//! GM-мост пользовательских скриптов.
//!
//! Страница присылает `rb:"gm"` с токеном скрипта. Токен выводится из общего
//! секрета ORVYN и id скрипта, поэтому подделать запрос из кода сайта нельзя.
//! Сеть, значения и вкладки выполняются в Rust; страница получает только
//! ответы для своего скрипта.

use super::*;
use crate::userscripts;
use serde_json::{json, Map};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;
use wry::WebViewExtWindows;

const MAX_BODY: usize = 50 * 1024 * 1024;
const MAX_REQUEST_BODY: usize = 10 * 1024 * 1024;
const MAX_REQUESTS_PER_MIN: usize = 120;

struct FetchOpts {
    method: String,
    url: String,
    headers: Map<String, Value>,
    data: String,
    timeout: u64,
    response_type: String,
    cookie: Option<String>,
    user: String,
    password: String,
    connects: Vec<String>,
    page_host: String,
}

enum FetchKind {
    Xhr,
    Download { path: PathBuf },
}

impl App {
    pub(super) fn on_gm_message(&mut self, tab_id: usize, v: &Value) {
        let secret = adblock::bridge_secret();
        let script_id = v["script"].as_str().unwrap_or("").to_string();
        let token = v["token"].as_str().unwrap_or("");
        if !userscripts::verify_token(&secret, &script_id, token) {
            return;
        }
        let Some(meta) = userscripts::script_meta(&script_id) else {
            return;
        };
        if !meta.enabled {
            return;
        }
        let Some(tab) = self.tabs.iter().find(|t| t.id == tab_id) else {
            return;
        };
        let Some(tab_origin) = security::origin_of(&tab.url) else {
            return;
        };
        let tab_origin = vault::canon_origin(&tab_origin);
        let page_origin = vault::canon_origin(v["origin"].as_str().unwrap_or(""));
        if !page_origin.eq_ignore_ascii_case(&tab_origin) {
            return;
        }
        let page_url = v["href"].as_str().unwrap_or("");
        let page_url = if page_url.starts_with("http") {
            page_url
        } else {
            &tab.url
        };
        if !userscripts::matches_url(&meta, page_url) {
            return;
        }
        let page_host = userscripts::host_of(page_url);
        let op = v["op"].as_str().unwrap_or("");
        match op {
            "setValue" => {
                let key = v["key"].as_str().unwrap_or("");
                let value = v.get("value").cloned().unwrap_or(Value::Null);
                let limit = self.store.settings.userscripts_max_storage_mb.max(1) as usize
                    * 1024
                    * 1024;
                match userscripts::set_value(&script_id, key, &value, limit) {
                    Ok(()) => {
                        // Снимок значений в внедряемом бандле обновляем сразу:
                        // следующая навигация должна получить актуальные GM_*.
                        self.rebuild_inject();
                        self.push_gm_values(&script_id);
                        let msg = json!({
                            "type": "value", "script": script_id, "key": key,
                            "value": value, "deleted": false
                        });
                        self.gm_broadcast(tab_id, &msg);
                    }
                    Err(e) => userscripts::record_error(&script_id, &e),
                }
            }
            "deleteValue" => {
                let key = v["key"].as_str().unwrap_or("");
                if userscripts::delete_value(&script_id, key).is_ok() {
                    self.rebuild_inject();
                    self.push_gm_values(&script_id);
                    let msg = json!({
                        "type": "value", "script": script_id, "key": key,
                        "value": Value::Null, "deleted": true
                    });
                    self.gm_broadcast(tab_id, &msg);
                }
            }
            "xhr" => self.gm_xhr(tab_id, &script_id, &meta, &page_host, v),
            "download" => self.gm_download(tab_id, &script_id, &meta, &page_host, v),
            "openTab" => {
                let url = v["url"].as_str().unwrap_or("");
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    return;
                }
                let active = v["active"].as_bool().unwrap_or(true);
                let incognito = tab.incognito;
                self.new_tab_full(Some(url.to_string()), active, false, false, incognito);
                let id = self.tabs.last().map(|t| t.id).unwrap_or(0);
                let msg = json!({
                    "type": "openTab", "reqId": v["reqId"].as_str().unwrap_or(""), "id": id
                });
                self.gm_deliver(tab_id, &msg.to_string());
            }
            "closeTab" => {
                if let Some(id) = v["id"].as_u64() {
                    self.close_tab(id as usize);
                }
            }
            "menu" => {
                let id = v["id"].as_str().unwrap_or("").to_string();
                let caption = v["caption"].as_str().unwrap_or("").to_string();
                if !id.is_empty() {
                    let list = self.gm_menus.entry(tab_id).or_default();
                    if !list
                        .iter()
                        .any(|(s, x, _)| s == &script_id && x == &id)
                    {
                        list.push((script_id.clone(), id, caption));
                        if list.len() > 50 {
                            list.remove(0);
                        }
                    }
                    self.refresh();
                }
            }
            "menuRemove" => {
                if let Some(list) = self.gm_menus.get_mut(&tab_id) {
                    let id = v["id"].as_str().unwrap_or("");
                    list.retain(|(s, x, _)| !(s == &script_id && x == id));
                }
                self.refresh();
            }
            "error" => {
                let msg = v["message"].as_str().unwrap_or("script error");
                userscripts::record_error(&script_id, msg);
            }
            _ => {}
        }
    }

    fn gm_xhr(
        &mut self,
        tab_id: usize,
        script_id: &str,
        meta: &userscripts::Meta,
        page_host: &str,
        v: &Value,
    ) {
        let req_id = v["reqId"].as_str().unwrap_or("").to_string();
        if req_id.is_empty() {
            return;
        }
        let url = v["url"].as_str().unwrap_or("").to_string();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            self.gm_error(tab_id, &req_id, "разрешены только http(s)-адреса");
            return;
        }
        let host = userscripts::host_of(&url);
        if !userscripts::connect_allows(meta, &host, page_host) {
            self.gm_error(tab_id, &req_id, "домен не разрешён в @connect");
            return;
        }
        if !self.gm_rate_ok(tab_id, script_id) {
            self.gm_error(tab_id, &req_id, "слишком много запросов; подожди минуту");
            return;
        }
        if !userscripts::begin_request(tab_id, script_id) {
            self.gm_error(tab_id, &req_id, "слишком много одновременных запросов");
            return;
        }
        let method = v["method"].as_str().unwrap_or("GET").to_ascii_uppercase();
        if !matches!(
            method.as_str(),
            "GET" | "POST" | "PUT" | "DELETE" | "HEAD" | "PATCH" | "OPTIONS"
        ) {
            userscripts::end_request(tab_id, script_id);
            self.gm_error(tab_id, &req_id, "метод не разрешён");
            return;
        }
        let data = v["data"].as_str().unwrap_or("").to_string();
        if data.len() > MAX_REQUEST_BODY {
            userscripts::end_request(tab_id, script_id);
            self.gm_error(tab_id, &req_id, "тело запроса больше 10 МБ");
            return;
        }
        let headers = v["headers"].as_object().cloned().unwrap_or_default();
        let timeout = v["timeout"].as_u64().unwrap_or(30).clamp(1, 120);
        let response_type = v["responseType"].as_str().unwrap_or("").to_string();
        let cookies = v["cookies"].as_bool().unwrap_or(false) && self.store.settings.userscripts_cookies;
        let cookie = if cookies {
            self.tabs
                .iter()
                .find(|t| t.id == tab_id)
                .and_then(|t| t.webview.as_ref())
                .and_then(|wv| wv.cookies_for_url(&url).ok())
                .map(|list| {
                    list.iter()
                        .map(|c| format!("{}={}", c.name(), c.value()))
                        .collect::<Vec<_>>()
                        .join("; ")
                })
                .filter(|s| !s.is_empty())
        } else {
            None
        };
        let opts = FetchOpts {
            method,
            url,
            headers,
            data,
            timeout,
            response_type,
            cookie,
            user: v["user"].as_str().unwrap_or("").to_string(),
            password: v["password"].as_str().unwrap_or("").to_string(),
            connects: meta.connects.clone(),
            page_host: page_host.to_string(),
        };
        let proxy = self.proxy.clone();
        let tab = tab_id;
        let sid = script_id.to_string();
        std::thread::spawn(move || {
            run_fetch(proxy, tab, sid, req_id, opts, FetchKind::Xhr);
        });
    }

    fn gm_download(
        &mut self,
        tab_id: usize,
        script_id: &str,
        meta: &userscripts::Meta,
        page_host: &str,
        v: &Value,
    ) {
        let req_id = v["reqId"].as_str().unwrap_or("").to_string();
        if req_id.is_empty() {
            return;
        }
        let url = v["url"].as_str().unwrap_or("").to_string();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            self.gm_download_error(tab_id, &req_id, "разрешены только http(s)-адреса");
            return;
        }
        let host = userscripts::host_of(&url);
        if !userscripts::connect_allows(meta, &host, page_host) {
            self.gm_download_error(tab_id, &req_id, "домен не разрешён в @connect");
            return;
        }
        if !self.gm_rate_ok(tab_id, script_id) {
            self.gm_download_error(tab_id, &req_id, "слишком много запросов; подожди минуту");
            return;
        }
        if !userscripts::begin_request(tab_id, script_id) {
            self.gm_download_error(tab_id, &req_id, "слишком много одновременных запросов");
            return;
        }
        let suggested = v["name"].as_str().unwrap_or("");
        let name = safe_file_name(if suggested.is_empty() {
            url.rsplit('/').next().unwrap_or("download.bin")
        } else {
            suggested
        });
        let save_as = v["saveAs"].as_bool().unwrap_or(false);
        let path = if save_as {
            let picked = rfd::FileDialog::new()
                .set_title("Сохранить файл скрипта")
                .set_file_name(&name)
                .save_file();
            match picked {
                Some(p) => p,
                None => {
                    userscripts::end_request(tab_id, script_id);
                    self.gm_download_error(tab_id, &req_id, "сохранение отменено");
                    return;
                }
            }
        } else {
            unique_path(&downloads_dir().join(&name))
        };
        let opts = FetchOpts {
            method: "GET".to_string(),
            url,
            headers: v["headers"].as_object().cloned().unwrap_or_default(),
            data: String::new(),
            timeout: 120,
            response_type: "".to_string(),
            cookie: None,
            user: String::new(),
            password: String::new(),
            connects: meta.connects.clone(),
            page_host: page_host.to_string(),
        };
        let proxy = self.proxy.clone();
        let tab = tab_id;
        let sid = script_id.to_string();
        std::thread::spawn(move || {
            run_fetch(proxy, tab, sid, req_id, opts, FetchKind::Download { path });
        });
    }

    fn gm_rate_ok(&mut self, tab_id: usize, script_id: &str) -> bool {
        let now = Instant::now();
        let list = self
            .gm_rate
            .entry((tab_id, script_id.to_string()))
            .or_default();
        list.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
        if list.len() >= MAX_REQUESTS_PER_MIN {
            return false;
        }
        list.push(now);
        true
    }

    fn gm_download_error(&self, tab_id: usize, req_id: &str, message: &str) {
        let msg = json!({
            "type": "download", "reqId": req_id, "event": "error", "error": message
        });
        self.gm_deliver(tab_id, &msg.to_string());
    }

    fn gm_error(&self, tab_id: usize, req_id: &str, message: &str) {
        let msg = json!({
            "type": "xhr", "reqId": req_id, "event": "error", "error": message
        });
        self.gm_deliver(tab_id, &msg.to_string());
    }

    /// Обновляет GM-значения в уже созданных вкладках. Скрипт добавляется как
    /// initialization script и сработает при следующей навигации, до запуска
    /// пользовательских скриптов.
    fn push_gm_values(&self, script_id: &str) {
        use webview2_com::{
            AddScriptToExecuteOnDocumentCreatedCompletedHandler, CoTaskMemPWSTR,
        };
        let js = crate::userscripts::values_script(script_id);
        if js.is_empty() {
            return;
        }
        for tab in &self.tabs {
            let Some(wv) = tab.webview.as_ref() else { continue };
            let webview = wv.webview();
            let js = js.clone();
            let res = AddScriptToExecuteOnDocumentCreatedCompletedHandler::wait_for_async_operation(
                Box::new(move |handler| unsafe {
                    let js = CoTaskMemPWSTR::from(js.as_str());
                    webview
                        .AddScriptToExecuteOnDocumentCreated(*js.as_ref().as_pcwstr(), &handler)
                        .map_err(webview2_com::Error::WindowsError)
                }),
                Box::new(|error_code, _id| error_code),
            );
            if let Err(e) = res {
                crate::logging::warn(&format!("GM values script: {e}"));
            }
        }
    }

    pub(super) fn gm_deliver(&self, tab_id: usize, payload: &str) {
        let Some(wv) = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .and_then(|t| t.webview.as_ref())
        else {
            return;
        };
        let secret = serde_json::to_string(&adblock::bridge_secret()).unwrap_or_else(|_| "\"\"".into());
        let js = format!(
            "window.__orvynGmDispatch && window.__orvynGmDispatch({secret}, {payload});"
        );
        let _ = wv.evaluate_script(&js);
    }

    fn gm_broadcast(&self, except_tab: usize, payload: &Value) {
        let text = payload.to_string();
        let secret = serde_json::to_string(&adblock::bridge_secret()).unwrap_or_else(|_| "\"\"".into());
        let js = format!(
            "window.__orvynGmDispatch && window.__orvynGmDispatch({secret}, {text});"
        );
        for tab in &self.tabs {
            if tab.id == except_tab {
                continue;
            }
            if let Some(wv) = tab.webview.as_ref() {
                let _ = wv.evaluate_script(&js);
            }
        }
    }

    /// Выполнить команду GM_registerMenuCommand из панели ORVYN.
    pub(super) fn gm_run_menu(&mut self, tab_id: usize, script_id: &str, command_id: &str) {
        let msg = json!({
            "type": "menuCommand", "script": script_id, "id": command_id
        });
        self.gm_deliver(tab_id, &msg.to_string());
    }

    pub(super) fn gm_menu_commands(&self, tab_id: usize) -> Vec<(String, String, String)> {
        self.gm_menus.get(&tab_id).cloned().unwrap_or_default()
    }
}

