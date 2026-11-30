//! Локальный менеджер паролей: хранилище, подстановка, сохранение, проверка.
//!
//! Шифрование и SQLite живут в `vault.rs`. Здесь — команды интерфейса и мост
//! к странице: страница получает только выбранную пользователем запись, а
//! пароль для сохранения остаётся в Rust до явного подтверждения.

use super::*;
use sha1::{Digest, Sha1};

impl App {
    pub(super) fn ensure_vault(&mut self, master: &str) -> bool {
        if self.vault.is_some() {
            return true;
        }
        let res = if master.is_empty() {
            vault::open_auto()
        } else {
            vault::open(master)
        };
        match res {
            Ok(v) => {
                self.vault = Some(v);
                self.vault_exists = true;
                self.vault_error.clear();
                self.vault_last_use = Instant::now();
                self.vault_manual_lock = false;
                self.vault_refresh_meta();
                true
            }
            Err(e) => {
                self.vault_error = e;
                false
            }
        }
    }

    /// Пересчитывает число записей по сайтам и список «никогда».
    pub(super) fn vault_refresh_meta(&mut self) {
        self.vault_counts.clear();
        if let Some(v) = self.vault.as_ref() {
            for e in &v.entries {
                *self.vault_counts.entry(e.origin.clone()).or_insert(0) += 1;
            }
        }
        self.vault_never = vault::never_list();
    }

    pub(super) fn vault_site_count(&self, origin: &str) -> usize {
        if let Some(v) = self.vault.as_ref() {
            return v
                .matching_rule(origin, self.store.settings.password_subdomains)
                .len();
        }
        // Хранилище закрыто: считаем по кэшу, но с тем же правилом поддоменов.
        self.vault_counts
            .iter()
            .filter(|(o, _)| {
                vault::origin_match(o, origin, self.store.settings.password_subdomains)
            })
            .map(|(_, n)| *n)
            .sum()
    }

    /// Сохраняет открытое хранилище. Если запись не удалась, перечитывает
    /// записи с диска: интерфейс не должен показывать несохранённые изменения.
    pub(super) fn vault_persist(&mut self) -> Result<(), String> {
        let res = match self.vault.as_mut() {
            Some(v) => v.save(),
            None => Err("хранилище закрыто".to_string()),
        };
        if res.is_err() {
            if let Some(v) = self.vault.as_mut() {
                let _ = v.reload();
            }
        }
        res
    }

    pub(super) fn vault_create(&mut self, password: &str, repeat: &str) {
        if !password.is_empty() {
            if password.chars().count() < 8 {
                self.vault_error = "Основной пароль — минимум 8 символов.".to_string();
                self.refresh();
                return;
            }
            if password != repeat {
                self.vault_error = "Пароли не совпадают.".to_string();
                self.refresh();
                return;
            }
        }
        let mut password = password.to_string();
        let res = vault::create(&password);
        password.zeroize();
        match res {
            Ok(v) => {
                self.vault = Some(v);
                self.vault_exists = true;
                self.vault_error.clear();
                self.vault_last_use = Instant::now();
                self.vault_manual_lock = false;
                self.vault_refresh_meta();
                self.panel = Some("passwords".to_string());
                self.status = "Хранилище паролей создано.".to_string();
                self.layout();
            }
            Err(e) => {
                self.vault_error = e.clone();
                self.status = e;
            }
        }
        self.refresh();
    }

    pub(super) fn vault_unlock(&mut self, password: &str) {
        let mut password = password.to_string();
        let res = vault::open(&password);
        password.zeroize();
        match res {
            Ok(v) => {
                self.vault = Some(v);
                self.vault_exists = true;
                self.vault_error.clear();
                self.vault_last_use = Instant::now();
                self.vault_manual_lock = false;
                self.vault_refresh_meta();
                self.status = "Хранилище открыто.".to_string();
            }
            Err(e) => {
                self.vault_error = e.clone();
                self.status = e;
            }
        }
        self.refresh();
    }

    pub(super) fn vault_lock(&mut self, msg: &str) {
        self.vault = None;
        self.vault_revealed = None;
        self.vault_manual_lock = true;
        self.vault_last_use = Instant::now();
        self.status = msg.to_string();
        self.refresh();
    }

