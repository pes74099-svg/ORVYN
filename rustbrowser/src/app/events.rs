//! События рантайма: загрузки, страницы, AI, прокси, WARP, снимки и закрытие.
//!
//! Вынесено из app.rs, чтобы цикл событий оставался читаемым.

use super::*;

impl App {
    pub(super) fn on_user_event(&mut self, ev: UserEvent) {
        match ev {
            UserEvent::Chrome(raw) => self.on_chrome(&raw),
            UserEvent::Page(id, pane, raw) => self.on_page(id, pane, &raw),
            UserEvent::Loaded { id, pane, url, done } => {
                // Стартовый скрипт вкладки мог быть собран до последней смены
                // настроек гирлянды: после загрузки накладываем актуальный свет.
                if done {
                    self.refresh_winter_light_tab(id, pane);
                }
                if pane == 1 {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                        if let Some(sp) = t.split.as_mut() {
                            if !url.is_empty() && !url.starts_with("about:blank") {
                                sp.url = url.clone();
                            }
                            sp.loading = !done;
                            if !done {
                                sp.heap_mb = 0.0;
                            }
                            if done {
                                sp.first_load = false;
                                if url.starts_with("http") && sp.nav_history.last() != Some(&url) {
                                    sp.nav_history.push(url.clone());
                                    if sp.nav_history.len() > 50 {
                                        sp.nav_history.remove(0);
                                    }
                                    sp.nav_pos = sp.nav_history.len().saturating_sub(1);
                                }
                            }
                        }
                    }
                    self.layout();
                    self.refresh();
                    return;
                }
                if done && !self.start_trace_load {
                    self.start_trace_load = true;
                    self.start_trace
                        .mark(&format!("content: first load finished tab {id} {url}"));
                }
                // Новая навигация — старые команды меню от прежней страницы
                // больше не существуют.
                if !done {
                    self.gm_menus.remove(&id);
                }
                let mut hist = None;
                let mut incognito = false;
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                    // Внутренняя страница установки не должна менять адрес на
                    // отменённый `.user.js` из запоздавшего Loaded.
                    if !url.is_empty()
                        && !url.starts_with("about:blank")
                        && !t.url.starts_with("orvyn://userscript")
                    {
                        t.url = url.clone();
                    }
                    if url.starts_with("http") {
                        t.kind = TabKind::Web;
                    }
                    // about:blank не меняет url вкладки, поэтому internal_page
                    // выставляем здесь явно, а не по tab.url.
                    if url.starts_with("orvyn://") {
                        t.internal_page = true;
                    } else if url.starts_with("http://")
                        || url.starts_with("https://")
                        || url.starts_with("file://")
                    {
                        t.internal_page = false;
                    }
                    t.loading = !done;
                    if !done {
                        t.heap_mb = 0.0;
                    }

                    incognito = t.incognito;
                    if done {
                        hist = Some((t.url.clone(), t.title.clone()));
                    }
                }
                if !done {
                    // Переход внутри того же сайта не сбрасывает предложение
                    // сохранить пароль: пузырь покажем уже на новой странице.
                    if let Some(p) = &self.vault_prompt {
                        if p.tab_id == id {
                            let same = security::origin_of(&url)
                                .map(|o| o.eq_ignore_ascii_case(&p.origin))
                                .unwrap_or(false);
                            if !same {
                                self.vault_prompt = None;
                            }
                        }
                    }
                }
                if done {
                    self.apply_site_policy(id);
                    if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                        self.probe_tab(i);
                    }
                    self.vault_resend_prompt(id);
                }
                if let Some((u, ti)) = hist {
                    if !incognito {
                        storage::add_history(&mut self.store, &u, &ti);
                    }
                    let mut js = None;
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                        if u.starts_with("http") {
                            if let Some(pos) = t.nav_history.iter().rposition(|x| x == &u) {
                                t.nav_pos = pos;
                            } else if t.nav_history.get(t.nav_pos) != Some(&u) {
                                t.nav_history.truncate(t.nav_pos + 1);
                                t.nav_history.push(u.clone());
                                if t.nav_history.len() > 50 {
                                    t.nav_history.remove(0);
                                }
                                t.nav_pos = t.nav_history.len().saturating_sub(1);
                            }
                        }
                        if let Some((x, y)) = t.scroll_restore.take() {
                            if x > 0.0 || y > 0.0 {
                                js = Some(format!(
                                    "requestAnimationFrame(function(){{window.scrollTo({x},{y});requestAnimationFrame(function(){{window.scrollTo({x},{y});}});}});"
                                ));
                            }
                        }
                    }
                    if let (Some(js), Some(wv)) = (
                        js,
                        self.tabs
                            .iter()
                            .find(|t| t.id == id)
                            .and_then(|t| t.webview.as_ref()),
                    ) {
                        let _ = wv.evaluate_script(&js);
                    }
                }
                self.refresh();
            }
            UserEvent::Title { id, pane, title } => {
                if pane == 1 {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                        if let Some(sp) = t.split.as_mut() {
                            sp.title = title;
                        }
                    }
                    self.refresh();
                    return;
                }
                let mut changed = false;
                let mut incognito = false;
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                    t.title = title.clone();
                    incognito = t.incognito;
                    if let Some(last) = self.store.history.last_mut() {
                        if last.url == t.url && last.title != title {
                            last.title = title;
                            changed = true;
                        }
                    }
                }
                if changed && !incognito {
                    storage::save(&self.store);
                }
                self.refresh();
            }
            UserEvent::NewWindow { url, proxied, incognito } => {
                // Повторная защита: пустой/about:blank popup не открываем.
                let t = url.trim();
                if !t.is_empty() && !t.eq_ignore_ascii_case("about:blank") {
                    let s = &self.store.settings;
                    let music = s.proxy_on && s.proxy_ready() && music::is_music_url(&url);
                    self.new_tab_full(Some(url), true, proxied || music, false, incognito);
                }
            }
            UserEvent::ExternalUrl(url) => {
                let t = url.trim();
                if !t.is_empty() {
                    self.new_tab_full(Some(t.to_string()), true, false, false, false);
                }
            }
            UserEvent::ProxyTest(result) => {
                self.proxy_status = result;
                self.refresh();
            }
            UserEvent::Usage(host, n) => {
                self.usage.push((host, n));
                self.usage_pending = self.usage_pending.saturating_sub(1);
                if self.usage_pending == 0 {
                    self.usage_scanning = false;
                    self.usage.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                    self.usage.retain(|(_, n)| *n > 0);
                    self.usage.truncate(8);
                    self.status = if self.usage.is_empty() {
                        "Сайты не занимают заметного места.".to_string()
                    } else {
                        "Подсчёт места сайтов готов.".to_string()
                    };
                    self.refresh();
                }
            }
            UserEvent::CleanSize(n) => {
                self.clean_size = n;
                self.clean_scanning = false;
                self.refresh();
            }
            UserEvent::ShotSize { id, width, height } => {
                self.capture_page(id, width, height);
            }
            UserEvent::Saved { kind, path, id } => {
                self.status = format!("{kind}: {path}");
                self.page_toast(id, &format!("{kind}: {path}"));
                self.refresh();
            }
            UserEvent::SaveError(msg) => {
                self.status = msg;
                self.refresh();
            }
            UserEvent::Quit => {}
            UserEvent::Gm { tab_id, payload } => self.gm_deliver(tab_id, &payload),
            UserEvent::ScriptsChanged => {
                crate::userscripts::refresh();
                self.rebuild_inject();
                self.status = "Скрипты обновлены.".to_string();
                self.refresh();
            }
            UserEvent::UserscriptUrl { id, pane, url } => {
                // Установка скрипта из правой панели открывается отдельной
                // вкладкой: страница установки не должна занять левую страницу.
                if pane == 1 {
                    self.new_tab_full(Some(url), true, false, false, false);
                } else {
                    self.userscript_install_open(id, url);
                }
            }
            UserEvent::UserscriptPageFetched {
                id,
                token,
                url,
                result,
            } => {
                self.userscript_page_fetched(id, token, url, result);
            }
            UserEvent::UserscriptFetched(result) => match result {
                Ok(mut prepared) => {
                    self.userscript_token = self.userscript_token.wrapping_add(1);
                    let millis = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or(0);
                    let token = format!("{millis:x}-{:x}", self.userscript_token);
                    if let Some(obj) = prepared.prompt.as_object_mut() {
                        obj.insert("token".to_string(), json!(token));
                    }
                    let prompt = prepared.prompt.clone();
                    self.pending_userscripts.insert(token, prepared);
                    let js = format!(
                        "window.usInstallPrompt && window.usInstallPrompt({prompt});"
                    );
                    let _ = self.chrome.evaluate_script(&js);
                }
                Err(e) => {
                    let arg = serde_json::to_string(&e).unwrap_or_else(|_| "\"ошибка\"".into());
                    let js = format!(
                        "window.usInstallError && window.usInstallError({arg});"
                    );
                    let _ = self.chrome.evaluate_script(&js);
                }
            },
            UserEvent::UserscriptInstalled(result) => {
                let js = match &result {
                    Ok(name) => {
                        self.status = format!("Скрипт «{name}» установлен.");
                        self.rebuild_inject();
                        json!({ "ok": true, "name": name })
                    }
                    Err(e) => {
                        self.status = format!("Не удалось установить скрипт: {e}");
                        json!({ "ok": false, "error": e })
                    }
                };
                self.refresh();
                self.push_userscripts_installed();
                let _ = self.chrome.evaluate_script(&format!(
                    "window.usInstallDone && window.usInstallDone({js});"
                ));
            }
            UserEvent::UserscriptDownloaded(result) => {
                let js = match &result {
                    Ok((path, name)) => {
                        self.status = format!("Скрипт «{name}» скачан и установлен: {path}");
                        self.rebuild_inject();
                        self.push_userscripts_installed();
                        json!({ "ok": true, "path": path, "name": name })
                    }
                    Err(e) => {
                        self.status = format!("Не удалось скачать файл скрипта: {e}");
                        json!({ "ok": false, "error": e })
                    }
                };
                self.refresh();
                let _ = self.chrome.evaluate_script(&format!(
                    "window.usDownloadDone && window.usDownloadDone({js});"
                ));
            }
            UserEvent::UserscriptCatalogRefreshed(result) => {
                let js = match &result {
                    Ok(n) => {
                        self.status = if *n > 0 {
                            format!("Каталог обновлён: добавлено {n}.")
                        } else {
                            "Каталог обновлён: новых скриптов нет.".to_string()
                        };
                        json!({ "ok": true, "added": n, "meta": crate::userscripts_catalog::meta_json() })
                    }
                    Err(e) => {
                        self.status = e.clone();
                        json!({ "ok": false, "error": e, "meta": crate::userscripts_catalog::meta_json() })
                    }
                };
                self.refresh();
                let _ = self.chrome.evaluate_script(&format!(
                    "window.usCatalogRefresh && window.usCatalogRefresh({js});"
                ));
            }
            UserEvent::WarpStatus(label, reason) => {
                let prev = self.warp_status.clone();
                if label == "Connected" {
                    if prev != "Connected" || self.warp_since.is_none() {
                        self.warp_since = Some(Instant::now());
                    }
                } else {
                    self.warp_since = None;
                }
                if label == "Missing" || label == "Error" {
                    if !reason.is_empty() {
                        self.warp_error = reason.clone();
                    }
                } else if label == "Connected" {
                    self.warp_error.clear();
                }
                self.warp_status = label.clone();
                if self.warp_auto_pending {
                    if label == "Connected" {
                        self.warp_auto_pending = false;
                    } else if matches!(label.as_str(), "Disconnected" | "Unknown" | "Error") {
                        self.warp_auto_pending = false;
                        self.warp_action("connect");
                    } else if label == "Missing" {
                        self.warp_auto_pending = false;
                    }
                }
                if self.panel.as_deref() == Some("warp") {
                    self.refresh();
                }
            }
            UserEvent::VpnProxy(port) => {
                if self.vpn_route == "tor" {
                    // Пока выбран Tor, статус WARP не должен переключать маршрут.
                    return;
                }
                match port {
                    Some(p) => {
                        self.vpn_route = "warp".to_string();
                        self.vpn_busy = false;
                        self.vpn_apply_forwarder(vpn::Route::Warp { port: p }, "WARP");
                    }
                    None => {
                        if self.vpn_route == "warp" {
                            // WARP пропал: kill switch. Не отправляем трафик
                            // напрямую молча — пользователь решает сам.
                            self.vpn_busy = false;
                            self.vpn_error =
                                "WARP отключён. Трафик не идёт напрямую (kill switch)."
                                    .to_string();
                            self.status = self.vpn_error.clone();
                            self.refresh();
                        } else if self.vpn_route == "off" {
                            let _ = self.vpn.set_route(vpn::Route::Direct);
                            self.apply_vpn_port(None);
                        }
                    }
                }
            }
            UserEvent::VpnTor(res) => {
                self.vpn_busy = false;
                match res {
                    Ok(tor) => {
                        let port = tor.port();
                        self.vpn_tor = Some(tor);
                        self.vpn_error.clear();
                        self.vpn_apply_forwarder(vpn::Route::Tor { port }, "Tor");
                        if self.private_tor {
                            self.vpn_apply_pending_url();
                        }
                    }
                    Err(e) => {
                        self.vpn_error = e.clone();
                        self.status = e;
                        self.refresh();
                    }
                }
            }
            UserEvent::WarpAction(res) => {
                self.warp_busy = false;
                match res {
                    Ok(msg) => {
                        self.warp_error.clear();
                        self.status = msg;
                        self.warp_check();
                    }
                    Err(e) => {
                        self.warp_error = e.clone();
                        self.status = e;
                    }
                }
                self.refresh();
            }
            UserEvent::AiReply(res) => {
                self.ai_busy = false;
                match res {
                    Ok(r) => {
                        if !r.model.is_empty() {
                            self.ai_model = r.model;
                        }
                        self.ai_history.push(storage::AiMessage {
                            role: "assistant".to_string(),
                            content: r.text,
                        });
                        if self.ai_history.len() > 40 {
                            let cut = self.ai_history.len() - 40;
                            self.ai_history.drain(0..cut);
                        }
                        self.ai_persist();
                        self.ai_error.clear();
                        self.status = "ORVYN AI ответил.".to_string();
                    }
                    Err(e) => {
                        self.ai_error = e.clone();
                        self.status = e;
                    }
                }
                self.refresh();
            }
            UserEvent::AiPageText(text) => {
                let text = text.trim().to_string();
                if text.is_empty() {
                    self.ai_error = "На странице нет текста, который можно взять.".to_string();
                } else {
                    let count = text.chars().count();
                    self.ai_context = Some(text.chars().take(12_000).collect());
                    self.ai_error.clear();
                    self.status = format!(
                        "Контекст страницы: {count} символов. Он уйдёт только со следующим вопросом."
                    );
                }
                self.refresh();
            }
            UserEvent::Breach(res) => {
                self.vault_breach_busy = false;
                match res {
                    Ok(list) => {
                        self.vault_breach = list;
                        self.vault_breach_error.clear();
                        self.status = if self.vault_breach.is_empty() {
                            "Проверка утечек: совпадений не найдено.".to_string()
                        } else {
                            format!(
                                "Проверка утечек: найдено {} паролей в известных утечках.",
                                self.vault_breach.len()
                            )
                        };
                    }
                    Err(e) => {
                        self.vault_breach_error = e.clone();
                        self.status = e;
                    }
                }
                self.refresh();
            }
            UserEvent::Update(res) => {
                self.update_checking = false;
                if let Ok(r) = &res {
                    if update::is_newer(env!("CARGO_PKG_VERSION"), &r.tag) {
                        self.status = format!("Доступна новая версия {}.", r.tag);
                    }
                }
                self.update_result = Some(res);
                self.refresh();
            }
            UserEvent::RulesUpdated(res) => {
                self.adblock_busy = false;
                match res {
                    Ok(r) => {
                        self.adblock_error.clear();
                        self.status = format!("Правила блокировки обновлены: {}.", r.version);
                        self.rebuild_inject();
                        self.reload_youtube_tabs();
                    }
                    Err(e) => {
                        self.adblock_error = e.clone();
                        adblock::set_last_error(&e);
                        self.status = format!("Правила не обновлены: {e}");
                    }
                }
                self.refresh();
            }
            UserEvent::CleanUrl { id, pane, url } => {
                let mut loaded = false;
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                    if pane == 1 {
                        if let Some(sp) = t.split.as_mut() {
                            sp.url = url.clone();
                            sp.loading = true;
                            if let Some(wv) = sp.webview.as_ref() {
                                loaded = wv.load_url(&url).is_ok();
                            }
                        }
                    } else {
                        t.url = url.clone();
                        t.kind = TabKind::Web;
                        t.loading = true;
                        t.internal_page = false;
                        if let Some(wv) = t.webview.as_ref() {
                            loaded = wv.load_url(&url).is_ok();
                        }
                    }
                }
                if loaded {
                    self.layout();
                    self.refresh();
                }
            }
            UserEvent::BadSite { id, pane, url, reason } => {
                let light = self.store.settings.light();
                if pane == 1 {
                    let mut shown = false;
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                        if let Some(sp) = t.split.as_mut() {
                            sp.url = url.clone();
                            sp.title = "Опасный сайт".to_string();
                            sp.loading = false;
                            if let Some(wv) = sp.webview.as_ref() {
                                shown = wv
                                    .load_html(&security::warning_page(
                                        &url,
                                        reason.as_deref(),
                                        light,
                                    ))
                                    .is_ok();
                            }
                        }
                    }
                    if shown {
                        self.bad_override = Some(id);
                        self.bad_override_pane = 1;
                    }
                    self.panel = None;
                    self.layout();
                    self.refresh();
                    return;
                }
                let mut shown = false;
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                    t.url = url.clone();
                    t.title = "Опасный сайт".to_string();
                    t.kind = TabKind::Web;
                    t.loading = false;
                    t.internal_page = true;
                    if let Some(wv) = t.webview.as_ref() {
                        shown = wv
                            .load_html(&security::warning_page(&url, reason.as_deref(), light))
                            .is_ok();
                    }
                }
                // Разрешение выдаём только после того, как страница
                // предупреждения действительно загружена. Иначе при сбое
                // load_html флаг остался бы у прежней страницы.
                if shown {
                    self.bad_override = Some(id);
                    self.bad_override_pane = 0;
                }
                self.panel = None;
                self.layout();
                self.refresh();
            }
            UserEvent::CtxMenu {
                id,
                pane,
                x,
                y,
                kind,
                link,
                src,
                sel,
                editable,
                page,
            } => {
                // Своё меню Firefox живёт в chrome-слое и действует на главную
                // страницу вкладки. Для правой панели оставляем меню Chromium.
                if pane == 0 {
                    self.show_ctx_menu(id, x, y, kind, link, src, sel, editable, page);
                }
            }
            UserEvent::ProcessFailed { id, pane, kind } => {
                log_err(&format!(
                    "WebView2 process failed: id={id} pane={pane} kind={kind}"
                ));
                // 1 — renderer, 3 — frame renderer: страницу можно перезагрузить.
                let reload = matches!(kind, 1 | 3);
                let mut title = None;
                let mut wv_reload = false;
                if pane == 1 {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                        if let Some(sp) = t.split.as_mut() {
                            if reload {
                                sp.loading = true;
                                wv_reload = sp.webview.is_some();
                            } else {
                                sp.loading = false;
                                sp.title = "Страница недоступна".to_string();
                            }
                        }
                    }
                    if wv_reload {
                        if let Some(wv) = self
                            .tabs
                            .iter()
                            .find(|t| t.id == id)
                            .and_then(|t| t.split.as_ref())
                            .and_then(|sp| sp.webview.as_ref())
                        {
                            let _ = wv.reload();
                        }
                        self.status =
                            "Процесс правой панели упал — перезагружаю её.".to_string();
                    } else {
                        self.status = format!(
                            "Процесс WebView2 правой панели завершился (код {kind})."
                        );
                    }
                    self.refresh();
                    return;
                }
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                    if reload {
                        t.loading = true;
                        wv_reload = t.webview.is_some();
                    } else {
                        t.loading = false;
                        title = Some("Страница недоступна".to_string());
                    }
                }
                if wv_reload {
                    if let Some(wv) = self.tabs.iter().find(|t| t.id == id).and_then(|t| t.webview.as_ref()) {
                        let _ = wv.reload();
                    }
                    self.status = "Процесс страницы упал — перезагружаю вкладку.".to_string();
                } else if let Some(ti) = title {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                        t.title = ti;
                    }
                    self.status = format!("Процесс WebView2 завершился (код {kind}). Перезагрузи вкладку.");
                }
                self.refresh();
            }
            UserEvent::Frozen { id, ok } => {
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                    t.freeze_pending = false;
                    t.frozen = ok;
                    if !ok {
                        t.ms_block = "WebView2 не разрешил заморозку".to_string();
                    } else {
                        t.ms_block.clear();
                    }
                }
                if ok {
                    crate::logging::warn("Memory Saver: вкладка заморожена (TrySuspend).");
                }
                self.refresh();
            }
            UserEvent::SearchDone { id, q, html } => {
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                    if t.kind != TabKind::Search(q) {
                        return;
                    }
                    t.internal_page = true;
                    if let Some(wv) = t.webview.as_ref() {
                        let _ = wv.load_html(&html);
                    }
                    t.loading = false;
                }
                self.refresh();
            }
            UserEvent::Download(msg) => {
                match msg {
                    downloads::Msg::Started { id, url, path, tab } => {
                        let name = std::path::Path::new(&path)
                            .file_name()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| {
                                url.rsplit('/').next().unwrap_or("файл").to_string()
                            });
                        self.downloads.push(DownloadItem {
                            id,
                            url,
                            name,
                            path,
                            bytes: 0,
                            total: -1,
                            speed: 0,
                            state: "progress".to_string(),
                            reason: String::new(),
                            tab,
                            created: storage::now(),
                            finished: 0,
                        });
                        // Панель Firefox по умолчанию не открываем: она модальная.
                        // В режиме Chrome показываем немодальную нижнюю панель —
                        // она перекрывает страницу, но не забирает фокус.
                        if self.store.settings.download_style == "bubble" {
                            self.download_bubble = Some(id);
                            self.layout();
                        }
                        self.refresh_downloads(true);
                        downloads::save_downloads(&self.dl_entries());
                    }
                    downloads::Msg::Danger { id, url, path, reason, tab } => {
                        if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                            d.state = "blocked".to_string();
                            d.speed = 0;
                            d.reason = reason;
                        } else {
                            let name = std::path::Path::new(&path)
                                .file_name()
                                .map(|s| s.to_string_lossy().to_string())
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| {
                                    url.rsplit('/').next().unwrap_or("файл").to_string()
                                });
                            self.downloads.push(DownloadItem {
                                id,
                                url,
                                name,
                                path,
                                bytes: 0,
                                total: -1,
                                speed: 0,
                                state: "blocked".to_string(),
                                reason,
                                tab,
                                created: storage::now(),
                                finished: 0,
                            });
                        }
                        // Опасную загрузку в стиле Chrome показываем сразу:
                        // кнопка «Разрешить» должна быть на виду.
                        if self.store.settings.download_style == "bubble" {
                            self.download_bubble = Some(id);
                            self.layout();
                        }
                        self.refresh_downloads(true);
                    }
                    downloads::Msg::Progress { id, bytes, total, speed, state } => {
                        let mut done = false;
                        let mut persisted = false;
                        if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                            let before = d.state.clone();
                            d.bytes = bytes;
                            d.total = total;
                            if speed > 0 {
                                // Сглаживаем всплески/просадки, чтобы цифра в панели
                                // показывала устойчивую скорость, а не скачки по 100 мс.
                                d.speed = if d.speed > 0 {
                                    (d.speed.saturating_mul(3).saturating_add(speed)) / 4
                                } else {
                                    speed
                                };
                            }
                            if state == "completed" {
                                d.state = "completed".to_string();
                                d.speed = 0;
                                if total > 0 {
                                    d.bytes = total as u64;
                                }
                                if before != "completed" {
                                    d.finished = storage::now();
                                }
                                done = true;
                                persisted = before != "completed";
                            } else if state == "paused" {
                                if d.state != "blocked" {
                                    d.state = "paused".to_string();
                                }
                                d.speed = 0;
                                persisted = before != "paused";
                            } else if state == "canceled" {
                                d.state = "canceled".to_string();
                                d.speed = 0;
                                if before != "canceled" {
                                    d.finished = storage::now();
                                }
                                done = true;
                                persisted = before != "canceled";
                            } else if state == "interrupted" {
                                d.state = "interrupted".to_string();
                                d.speed = 0;
                                if before != "interrupted" {
                                    d.finished = storage::now();
                                }
                                done = true;
                                persisted = before != "interrupted";
                            } else if d.state != "paused" && d.state != "blocked"
                                && d.state != "completed" && d.state != "canceled"
                                && d.state != "interrupted" {
                                d.state = "progress".to_string();
                            }
                        }
                        // «interrupted» тоже терминальное состояние: без этого
                        // COM-операция навсегда оставалась бы в карте OPS.
                        if done {
                            downloads::forget(id);
                        }
                        if persisted {
                            downloads::save_downloads(&self.dl_entries());
                        }
                        self.refresh_downloads(done);
                    }
                }
            }
        }
    }

    /// Сериализуемая копия текущего списка загрузок для сохранения на диск.
    pub(super) fn dl_entries(&self) -> Vec<downloads::DlEntry> {
        self.downloads
            .iter()
            .map(|d| downloads::DlEntry {
                id: d.id,
                url: d.url.clone(),
                name: d.name.clone(),
                path: d.path.clone(),
                bytes: d.bytes,
                total: d.total,
                speed: d.speed,
                state: d.state.clone(),
                reason: d.reason.clone(),
                tab: d.tab,
                created: d.created,
                finished: d.finished,
            })
            .collect()
    }
}
