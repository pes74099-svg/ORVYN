//! Своё контекстное меню страницы для пресета Firefox.
//!
//! Само меню рисуется в ui.html (#ctxmenu), потому что chrome-WebView уже
//! умеет подниматься над страницей и обрезаться по domOverlay. Здесь — приём
//! события из WebView2 и выполнение выбранных пунктов.

use super::*;

use crate::clipboard;

/// JS, который удаляет выделение (для «Вырезать»/«Удалить»).
const DELETE_SEL_JS: &str = r#"(() => {
  const a = document.activeElement;
  if (a && (a.tagName === "INPUT" || a.tagName === "TEXTAREA")) {
    const s = a.selectionStart == null ? a.value.length : a.selectionStart;
    const e = a.selectionEnd == null ? s : a.selectionEnd;
    a.setRangeText("", s, e, "end");
    a.dispatchEvent(new Event("input", { bubbles: true }));
  } else {
    const g = window.getSelection();
    if (g && g.rangeCount) g.deleteFromDocument();
  }
})();"#;

impl App {
    /// Показывает меню в chrome-слое по координатам клика.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn show_ctx_menu(
        &mut self,
        id: usize,
        x: i32,
        y: i32,
        kind: i32,
        link: String,
        src: String,
        sel: String,
        editable: bool,
        page: String,
    ) {
        if self.current_tab().map(|t| t.id) != Some(id) {
            return;
        }
        // Меню принадлежит пресету Firefox; в остальных пресетах его нет.
        if self.store.settings.ui_style != "firefox" {
            return;
        }
        let (back, forward) = self
            .current_tab()
            .and_then(|t| t.webview.as_ref())
            .map(|wv| {
                (
                    wv.can_go_back().unwrap_or(false),
                    wv.can_go_forward().unwrap_or(false),
                )
            })
            .unwrap_or((false, false));
        let engine = self.store.settings.engine().to_string();
        let engine_name = match engine.as_str() {
            "google" => "Google",
            "ddg" => "DuckDuckGo",
            _ => "ORVYN",
        };
        // «Вставить» серое, если в клипборде нет текста.
        let paste = clipboard::get_text().map(|t| !t.is_empty()).unwrap_or(false);
        let top = self.chrome_bar_height();
        // Клавиатурный вызов (Menu/Shift+F10) может отдать (-1,-1) или 0,0.
        let px = if x < 0 { 12 } else { x };
        let py = if y < 0 { 12 } else { y };
        let payload = json!({
            "tab": id,
            "x": px,
            "y": (py as f64 + top).round() as i32,
            "kind": kind,
            "link": link,
            "src": src,
            "sel": sel,
            "editable": editable,
            "page": page,
            "back": back,
            "forward": forward,
            "engine": engine,
            "engineName": engine_name,
            "paste": paste,
        });
        self.ctx_menu_tab = Some(id);
        let js = format!("window.__orvynCtxOpen && window.__orvynCtxOpen({payload});");
        let _ = self.chrome.evaluate_script(&js);
    }

    /// Убирает меню и возвращает фокус странице.
    pub(super) fn close_ctx_menu(&mut self) {
        let was_open = self.ctx_menu_tab.take().is_some();
        let _ = self
            .chrome
            .evaluate_script("window.__orvynHideCtxMenu && window.__orvynHideCtxMenu();");
        if was_open && self.dom_overlay.is_some() {
            self.dom_overlay = None;
            self.layout();
        }
    }

    fn eval_page(&self, js: &str) {
        if let Some(wv) = self.current_tab().and_then(|t| t.webview.as_ref()) {
            let _ = wv.evaluate_script(js);
        }
    }

    fn download_url(&self, url: &str) {
        if url.is_empty() {
            return;
        }
        let quoted = serde_json::to_string(url).unwrap_or_else(|_| "\"\"".to_string());
        let js = format!(
            r#"(() => {{
  const u = {quoted};
  if (!u) return;
  const a = document.createElement("a");
  a.href = u;
  a.download = "";
  a.rel = "noreferrer";
  document.body.appendChild(a);
  a.click();
  a.remove();
}})();"#
        );
        self.eval_page(&js);
    }

    /// Выполняет пункт контекстного меню. Данные пункта приходят из ui.html
    /// вместе с командой: Rust не хранит выделение/ссылки между рендерами.
    pub(super) fn ctx_action(&mut self, act: &str, v: &Value) {
        let ctx = &v["ctx"];
        let link = ctx["link"].as_str().unwrap_or("").to_string();
        let src = ctx["src"].as_str().unwrap_or("").to_string();
        let sel = ctx["sel"].as_str().unwrap_or("").to_string();
        let page = ctx["page"].as_str().unwrap_or("").to_string();
        self.close_ctx_menu();
        match act {
            "copy" => {
                if clipboard::set_text(&sel) {
                    self.status = "Скопировано.".to_string();
                }
            }
            "cut" => {
                if clipboard::set_text(&sel) {
                    self.eval_page(DELETE_SEL_JS);
                    self.status = "Вырезано.".to_string();
                }
            }
            "paste" => match clipboard::get_text() {
                Some(t) if !t.is_empty() => {
                    let quoted = serde_json::to_string(&t).unwrap_or_else(|_| "\"\"".to_string());
                    let js = format!(
                        r#"(() => {{
  const t = {quoted};
  const a = document.activeElement;
  if (a && (a.tagName === "INPUT" || a.tagName === "TEXTAREA")) {{
    const s = a.selectionStart == null ? a.value.length : a.selectionStart;
    const e = a.selectionEnd == null ? s : a.selectionEnd;
    a.setRangeText(t, s, e, "end");
    a.dispatchEvent(new Event("input", {{ bubbles: true }}));
  }} else {{
    document.execCommand("insertText", false, t);
  }}
}})();"#
                    );
                    self.eval_page(&js);
                    self.status = "Вставлено.".to_string();
                }
                _ => {
                    self.status = "Буфер обмена пуст.".to_string();
                }
            },
            "delete" => {
                self.eval_page(DELETE_SEL_JS);
            }
            "undo" => self.eval_page("document.execCommand('undo');"),
            "redo" => self.eval_page("document.execCommand('redo');"),
            "selectall" => self.eval_page(
                r#"(() => {
  const a = document.activeElement;
  if (a && (a.tagName === "INPUT" || a.tagName === "TEXTAREA")) a.select();
  else document.execCommand("selectAll");
})();"#,
            ),
            "link.open" => self.new_tab(Some(link), true),
            "link.private" => self.new_tab_full(Some(link), true, false, false, true),
            "img.open" => self.new_tab(Some(src), true),
            "img.private" => self.new_tab_full(Some(src), true, false, false, true),
            "link.copy" => {
                if clipboard::set_text(&link) {
                    self.status = "Ссылка скопирована.".to_string();
                }
            }
            "img.copyurl" => {
                if clipboard::set_text(&src) {
                    self.status = "Адрес изображения скопирован.".to_string();
                }
            }
            "link.save" => self.download_url(&link),
            "img.save" => self.download_url(&src),
            "back" => {
                if let Some(wv) = self.current_tab().and_then(|t| t.webview.as_ref()) {
                    let _ = wv.go_back();
                }
            }
            "forward" => {
                if let Some(wv) = self.current_tab().and_then(|t| t.webview.as_ref()) {
                    let _ = wv.go_forward();
                }
            }
            "reload" => self.reload_active(),
            "savepage" => self.save_page(),
            "print" => {
                let printed = self
                    .current_tab()
                    .and_then(|t| t.webview.as_ref())
                    .and_then(|wv| wv.webview().cast::<ICoreWebView2_16>().ok())
                    .map(|core| unsafe { core.ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_SYSTEM) });
                match printed {
                    Some(Ok(())) => {}
                    _ => self.status = "Печать недоступна в этой версии WebView2.".to_string(),
                }
            }
            "viewsource" => {
                if page.starts_with("http://")
                    || page.starts_with("https://")
                    || page.starts_with("file://")
                {
                    self.new_tab(Some(format!("view-source:{page}")), true);
                } else {
                    self.status = "Исходный код доступен только для веб-страниц.".to_string();
                }
            }
            "inspect" => {
                if let Some(wv) = self.current_tab().and_then(|t| t.webview.as_ref()) {
                    wv.open_devtools();
                }
            }
            _ => {}
        }
        self.refresh();
    }
}