    pub(super) fn vault_save_entry(
        &mut self,
        id: u64,
        origin: &str,
        title: &str,
        username: &str,
        password: &str,
        note: &str,
    ) {
        if self.vault.is_none() && !self.ensure_vault("") {
            self.panel = Some("passwords".to_string());
            self.status = "Сначала открой хранилище паролей.".to_string();
            self.layout();
            self.refresh();
            return;
        }
        let origin = vault::normalize_origin(origin);
        if origin.is_empty() {
            self.vault_error = "Нужен адрес сайта вида https://example.com.".to_string();
            self.refresh();
            return;
        }
        let existing = if id != 0 {
            self.vault.as_ref().and_then(|v| v.find(id)).cloned()
        } else {
            None
        };
        if id != 0 && existing.is_none() {
            self.vault_error = "Запись не найдена. Обнови список паролей.".to_string();
            self.refresh();
            return;
        }
        // Пустое поле пароля при редактировании означает «не менять»: иначе
        // скрытый пароль нельзя было бы сохранить, не раскрывая его.
        let password = if password.is_empty() {
            match &existing {
                Some(e) if e.origin.eq_ignore_ascii_case(&origin) => e.password.clone(),
                _ => {
                    self.vault_error = "Пароль пустой.".to_string();
                    self.refresh();
                    return;
                }
            }
        } else {
            password.to_string()
        };
        let title = if title.trim().is_empty() {
            origin.clone()
        } else {
            title.trim().chars().take(80).collect::<String>()
        };
        let entry = vault::Credential {
            id,
            origin: origin.clone(),
            title,
            username: username.trim().chars().take(160).collect(),
            password,
            note: note.trim().chars().take(1000).collect(),
            created: 0,
            updated: 0,
            last_used: 0,
        };
        if let Some(v) = self.vault.as_mut() {
            v.upsert(entry);
        }
        let saved = self.vault_persist();
        self.vault_last_use = Instant::now();
        match saved {
            Ok(()) => {
                self.vault_error.clear();
                self.status = format!("Пароль для {origin} сохранён.");
            }
            Err(e) => {
                self.vault_error = e.clone();
                self.status = e;
            }
        }
        self.vault_refresh_meta();
        self.refresh();
    }

    pub(super) fn vault_delete(&mut self, id: u64) {
        self.vault_delete_many(&[id]);
    }

    /// Удаляет одну или несколько записей; все они возвращаются кнопкой «Отменить».
    pub(super) fn vault_delete_many(&mut self, ids: &[u64]) {
        if ids.is_empty() {
            return;
        }
        let mut removed = Vec::new();
        if let Some(v) = self.vault.as_mut() {
            for id in ids {
                if let Some(old) = v.remove_credential(*id) {
                    removed.push(old);
                }
            }
        }
        let res = self.vault_persist();
        self.vault_last_use = Instant::now();
        match res {
            Ok(()) => {
                let n = removed.len();
                self.vault_undo = removed;
                self.status = if n > 1 {
                    format!("Удалено {n} записей. Можно отменить.")
                } else {
                    "Пароль удалён. Можно отменить.".to_string()
                };
            }
            Err(e) => {
                // При ошибке reload вернул записи с диска; прежняя отмена
                // остаётся доступной, ничего не теряем.
                self.vault_error = e.clone();
                self.status = e;
            }
        }
        self.vault_refresh_meta();
        self.refresh();
    }

    pub(super) fn vault_undo_delete(&mut self) {
        if self.vault_undo.is_empty() {
            return;
        }
        let old = self.vault_undo.clone();
        let n = old.len();
        if let Some(v) = self.vault.as_mut() {
            for entry in old {
                v.upsert(entry);
            }
        }
        match self.vault_persist() {
            Ok(()) => {
                self.vault_undo.clear();
                self.status = if n > 1 {
                    format!("Восстановлено {n} записей.")
                } else {
                    "Удаление отменено.".to_string()
                };
            }
            Err(e) => {
                // Отмена остаётся в списке: после reload записи снова на диске,
                // пользователь может повторить попытку.
                self.vault_error = e.clone();
                self.status = e;
            }
        }
        self.vault_refresh_meta();
        self.refresh();
    }

