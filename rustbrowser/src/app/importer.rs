//! Импорт из других браузеров: поиск профилей, закладки, история, пароли и
//! поисковая система. Чтение баз и CSV живёт в `import.rs`.

use super::*;
use zeroize::Zeroize;

impl App {
    /// Ищет профили Chrome, Edge, Firefox и других браузеров.
    pub(super) fn scan_import(&mut self) {
        self.import_targets = import::detect();
        self.status = if self.import_targets.is_empty() {
            "Браузеры для импорта не найдены.".to_string()
        } else {
            format!("Найдено профилей: {}.", self.import_targets.len())
        };
    }

    /// Импортирует выбранные профили и категории.
    pub(super) fn import_run(&mut self, ids: &[String], mut parts: import::Parts, winpass: &str) {
        if ids.is_empty() {
            self.status = "Не выбран ни один профиль.".to_string();
            self.refresh();
            return;
        }
        let selected: Vec<import::Browser> = self
            .import_targets
            .iter()
            .filter(|b| ids.iter().any(|id| id == &b.id))
            .cloned()
            .collect();
        if selected.is_empty() {
            self.status = "Профили не найдены. Открой список заново.".to_string();
            self.refresh();
            return;
        }

        let mut warnings: Vec<String> = Vec::new();
        let wants_passwords = parts.passwords
            && selected
                .iter()
                .any(|b| b.has_passwords && b.kind == import::Kind::Chromium);
        if wants_passwords {
            if self.vault.is_none() {
                if vault::exists() {
                    if !self.ensure_vault("") {
                        warnings.push(
                            "хранилище паролей закрыто: откройте его и повторите импорт паролей"
                                .to_string(),
                        );
                    }
                } else {
                    match vault::create("") {
                        Ok(v) => {
                            self.vault = Some(v);
                            self.vault_exists = true;
                            self.vault_error.clear();
                            self.vault_last_use = Instant::now();
                            self.vault_manual_lock = false;
                            self.vault_refresh_meta();
                        }
                        Err(e) => warnings.push(format!("хранилище не создано: {e}")),
                    }
                }
            }
            if self.vault.is_none() {
                parts.passwords = false;
            } else {
                match vault::confirm_action(
                    "Импорт сохранённых паролей из браузеров",
                    winpass,
                ) {
                    Ok(()) => {}
                    Err(e) => {
                        warnings.push(format!("пароли не прочитаны: {e}"));
                        parts.passwords = false;
                    }
                }
            }
        } else if parts.passwords {
            // Только Firefox: прямого чтения нет, но предупреждение полезно.
            if selected
                .iter()
                .any(|b| b.has_passwords && b.kind == import::Kind::Firefox)
            {
                warnings.push(
                    "Firefox: пароли защищены NSS/key4.db, используйте CSV-экспорт".to_string(),
                );
            }
            parts.passwords = false;
        }

        let mut added_bookmarks = 0usize;
        let mut added_history = 0usize;
        let mut skipped_bookmarks = 0usize;
        let mut skipped_history = 0usize;
        let mut locked_passwords = 0usize;
        let mut failed_profiles = 0usize;
        let mut password_added = 0usize;
        let mut password_updated = 0usize;
        let mut password_skipped = 0usize;
        let mut engine_applied: Option<String> = None;
        let mut engine_skipped: HashSet<String> = HashSet::new();
        let mut seen_bookmarks: HashSet<String> = self
            .store
            .bookmarks
            .iter()
            .map(|b| b.url.to_lowercase())
            .collect();
        let mut seen_history: HashSet<String> = self
            .store
            .history
            .iter()
            .map(|h| h.url.to_lowercase())
            .collect();

        for browser in &selected {
            match import::read(browser, parts) {
                Ok(data) => {
                    warnings.extend(data.warnings);
                    locked_passwords += data.locked_passwords;
                    for bookmark in data.bookmarks {
                        if seen_bookmarks.insert(bookmark.url.to_lowercase()) {
                            self.store.bookmarks.push(bookmark);
                            added_bookmarks += 1;
                        } else {
                            skipped_bookmarks += 1;
                        }
                    }
                    for entry in data.history {
                        if seen_history.insert(entry.url.to_lowercase()) {
                            self.store.history.push(entry);
                            added_history += 1;
                        } else {
                            skipped_history += 1;
                        }
                    }
                    if parts.search {
                        if let Some(engine) = data.search_engine {
                            if engine_applied.is_none() {
                                self.store.settings.search_engine = engine.clone();
                                engine_applied = Some(engine);
                            }
                        } else if !data.search_label.trim().is_empty()
                            && !data.search_label.eq_ignore_ascii_case("google")
                        {
                            engine_skipped.insert(data.search_label);
                        }
                    }
                    if parts.passwords && !data.passwords.is_empty() {
                        if let Some(v) = self.vault.as_mut() {
                            for mut row in data.passwords {
                                let origin = vault::normalize_origin(&row.origin);
                                if origin.is_empty() || row.password.is_empty() {
                                    password_skipped += 1;
                                    row.password.zeroize();
                                    continue;
                                }
                                let existing = v
                                    .entries
                                    .iter()
                                    .find(|e| e.origin == origin && e.username == row.username)
                                    .map(|e| e.id);
                                let title = if row.title.trim().is_empty() {
                                    origin.clone()
                                } else {
                                    row.title.trim().chars().take(80).collect::<String>()
                                };
                                v.upsert(vault::Credential {
                                    id: existing.unwrap_or(0),
                                    origin,
                                    title,
                                    username: row.username.trim().chars().take(160).collect(),
                                    password: row.password.clone(),
                                    note: String::new(),
                                    created: 0,
                                    updated: 0,
                                    last_used: 0,
                                });
                                if existing.is_some() {
                                    password_updated += 1;
                                } else {
                                    password_added += 1;
                                }
                                row.password.zeroize();
                            }
                        }
                    }
                }
                Err(e) => {
                    failed_profiles += 1;
                    warnings.push(format!("{} ({}): {e}", browser.name, browser.profile_name))
                }
            }
        }

        if added_history > 0 {
            self.store.history.sort_by_key(|h| h.ts);
            if self.store.history.len() > 2000 {
                let cut = self.store.history.len() - 2000;
                self.store.history.drain(0..cut);
            }
        }
        if added_bookmarks > 0 {
            crate::db::replace_bookmarks(&self.store.bookmarks);
        }
        if added_history > 0 {
            crate::db::replace_history(&self.store.history);
        }
        if added_bookmarks + added_history > 0 {
            storage::save(&self.store);
        }
        if password_added + password_updated > 0 {
            if let Err(e) = self.vault_persist() {
                warnings.push(format!("хранилище не сохранилось: {e}"));
            }
            self.vault_last_use = Instant::now();
            self.vault_refresh_meta();
        }

        let mut report = format!(
            "Профилей: {}/{}. +{added_bookmarks} закладок, +{added_history} истории",
            selected.len() - failed_profiles,
            selected.len()
        );
        if skipped_bookmarks + skipped_history > 0 {
            report.push_str(&format!(
                ", пропущено дублей: {} закладок, {} истории",
                skipped_bookmarks, skipped_history
            ));
        }
        if parts.passwords {
            report.push_str(&format!(
                ", пароли +{password_added}/обновлено {password_updated}"
            ));
            if password_skipped > 0 {
                report.push_str(&format!("/пропущено {password_skipped}"));
            }
        }
        if locked_passwords > 0 {
            report.push_str(&format!(", v20 без импорта: {locked_passwords}"));
        }
        if let Some(engine) = engine_applied {
            let label = match engine.as_str() {
                "ddg" => "DuckDuckGo",
                "google" => "Google",
                _ => "ORVYN",
            };
            report.push_str(&format!(", поиск: {label}"));
        }
        if !engine_skipped.is_empty() {
            let names: Vec<String> = engine_skipped.into_iter().take(3).collect();
            warnings.push(format!(
                "поисковые системы не перенесены: {}",
                names.join(", ")
            ));
        }
        if !warnings.is_empty() {
            let mut uniq: Vec<String> = Vec::new();
            for w in warnings {
                if !uniq.iter().any(|x| x == &w) {
                    uniq.push(w);
                }
            }
            report.push_str(". Не удалось: ");
            report.push_str(&uniq.iter().take(4).cloned().collect::<Vec<_>>().join("; "));
        }
        self.status = report;
        self.refresh();
    }

