//! Загрузки: действия из интерфейса и обновление панели.
//!
//! Вынесено из app.rs; сам движок загрузок живёт в downloads.rs.

use super::*;

impl App {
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
            return;
        }
        if path.is_empty() {
            self.status = "У загрузки нет пути к файлу.".to_string();
            self.refresh();
            return;
        }
        crate::logging::info(&format!("download drag id={id}"));
        if let Err(e) = crate::dragdrop::drag_file(&path) {
            crate::logging::warn(&format!("download drag failed id={id}: {e}"));
            self.status = e;
            self.refresh();
        }
    }

    pub(super) fn refresh_downloads(&mut self, force: bool) {
        // Раньше обновление шло только при открытой панели, поэтому кольцо
        // прогресса на кнопке загрузок замирало, пока панель закрыта.
        // Теперь состояние обновляется всегда, но не чаще 300 мс.
        if force || self.last_dl_ui.elapsed() >= Duration::from_millis(300) {
            self.last_dl_ui = Instant::now();
            self.refresh();
        }
    }
}