    pub(super) fn vault_reveal(&mut self, id: u64, master: &str, windows_password: &str) {
        if self.vault.is_none() && !self.ensure_vault(master) {
            self.refresh();
            return;
        }
        let Some(entry) = self.vault.as_ref().and_then(|v| v.find(id)).cloned() else {
            return;
        };
        let is_master = self.vault.as_ref().map(|v| v.is_master()).unwrap_or(false);
        let confirmed = if is_master {
            if master.is_empty() {
                self.vault_error = "Введи основной пароль, чтобы показать пароль.".to_string();
                self.refresh();
                return;
            }
            match self.vault.as_ref().map(|v| v.verify_master(master)) {
                Some(Ok(())) => Ok(()),
                _ => Err("Неверный основной пароль.".to_string()),
            }
        } else {
            vault::confirm_action(
                &format!("Показать пароль для {}", entry.origin),
                windows_password,
            )
        };
        if let Err(e) = confirmed {
            self.vault_error = e;
            self.refresh();
            return;
        }
        self.vault_revealed = Some((id, entry.password.clone(), Instant::now()));
        self.vault_error.clear();
        self.vault_last_use = Instant::now();
        self.refresh();
    }

    pub(super) fn vault_fill(&mut self, id: u64) {
        if self.vault.is_none() && !self.ensure_vault("") {
            self.panel = Some("passwords".to_string());
            self.status = "Сначала открой хранилище паролей.".to_string();
            self.layout();
            self.refresh();
            return;
        }
        let Some(v) = self.vault.as_ref() else { return };
        let Some(e) = v.find(id).cloned() else { return };
        let Some(tab) = self.current_tab() else { return };
        let tab_id = tab.id;
        let incognito = tab.incognito;
        let Some(origin) = security::origin_of(&tab.url) else {
            self.status = "Заполнить можно только на обычной странице http(s).".to_string();
            self.refresh();
            return;
        };
        let origin = vault::canon_origin(&origin);
        if !vault::origin_match(
            &e.origin,
            &origin,
            self.store.settings.password_subdomains,
        ) {
            self.status = format!(
                "Пароль сохранён для {}, а открыт {}. Заполнение запрещено.",
                e.origin, origin
            );
            self.refresh();
            return;
        }
        if incognito && !self.store.settings.password_private_fill {
            self.status = "В приватном окне подстановка паролей выключена в настройках.".to_string();
            self.refresh();
            return;
        }
        let payload = json!({
            "username": e.username,
            "password": e.password,
            "origin": origin,
        });
        let js = format!(
            "window.__orvynPw && window.__orvynPw.fill({});",
            serde_json::to_string(&payload).unwrap_or_else(|_| "null".to_string())
        );
        if let Some(wv) = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .and_then(|t| t.webview.as_ref())
        {
            let _ = wv.evaluate_script(&js);
            self.page_toast(tab_id, "Логин и пароль подставлены");
        }
        if let Some(v) = self.vault.as_mut() {
            v.touch(id);
        }
        self.panel = None;
        self.layout();
        self.status = format!("Пароль для {} подставлен.", e.origin);
        self.vault_last_use = Instant::now();
        self.refresh();
    }

    pub(super) fn vault_fill_current(&mut self) {
        if self.vault.is_none() && !self.ensure_vault("") {
            self.panel = Some("passwords".to_string());
            self.status = if self.vault_exists {
                "Введи основной пароль, чтобы открыть хранилище.".to_string()
            } else {
                "Хранилище ещё не создано.".to_string()
            };
            self.layout();
            self.refresh();
            return;
        }
        let Some(origin) = self
            .current_tab()
            .and_then(|t| security::origin_of(&t.url))
            .map(|o| vault::canon_origin(&o))
        else {
            self.status = "Заполнить можно только на обычной странице http(s).".to_string();
            self.refresh();
            return;
        };
        let ids: Vec<u64> = self
            .vault
            .as_ref()
            .map(|v| {
                v.matching_rule(&origin, self.store.settings.password_subdomains)
                    .iter()
                    .map(|e| e.id)
                    .collect()
            })
            .unwrap_or_default();
        match ids.len() {
            0 => {
                self.panel = Some("passwords".to_string());
                self.status = format!("Для {origin} паролей нет. Добавь в панели паролей.");
                self.layout();
                self.refresh();
            }
            1 => self.vault_fill(ids[0]),
            _ => {
                self.panel = Some("passwords".to_string());
                self.status = format!("Для {origin} несколько записей — выбери нужную.");
                self.layout();
                self.refresh();
            }
        }
    }