fn run_fetch(
    proxy: EventLoopProxy<UserEvent>,
    tab_id: usize,
    script_id: String,
    req_id: String,
    opts: FetchOpts,
    kind: FetchKind,
) {
    let is_download = matches!(&kind, FetchKind::Download { .. });
    let result = fetch_impl(&proxy, tab_id, &req_id, &opts, kind);
    match result {
        Ok(payload) => {
            let _ = proxy.send_event(UserEvent::Gm {
                tab_id,
                payload: payload.to_string(),
            });
        }
        Err((event, message)) => {
            let payload = json!({
                "type": if is_download { "download" } else { "xhr" },
                "reqId": req_id, "event": event, "error": message
            });
            let _ = proxy.send_event(UserEvent::Gm {
                tab_id,
                payload: payload.to_string(),
            });
        }
    }
    userscripts::end_request(tab_id, &script_id);
}

fn fetch_impl(
    proxy: &EventLoopProxy<UserEvent>,
    tab_id: usize,
    req_id: &str,
    opts: &FetchOpts,
    kind: FetchKind,
) -> Result<Value, (&'static str, String)> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(opts.timeout))
        .redirects(0)
        .user_agent("ORVYN/1.2 userscript")
        .build();
    let mut url = opts.url.clone();
    let mut redirects = 0;
    loop {
        let mut req = agent.request(&opts.method, &url);
        for (k, v) in &opts.headers {
            let key = k.to_ascii_lowercase();
            if matches!(key.as_str(), "host" | "content-length" | "connection" | "cookie") {
                continue;
            }
            if let Some(val) = v.as_str() {
                req = req.set(k, val);
            }
        }
        if let Some(cookie) = &opts.cookie {
            req = req.set("Cookie", cookie);
        }
        if !opts.user.is_empty() {
            use base64::Engine;
            let token = base64::engine::general_purpose::STANDARD
                .encode(format!("{}:{}", opts.user, opts.password));
            req = req.set("Authorization", &format!("Basic {token}"));
        }
        let resp = if opts.method == "GET" || opts.method == "HEAD" || opts.data.is_empty() {
            req.call()
        } else {
            req.send_string(&opts.data)
        };
        let resp = match resp {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(e) => return Err(("error", format!("сеть: {e}"))),
        };
        let status = resp.status();
        if (300..400).contains(&status) {
            let Some(loc) = resp.header("location") else {
                return Err(("error", "редирект без Location".to_string()));
            };
            if redirects >= 5 {
                return Err(("error", "слишком много редиректов".to_string()));
            }
            redirects += 1;
            let next = join_url(&url, loc);
            let host = userscripts::host_of(&next);
            if !userscripts::connect_allows_list(&opts.connects, &host, &opts.page_host) {
                return Err(("error", "редирект на домен вне @connect".to_string()));
            }
            url = next;
            continue;
        }
        let status_text = resp.status_text().to_string();
        let final_url = url.clone();
        let is_download = matches!(&kind, FetchKind::Download { .. });
        if is_download && status >= 400 {
            return Err(("error", format!("HTTP {status}")));
        }
        let content_type = resp.header("content-type").unwrap_or("").to_string();
        let total: u64 = resp
            .header("content-length")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let mut headers = Map::new();
        for name in resp.headers_names() {
            if let Some(val) = resp.header(&name) {
                headers.insert(name.to_ascii_lowercase(), Value::String(val.to_string()));
            }
        }
        let event_type = if is_download { "download" } else { "xhr" };
        let headers_payload = json!({
            "type": event_type, "reqId": req_id, "event": "headers",
            "status": status, "statusText": status_text, "headers": headers,
            "finalUrl": final_url
        });
        if !is_download {
            let _ = proxy.send_event(UserEvent::Gm {
                tab_id,
                payload: headers_payload.to_string(),
            });
        }

        let mut reader = resp.into_reader();
        let mut bytes = Vec::new();
        let mut file = match &kind {
            FetchKind::Download { path } => match std::fs::File::create(path) {
                Ok(f) => Some(f),
                Err(e) => return Err(("error", format!("файл: {e}"))),
            },
            _ => None,
        };
        let mut loaded: u64 = 0;
        let mut last_report = std::time::Instant::now();
        let mut chunk = [0u8; 64 * 1024];
        loop {
            let n = match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) => {
                    if let Some(f) = file.take() {
                        let _ = f;
                    }
                    return Err(("error", format!("чтение ответа: {e}")));
                }
            };
            loaded += n as u64;
            if loaded as usize > MAX_BODY {
                return Err(("error", "ответ больше 50 МБ".to_string()));
            }
            if let Some(f) = file.as_mut() {
                if f.write_all(&chunk[..n]).is_err() {
                    return Err(("error", "запись файла".to_string()));
                }
            } else {
                bytes.extend_from_slice(&chunk[..n]);
            }
            if last_report.elapsed() >= Duration::from_millis(120) {
                last_report = std::time::Instant::now();
                let payload = json!({
                    "type": event_type, "reqId": req_id, "event": "progress",
                    "loaded": loaded, "total": total
                });
                let _ = proxy.send_event(UserEvent::Gm {
                    tab_id,
                    payload: payload.to_string(),
                });
            }
        }
        if let Some(f) = file.as_mut() {
            let _ = f.flush();
        }
        return match kind {
            FetchKind::Xhr => {
                let mut text = String::new();
                let mut b64 = String::new();
                let binary = matches!(opts.response_type.as_str(), "arraybuffer" | "blob");
                if binary {
                    use base64::Engine;
                    b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                } else {
                    text = String::from_utf8_lossy(&bytes).to_string();
                }
                Ok(json!({
                    "type": "xhr", "reqId": req_id, "event": "load",
                    "status": status, "statusText": status_text, "headers": headers,
                    "text": text, "b64": b64, "contentType": content_type,
                    "finalUrl": final_url
                }))
            }
            FetchKind::Download { path } => {
                Ok(json!({
                    "type": "download", "reqId": req_id, "event": "load",
                    "finalUrl": final_url, "path": path.to_string_lossy()
                }))
            }
        };
    }
}

