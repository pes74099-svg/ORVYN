//! Обработчики сообщений из веб-страниц и горячие клавиши.
//!
//! Вынесено из `app.rs`, чтобы основной файл не разрастался.
//! Доступ к полям `App` остаётся через родительский модуль.

use super::*;

/// Страница может засыпать IPC предупреждениями: пишем в журнал не чаще
/// одного раза в 2 секунды, чтобы не раздувать лог и не грузить диск.
fn warn_ipc(message: &str) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    if now.saturating_sub(LAST.load(Ordering::Relaxed)) >= 2000 {
        LAST.store(now, Ordering::Relaxed);
        crate::logging::warn(message);
    }
}

impl App {
    pub(super) fn on_page(&mut self, id: usize, pane: u8, raw: &str) {
        let Ok(v) = serde_json::from_str::<Value>(raw) else { return };
        let kind = v["rb"].as_str().unwrap_or("");
        // Привилегированные сообщения принимаем только от внутренних страниц.
        // tab.url не подходит: about:blank не обновляет его, и обычная вкладка
        // выглядит как orvyn://newtab. Флаг выставляется в момент загрузки.
        let internal = if pane == 1 {
            self.tabs
                .iter()
                .find(|t| t.id == id)
                .and_then(|t| t.split.as_ref())
                .map(|sp| sp.url.is_empty() || sp.url.starts_with("orvyn://"))
                .unwrap_or(false)
        } else {
            self.tabs
                .iter()
                .find(|t| t.id == id)
                .map(|t| t.internal_page)
                .unwrap_or(false)
        };
        if !internal
            && matches!(
                kind,
                "shortcuts" | "shortcutsReset" | "panel" | "search" | "ready" | "dlPage"
            )
        {
            warn_ipc("page IPC: привилегированное сообщение от веб-страницы отклонено");
            return;
        }
        // Действия, которые может инициировать только пользователь активной
        // вкладки. Фоновая страница (рекламный iframe, старая вкладка) не должна
        // закрывать вкладки, звать hotkey, включать fullscreen или открывать окна.
        let active = self.tabs.get(self.active).map(|t| t.id) == Some(id);
        // Клик/клавиша в панели делают её целью адресной строки и Ctrl+W.
        if active && matches!(kind, "pointer" | "key" | "gesture" | "escape" | "ctxkey") {
            let next_pane = pane.min(1);
            if self.active_pane != next_pane {
                self.active_pane = next_pane;
                // Адресная строка/статус показывают активную панель.
                self.refresh();
            }
        }
        if !active
            && matches!(
                kind,
                "key" | "fullscreen" | "gesture" | "pointer" | "escape" | "newtab" | "proxytab"
                    | "ctxkey"
            )
        {
            return;
        }
        // Действия пользователя (клавиши, Escape, жест, fullscreen, ссылка
        // target=_blank) приходят от внедрённого скрипта с секретом моста.
        // Страница не знает секрет и не может напрямую попросить браузер
        // закрыть вкладку, открыть DevTools, заполнить пароль или открыть окно.
        let secret_ok = v["secret"].as_str() == Some(crate::adblock::bridge_secret());
        if matches!(
            kind,
            "key" | "escape" | "pointer" | "gesture" | "fullscreen" | "ctxkey"
        ) && !secret_ok
        {
            warn_ipc("page IPC: действие без секрета моста отклонено");
            return;
        }
        // newtab.html — внутренняя страница, ей секрет не нужен; веб-странице
        // для ссылки target=_blank он обязателен.
        if kind == "newtab" && !internal && !secret_ok {
            warn_ipc("page IPC: newtab без секрета моста отклонён");
            return;
        }
        match kind {
            "gm" => {
                self.on_gm_message(id, &v);
                return;
            }
            "userscriptPage" => {
                self.on_userscript_page(id, &v);
                return;
            }
            "pointer" => {
                // Клик по странице при открытом оверлее: закрываем панель/подсказки
                // и возвращаем контентный WebView в верхний слой единым проходом layout().
                self.close_overlays();
                // Фокус ушёл в страницу — снимаем синюю обводку с омнибокса,
                // иначе она остаётся висеть, пока пользователь работает с сайтом.
                let _ = self.chrome.evaluate_script(
                    "document.activeElement && document.activeElement.blur && document.activeElement.blur();",
                );
            }
            "escape" => {
                // Escape из контентного WebView (фокус не в chrome).
                // В F11 Escape выходит из полноэкранного режима, как в Chrome,
                // но полноэкранное видео страницы закрываем отдельно — его
                // обрабатывает сама страница, F11 при этом остаётся.
                if self.fullscreen && !self.in_video_fullscreen() {
                    self.toggle_fullscreen();
                } else {
                    self.close_overlays();
                }
            }
            "fullscreen" => {
                // Полноэкранное видео в правой панели пока не поддерживаем:
                // иначе split пришлось бы прятать и менять геометрию окна.
                if pane == 1 {
                    return;
                }
                // Видео вошло/вышло из полноэкранного режима элемента (YouTube F и т.п.).
                // Скрываем хром-бар, расширяем контент на всё окно и убираем панель
                // задач через borderless-fullscreen — как в Firefox.
                let on = v["on"].as_bool().unwrap_or(false);
                let cur = self.tabs.get(self.active).map(|t| t.id);
                let change = if on {
                    self.video_fullscreen_tab != cur
                } else {
                    self.video_fullscreen_tab == cur
                };
                if change {
                    self.video_fullscreen_tab = if on { cur } else { None };
                    // Сначала укладываем хром/контент, потом меняем режим окна:
                    // при входе панель уже скрыта, при выходе — уже показана.
                    self.layout();
                    if on {
                        self.enter_video_window_fullscreen();
                    } else {
                        self.exit_video_window_fullscreen();
                    }
                    self.refresh();
                }
            }
            "blocked" => {
                self.blocked = self.blocked.saturating_add(1);
                if let Some(h) = v["host"].as_str() {
                    let h = h.trim();
                    // Домен приходит из страницы: ограничиваем длину и число
                    // уникальных записей, иначе рекламный iframe мог раздуть
                    // blocked_domains тысячами строк и съесть память.
                    if !h.is_empty() && h.len() <= 255 {
                        if let Some(n) = self.blocked_domains.get_mut(h) {
                            *n = n.saturating_add(1);
                        } else if self.blocked_domains.len() < 4096 {
                            self.blocked_domains.insert(h.to_string(), 1);
                        }
                    }
                }
                if let Some(tab) = self.tabs.iter().find(|t| t.id == id) {
                    if let Some(h) = security::host_of(&tab.url) {
                        if let Some(n) = self.blocked_site.get_mut(&h) {
                            *n = n.saturating_add(1);
                        } else if self.blocked_site.len() < 4096 {
                            self.blocked_site.insert(h, 1);
                        }
                    }
                }
                if self.last_blocked.elapsed().as_millis() > 250 {
                    self.last_blocked = Instant::now();
                    let js = format!("window.setBlocked && window.setBlocked({});", self.blocked);
                    let _ = self.chrome.evaluate_script(&js);
                    if self.panel.as_deref() == Some("shield") {
                        self.refresh();
                    }
                }
            }
            "ytad" => {
                self.yt_blocked = self.yt_blocked.saturating_add(1);
                if self.last_blocked.elapsed().as_millis() > 250 {
                    self.last_blocked = Instant::now();
                    if matches!(self.panel.as_deref(), Some("shield") | Some("adblock")) {
                        self.refresh();
                    }
                }
            }
            "msstate" => {
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                    t.ms_media = v["media"].as_bool().unwrap_or(false);
                    t.ms_form = v["form"].as_bool().unwrap_or(false);
                    t.ms_focus = v["typing"].as_bool().unwrap_or(false);
                    t.ms_pip = v["pip"].as_bool().unwrap_or(false);
                    t.ms_streams = v["streams"].as_u64().unwrap_or(0).min(32) as u32;
                    let x = v["x"].as_f64().unwrap_or(0.0).max(0.0);
                    let y = v["y"].as_f64().unwrap_or(0.0).max(0.0);
                    if x > 0.0 || y > 0.0 {
                        t.last_scroll = (x, y);
                    }
                    if let Some(icon) = v["icon"].as_str() {
                        if !icon.is_empty() && icon.len() <= 2048 {
                            t.favicon = icon.to_string();
                        }
                    }
                }
            }
            "ready" => {
                if pane == 1 {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                        if let Some(sp) = t.split.as_mut() {
                            sp.first_load = false;
                        }
                    }
                    self.layout();
                    self.refresh();
                    return;
                }
                if !self.start_trace_frame {
                    self.start_trace_frame = true;
                    self.start_trace
                        .mark(&format!("content: first frame ready tab {id}"));
                }
                // newtab.html: первый кадр реально отрисован. Только теперь
                // показываем вкладку — до этого она лежала под старой/фоном.
                let active = self.tabs.get(self.active).map(|t| t.id) == Some(id);
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                    t.first_load = false;
                    if !active {
                        if let Some(wv) = t.webview.as_ref() {
                            let _ = wv.set_visible(false);
                            let _ = wv.set_memory_usage_level(MemoryUsageLevel::Low);
                        }
                    }
                }
                if active {
                    self.layout();
                    self.refresh();
                }
            }
            "heap" => {
                if let Some(mb) = v["mb"].as_f64() {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                        if pane == 1 {
                            if let Some(sp) = t.split.as_mut() {
                                sp.heap_mb = mb.max(0.0);
                            }
                        } else {
                            t.heap_mb = mb.max(0.0);
                        }
                    }
                }
            }
            "ctxkey" => {
                // Правая панель не имеет своего chrome-меню Firefox:
                // не подменяем координаты и оставляем стандартное меню.
                if pane == 1 {
                    return;
                }
                // Shift+F10/Menu: WebView2 не поднимает ContextMenuRequested,
                // поэтому страница присылает координаты и контекст сама.
                let Some(url) = self
                    .tabs
                    .iter()
                    .find(|t| t.id == id)
                    .map(|t| t.url.clone())
                else {
                    return;
                };
                if !(url.starts_with("http://")
                    || url.starts_with("https://")
                    || url.starts_with("file://"))
                {
                    return;
                }
                let x = v["x"].as_i64().unwrap_or(12) as i32;
                let y = v["y"].as_i64().unwrap_or(12) as i32;
                let editable = v["editable"].as_bool().unwrap_or(false);
                let sel = v["sel"].as_str().unwrap_or("").to_string();
                let link = v["link"].as_str().unwrap_or("").to_string();
                let kind = v["kind"].as_i64().unwrap_or(0) as i32;
                self.show_ctx_menu(
                    id,
                    x,
                    y,
                    kind,
                    link,
                    String::new(),
                    sel,
                    editable,
                    url,
                );
            }
            "gesture" => {
                // Отметка для контекстного меню: после жеста правой кнопкой
                // меню не открываем (оно всплывало бы поверх навигации).
                self.gesture_at.store(now_ms(), Ordering::Relaxed);
                let action = v["action"].as_str().unwrap_or("");
                let wv = self
                    .tabs
                    .iter()
                    .find(|t| t.id == id)
                    .and_then(|t| {
                        if pane == 1 {
                            t.split.as_ref().and_then(|sp| sp.webview.as_ref())
                        } else {
                            t.webview.as_ref()
                        }
                    });
                if let Some(wv) = wv {
                    match action {
                        "back" => {
                            let _ = wv.go_back();
                        }
                        "forward" => {
                            let _ = wv.go_forward();
                        }
                        "top" => {
                            let _ = wv.evaluate_script("window.scrollTo({top:0,behavior:'smooth'})");
                        }
                        "bottom" => {
                            let _ = wv.evaluate_script(
                                "window.scrollTo({top:document.documentElement.scrollHeight,behavior:'smooth'})",
                            );
                        }
                        _ => {}
                    }
                }
                if action == "back" || action == "forward" {
                    self.refresh();
                }
            }
            "key" => {
                if let Some(combo) = v["combo"].as_str() {
                    self.hotkey(combo);
                }
            }
            "newtab" => {
                if let Some(url) = v["url"].as_str() {
                    let incog = self.tabs.iter().find(|t| t.id == id).map(|t| t.incognito).unwrap_or(false);
                    // Адрес с новой вкладки открываем сразу на виду, а не фоном:
                    // иначе кажется, что клик ничего не сделал.
                    self.new_tab_full(Some(url.to_string()), true, false, false, incog);
                }
            }
            "proxytab" => {
                if let Some(url) = v["url"].as_str() {
                    if self.store.settings.proxy_ready() {
                        self.new_tab_full(Some(url.to_string()), true, true, false, false);
                    } else {
                        self.panel = Some("music".to_string());
                        self.layout();
                        self.refresh();
                    }
                }
            }
            "dlPage" => {
                self.on_downloads_page(id, pane, &v);
                return;
            }
            "panel" => {
                if let Some(name) = v["name"].as_str() {
                    self.panel = Some(name.to_string());
                    if self.panel.as_deref() == Some("monitor") {
                        self.sample_stats();
                    }
                    self.layout();
                    self.refresh();
                }
            }
            "shortcuts" => {
                let mut list = Vec::new();
                if let Some(items) = v["items"].as_array() {
                    for it in items.iter().take(12) {
                        let url = it["url"].as_str().unwrap_or("").trim().to_string();
                        let title = it["title"].as_str().unwrap_or("").trim().to_string();
                        let ok = url == "#music"
                            || url.starts_with("http://")
                            || url.starts_with("https://");
                        if !ok || url.is_empty() {
                            continue;
                        }
                        list.push(storage::Shortcut {
                            title: if title.is_empty() { url.clone() } else { title },
                            url,
                        });
                    }
                }
                self.store.shortcuts = list;
                storage::save(&self.store);
                self.reload_newtabs();
                self.status = "Быстрые сайты сохранены.".to_string();
                self.refresh();
            }
            "shortcutsReset" => {
                self.store.shortcuts.clear();
                storage::save(&self.store);
                self.reload_newtabs();
                self.status = "Быстрые сайты сброшены.".to_string();
                self.refresh();
            }
            "search" => {
                if let Some(q) = v["q"].as_str() {
                    if q.trim().is_empty() {
                        return;
                    }
                    if pane == 1 {
                        let url = format!(
                            "https://duckduckgo.com/?q={}",
                            encode_query(q)
                        );
                        self.navigate_split(&url);
                    } else if let Some(idx) = self.tabs.iter().position(|t| t.id == id) {
                        self.start_search_at(idx, q);
                    }
                }
            }
            "pw" => self.on_password_message(id, &v),
            "allowbad" => {
                // Разрешение опасного сайта принимаем только от той вкладки,
                // которой Rust сам показал страницу предупреждения.
                if self.bad_override != Some(id) || self.bad_override_pane != pane {
                    warn_ipc("page IPC: allowbad без страницы предупреждения отклонён");
                    return;
                }
                self.bad_override = None;
                if let Some(url) = v["url"].as_str() {
                    if let Some(host) = security::host_of(url) {
                        self.guard.allow(&host);
                    }
                    if pane == 1 {
                        self.navigate_split(url);
                    } else {
                        self.navigate(url);
                    }
                }
            }
            "gonav" => {
                if let Some(url) = v["url"].as_str() {
                    if pane == 1 {
                        self.navigate_split(url);
                    } else {
                        self.navigate(url);
                    }
                }
            }
            _ => {}
        }
    }

    /// Закрывает панель и/или список подсказок независимо от того, где фокус.
    fn close_overlays(&mut self) {
        let had_panel = self.panel.take().is_some();
        let had_menu = self.tab_menu.take().is_some();
        let had_dom = self.dom_overlay.take().is_some();
        let had_ctx = self.ctx_menu_tab.take().is_some();
        let had_bubble = self.download_bubble.take().is_some();
        let had_sug = self.suggesting;
        if had_sug {
            self.suggesting = false;
            self.suggest_rect = None;
            let _ = self
                .chrome
                .evaluate_script("window.__orvynHideSug && window.__orvynHideSug();");
        }
        if had_dom {
            // Меню закладки рисует ui.html: без этого вызова оно осталось бы
            // висеть после клика/Escape по странице.
            let _ = self
                .chrome
                .evaluate_script("window.__orvynHideBmMenu && window.__orvynHideBmMenu();");
        }
        if had_ctx {
            // Меню страницы живёт в chrome-слое: клик/Escape по контенту
            // закрывает его так же, как панель.
            let _ = self
                .chrome
                .evaluate_script("window.__orvynHideCtxMenu && window.__orvynHideCtxMenu();");
        }
        if had_panel || had_sug || had_menu || had_dom || had_ctx || had_bubble {
            self.layout();
            self.refresh();
        }
    }

    pub(super) fn hotkey(&mut self, combo: &str) {
        match combo {
            "ctrl+1" | "ctrl+2" | "ctrl+3" | "ctrl+4" | "ctrl+5" | "ctrl+6" | "ctrl+7" | "ctrl+8" => {
                let idx = combo.chars().last().and_then(|c| c.to_digit(10)).unwrap_or(1) as usize;
                if idx > 0 && idx <= self.tabs.len() {
                    self.select(idx - 1);
                }
            }
            "ctrl+9" => {
                if !self.tabs.is_empty() {
                    self.select(self.tabs.len() - 1);
                }
            }
            "ctrl+t" => self.new_tab(None, true),
            "shift+escape" => {
                self.panel = Some("tasks".to_string());
                self.sample_stats();
                self.layout();
                self.refresh();
            }
            "ctrl+shift+t" => self.reopen_closed(),
            "ctrl+shift+n" => self.new_incognito(),
            "ctrl+w" => {
                if self.active_pane == 1
                    && self.current_tab().and_then(|t| t.split.as_ref()).is_some()
                {
                    self.split_close();
                } else if let Some(t) = self.current_tab() {
                    let id = t.id;
                    self.close_tab(id);
                }
            }
            "ctrl+l" => {
                let _ = self.chrome.focus();
                let _ = self.chrome.evaluate_script("window.focusBar && window.focusBar();");
            }
            "ctrl+r" | "f5" => self.reload_active(),
            "f11" => self.toggle_fullscreen(),
            "ctrl+d" => self.toggle_bookmark(),
            "ctrl+tab" => self.cycle(1),
            "ctrl+shift+tab" => self.cycle(-1),
            "ctrl+shift+i" => {
                if let Some(wv) = self.active_webview() {
                    wv.open_devtools();
                }
            }
            "alt+arrowleft" => {
                if let Some(wv) = self.active_webview() {
                    let _ = wv.go_back();
                }
                self.refresh();
            }
            "alt+arrowright" => {
                if let Some(wv) = self.active_webview() {
                    let _ = wv.go_forward();
                }
                self.refresh();
            }
            "alt+home" => {
                let home = self.store.settings.homepage.clone();
                self.navigate(&home);
            }
            "ctrl+equal" | "ctrl++" | "ctrl+=" => self.zoom_by(0.1),
            "ctrl+-" => self.zoom_by(-0.1),
            "ctrl+0" => self.zoom_by(0.0),
            "ctrl+shift+d" => {
                if let Some(t) = self.current_tab() {
                    let id = t.id;
                    self.duplicate_tab(id);
                }
            }
            "ctrl+f" => self.find_in_page(),
            "ctrl+m" => {
                if let Some(t) = self.current_tab() {
                    let id = t.id;
                    self.toggle_mute(id);
                }
            }
            // Chrome-стиль: меню профилей доступно и со страницы, не только из тулбара.
            "ctrl+shift+m" => {
                self.panel = Some("profile".to_string());
                self.refresh_profiles_cache();
                self.layout();
                self.refresh();
            }
            "ctrl+shift+a" => {
                self.panel = Some("tabs".to_string());
                self.layout();
                self.refresh();
            }
            "ctrl+shift+b" => {
                let next = !self.store.settings.bookmarks_bar;
                self.set_setting("bookmarksBar", &serde_json::Value::Bool(next));
            }
            "ctrl+h" => {
                self.panel = Some("history".to_string());
                self.layout();
                self.refresh();
            }
            "ctrl+j" => {
                self.panel = Some("downloads".to_string());
                self.layout();
                self.refresh();
            }
            "ctrl+shift+o" => {
                self.panel = Some("bookmarks".to_string());
                self.layout();
                self.refresh();
            }
            "ctrl+shift+delete" => {
                self.panel = Some("clean".to_string());
                self.scan_profile_size();
                self.layout();
                self.refresh();
            }
            "ctrl+shift+l" => self.vault_fill_current(),
            "alt+a" => {
                self.panel = Some("ai".to_string());
                self.layout();
                self.refresh();
            }
            _ => {}
        }
    }

    pub(super) fn zoom_by(&mut self, d: f64) {
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.zoom = if d == 0.0 { 1.0 } else { (t.zoom + d).clamp(0.25, 5.0) };
            let z = t.zoom;
            if let Some(wv) = t.webview.as_ref() {
                let _ = wv.zoom(z);
            }
        }
        self.refresh();
    }
}