    pub(super) fn vault_export_csv(&mut self, master: &str, windows_password: &str) {
        if self.vault.is_none() && !self.ensure_vault(master) {
            self.refresh();
            return;
        }
        let is_master = self.vault.as_ref().map(|v| v.is_master()).unwrap_or(false);
        let confirmed = if is_master {
            if master.is_empty() {
                Err("Введи основной пароль для экспорта.".to_string())
            } else {
                match self.vault.as_ref().map(|v| v.verify_master(master)) {
                    Some(Ok(())) => Ok(()),
                    _ => Err("Неверный основной пароль.".to_string()),
                }
            }
        } else {
            vault::confirm_action("Экспорт паролей в CSV", windows_password)
        };
        if let Err(e) = confirmed {
            self.vault_error = format!("Экспорт отменён: {e}");
            self.refresh();
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .set_title("Экспорт паролей ORVYN")
            .set_file_name("orvyn-passwords.csv")
            .add_filter("CSV", &["csv"])
            .save_file()
        else {
            self.status = "Экспорт отменён.".to_string();
            self.refresh();
            return;
        };
        let Some(v) = self.vault.as_ref() else { return };
        let mut text = String::from("name,url,username,password,note\n");
        for e in &v.entries {
            text.push_str(&format!(
                "{},{},{},{},{}\n",
                csv_cell(&e.title),
                csv_cell(&e.origin),
                csv_cell(&e.username),
                csv_cell(&e.password),
                csv_cell(&e.note)
            ));
        }
        let count = v.entries.len();
        self.status = match std::fs::write(&path, text) {
            Ok(()) => format!(
                "Экспортировано {count} записей в {}. Файл не защищён — удали его после переноса.",
                path.display()
            ),
            Err(e) => format!("Не удалось записать CSV: {e}"),
        };
        self.refresh();
    }

    pub(super) fn vault_import_csv(&mut self) {
        if self.vault.is_none() && !self.ensure_vault("") {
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
            self.status = "Импорт отменён.".to_string();
            self.refresh();
            return;
        };
        let text = match std::fs::read_to_string(&path) {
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
                self.status = format!("CSV не разобран: {e}");
                self.refresh();
                return;
            }
        };
        let mut added = 0usize;
        let mut skipped = 0usize;
        if let Some(v) = self.vault.as_mut() {
            for row in rows {
                let origin = vault::normalize_origin(&row.origin);
                if origin.is_empty() || row.password.is_empty() {
                    skipped += 1;
                    continue;
                }
                if v.matching(&origin)
                    .iter()
                    .any(|e| e.username == row.username && e.password == row.password)
                {
                    skipped += 1;
                    continue;
                }
                v.upsert(vault::Credential {
                    id: 0,
                    origin,
                    title: if row.title.trim().is_empty() {
                        row.origin
                    } else {
                        row.title
                    },
                    username: row.username,
                    password: row.password,
                    note: String::new(),
                    created: 0,
                    updated: 0,
                    last_used: 0,
                });
                added += 1;
            }
        }
        match self.vault_persist() {
            Ok(()) => {
                self.vault_error.clear();
                self.status = format!("Импортировано {added}, пропущено {skipped}.");
            }
            Err(e) => {
                self.vault_error = e.clone();
                self.status = e;
            }
        }
        self.vault_refresh_meta();
        self.refresh();
    }

    pub(super) fn vault_set_master(&mut self, master: &str, repeat: &str, current: &str) {
        if master != repeat {
            self.vault_error = "Основные пароли не совпадают.".to_string();
            self.refresh();
            return;
        }
        if self.vault.is_none() && !self.ensure_vault(current) {
            self.refresh();
            return;
        }
        let res = self
            .vault
            .as_mut()
            .map(|v| v.set_master(master, current))
            .unwrap_or_else(|| Err("хранилище закрыто".to_string()));
        match res {
            Ok(()) => {
                self.vault_error.clear();
                self.status = "Основной пароль включён.".to_string();
            }
            Err(e) => {
                self.vault_error = e.clone();
                self.status = e;
            }
        }
        self.refresh();
    }

