//! Загрузки: действия из интерфейса и обновление панели.
//!
//! Вынесено из app.rs; сам движок загрузок живёт в downloads.rs.

use super::*;

impl App {
    /// Полная страница загрузок (orvyn://downloads) в стиле Firefox.
    /// Пустую вкладку переиспользуем, иначе открываем новую — как «Все
    /// загрузки» в панели Firefox.
    pub(super) fn open_downloads_page(&mut self) {
        let blank = self
            .current_tab()
            .map(|t| t.url.is_empty() || t.url == "orvyn://newtab")
            .unwrap_or(false);
        if blank {
            self.navigate("orvyn://downloads");
        } else {
            self.new_tab_full(
                Some("orvyn://downloads".to_string()),
                true,
                false,
                false,
                false,
            );
        }
    }

    /// IPC со страницы загрузок. Принимаем только от самой страницы:
    /// `internal_page` выставляется Rust при загрузке, веб-сайт его не получит.
    pub(super) fn on_downloads_page(&mut self, id: usize, pane: u8, v: &Value) {
        if pane != 0 {
            return;
        }
        let allowed = self
            .tabs
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.internal_page && t.url == "orvyn://downloads")
            .unwrap_or(false);
        if !allowed {
            crate::logging::warn("page IPC: dlPage вне страницы загрузок отклонён");
            return;
        }
        let action = v["action"].as_str().unwrap_or("");
        match action {
            "state" => self.sync_downloads_page(),
            "drag" => self.download_drag(v["id"].as_u64().unwrap_or(0)),
            "folderAll" => self.open_downloads_folder(),
            _ => {
                let dl_id = v["id"].as_u64().unwrap_or(0);
                self.download_action(dl_id, action);
            }
        }
    }

    /// Отправляет странице загрузок свежий список. Обычные сайты этот скрипт
    /// не получают — обходим только вкладки с адресом orvyn://downloads.
    pub(super) fn sync_downloads_page(&self) {
        if !self
            .tabs
            .iter()
            .any(|t| t.url == "orvyn://downloads" && t.webview.is_some())
        {
            return;
        }
        let items: Vec<Value> = self
            .downloads
            .iter()
            .map(|d| {
                json!({
                    "id": d.id,
                    "name": d.name,
                    "url": d.url,
                    "path": d.path,
                    "bytes": d.bytes,
                    "total": d.total,
                    "speed": d.speed,
                    "state": d.state,
                    "reason": d.reason,
                    "created": d.created,
                    "finished": d.finished,
                })
            })
            .collect();
        let payload = json!({ "downloads": items, "status": self.status });
        let js = format!("window.dlRender && window.dlRender({payload});");
        for t in self.tabs.iter() {
            if t.url == "orvyn://downloads" {
                if let Some(wv) = t.webview.as_ref() {
                    let _ = wv.evaluate_script(&js);
                }
            }
        }
    }

    pub(super) fn download_action(&mut self, id: u64, action: &str) {
        if action == "clear_done" {
            let ids: Vec<u64> = self
                .downloads
                .iter()
                .filter(|d| matches!(d.state.as_str(), "completed" | "canceled" | "interrupted"))
                .map(|d| d.id)
                .collect();
            crate::logging::info(&format!("download clear_done count={}", ids.len()));
            for did in ids {
                downloads::forget(did);
            }
            self.downloads.retain(|d| {
                !matches!(d.state.as_str(), "completed" | "canceled" | "interrupted")
            });
            if self
                .download_bubble
                .map(|bid| !self.downloads.iter().any(|d| d.id == bid))
                .unwrap_or(false)
            {
                self.download_bubble = None;
                self.layout();
            }
            self.refresh();
            self.sync_downloads_page();
            return;
        }

        if action == "resume" {
            let blocked = self
                .downloads
                .iter()
                .find(|d| d.id == id && d.state == "blocked")
                .map(|d| d.url.clone());
            if let Some(url) = blocked {
                downloads::allow_once(&url);
                self.downloads.retain(|d| d.id != id);
                if let Some(wv) = self.current_tab().and_then(|t| t.webview.as_ref()) {
                    let _ = wv.load_url(&url);
                }
                if self.download_bubble == Some(id) {
                    self.download_bubble = None;
                    self.layout();
                }
                self.status = "Загрузка разрешена вручную, качается заново.".to_string();
                self.refresh();
                self.sync_downloads_page();
                return;
            }
        }

        let Some(pos) = self.downloads.iter().position(|d| d.id == id) else {
            crate::logging::warn(&format!("download action missing id={id} action={action}"));
            return;
        };
        let state = self.downloads[pos].state.clone();
        crate::logging::info(&format!("download action id={id} action={action} state={state}"));

        match action {
            "pause" => {
                if downloads::control(id, "pause") {
                    let d = &mut self.downloads[pos];
                    d.state = "paused".to_string();
                    d.speed = 0;
                }
            }
            "resume" => {
                if downloads::control(id, "resume") {
                    let d = &mut self.downloads[pos];
                    d.state = "progress".to_string();
                    d.finished = 0;
                }
            }
            "retry" => {
                if downloads::control(id, "resume") {
                    let d = &mut self.downloads[pos];
                    d.state = "progress".to_string();
                    d.reason.clear();
                    d.finished = 0;
                } else {
                    // После отмены COM-операция уже освобождена, поэтому
                    // «Повторить» честно открывает исходную ссылку в новой
                    // вкладке: оттуда загрузка начнётся заново.
                    let url = self.downloads[pos].url.clone();
                    if url.starts_with("http://") || url.starts_with("https://") {
                        downloads::forget(id);
                        self.downloads.retain(|d| d.id != id);
                        // new_tab активирует вкладку и тем самым закрывает панели.
                        // В Firefox «Повторить» не выкидывает из списка загрузок,
                        // поэтому возвращаем открытую панель на место.
                        let reopen = self.panel.as_deref() == Some("downloads");
                        self.new_tab(Some(url), true);
                        if reopen {
                            self.panel = Some("downloads".to_string());
                        }
                        self.status =
                            "Продолжить автоматически не удалось — открыл ссылку в новой вкладке."
                                .to_string();
                    } else {
                        self.status =
                            "Не удалось продолжить: откройте ссылку и скачайте файл заново."
                                .to_string();
                    }
                }
            }
            "cancel" => {
                let controlled = downloads::control(id, "cancel");
                if controlled || state == "blocked" {
                    let d = &mut self.downloads[pos];
                    d.state = "canceled".to_string();
                    d.speed = 0;
                    d.finished = storage::now();
                    downloads::forget(id);
                }
            }
            "open" => {
                let path = self.downloads[pos].path.clone();
                if path.is_empty() {
                    self.status = "У загрузки нет пути к файлу.".to_string();
                } else if !std::path::Path::new(&path).exists() {
                    self.status = "Файл не найден. Возможно, он был перемещён или удалён.".to_string();
                } else if let Err(e) = std::process::Command::new("explorer").arg(&path).spawn() {
                    crate::logging::warn(&format!("download open failed id={id}: {e}"));
                    self.status = "Не удалось открыть файл.".to_string();
                }
            }
            "folder" => {
                let path = self.downloads[pos].path.clone();
                if path.is_empty() {
                    self.status = "У загрузки нет пути к файлу.".to_string();
                } else if !std::path::Path::new(&path).exists() {
                    self.status = "Файл не найден. Возможно, он был перемещён или удалён.".to_string();
                } else {
                    let arg = format!("/select,\"{}\"", path.replace('"', ""));
                    if let Err(e) = std::process::Command::new("explorer").arg(arg).spawn() {
                        crate::logging::warn(&format!("download folder failed id={id}: {e}"));
                        self.status = "Не удалось открыть папку загрузки.".to_string();
                    }
                }
            }
            "delete_file" => {
                // JS присылает только id: путь берём из записи загрузки.
                let path = self.downloads[pos].path.clone();
                let removable = matches!(state.as_str(), "completed" | "canceled" | "interrupted");
                if !removable {
                    self.status =
                        "Файл ещё не готов: сначала отмените или дождитесь загрузки.".to_string();
                } else if path.is_empty() {
                    self.status = "У загрузки нет пути к файлу.".to_string();
                } else if !std::path::Path::new(&path).exists() {
                    downloads::forget(id);
                    self.downloads.retain(|d| d.id != id);
                    downloads::save_downloads(&self.dl_entries());
                    self.status = "Файл уже удалён или перемещён.".to_string();
                } else {
                    match std::fs::remove_file(&path) {
                        Ok(()) => {
                            downloads::forget(id);
                            self.downloads.retain(|d| d.id != id);
                            downloads::save_downloads(&self.dl_entries());
                            self.status = "Файл удалён.".to_string();
                        }
                        Err(e) => {
                            crate::logging::warn(&format!(
                                "download delete failed id={id}: {e}"
                            ));
                            self.status =
                                "Не удалось удалить файл: возможно, он открыт в другой программе."
                                    .to_string();
                        }
                    }
                }
            }
            "clear" => {
                downloads::forget(id);
                self.downloads.retain(|d| d.id != id);
            }
            _ => {}
        }
        // Chrome закрывает панель после отмены/открытия файла, а также если
        // запись убрали из списка (clear/retry): иначе остался бы пустой
        // вырез внизу окна, перехватывающий клики.
        let bubble_gone = self.download_bubble == Some(id)
            && (matches!(action, "cancel" | "open")
                || !self.downloads.iter().any(|d| d.id == id));
        if bubble_gone {
            self.download_bubble = None;
            self.layout();
        }
        self.refresh();
        self.sync_downloads_page();
    }

    pub(super) fn download_drag(&mut self, id: u64) {
        // JS присылает только id: путь, состояние и наличие файла проверяем
        // здесь, чтобы из веб-интерфейса нельзя было перетащить чужой путь.
        let Some(d) = self.downloads.iter().find(|d| d.id == id) else {
            crate::logging::warn(&format!("download drag missing id={id}"));
            return;
        };
        let state = d.state.clone();
        let path = d.path.clone();
        if state != "completed" {
            self.status = "Перетаскивать можно только завершённые загрузки.".to_string();
            self.refresh();
            self.sync_downloads_page();
            return;
        }
        if path.is_empty() {
            self.status = "У загрузки нет пути к файлу.".to_string();
            self.refresh();
            self.sync_downloads_page();
            return;
        }
        crate::logging::info(&format!("download drag id={id}"));
        if let Err(e) = crate::dragdrop::drag_file(&path) {
            crate::logging::warn(&format!("download drag failed id={id}: {e}"));
            self.status = e;
            self.refresh();
            self.sync_downloads_page();
        }
    }

    pub(super) fn refresh_downloads(&mut self, force: bool) {
        // Раньше обновление шло только при открытой панели, поэтому кольцо
        // прогресса на кнопке загрузок замирало, пока панель закрыта.
        // Теперь состояние обновляется всегда, но не чаще 300 мс.
        if force || self.last_dl_ui.elapsed() >= Duration::from_millis(300) {
            self.last_dl_ui = Instant::now();
            self.refresh();
            self.sync_downloads_page();
        }
    }
}
