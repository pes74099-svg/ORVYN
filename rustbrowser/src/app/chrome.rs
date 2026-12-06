//! Команды из интерфейса браузера (chrome WebView).
//!
//! Вынесено из app.rs: разбор одной большой строки команд стал отдельным модулем.

use super::*;

impl App {
    pub(super) fn on_chrome(&mut self, raw: &str) {
        let Ok(v) = serde_json::from_str::<Value>(raw) else { return };
        let cmd = v["cmd"].as_str().unwrap_or("").to_string();
        match cmd.as_str() {
            "newTab" => {
                let url = v["url"].as_str().map(|s| s.to_string());
                let incog = self.current_tab().map(|t| t.incognito).unwrap_or(false);
                self.new_tab_full(url, true, false, false, incog);
            }
            "newIncognito" => self.new_incognito(),
            "splitOpen" => {
                if let Some(id) = v["id"].as_u64() {
                    if let Some(pos) = self.tabs.iter().position(|t| t.id == id as usize) {
                        if pos != self.active {
                            self.select(pos);
                        }
                    }
                }
                let url = v["url"].as_str().map(|s| s.to_string());
                let title = v["title"].as_str().map(|s| s.to_string());
                self.split_open(url, title);
            }
            "splitClose" => {
                if let Some(id) = v["id"].as_u64() {
                    self.split_close_for(id as usize);
                } else {
                    self.split_close();
                }
            }
            "splitSwap" => {
                if let Some(id) = v["id"].as_u64() {
                    self.split_swap_for(id as usize);
                } else {
                    self.split_swap();
                }
            }
            "splitRatio" => {
                if let Some(value) = v["value"].as_f64() {
                    self.set_split_ratio(value, v["commit"].as_bool().unwrap_or(false));
                }
            }
            "closeTab" => {
                let id = v["id"]
                    .as_u64()
                    .or_else(|| self.current_tab().map(|t| t.id as u64))
                    .unwrap_or(0);
                self.close_tab(id as usize);
            }
            "selectTab" => {
                if let Some(id) = v["id"].as_u64() {
                    if let Some(pos) = self.tabs.iter().position(|t| t.id == id as usize) {
                        self.select(pos);
                    }
                }
            }
            "pinTab" => {
                if let Some(id) = v["id"].as_u64() {
                    self.toggle_pin(id as usize);
                }
            }
            "muteTab" => {
                if let Some(id) = v["id"].as_u64() {
                    self.toggle_mute(id as usize);
                }
            }
            "dupTab" => {
                if let Some(id) = v["id"].as_u64() {
                    self.duplicate_tab(id as usize);
                }
            }
            "reloadTab" => {
                if let Some(id) = v["id"].as_u64() {
                    self.reload_tab(id as usize);
                }
            }
            "closeOtherTabs" => {
                if let Some(id) = v["id"].as_u64() {
                    self.close_other_tabs(id as usize);
                }
            }
            "closeTabsRight" => {
                if let Some(id) = v["id"].as_u64() {
                    self.close_tabs_right(id as usize);
                }
            }
            "quit" => {
                let _ = self.proxy.send_event(UserEvent::Quit);
            }
            "windowMin" => {
                self.window.set_minimized(true);
            }
            "windowMax" => self.toggle_maximize(),
            "windowFull" => self.toggle_fullscreen(),
            "windowClose" => self.request_close(),
            "windowDrag" => {
                let _ = self.window.drag_window();
            }
            "findInPage" => self.find_in_page(),
            "copySelection" => self.copy_selection(),
            "copyLinks" => self.copy_links(),
            "reader" => self.reader_mode(),
            "translate" => {
                let lang = v["lang"]
                    .as_str()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| self.store.settings.translate_lang.clone());
                self.translate_page(&lang);
            }
            "qr" => self.show_qr(),
            "screenshot" => self.screenshot(),
            "savePage" => self.save_page(),
            "reopenTab" => {
                if let Some(idx) = v["idx"].as_u64() {
                    self.reopen_closed_idx(Some(idx as usize));
                } else {
                    self.reopen_closed();
                }
            }
            "restoreSession" => {
                // Снимок после сбоя хранится отдельно: кнопка должна реально
                // открыть вкладки, а не просто закрыть плашку.
                let (saved, active) = if !self.recovery_session.is_empty() {
                    (std::mem::take(&mut self.recovery_session), self.recovery_active)
                } else {
                    (self.store.session.clone(), self.store.session_active)
                };
                let n = saved.len();
                self.panel = None;
                if n == 0 {
                    self.status = "Сессия пуста.".to_string();
                    self.layout();
                    self.refresh();
                    return;
                }
                // Пустая вкладка-заглушка не должна оставаться рядом с сессией:
                // иначе активная вкладка смещается на единицу.
                if self.tabs.len() == 1 {
                    let only = &self.tabs[0];
                    let placeholder = !only.pinned
                        && !only.incognito
                        && (only.url.is_empty()
                            || only.url == "orvyn://newtab"
                            || only.url == "about:blank");
                    if placeholder {
                        // Заглушку убираем через тот же безопасный путь, что и
                        // обычное закрытие: у newtab в фокусе поиск, и резкое
                        // уничтожение WebView может уронить ctfmon.exe.
                        let mut only = self.tabs.remove(0);
                        if let Some(wv) = only.webview.take() {
                            self.retire_webview(wv);
                        }
                        drop(only);
                        self.active = 0;
                    }
                }
                let ok = self.load_session_tabs(saved, active);
                self.recovery_active = 0;
                if ok {
                    self.status = format!("Восстановлено вкладок: {n}.");
                } else {
                    self.new_tab(None, true);
                    self.status = "Не удалось восстановить сессию: снимок пуст.".to_string();
                }
                self.layout();
                self.refresh();
            }
            "navigate" => {
                let text = v["text"].as_str().unwrap_or("").to_string();
                self.navigate(&text);
            }
            "back" => {
                if let Some(wv) = self.active_webview() {
                    let _ = wv.go_back();
                }
                self.refresh();
            }
            "forward" => {
                if let Some(wv) = self.active_webview() {
                    let _ = wv.go_forward();
                }
                self.refresh();
            }
            "reload" => self.reload_active(),
            "tabMenu" => {
                self.tab_menu = v["id"].as_u64().map(|x| x as usize);
                let open = self.tab_menu.is_some();
                if open {
                    self.sample_stats();
                }
                self.layout();
                self.refresh();
            }
            "tabMenuClose" => {
                if self.tab_menu.take().is_some() {
                    self.layout();
                    self.refresh();
                }
            }
            "domOverlay" => {
                // Прямоугольник меню, нарисованного в ui.html (#bmmenu/#ctxmenu),
                // в логических пикселях. null означает «меню закрыто».
                self.dom_overlay = v.get("rect").and_then(|r| r.as_array()).and_then(|a| {
                    if a.len() != 4 {
                        return None;
                    }
                    let x = a[0].as_f64()?;
                    let y = a[1].as_f64()?;
                    let w = a[2].as_f64()?;
                    let h = a[3].as_f64()?;
                    if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
                        return None;
                    }
                    Some((x, y, w.max(1.0), h.max(1.0)))
                });
                let keep_panel = v.get("keepPanel").and_then(|k| k.as_bool()).unwrap_or(false);
                if self.dom_overlay.is_some() {
                    // Меню закладки должно быть поверх остальных оверлеев;
                    // контекстное меню внутри панели (keepPanel) не закрывает саму панель.
                    if !keep_panel {
                        self.panel = None;
                    }
                    self.tab_menu = None;
                    self.suggesting = false;
                    self.suggest_rect = None;
                }
                self.layout();
                self.refresh();
            }
            "ctxAct" => {
                let act = v["act"].as_str().unwrap_or("").to_string();
                self.ctx_action(&act, &v);
            }
            "ctxClose" => {
                // Меню закрыл сам ui.html (Escape/клик): оверлей уже снят.
                self.ctx_menu_tab = None;
            }
            "discardTab" => {
                let id = v["id"].as_u64().unwrap_or(0) as usize;
                let idx = self.tabs.iter().position(|t| t.id == id);
                if let Some(i) = idx {
                    if self.discard_tab_ms(i) {
                        self.status = "Вкладка выгружена для экономии памяти.".to_string();
                        self.save_session();
                    } else {
                        self.status = format!("Нельзя выгрузить: {}.", self.ms_block_reason(i));
                    }
                }
                self.tab_menu = None;
                self.layout();
                self.refresh();
            }
            "discardOthers" => {
                let keep = v["id"].as_u64().unwrap_or(0) as usize;
                let mut n = 0usize;
                for i in 0..self.tabs.len() {
                    if self.tabs[i].id != keep && self.can_discard(i) && self.discard_tab_ms(i) {
                        n += 1;
                    }
                }
                if n > 0 {
                    self.save_session();
                }
                self.status = format!("Выгружено вкладок: {n}.");
                self.tab_menu = None;
                self.layout();
                self.refresh();
            }
            "msExceptionTab" => {
                let id = v["id"].as_u64().unwrap_or(0) as usize;
                if let Some(t) = self.tabs.iter().find(|t| t.id == id) {
                    let host = security::host_of(&t.url).unwrap_or_default();
                    if let Some(h) = storage::clean_site(&host) {
                        let list = &mut self.store.settings.ms_exceptions;
                        if !list.contains(&h) {
                            list.push(h.clone());
                            list.sort();
                            list.dedup();
                        }
                        storage::save(&self.store);
                        self.status = format!("{h} всегда активен: вкладка не будет выгружаться.");
                    }
                }
                self.tab_menu = None;
                self.layout();
                self.refresh();
            }
            "killTabProcess" => {
                let id = v["id"].as_u64().unwrap_or(0) as usize;
                let pid = self.tabs.iter().find(|t| t.id == id).map(|t| t.pid).unwrap_or(0);
                // PID вкладки — это HWND хоста, а не рендерера. Завершать его
                // нельзя: так можно убить сам ORVYN, а после переиспользования
                // PID — чужой процесс (например, ctfmon.exe -> Fail Fast).
                if pid > 0 && process_image_name(pid) == "msedgewebview2.exe" {
                    match unsafe {
                        windows::Win32::System::Threading::OpenProcess(
                            windows::Win32::System::Threading::PROCESS_TERMINATE,
                            false,
                            pid,
                        )
                    } {
                        Ok(h) => {
                            let ok = unsafe {
                                windows::Win32::System::Threading::TerminateProcess(h, 1)
                            }
                            .is_ok();
                            let _ = unsafe { windows::Win32::Foundation::CloseHandle(h) };
                            self.status = if ok {
                                format!("Процесс вкладки (pid {pid}) завершён.")
                            } else {
                                "Не удалось завершить процесс.".to_string()
                            };
                        }
                        Err(e) => self.status = format!("Не удалось открыть процесс: {e}"),
                    }
                } else if let Some(t) = self.tabs.iter().find(|t| t.id == id) {
                    // Безопасный путь: не трогаем чужие PID, просто перезагружаем.
                    if let Some(wv) = t.webview.as_ref() {
                        let _ = wv.reload();
                        self.status = "Вкладка перезагружена.".to_string();
                    } else {
                        self.status = "Вкладка уже выгружена — откроется при выборе.".to_string();
                    }
                } else {
                    self.status = "Вкладка не найдена.".to_string();
                }
                self.refresh();
            }
            "msApplyRec" => {
                let rec = if (self.sys_mem.total_mb > 0.0 && self.sys_mem.total_mb < 8704.0)
                    || self.energy_low()
                    || self.tabs.len() >= 40
                {
                    "balanced"
                } else {
                    "balanced"
                };
                self.set_setting("memorySaverMode", &serde_json::Value::String(rec.to_string()));
                self.status = "Рекомендуемый режим применён.".to_string();
                self.refresh();
            }
            "msDiscardAll" => {
                let mut n = 0usize;
                for i in 0..self.tabs.len() {
                    if self.can_discard(i) && self.discard_tab_ms(i) {
                        n += 1;
                    }
                }
                if n > 0 {
                    self.save_session();
                }
                self.status = format!("Выгружено вкладок: {n}.");
                self.refresh();
            }
            "home" => {
                let home = self.store.settings.homepage.clone();
                self.navigate(&home);
            }
            "bookmark" => self.toggle_bookmark(),
            "panel" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                // Любая панель перекрывает полосу вкладок: открытое меню
                // вкладки/полосы закрываем, иначе оно висит поверх панели.
                self.tab_menu = None;
                // Панель — модальный слой: нижняя панель загрузок Chrome
                // уступает ей место, как в браузере при открытии меню.
                self.download_bubble = None;
                let was_recovered = self.panel.as_deref() == Some("recovered");
                self.panel = match name.as_str() {
                    "" => None,
                    other => {
                        if self.panel.as_deref() == Some(other) {
                            None
                        } else {
                            Some(other.to_string())
                        }
                    }
                };
                // Плашку закрыли (или ушли в другую панель), не восстановив:
                // снимок больше не предлагаем и не блокируем им save_session.
                if was_recovered && self.panel.as_deref() != Some("recovered") {
                    self.recovery_session.clear();
                    self.recovery_active = 0;
                }
                if self.panel.as_deref() == Some("monitor") {
                    self.sample_stats();
                }
                // Статус загрузок относится к прошлому открытию панели;
                // не тащим старое сообщение в новый список.
                if self.panel.as_deref() == Some("downloads") {
                    self.status.clear();
                }
                if matches!(self.panel.as_deref(), Some("performance") | Some("tasks")) {
                    self.sample_stats();
                    self.ms_refresh_system();
                }
                if self.panel.as_deref() == Some("clean") {
                    self.scan_profile_size();
                }
                if matches!(self.panel.as_deref(), Some("passwords") | Some("pwmenu")) {
                    self.vault_last_use = Instant::now();
                    if self.vault.is_none() && !self.vault_manual_lock {
                        let _ = self.ensure_vault("");
                    }
                }
                if self.panel.as_deref() == Some("import") {
                    self.scan_import();
                }
                // Панель профилей: обновляем список и отметки «открыт в другом окне».
                if self.panel.as_deref() == Some("profile") {
                    self.refresh_profiles_cache();
                }
                self.layout();
                self.refresh();
            }
            "checkUpdate" => {
                if !self.update_checking {
                    self.update_checking = true;
                    self.update_result = None;
                    self.status = "Проверяю обновления…".to_string();
                    let proxy = self.proxy.clone();
                    std::thread::spawn(move || {
                        let _ = proxy.send_event(UserEvent::Update(update::check()));
                    });
                }
                self.refresh();
            }
            "openUpdate" => {
                if let Some(Ok(r)) = &self.update_result {
                    let url = r
                        .setup_url
                        .clone()
                        .unwrap_or_else(|| r.url.clone());
                    if !url.is_empty() {
                        self.panel = None;
                        self.new_tab_full(Some(url), true, false, false, false);
                    }
                }
            }
            "syncPick" => self.sync_pick(),
            "syncNow" => self.sync_now(),
            "suggest" => {
                let open = v["open"].as_bool().unwrap_or(false);
                let rect = if open {
                    match (
                        v["x"].as_f64(),
                        v["y"].as_f64(),
                        v["w"].as_f64(),
                        v["h"].as_f64(),
                    ) {
                        (Some(x), Some(y), Some(w), Some(h)) if w > 0.0 && h > 0.0 => {
                            Some((x, y, w, h))
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                if self.suggesting != open || self.suggest_rect != rect {
                    self.suggesting = open;
                    self.suggest_rect = rect;
                    self.layout();
                    self.refresh();
                }
            }
            "fullbar" => {
                // F11: верхняя строка выехала/спряталась. Регион и z-order
                // пересчитывает layout(), размеры контента не меняются.
                self.fullbar = v["open"].as_bool().unwrap_or(false) && self.fullscreen;
                self.last_overlay = u8::MAX;
                self.layout();
            }
            "tabCard" => {
                let open = v["open"].as_bool().unwrap_or(false);
                self.tab_card_rect = if open {
                    match (
                        v["x"].as_f64(),
                        v["y"].as_f64(),
                        v["w"].as_f64(),
                        v["h"].as_f64(),
                    ) {
                        (Some(x), Some(y), Some(w), Some(h)) if w > 0.0 && h > 0.0 => {
                            Some((x, y, w, h))
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                self.layout();
                self.refresh();
            }
            "panelRect" => {
                let open = v["open"].as_bool().unwrap_or(false);
                self.panel_rect = if open {
                    match (
                        v["x"].as_f64(),
                        v["y"].as_f64(),
                        v["w"].as_f64(),
                        v["h"].as_f64(),
                    ) {
                        (Some(x), Some(y), Some(w), Some(h)) if w > 0.0 && h > 0.0 => {
                            Some((x, y, w, h))
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                self.layout();
                self.refresh();
            }
            "moveTab" => {
                if let (Some(id), Some(index)) = (v["id"].as_u64(), v["index"].as_u64()) {
                    self.move_tab(id as usize, index as usize);
                }
            }
            "cycleTab" => {
                self.cycle(v["delta"].as_i64().unwrap_or(1));
            }
            "delBookmark" => {
                if let Some(url) = v["url"].as_str() {
                    self.store.bookmarks.retain(|b| b.url != url);
                    crate::db::remove_bookmark(url);
                    storage::save(&self.store);
                }
                self.refresh();
            }
            "editBookmark" => {
                let old = v["url"].as_str().unwrap_or("").to_string();
                let new_url = v["newUrl"].as_str().unwrap_or(&old).to_string();
                let title = v["title"].as_str().unwrap_or("").to_string();
                if !old.is_empty() && !new_url.is_empty() {
                    if let Some(b) = self.store.bookmarks.iter_mut().find(|b| b.url == old) {
                        b.url = new_url.clone();
                        b.title = title.clone();
                        crate::db::remove_bookmark(&old);
                        crate::db::upsert_bookmark(&new_url, &title);
                        storage::save(&self.store);
                    }
                }
                self.refresh();
            }
            "reorderBookmark" => {
                let from = v["from"].as_str().unwrap_or("");
                let to = v["to"].as_str().unwrap_or("");
                if !from.is_empty() && !to.is_empty() && from != to {
                    let bm = &mut self.store.bookmarks;
                    let i = bm.iter().position(|b| b.url == from);
                    let j = bm.iter().position(|b| b.url == to);
                    if let (Some(i), Some(j)) = (i, j) {
                        let item = bm.remove(i);
                        let j2 = if j > i { j - 1 } else { j };
                        bm.insert(j2, item);
                        crate::db::replace_bookmarks(bm.as_slice());
                        storage::save(&self.store);
                    }
                }
                self.refresh();
            }
            "clearHistory" => self.clear_data("history"),
            "devtools" => {
                if let Some(wv) = self.current_tab().and_then(|t| t.webview.as_ref()) {
                    wv.open_devtools();
                }
                self.panel = None;
                self.layout();
                self.refresh();
            }
            "userscripts" => {
                let dir = adblock::userscript_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = adblock::user_scripts();
                let _ = std::process::Command::new("explorer").arg(&dir).spawn();
                self.panel = None;
                self.layout();
                self.refresh();
            }
            "music" => {
                self.panel = if self.panel.as_deref() == Some("music") {
                    None
                } else {
                    Some("music".to_string())
                };
                self.layout();
                self.refresh();
            }
            "proxy" => {
                self.save_proxy_form(&v);
                if self.store.settings.proxy_on && !self.store.settings.proxy_ready() {
                    self.store.settings.proxy_on = false;
                    self.proxy_status = "Не хватает адреса или порта — прокси выключен.".to_string();
                    storage::save(&self.store);
                } else if self.store.settings.proxy_on {
                    self.proxy_status = "Прокси включён: музыка пойдёт через него.".to_string();
                } else {
                    self.proxy_status = "Прокси выключен.".to_string();
                }
                self.panel = Some("music".to_string());
                self.layout();
                self.refresh();
            }
            "proxyTest" => {
                self.save_proxy_form(&v);
                if let Some((_, host, port)) = self.store.settings.proxy_parts() {
                    self.proxy_status = "Проверяю прокси…".to_string();
                    let proxy = self.proxy.clone();
                    std::thread::spawn(move || {
                        let _ = proxy.send_event(UserEvent::ProxyTest(probe_proxy(&host, &port)));
                    });
                } else {
                    self.proxy_status = "Укажи сервер и порт.".to_string();
                }
                self.panel = Some("music".to_string());
                self.refresh();
            }
            "toggle" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                let current = match name.as_str() {
                    "snow" => self.store.settings.snow,
                    "particles" => self.store.settings.particles || self.store.settings.snow,
                    "particlesMixed" => self.store.settings.particles_mixed,
                    "glow" => self.store.settings.glow,
                    "anim" => self.store.settings.anim,
                    "restore" => self.store.settings.restore_session,
                    "memSaver" => self.store.settings.memory_saver,
                    "hw" => self.store.settings.hw_accel,
                    "bg" => self.store.settings.bg_limit,
                    "permNotif" => self.store.settings.perm_notifications,
                    "permGeo" => self.store.settings.perm_geolocation,
                    "permCam" => self.store.settings.perm_camera,
                    "permMic" => self.store.settings.perm_microphone,
                    "protection" => self.store.settings.protection_on,
                    "youtubeBlockAds" => self.store.settings.youtube_block_ads,
                    "adblockRulesAuto" => self.store.settings.adblock_rules_auto_update,
                    "redirectGuard" => self.store.settings.redirect_guard,
                    "dlGuard" => self.store.settings.download_guard,
                    "allowMultiDl" => self.store.settings.allow_multi_downloads,
                    "tabMetrics" => self.store.settings.tab_metrics,
                    "lazyTabs" => self.store.settings.lazy_tabs,
                    "autoClean" => self.store.settings.auto_clean,
                    "cleanHistory" => self.store.settings.clean_history,
                    "cleanCache" => self.store.settings.clean_cache,
                    "cleanCookies" => self.store.settings.clean_cookies,
                    "closeWarn" => self.store.settings.close_warn,
                    "bkBookmarks" => self.store.settings.backup_bookmarks,
                    "bkSettings" => self.store.settings.backup_settings,
                    "bkHistory" => self.store.settings.backup_history,
                    "bkSession" => self.store.settings.backup_session,
                    "bkSpaces" => self.store.settings.backup_spaces,
                    "bkSets" => self.store.settings.backup_sets,
                    "bkReplace" => self.store.settings.backup_replace,
                    "toolbarHidden" => self.store.settings.toolbar_hidden,
                    "panelLeft" => self.store.settings.panel_left,
                    "addressRow" => self.store.settings.address_row,
                    "warpAuto" => self.store.settings.warp_auto,
                    "particlesPauseSettings" => self.store.settings.particles_pause_settings,
                    "particlesAutoOptimize" => self.store.settings.particles_auto_optimize,
                    "particlesNewyearPages" => self.store.settings.particles_newyear_pages,
                    "particlesNewyearChrome" => self.store.settings.particles_newyear_chrome,
                    "particlesFocusDim" => self.store.settings.particles_focus_dim,
                    "particlesPauseMinimized" => self.store.settings.particles_pause_minimized,
                    "particlesPauseBattery" => self.store.settings.particles_pause_battery,
                    "winterAuto" => self.store.settings.winter_auto,
                    "winterOn" => self.store.settings.winter_on,
                    "decorSettle" => self.store.settings.decor_settle,
                    "snowDrag" => self.store.settings.snow_drag,
                    "plowOn" => self.store.settings.plow_on,
                    "countdownOn" => self.store.settings.countdown_on,
                    "frostOn" => self.store.settings.frost_on,
                    "fireworksOn" => self.store.settings.fireworks_on,
                    "ntpSettle" => self.store.settings.ntp_settle,
                    "ntpSearchRing" => self.store.settings.ntp_search_ring,
                    "treeOn" => self.store.settings.tree_on,
                    "treeSnow" => self.store.settings.tree_snow,
                    "treeStar" => self.store.settings.tree_star,
                    "treeGifts" => self.store.settings.tree_gifts,
                    "treeGarland" => self.store.settings.tree_garland,
                    "aiOn" => self.store.settings.ai_on,
                    "aiSave" => self.store.settings.ai_save,
                    "mouseGestures" => self.store.settings.mouse_gestures,
                    "bookmarksBar" => self.store.settings.bookmarks_bar,
                    "passwordSaveOffer" => self.store.settings.password_save_offer,
                    "passwordAutofill" => self.store.settings.password_autofill,
                    "passwordGenerator" => self.store.settings.password_generator,
                    "passwordPrivateFill" => self.store.settings.password_private_fill,
                    "passwordBreachCheck" => self.store.settings.password_breach_check,
                    "passwordAutofillSingle" => self.store.settings.password_autofill_single,
                    "passwordSubdomains" => self.store.settings.password_subdomains,
                    "userscriptsEnabled" => self.store.settings.userscripts_enabled,
                    "userscriptsPrivate" => self.store.settings.userscripts_private,
                    "userscriptsCookies" => self.store.settings.userscripts_cookies,
                    "userscriptsCatalogSleazy" => self.store.settings.userscripts_catalog_sleazy,
                    _ => return,
                };
                self.apply_toggle(&name, !current);
            }
            "set" => {
                let key = v["key"].as_str().unwrap_or("").to_string();
                self.set_setting(&key, &v["value"]);
            }
            "clear" => {
                let what = v["what"].as_str().unwrap_or("").to_string();
                self.clear_data(&what);
            }
            "cleanNow" => self.clean_selected(),
            "cleanUsage" => self.scan_usage(),
            "spaceNew" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                let icon = v["icon"].as_str().unwrap_or("star").to_string();
                self.workspace_new(&name, &icon);
            }
            "spaceOpen" => {
                if let Some(id) = v["id"].as_u64() {
                    self.workspace_open(id);
                }
            }
            "spaceSave" => self.workspace_save(),
            "tabGroup" => {
                if let Some(id) = v["id"].as_u64() {
                    let name = v["name"].as_str().unwrap_or("").to_string();
                    self.set_tab_group(id as usize, &name);
                }
            }
            "groupRename" => {
                let old = v["old"].as_str().unwrap_or("").to_string();
                let new = v["name"].as_str().unwrap_or("").to_string();
                self.rename_group(&old, &new);
            }
            "groupClear" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                self.clear_group(&name);
            }
            "groupFocus" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                self.focus_group(&name);
            }
            "groupCollapse" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                self.group_toggle_collapse(&name);
            }
            "groupNewTab" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                self.group_new_tab(&name);
            }
            "groupUngroup" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                self.group_ungroup(&name);
            }
            "groupClose" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                self.group_close(&name);
            }
            "switchProfile" | "openProfile" => {
                let id = v["id"].as_str().unwrap_or("").to_string();
                if !storage::valid_profile_slug(&id) { return; }
                if id == self.profile_id {
                    self.status = "Этот профиль уже открыт в текущем окне.".to_string();
                    self.refresh();
                    return;
                }
                let name = self
                    .profiles_cache
                    .iter()
                    .find(|p| p.id == id)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| storage::profile_display_name(&id));
                // Chromium-стиль: другой профиль открывается отдельным окном,
                // текущее окно и его вкладки не закрываются. Если окно уже
                // открыто, второй экземпляр сам сфокусирует его по мьютексу.
                if let Ok(exe) = std::env::current_exe() {
                    match std::process::Command::new(&exe).arg("--profile").arg(&id).spawn() {
                        Ok(_) => {
                            // Если окно уже было открыто, второй экземпляр
                            // сфокусирует его по мьютексу — не обещаем «новое».
                            self.status = format!("Профиль «{name}» открыт.");
                        }
                        Err(e) => {
                            self.status = format!("Не удалось открыть профиль: {e}");
                        }
                    }
                }
                self.refresh_profiles_running();
                self.refresh();
            }
            "openGuest" => {
                if self.guest {
                    self.status = "Гостевой режим уже открыт в этом окне.".to_string();
                } else if let Ok(exe) = std::env::current_exe() {
                    match std::process::Command::new(&exe).arg("--guest").spawn() {
                        Ok(_) => {
                            self.status =
                                "Гостевой режим открыт в новом окне. Данные удалятся после его закрытия."
                                    .to_string();
                        }
                        Err(e) => {
                            self.status = format!("Не удалось открыть гостевой режим: {e}");
                        }
                    }
                }
                self.refresh();
            }
            "addProfile" => {
                if self.guest {
                    self.status = "В гостевом режиме профили недоступны.".to_string();
                    self.refresh();
                    return;
                }
                let name = v["name"].as_str().unwrap_or("").trim().to_string();
                if name.is_empty() { return; }
                let name: String = name.chars().take(40).collect();
                let base = storage::profile_id_from_name(&name);
                let id = storage::unique_profile_id(&base);
                let dir = storage::profile_dir(&id);
                let _ = std::fs::create_dir_all(&dir);
                let color = v["color"]
                    .as_str()
                    .filter(|c| storage::valid_profile_color(c))
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| storage::profile_color(&id));
                let mut meta = storage::load_profiles_meta();
                meta.names.insert(id.clone(), name.clone());
                meta.colors.insert(id.clone(), color);
                storage::save_profiles_meta(&meta);
                // Chromium сразу открывает только что созданный профиль.
                let opened = std::env::current_exe()
                    .ok()
                    .and_then(|exe| {
                        std::process::Command::new(exe)
                            .arg("--profile")
                            .arg(&id)
                            .spawn()
                            .ok()
                    })
                    .is_some();
                self.status = if opened {
                    format!("Профиль «{name}» создан и открыт в новом окне.")
                } else {
                    format!("Профиль «{name}» создан. Откройте его в меню профиля.")
                };
                self.refresh_profiles_cache();
                self.refresh();
            }
            "editProfile" => {
                if self.guest {
                    self.status = "В гостевом режиме профили недоступны.".to_string();
                    self.refresh();
                    return;
                }
                let id = v["id"].as_str().unwrap_or("").to_string();
                let name = v["name"].as_str().unwrap_or("").trim().to_string();
                if !storage::valid_profile_slug(&id) || name.is_empty() { return; }
                let name: String = name.chars().take(40).collect();
                // id и папка профиля не меняются: переименование не должно
                // ломать историю, сессию и путь WebView2.
                let mut meta = storage::load_profiles_meta();
                meta.names.insert(id.clone(), name.clone());
                if let Some(c) = v["color"].as_str() {
                    if storage::valid_profile_color(c) {
                        meta.colors.insert(id.clone(), c.to_string());
                    }
                }
                storage::save_profiles_meta(&meta);
                // Совместимость со старыми сборками, которые читали цвет из store.
                if let Some(c) = meta.colors.get(&id) {
                    self.store.profile_colors.insert(id.clone(), c.clone());
                    storage::save(&self.store);
                }
                self.status = format!("Профиль «{name}» обновлён.");
                self.refresh_profiles_cache();
                self.refresh();
            }
            "deleteProfile" => {
                if self.guest {
                    self.status = "В гостевом режиме профили недоступны.".to_string();
                    self.refresh();
                    return;
                }
                let id = v["id"].as_str().unwrap_or("").to_string();
                if !storage::valid_profile_slug(&id)
                    || id == storage::DEFAULT_PROFILE_ID
                    || id == storage::GUEST_PROFILE_ID
                    || id == self.profile_id
                {
                    return;
                }
                let name = self
                    .profiles_cache
                    .iter()
                    .find(|p| p.id == id)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| storage::profile_display_name(&id));
                // Нельзя стирать профиль, открытый в другом окне: WebView2 и
                // SQLite держат файлы, а пользователь потеряет данные на ходу.
                if crate::instance::is_profile_running(&id) {
                    self.status = format!(
                        "Профиль «{name}» открыт в другом окне. Закройте его и повторите."
                    );
                    self.refresh();
                    return;
                }
                let dir = storage::profile_dir(&id);
                if dir.exists() {
                    if let Err(e) = std::fs::remove_dir_all(&dir) {
                        self.status = format!("Не удалось удалить профиль «{name}»: {e}");
                        self.refresh();
                        return;
                    }
                }
                let mut meta = storage::load_profiles_meta();
                meta.names.remove(&id);
                meta.colors.remove(&id);
                storage::save_profiles_meta(&meta);
                self.store.profile_colors.remove(&id);
                storage::save(&self.store);
                self.status = format!("Профиль «{name}» удалён.");
                self.refresh_profiles_cache();
                self.refresh();
            }
            "setSave" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                self.saved_set_save(&name);
            }
            "setOpen" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                self.saved_set_open(&name);
            }
            "setRename" => {
                let old = v["old"].as_str().unwrap_or("").to_string();
                let new = v["name"].as_str().unwrap_or("").to_string();
                self.saved_set_rename(&old, &new);
            }
            "setDelete" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                self.saved_set_delete(&name);
            }
            "backupExport" => self.backup_export(),
            "backupImport" => self.backup_import(),
            "importScan" => {
                self.scan_import();
                self.refresh();
            }
            "importRun" => {
                let ids: Vec<String> = v["ids"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str())
                            .map(|s| s.chars().take(120).collect::<String>())
                            .collect()
                    })
                    .unwrap_or_default();
                let parts = import::Parts {
                    bookmarks: v["bookmarks"].as_bool().unwrap_or(true),
                    history: v["history"].as_bool().unwrap_or(true),
                    passwords: v["passwords"].as_bool().unwrap_or(false),
                    search: v["search"].as_bool().unwrap_or(true),
                };
                let winpass = v["winpass"].as_str().unwrap_or("").to_string();
                self.import_run(&ids, parts, &winpass);
            }
            "importPasswords" => self.import_passwords_csv(),
            "themeSave" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                self.theme_save(&name);
            }
            "themeApply" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                self.theme_apply(&name);
            }
            "themeDelete" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                self.theme_delete(&name);
            }
            "themeReset" => self.theme_reset(),
            "themeExport" => self.theme_export(),
            "themeImport" => self.theme_import(),
            "themePreset" => {
                if let Some(id) = v["id"].as_str() {
                    self.theme_preset_apply(id);
                }
            }
            "warp" => {
                let action = v["action"].as_str().unwrap_or("check").to_string();
                if action == "check" {
                    self.warp_check();
                } else {
                    self.warp_action(&action);
                }
            }
            "warpCheck" => self.warp_check(),
            "warpOpen" => self.warp_open(),
            "warpInstall" => self.warp_install(),
            "vpn" => {
                let action = v["action"].as_str().unwrap_or("").to_string();
                match action.as_str() {
                    "off" | "warp" | "tor" | "proxy" => self.vpn_select(&action),
                    "torRestart" => {
                        self.vpn_stop_tor();
                        self.vpn_start_tor();
                    }
                    "privateTor" => self.vpn_open_private_tor(),
                    "country" => {
                        self.vpn_set_country(v["value"].as_str().unwrap_or(""));
                    }
                    "torPath" => {
                        self.vpn_set_tor_path(v["path"].as_str().unwrap_or(""));
                    }
                    "proxySave" => {
                        self.vpn_set_proxy(
                            v["host"].as_str().unwrap_or(""),
                            v["port"].as_str().unwrap_or(""),
                        );
                    }
                    "check" => {
                        self.vpn_tor_available =
                            vpn::tor::find_tor(&self.store.settings.vpn_tor_path).is_some();
                        self.refresh();
                    }
                    _ => {}
                }
            }
            "vaultCreate" => {
                let password = v["password"].as_str().unwrap_or("");
                let repeat = v["repeat"].as_str().unwrap_or("");
                self.vault_create(password, repeat);
            }
            "vaultUnlock" => {
                let password = v["password"].as_str().unwrap_or("");
                self.vault_unlock(password);
            }
            "vaultLock" => self.vault_lock("Хранилище паролей заблокировано."),
            "vaultSave" => {
                let id = v["id"].as_u64().unwrap_or(0);
                let origin = v["origin"].as_str().unwrap_or("").to_string();
                let title = v["title"].as_str().unwrap_or("").to_string();
                let username = v["username"].as_str().unwrap_or("").to_string();
                let password = v["password"].as_str().unwrap_or("").to_string();
                let note = v["note"].as_str().unwrap_or("").to_string();
                self.vault_save_entry(id, &origin, &title, &username, &password, &note);
            }
            "vaultDelete" => {
                if let Some(id) = v["id"].as_u64() {
                    self.vault_delete(id);
                }
            }
            "vaultUndo" => self.vault_undo_delete(),
            "vaultDeleteMany" => {
                let ids: Vec<u64> = v["ids"]
                    .as_array()
                    .map(|a| a.iter().filter_map(Value::as_u64).collect())
                    .unwrap_or_default();
                self.vault_delete_many(&ids);
            }
            "vaultHide" => {
                self.vault_revealed = None;
                self.refresh();
            }
            "vaultReveal" => {
                if let Some(id) = v["id"].as_u64() {
                    let password = v["password"].as_str().unwrap_or("");
                    let winpass = v["winpass"].as_str().unwrap_or("");
                    self.vault_reveal(id, password, winpass);
                }
            }
            "vaultFill" => {
                if let Some(id) = v["id"].as_u64() {
                    self.vault_fill(id);
                }
            }
            "vaultFillCurrent" => self.vault_fill_current(),
            "vaultExport" | "vaultExportCsv" => {
                let master = v["password"].as_str().unwrap_or("");
                let winpass = v["winpass"].as_str().unwrap_or("");
                self.vault_export_csv(master, winpass);
            }
            "vaultImport" | "vaultImportCsv" => self.vault_import_csv(),
            "vaultSetMaster" => {
                let password = v["password"].as_str().unwrap_or("");
                let repeat = v["repeat"].as_str().unwrap_or("");
                let current = v["current"].as_str().unwrap_or("");
                self.vault_set_master(password, repeat, current);
            }
            "vaultChangeMaster" => {
                let old = v["old"].as_str().unwrap_or("");
                let new = v["new"].as_str().unwrap_or("");
                let repeat = v["repeat"].as_str().unwrap_or("");
                self.vault_change_master(old, new, repeat);
            }
            "vaultRemoveMaster" => {
                let current = v["current"].as_str().unwrap_or("");
                self.vault_remove_master(current);
            }
            "vaultNeverAdd" => {
                let origin = v["origin"].as_str().unwrap_or("");
                self.vault_never_add(origin);
            }
            "vaultNeverRemove" => {
                let origin = v["origin"].as_str().unwrap_or("");
                self.vault_never_remove(origin);
            }
            "vaultBreachCheck" => self.vault_breach_check(),
            "vaultReset" => self.vault_reset(),
            "aiSend" => {
                let text = v["text"].as_str().unwrap_or("").to_string();
                self.ai_send(&text);
            }
            "aiContext" => self.ai_context_grab(),
            "aiClear" => self.ai_clear(),
            "aiClearContext" => self.ai_clear_context(),
            "spaceRename" => {
                if let Some(id) = v["id"].as_u64() {
                    let name = v["name"].as_str().unwrap_or("").to_string();
                    self.workspace_rename(id, &name);
                }
            }
            "spaceIcon" => {
                if let Some(id) = v["id"].as_u64() {
                    self.workspace_cycle_icon(id);
                }
            }
            "spaceDelete" => {
                if let Some(id) = v["id"].as_u64() {
                    self.workspace_delete(id);
                }
            }
            "reset" => self.reset_settings(),
            "resetSection" => {
                if let Some(section) = v["section"].as_str() {
                    self.reset_settings_section(&section);
                }
            }
            "downloadBubbleClose" => {
                self.download_bubble = None;
                self.layout();
                self.refresh();
            }
            "siteProtect" => self.toggle_site_protection(),
            "siteYoutube" => self.toggle_site_youtube(),
            "adblockCheck" => self.adblock_check(),
            "adblockImport" => self.adblock_import_file(),
            "adblockEasyList" => self.adblock_easylist(),
            "adblockReport" => self.adblock_report(),
            "sitePerm" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                let on = v["on"].as_bool().unwrap_or(false);
                self.toggle_site_perm(&name, on);
            }
            "clearSite" => self.clear_site_data(),
            "checkSite" => self.quick_check(),
            "discardIdle" => self.discard_idle_now(),
            "zoom" => {
                let d = v["delta"].as_f64().unwrap_or(0.0);
                self.zoom_by(d);
            }
            "dlFolder" => self.open_downloads_folder(),
            "openDownloadsPage" => self.open_downloads_page(),
            "download" => {
                let id = v["id"].as_u64().unwrap_or(0);
                let action = v["action"].as_str().unwrap_or("");
                self.download_action(id, action);
            }
            "downloadDrag" => {
                let id = v["id"].as_u64().unwrap_or(0);
                self.download_drag(id);
            }
            "closeDownloads" => {
                self.panel = None;
                self.layout();
                self.refresh();
            }
            "focusBar" => {
                let _ = self.chrome.focus();
                let _ = self.chrome.evaluate_script("window.focusBar && window.focusBar();");
            }
            "focusPage" => self.focus_active_page(),
            // Ручной вызов снегоуборщика из настроек. Сама машина живёт в
            // ui.html; Rust только просит её выехать.
            "plowNow" => {
                let _ = self
                    .chrome
                    .evaluate_script("window.__orvynPlow && window.__orvynPlow();");
            }
            "userscriptMenu" => {
                // Команду можно вызвать только из текущей вкладки и только
                // если её действительно зарегистрировал этот скрипт.
                let script = v["script"].as_str().unwrap_or("").to_string();
                let command = v["id"].as_str().unwrap_or("").to_string();
                if script.is_empty() || command.is_empty() {
                    return;
                }
                let Some(tab_id) = self.current_tab().map(|t| t.id) else {
                    return;
                };
                let enabled = crate::userscripts::script_meta(&script)
                    .map(|m| m.enabled)
                    .unwrap_or(false);
                let known = enabled
                    && self
                        .gm_menu_commands(tab_id)
                        .iter()
                        .any(|(s, c, _)| s == &script && c == &command);
                if !known {
                    return;
                }
                self.gm_run_menu(tab_id, &script, &command);
                self.panel = None;
                self.layout();
                self.refresh();
            }
            "userscriptsCatalog" => {
                let act = v["act"].as_str().unwrap_or("").to_string();
                match act.as_str() {
                    "list" => {
                        let q = v["q"].as_str().unwrap_or("");
                        let sort = v["sort"].as_str().unwrap_or("popular");
                        let offset = v["offset"].as_u64().unwrap_or(0) as usize;
                        let limit = v["limit"].as_u64().unwrap_or(40) as usize;
                        let data = crate::userscripts_catalog::search(q, sort, offset, limit);
                        if let Ok(js) = serde_json::to_string(&data) {
                            let _ = self.chrome.evaluate_script(&format!(
                                "window.usCatalog && window.usCatalog({js});"
                            ));
                        }
                    }
                    "installed" => self.push_userscripts_installed(),
                    "prepare" => {
                        let Some(id) = v["id"].as_u64() else { return };
                        let proxy = self.proxy.clone();
                        std::thread::spawn(move || {
                            let result = crate::userscripts_catalog::prepare(id);
                            let _ = proxy.send_event(UserEvent::UserscriptFetched(result));
                        });
                    }
                    "install" => {
                        let token = v["token"].as_str().unwrap_or("").to_string();
                        let Some(prepared) = self.pending_userscripts.remove(&token) else {
                            let _ = self.chrome.evaluate_script(
                                "window.usInstallDone && window.usInstallDone({ok:false,error:'Подтверждение устарело. Скачайте скрипт заново.'});",
                            );
                            return;
                        };
                        let result = crate::userscripts_catalog::install(&prepared)
                            .map(|m| m.name)
                            .map_err(|e| e.to_string());
                        let _ = self
                            .proxy
                            .send_event(UserEvent::UserscriptInstalled(result));
                    }
                    "cancel" => {
                        let token = v["token"].as_str().unwrap_or("");
                        self.pending_userscripts.remove(token);
                    }
                    "download" => {
                        let Some(id) = v["id"].as_u64() else { return };
                        let proxy = self.proxy.clone();
                        std::thread::spawn(move || {
                            let result = crate::userscripts_catalog::download(id);
                            let _ = proxy.send_event(UserEvent::UserscriptDownloaded(result));
                        });
                    }
                    "refresh" => {
                        let q = v["q"].as_str().unwrap_or("").to_string();
                        let proxy = self.proxy.clone();
                        std::thread::spawn(move || {
                            let result = crate::userscripts_catalog::refresh_live(&q);
                            let _ = proxy
                                .send_event(UserEvent::UserscriptCatalogRefreshed(result));
                        });
                        let _ = self.chrome.evaluate_script(
                            "window.usCatalogRefresh && window.usCatalogRefresh({pending:true});",
                        );
                    }
                    "toggle" => {
                        let id = v["id"].as_str().unwrap_or("");
                        let enabled = v["enabled"].as_bool().unwrap_or(false);
                        match crate::userscripts::set_enabled(id, enabled) {
                            Ok(()) => {
                                self.rebuild_inject();
                                self.status = if enabled {
                                    "Скрипт включён.".to_string()
                                } else {
                                    "Скрипт выключен.".to_string()
                                };
                            }
                            Err(e) => self.status = e,
                        }
                        self.refresh();
                        self.push_userscripts_installed();
                    }
                    "remove" => {
                        let id = v["id"].as_str().unwrap_or("");
                        match crate::userscripts::remove_script(id) {
                            Ok(()) => {
                                self.rebuild_inject();
                                self.status = "Скрипт удалён.".to_string();
                            }
                            Err(e) => self.status = e,
                        }
                        self.refresh();
                        self.push_userscripts_installed();
                    }
                    "open" => {
                        let url = v["url"].as_str().unwrap_or("");
                        if url.starts_with("https://greasyfork.org/") {
                            self.new_tab_full(Some(url.to_string()), true, false, false, false);
                            self.panel = None;
                            self.layout();
                            self.refresh();
                        }
                    }
                    "folder" => {
                        let dir = adblock::userscript_dir();
                        let _ = std::fs::create_dir_all(&dir);
                        let _ = adblock::user_scripts();
                        let _ = std::process::Command::new("explorer").arg(&dir).spawn();
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// Отправляет в панель актуальный список установленных userscripts.
    pub(super) fn push_userscripts_installed(&self) {
        let data = crate::userscripts_catalog::installed_json();
        let Ok(js) = serde_json::to_string(&data) else {
            return;
        };
        let _ = self.chrome.evaluate_script(&format!(
            "window.usInstalled && window.usInstalled({js});"
        ));
    }
}