    pub(super) fn vault_change_master(&mut self, old: &str, new: &str, repeat: &str) {
        if new != repeat {
            self.vault_error = "Новые основные пароли не совпадают.".to_string();
            self.refresh();
            return;
        }
        if self.vault.is_none() && !self.ensure_vault(old) {
            self.refresh();
            return;
        }
        let res = self
            .vault
            .as_mut()
            .map(|v| v.change_master(old, new))
            .unwrap_or_else(|| Err("хранилище закрыто".to_string()));
        match res {
            Ok(()) => {
                self.vault_error.clear();
                self.status = "Основной пароль изменён.".to_string();
            }
            Err(e) => {
                self.vault_error = e.clone();
                self.status = e;
            }
        }
        self.refresh();
    }

    pub(super) fn vault_remove_master(&mut self, current: &str) {
        if self.vault.is_none() && !self.ensure_vault(current) {
            self.refresh();
            return;
        }
        let res = self
            .vault
            .as_mut()
            .map(|v| v.remove_master(current))
            .unwrap_or_else(|| Err("хранилище закрыто".to_string()));
        match res {
            Ok(()) => {
                self.vault_error.clear();
                self.status = "Основной пароль отключён. Хранилище защищено Windows.".to_string();
            }
            Err(e) => {
                self.vault_error = e.clone();
                self.status = e;
            }
        }
        self.refresh();
    }

    pub(super) fn vault_reset(&mut self) {
        self.status = match vault::remove() {
            Ok(()) => {
                self.vault = None;
                self.vault_exists = false;
                self.vault_error.clear();
                self.vault_prompt = None;
                self.vault_revealed = None;
                self.vault_counts.clear();
                self.vault_never.clear();
                self.vault_breach.clear();
                "Хранилище паролей удалено с этого ПК.".to_string()
            }
            Err(e) => e,
        };
        self.refresh();
    }

    pub(super) fn vault_never_add(&mut self, origin: &str) {
        let origin = vault::normalize_origin(origin);
        if origin.is_empty() {
            return;
        }
        match vault::never_add(&origin) {
            Ok(()) => {
                self.vault_prompt = None;
                self.status = format!("ORVYN больше не будет предлагать сохранение для {origin}.");
                if self.panel.as_deref() == Some("pwmenu") {
                    self.panel = None;
                    self.layout();
                }
            }
            Err(e) => self.vault_error = e,
        }
        self.vault_never = vault::never_list();
        self.refresh();
    }

    pub(super) fn vault_never_remove(&mut self, origin: &str) {
        if let Err(e) = vault::never_remove(origin) {
            self.vault_error = e;
        }
        self.vault_never = vault::never_list();
        self.refresh();
    }