    /// Импортирует пароли из CSV-файла в открытый сейф.
    pub(super) fn import_passwords_csv(&mut self) {
        if self.vault.is_none() && !self.ensure_vault("") {
            self.status = "Сначала открой хранилище паролей, потом повтори импорт.".to_string();
            self.panel = Some("passwords".to_string());
            self.layout();
            self.refresh();
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .set_title("Импорт паролей из CSV")
            .add_filter("CSV", &["csv"])
            .pick_file()
        else {
            return;
        };
        let mut text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                self.status = format!("Не удалось прочитать CSV: {e}");
                self.refresh();
                return;
            }
        };
        let rows = match import::parse_passwords_csv(&text) {
            Ok(r) => r,
            Err(e) => {
                text.zeroize();
                self.status = e;
                self.refresh();
                return;
            }
        };
        text.zeroize();

        let mut added = 0usize;
        let mut updated = 0usize;
        let mut skipped = 0usize;
        if let Some(v) = self.vault.as_mut() {
            for mut row in rows {
                let origin = vault::normalize_origin(&row.origin);
                if origin.is_empty() || row.password.is_empty() {
                    skipped += 1;
                    row.password.zeroize();
                    continue;
                }
                let existing = v
                    .entries
                    .iter()
                    .find(|e| e.origin == origin && e.username == row.username)
                    .map(|e| e.id);
                let title = if row.title.trim().is_empty() {
                    origin.clone()
                } else {
                    row.title.trim().chars().take(80).collect::<String>()
                };
                let entry = vault::Credential {
                    id: existing.unwrap_or(0),
                    origin,
                    title,
                    username: row.username.trim().chars().take(160).collect(),
                    password: row.password.clone(),
                    note: String::new(),
                    created: 0,
                    updated: 0,
                    last_used: 0,
                };
                v.upsert(entry);
                if existing.is_some() {
                    updated += 1;
                } else {
                    added += 1;
                }
                row.password.zeroize();
            }
        }
        let save_error = self.vault_persist().err();
        self.vault_last_use = Instant::now();
        self.vault_refresh_meta();
        self.status = match save_error {
            Some(e) => format!("Пароли импортированы, но хранилище не сохранилось: {e}"),
            None => format!(
                "Пароли: +{added}, обновлено {updated}, пропущено {skipped}. Удали CSV-файл."
            ),
        };
        self.refresh();
    }
}
