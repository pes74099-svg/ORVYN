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
                    self.downloads[pos].state = "progress".to_string();
                }
            }
            "cancel" => {
                let controlled = downloads::control(id, "cancel");
                if controlled || state == "blocked" {
                    let d = &mut self.downloads[pos];
                    d.state = "canceled".to_string();
                    d.speed = 0;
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
            "clear" => {
                downloads::forget(id);
                self.downloads.retain(|d| d.id != id);
            }
            _ => {}
        }
        self.refresh();
    }

    pub(super) fn refresh_downloads(&mut self, force: bool) {
        if self.panel.as_deref() != Some("downloads") && !force {
            return;
        }
        if force || self.last_dl_ui.elapsed() >= Duration::from_millis(300) {
            self.last_dl_ui = Instant::now();
            self.refresh();
        }
    }
}