    pub(super) fn vault_breach_check(&mut self) {
        if !self.store.settings.password_breach_check {
            self.vault_breach_error =
                "Проверка утечек выключена. Включи её в настройках → Пароли.".to_string();
            self.refresh();
            return;
        }
        if self.vault_breach_busy {
            return;
        }
        if self.vault.is_none() && !self.ensure_vault("") {
            self.refresh();
            return;
        }
        let entries: Vec<(u64, String)> = self
            .vault
            .as_ref()
            .map(|v| {
                v.entries
                    .iter()
                    .take(200)
                    .map(|e| (e.id, e.password.clone()))
                    .collect()
            })
            .unwrap_or_default();
        if entries.is_empty() {
            self.vault_breach.clear();
            self.status = "Нет паролей для проверки.".to_string();
            self.refresh();
            return;
        }
        self.vault_breach_busy = true;
        self.vault_breach_error.clear();
        self.status = "Проверяю утечки в фоне…".to_string();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let agent = ureq::AgentBuilder::new()
                .timeout_connect(Duration::from_secs(4))
                .timeout_read(Duration::from_secs(6))
                .user_agent("ORVYN/1.2 password-check")
                .build();
            let mut out = Vec::new();
            let mut failures = 0u32;
            let mut ok_requests = 0u32;
            for (id, mut password) in entries {
                let hash = format!("{:x}", Sha1::digest(password.as_bytes())).to_uppercase();
                password.zeroize();
                let (prefix, suffix) = hash.split_at(5);
                let url = format!("https://api.pwnedpasswords.com/range/{prefix}");
                let resp = match agent.get(&url).call() {
                    Ok(r) => r,
                    Err(_) => {
                        failures += 1;
                        if failures >= 4 {
                            break;
                        }
                        continue;
                    }
                };
                failures = 0;
                let Ok(body) = resp.into_string() else {
                    continue;
                };
                ok_requests += 1;
                for line in body.lines() {
                    let Some((s, n)) = line.split_once(':') else {
                        continue;
                    };
                    if s.eq_ignore_ascii_case(suffix) {
                        if let Ok(count) = n.trim().parse::<u64>() {
                            out.push((id, count));
                        }
                        break;
                    }
                }
            }
            let res = if ok_requests == 0 {
                Err("Не удалось связаться с api.pwnedpasswords.com. Проверь сеть.".to_string())
            } else {
                Ok(out)
            };
            let _ = proxy.send_event(UserEvent::Breach(res));
        });
        self.refresh();
    }

    // ------------------------------------------------------------------
    // Мост со страницей.
    // ------------------------------------------------------------------

    pub(super) fn on_password_message(&mut self, tab_id: usize, v: &Value) {
        if v["secret"].as_str() != Some(adblock::bridge_secret()) {
            return;
        }
        let op = v["op"].as_str().unwrap_or("");
        let page_origin = vault::canon_origin(v["origin"].as_str().unwrap_or(""));
        let Some(tab) = self.tabs.iter().find(|t| t.id == tab_id) else {
            return;
        };
        let Some(tab_origin) = security::origin_of(&tab.url) else {
            return;
        };
        let tab_origin = vault::canon_origin(&tab_origin);
        if !page_origin.eq_ignore_ascii_case(&tab_origin) {
            return;
        }
        let incognito = tab.incognito;
        match op {
            "hello" => {
                // Хранилище без основного пароля открывается само; вручную
                // заблокированное — только по кнопке пользователя.
                if self.vault.is_none() && !self.vault_manual_lock {
                    let _ = self.ensure_vault("");
                }
                let count = self.vault_site_count(&tab_origin);
                let locked = self.vault.is_none();
                let payload = json!({
                    "count": count,
                    "locked": locked,
                    "autofill": self.store.settings.password_autofill,
                    "generator": self.store.settings.password_generator,
                    "saveOffer": self.store.settings.password_save_offer,
                    "private": incognito,
                    "privateFill": self.store.settings.password_private_fill,
                    "tip": !self.store.settings.password_tip_shown && count > 0,
                    "theme": if self.store.settings.light() { "light" } else { "dark" },
                });
                self.pw_eval(
                    tab_id,
                    &format!(
                        "window.__orvynPw && window.__orvynPw.config({});",
                        serde_json::to_string(&payload).unwrap_or_else(|_| "null".to_string())
                    ),
                );
                if count > 0 && !self.store.settings.password_tip_shown {
                    self.store.settings.password_tip_shown = true;
                    storage::save(&self.store);
                }
                // Автоподстановка единственной записи — только по настройке.
                if self.store.settings.password_autofill_single
                    && count == 1
                    && self.vault.is_some()
                    && (!incognito || self.store.settings.password_private_fill)
                {
                    if let Some(e) = self
                        .vault
                        .as_ref()
                        .and_then(|v| {
                            v.matching_rule(
                                &tab_origin,
                                self.store.settings.password_subdomains,
                            )
                            .first()
                            .map(|e| (e.id, e.username.clone(), e.password.clone()))
                        })
                    {
                        let payload = json!({
                            "username": e.1,
                            "password": e.2,
                            "origin": tab_origin,
                        });
                        self.pw_eval(
                            tab_id,
                            &format!(
                                "window.__orvynPw && window.__orvynPw.fill({});",
                                serde_json::to_string(&payload)
                                    .unwrap_or_else(|_| "null".to_string())
                            ),
                        );
                        if let Some(v) = self.vault.as_mut() {
                            v.touch(e.0);
                        }
                    }
                }
            }
            "list" => {
                if self.vault.is_none() && !self.vault_manual_lock {
                    let _ = self.ensure_vault("");
                }
                let locked = self.vault.is_none();
                let accounts: Vec<Value> = self
                    .vault
                    .as_ref()
                    .map(|v| {
                        v.matching_rule(&tab_origin, self.store.settings.password_subdomains)
                            .iter()
                            .map(|e| {
                                json!({
                                    "id": e.id,
                                    "username": e.username,
                                    "title": e.title,
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let payload = json!({ "locked": locked, "accounts": accounts });
                self.pw_eval(
                    tab_id,
                    &format!(
                        "window.__orvynPw && window.__orvynPw.accounts({});",
                        serde_json::to_string(&payload).unwrap_or_else(|_| "null".to_string())
                    ),
                );
            }
            "fill" => {
                let id = v["id"].as_u64().unwrap_or(0);
                if incognito && !self.store.settings.password_private_fill {
                    self.pw_eval(
                        tab_id,
                        "window.__orvynPw && window.__orvynPw.error('private');",
                    );
                    return;
                }
                if self.vault.is_none() && !self.ensure_vault("") {
                    self.pw_eval(
                        tab_id,
                        "window.__orvynPw && window.__orvynPw.error('locked');",
                    );
                    return;
                }
                let Some(entry) = self.vault.as_ref().and_then(|v| v.find(id)).cloned() else {
                    return;
                };
                if !vault::origin_match(
                    &entry.origin,
                    &tab_origin,
                    self.store.settings.password_subdomains,
                ) {
                    return;
                }
                let payload = json!({
                    "username": entry.username,
                    "password": entry.password,
                    "origin": tab_origin,
                });
                self.pw_eval(
                    tab_id,
                    &format!(
                        "window.__orvynPw && window.__orvynPw.fill({});",
                        serde_json::to_string(&payload).unwrap_or_else(|_| "null".to_string())
                    ),
                );
                if let Some(v) = self.vault.as_mut() {
                    v.touch(id);
                }
                self.vault_last_use = Instant::now();
            }
            "submit" => {
                if incognito || !self.store.settings.password_save_offer {
                    return;
                }
                if self.vault.is_none()
                    && (self.vault_manual_lock || !self.ensure_vault(""))
                {
                    return;
                }
                if vault::is_never(&tab_origin) {
                    return;
                }
                let username = v["username"].as_str().unwrap_or("").trim().to_string();
                let password = v["password"].as_str().unwrap_or("").to_string();
                if password.is_empty() {
                    return;
                }
                let Some(vault_ref) = self.vault.as_ref() else {
                    return;
                };
                let matches = vault_ref.matching_rule(
                    &tab_origin,
                    self.store.settings.password_subdomains,
                );
                let same = matches
                    .iter()
                    .find(|e| !username.is_empty() && e.username == username)
                    // Смена пароля без поля логина: обновляем единственную запись
                    // сайта. Другой логин — это новая запись, а не обновление.
                    .or_else(|| {
                        if username.is_empty() && matches.len() == 1 {
                            matches.first()
                        } else {
                            None
                        }
                    });
                let (kind, id) = match same {
                    Some(e) if e.password == password => return,
                    Some(e) => ("update", e.id),
                    None => ("save", 0),
                };
                let title = self
                    .tabs
                    .iter()
                    .find(|t| t.id == tab_id)
                    .map(|t| t.title.clone())
                    .unwrap_or_else(|| tab_origin.clone());
                self.vault_prompt = Some(vault::SavePrompt {
                    tab_id,
                    origin: tab_origin.clone(),
                    username: username.clone(),
                    password: password.clone(),
                    title,
                    id,
                    kind: kind.to_string(),
                });
                self.vault_prompt_at = Instant::now();
                let payload = json!({
                    "kind": kind,
                    "id": id,
                    "username": username,
                    "password": password,
                    "origin": tab_origin,
                });
                self.pw_eval(
                    tab_id,
                    &format!(
                        "window.__orvynPw && window.__orvynPw.prompt({});",
                        serde_json::to_string(&payload).unwrap_or_else(|_| "null".to_string())
                    ),
                );
            }
            "save" => {
                let Some(prompt) = self.vault_prompt.clone() else {
                    return;
                };
                if prompt.tab_id != tab_id || !prompt.origin.eq_ignore_ascii_case(&tab_origin) {
                    return;
                }
                if self.vault.is_none() && !self.ensure_vault("") {
                    return;
                }
                if let Some(v) = self.vault.as_mut() {
                    v.upsert(vault::Credential {
                        id: prompt.id,
                        origin: prompt.origin.clone(),
                        title: prompt.title.clone(),
                        username: prompt.username.clone(),
                        password: prompt.password.clone(),
                        note: String::new(),
                        created: 0,
                        updated: 0,
                        last_used: storage::now(),
                    });
                }
                let saved = self.vault_persist();
                self.vault_prompt = None;
                match saved {
                    Ok(()) => {
                        self.status = format!("Пароль для {} сохранён.", prompt.origin);
                        self.vault_last_use = Instant::now();
                    }
                    Err(e) => {
                        self.vault_error = e.clone();
                        self.status = e;
                    }
                }
                self.vault_refresh_meta();
                self.pw_eval(tab_id, "window.__orvynPw && window.__orvynPw.done(true);");
                self.refresh();
            }
            "never" => {
                let Some(prompt) = self.vault_prompt.as_ref() else {
                    return;
                };
                if prompt.tab_id != tab_id || !prompt.origin.eq_ignore_ascii_case(&tab_origin) {
                    return;
                }
                let origin = tab_origin.clone();
                self.vault_prompt = None;
                let _ = vault::never_add(&origin);
                self.vault_never = vault::never_list();
                self.pw_eval(tab_id, "window.__orvynPw && window.__orvynPw.done(false);");
                self.status = format!("Сохранение паролей для {origin} отключено.");
                self.refresh();
            }
            "dismiss" => {
                if self
                    .vault_prompt
                    .as_ref()
                    .map(|p| p.tab_id == tab_id)
                    .unwrap_or(false)
                {
                    self.vault_prompt = None;
                }
            }
            "openPanel" => {
                self.panel = Some("passwords".to_string());
                self.layout();
                self.refresh();
            }
            _ => {}
        }
    }

    /// Повторно показывает пузырь сохранения после перехода на страницу входа.
    pub(super) fn vault_resend_prompt(&mut self, tab_id: usize) {
        let Some(p) = self.vault_prompt.clone() else {
            return;
        };
        if p.tab_id != tab_id {
            return;
        }
        let Some(origin) = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .and_then(|t| security::origin_of(&t.url))
            .map(|o| vault::canon_origin(&o))
        else {
            return;
        };
        if !origin.eq_ignore_ascii_case(&p.origin) {
            self.vault_prompt = None;
            return;
        }
        let payload = json!({
            "kind": p.kind,
            "id": p.id,
            "username": p.username,
            "password": p.password,
            "origin": p.origin,
        });
        self.pw_eval(
            tab_id,
            &format!(
                "window.__orvynPw && window.__orvynPw.prompt({});",
                serde_json::to_string(&payload).unwrap_or_else(|_| "null".to_string())
            ),
        );
    }

    pub(super) fn pw_eval(&self, tab_id: usize, js: &str) {
        if let Some(wv) = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .and_then(|t| t.webview.as_ref())
        {
            let _ = wv.evaluate_script(js);
        }
    }
}

fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_export_roundtrips_tricky_fields() {
        let rows = [
            (
                "Example, Inc.",
                "https://example.com",
                "user@example.com",
                "p,a\"ss\nword",
            ),
            ("Просто", "https://site.example", "логин", "пароль"),
        ];
        let mut text = String::from("name,url,username,password,note\n");
        for (title, origin, user, pass) in rows {
            text.push_str(&format!(
                "{},{},{},{},{}\n",
                csv_cell(title),
                csv_cell(origin),
                csv_cell(user),
                csv_cell(pass),
                csv_cell("")
            ));
        }
        let parsed = crate::import::parse_passwords_csv(&text).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].title, "Example, Inc.");
        assert_eq!(parsed[0].password, "p,a\"ss\nword");
        assert_eq!(parsed[1].username, "логин");
        assert_eq!(parsed[1].password, "пароль");
    }
}