fn join_url(base: &str, loc: &str) -> String {
    let loc = loc.trim();
    if loc.starts_with("http://") || loc.starts_with("https://") {
        return loc.split('#').next().unwrap_or(loc).to_string();
    }
    if let Some(rest) = loc.strip_prefix("//") {
        let scheme = base.split(':').next().unwrap_or("https");
        return format!("{scheme}://{rest}");
    }
    let (scheme, rest) = base.split_once("://").unwrap_or(("https", base));
    let origin_end = rest.find('/').unwrap_or(rest.len());
    let origin = format!("{scheme}://{}", &rest[..origin_end]);
    if loc.starts_with('/') {
        return format!("{origin}{loc}");
    }
    let path = &rest[origin_end..];
    let dir = path.rfind('/').map(|p| &path[..=p]).unwrap_or("/");
    format!("{origin}{dir}{loc}")
}

fn safe_file_name(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars().take(120) {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | ' ' | '(' | ')' | '[' | ']') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    let out = out.trim().trim_matches('.').to_string();
    if out.is_empty() {
        return "download.bin".to_string();
    }
    if !out.contains('.') {
        format!("{out}.bin")
    } else {
        out
    }
}

fn downloads_dir() -> PathBuf {
    dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
        .unwrap_or_else(std::env::temp_dir)
}

fn unique_path(path: &std::path::Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or(std::path::Path::new("."));
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "download".to_string());
    let ext = path.extension().map(|e| e.to_string_lossy().to_string());
    for i in 1..1000 {
        let name = match &ext {
            Some(e) => format!("{stem} ({i}).{e}"),
            None => format!("{stem} ({i})"),
        };
        let p = parent.join(name);
        if !p.exists() {
            return p;
        }
    }
    path.to_path_buf()
}
