//! Открытие и обработка внутренней страницы установки `.user.js`.

use super::*;
use crate::userscripts_install::{self, Pending, State};

impl App {
    /// Перехвачен переход на `.user.js`: показать страницу установки.
    pub(super) fn userscript_install_open(&mut self, id: usize, url: String) {
        // Повторный NavigationStarting на тот же адрес (WebView2 иногда шлёт
        // его дважды) не должен создавать вторую загрузку и второй токен.
        if self.userscript_pages.values().any(|p| {
            p.tab_id == id
                && p.url == url
                && matches!(p.state, State::Loading | State::Ready)
        }) {
            return;
        }
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else {
            return;
        };
        let return_url = if tab.url.starts_with("http://") || tab.url.starts_with("https://") {
            tab.url.clone()
        } else {
            "about:blank".to_string()
        };
        let token = self.new_page_token();
        let pending = Pending {
            token: token.clone(),
            tab_id: id,
            url: url.clone(),
            return_url,
            code: String::new(),
            meta: None,
            existing: None,
            old_code: String::new(),
            state: State::Loading,
            error: String::new(),
        };
        self.userscript_pages.insert(token.clone(), pending);
        let light = self.store.settings.light();
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
            t.url = "orvyn://userscript".to_string();
            t.title = "Установка скрипта".to_string();
            t.loading = true;
            t.kind = TabKind::Web;
            t.internal_page = true;
            if let Some(wv) = t.webview.as_ref() {
                let _ = wv.load_html(&userscripts_install::loading_page(&token, &url, light));
            }
        }
        self.layout();
        self.refresh();
        self.fetch_userscript_page(id, token, url);
    }

    fn new_page_token(&mut self) -> String {
        self.userscript_token = self.userscript_token.wrapping_add(1);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("{:x}{:x}{:x}", nanos, std::process::id(), self.userscript_token)
    }

    fn fetch_userscript_page(&self, id: usize, token: String, url: String) {
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result = userscripts_install::fetch(&url);
            let _ = proxy.send_event(UserEvent::UserscriptPageFetched {
                id,
                token,
                url,
                result,
            });
        });
    }

    pub(super) fn userscript_page_fetched(
        &mut self,
        id: usize,
        token: String,
        url: String,
        result: Result<String, String>,
    ) {
        let Some(p) = self.userscript_pages.get(&token) else {
            return;
        };
        if p.tab_id != id || p.url != url {
            return;
        }
        let return_url = p.return_url.clone();
        let light = self.store.settings.light();
        let html;
        let title;
        match result {
            Err(e) => {
                if let Some(p) = self.userscript_pages.get_mut(&token) {
                    p.state = State::Error;
                    p.error = e.clone();
                }
                html = userscripts_install::error_page(&token, &url, &e, light);
                title = "Скрипт не установлен".to_string();
            }
            Ok(code) => match userscripts_install::prepare(
                token.clone(),
                id,
                url.clone(),
                return_url,
                code,
            ) {
                Ok(mut ready) => {
                    ready.state = State::Ready;
                    title = ready
                        .meta
                        .as_ref()
                        .map(|m| {
                            format!(
                                "{}: {}",
                                if ready.existing.is_some() {
                                    "Обновление"
                                } else {
                                    "Установка"
                                },
                                m.name
                            )
                        })
                        .unwrap_or_else(|| "Установка скрипта".to_string());
                    html = userscripts_install::render(&ready, light);
                    self.userscript_pages.insert(token.clone(), ready);
                }
                Err(e) => {
                    if let Some(p) = self.userscript_pages.get_mut(&token) {
                        p.state = State::Error;
                        p.error = e.clone();
                    }
                    html = userscripts_install::error_page(&token, &url, &e, light);
                    title = "Скрипт не установлен".to_string();
                }
            },
        }
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
            t.loading = false;
            t.title = title;
            t.url = "orvyn://userscript".to_string();
            t.internal_page = true;
            if let Some(wv) = t.webview.as_ref() {
                let _ = wv.load_html(&html);
            }
        }
        self.refresh();
    }

    /// Сообщения со страницы установки. Токен одноразовый и привязан к вкладке;
    /// обычный сайт не может подделать его и вызвать установку.
    pub(super) fn on_userscript_page(&mut self, id: usize, v: &Value) {
        let token = v["token"].as_str().unwrap_or("");
        let action = v["action"].as_str().unwrap_or("");
        let Some(p) = self.userscript_pages.get(token) else {
            return;
        };
        if p.tab_id != id {
            return;
        }
        // Токен — основная защита. URL проверяем мягко: после отменённой
        // навигации WebView2 может вернуть в tab.url исходный `.user.js`.
        let internal = self
            .tabs
            .iter()
            .find(|t| t.id == id)
            .map(|t| {
                t.internal_page
                    || t.url.starts_with("orvyn://userscript")
                    || t.url == p.url
            })
            .unwrap_or(false);
        if !internal {
            return;
        }
        match action {
            "cancel" | "close" => self.close_userscript_page(id, token),
            "retry" => {
                let (url, was_error) = match self.userscript_pages.get(token) {
                    Some(p) => (p.url.clone(), p.state == State::Error),
                    None => return,
                };
                if !was_error {
                    return;
                }
                if let Some(p) = self.userscript_pages.get_mut(token) {
                    p.state = State::Loading;
                    p.error.clear();
                }
                let light = self.store.settings.light();
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                    t.loading = true;
                    t.title = "Установка скрипта".to_string();
                    t.internal_page = true;
                    if let Some(wv) = t.webview.as_ref() {
                        let _ = wv.load_html(&userscripts_install::loading_page(
                            token, &url, light,
                        ));
                    }
                }
                self.fetch_userscript_page(id, token.to_string(), url);
                self.refresh();
            }
            "install" => {
                let allow = v["grow"].as_bool().unwrap_or(false);
                let result = match self.userscript_pages.get(token) {
                    Some(p) if p.state == State::Ready => userscripts_install::install(p, allow),
                    _ => return,
                };
                let light = self.store.settings.light();
                match result {
                    Ok(meta) => {
                        if let Some(p) = self.userscript_pages.get_mut(token) {
                            p.state = State::Installed;
                            p.meta = Some(meta.clone());
                            p.error.clear();
                        }
                        self.rebuild_inject();
                        self.refresh();
                        let html = match self.userscript_pages.get(token) {
                            Some(p) => userscripts_install::render(p, light),
                            None => return,
                        };
                        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                            t.loading = false;
                            t.title = "Скрипт установлен".to_string();
                            t.url = "orvyn://userscript-installed".to_string();
                            t.internal_page = true;
                            if let Some(wv) = t.webview.as_ref() {
                                let _ = wv.load_html(&html);
                            }
                        }
                    }
                    Err(e) => {
                        if let Some(p) = self.userscript_pages.get_mut(token) {
                            p.error = e;
                        }
                        let html = match self.userscript_pages.get(token) {
                            Some(p) => userscripts_install::render(p, light),
                            None => return,
                        };
                        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                            t.loading = false;
                            t.internal_page = true;
                            if let Some(wv) = t.webview.as_ref() {
                                let _ = wv.load_html(&html);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn close_userscript_page(&mut self, id: usize, token: &str) {
        let Some(p) = self.userscript_pages.remove(token) else {
            return;
        };
        let back = if p.return_url.starts_with("http://") || p.return_url.starts_with("https://") {
            p.return_url
        } else {
            "about:blank".to_string()
        };
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
            t.url = back.clone();
            t.title.clear();
            t.loading = true;
            t.kind = TabKind::Web;
            if let Some(wv) = t.webview.as_ref() {
                let _ = wv.load_url(&back);
            }
        }
        self.layout();
        self.refresh();
    }

    /// Убирает страницы установки закрытой вкладки.
    pub(super) fn forget_userscript_pages(&mut self, id: usize) {
        self.userscript_pages.retain(|_, p| p.tab_id != id);
    }
}
