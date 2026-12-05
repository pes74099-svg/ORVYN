//! Импорт данных из других браузеров.
//!
//! Читает закладки, историю, поисковую систему и — только штатно — пароли
//! Chromium под текущим пользователем Windows. App-Bound Encryption (v20)
//! не обходится: такие записи пропускаются с понятной подсказкой про CSV.
//! Firefox-пароли защищены NSS/key4.db и напрямую не расшифровываются;
//! для них остаётся официальный CSV-экспорт.

use crate::storage::{Bookmark, HistoryEntry};
use crate::vault;
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use zeroize::Zeroize;

static TEMP_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Chromium,
    Firefox,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Parts {
    pub bookmarks: bool,
    pub history: bool,
    pub passwords: bool,
    pub search: bool,
}

impl Parts {
    pub fn all() -> Self {
        Self {
            bookmarks: true,
            history: true,
            passwords: true,
            search: true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Browser {
    /// Стабильный id для IPC. Путь из UI никогда не принимается.
    pub id: String,
    pub name: String,
    pub profile: PathBuf,
    pub profile_name: String,
    pub kind: Kind,
    pub has_bookmarks: bool,
    pub has_history: bool,
    pub has_passwords: bool,
    pub bookmark_count: usize,
    pub history_count: usize,
    pub password_count: usize,
    /// Записи с App-Bound Encryption: считать можно, расшифровывать нельзя.
    pub locked_passwords: usize,
    /// "google" | "ddg", если движок удалось сопоставить с ORVYN.
    pub search_engine: Option<String>,
    /// Человеческое имя движка для отчёта.
    pub search_label: String,
    /// Причина, по которой пароли не будут импортированы (Firefox и т.п.).
    pub password_note: Option<String>,
}

#[derive(Default)]
pub struct ImportData {
    pub bookmarks: Vec<Bookmark>,
    pub history: Vec<HistoryEntry>,
    pub passwords: Vec<PasswordRow>,
    pub locked_passwords: usize,
    pub warnings: Vec<String>,
    pub search_engine: Option<String>,
    pub search_label: String,
}

#[derive(Debug, Clone)]
pub struct PasswordRow {
    pub origin: String,
    pub title: String,
    pub username: String,
    pub password: String,
}

/// Ищет установленные браузеры и все их профили.
pub fn detect() -> Vec<Browser> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
    let mut out = Vec::new();

    let chromium = [
        (
            "chrome",
            "Google Chrome",
            local.as_ref().map(|p| p.join(r"Google\Chrome\User Data")),
        ),
        (
            "edge",
            "Microsoft Edge",
            local.as_ref().map(|p| p.join(r"Microsoft\Edge\User Data")),
        ),
        (
            "brave",
            "Brave",
            local
                .as_ref()
                .map(|p| p.join(r"BraveSoftware\Brave-Browser\User Data")),
        ),
        (
            "vivaldi",
            "Vivaldi",
            local.as_ref().map(|p| p.join(r"Vivaldi\User Data")),
        ),
        (
            "yandex",
            "Yandex Browser",
            local
                .as_ref()
                .map(|p| p.join(r"Yandex\YandexBrowser\User Data")),
        ),
        (
            "opera",
            "Opera",
            roaming
                .as_ref()
                .map(|p| p.join(r"Opera Software\Opera Stable")),
        ),
        (
            "opera-gx",
            "Opera GX",
            roaming
                .as_ref()
                .map(|p| p.join(r"Opera Software\Opera GX Stable")),
        ),
    ];

    for (id, name, root) in chromium {
        let Some(root) = root else { continue };
        for (profile_name, profile) in chromium_profiles(&root) {
            let has_bookmarks = profile.join("Bookmarks").exists();
            let has_history = profile.join("History").exists();
            let has_passwords = profile.join("Login Data").exists();
            if !has_bookmarks && !has_history && !has_passwords {
                continue;
            }
            let bookmark_count = if has_bookmarks {
                chromium_bookmarks(&profile.join("Bookmarks"))
                    .map(|v| v.len())
                    .unwrap_or(0)
            } else {
                0
            };
            let history_count = if has_history {
                chromium_history_count(&profile.join("History")).unwrap_or(0)
            } else {
                0
            };
            let (password_count, locked_passwords) = if has_passwords {
                chromium_password_stats(&profile.join("Login Data")).unwrap_or((0, 0))
            } else {
                (0, 0)
            };
            let (search_engine, search_label) = chromium_search_engine(&profile);
            let profile_id = profile_dir_id(&profile);
            out.push(Browser {
                id: format!("{id}:{profile_id}"),
                name: name.to_string(),
                profile,
                profile_name,
                kind: Kind::Chromium,
                has_bookmarks,
                has_history,
                has_passwords,
                bookmark_count,
                history_count,
                password_count,
                locked_passwords,
                search_engine,
                search_label,
                password_note: None,
            });
        }
    }

    let firefox_roots = [
        (
            "firefox",
            "Firefox",
            roaming
                .as_ref()
                .map(|p| p.join(r"Mozilla\Firefox\Profiles")),
        ),
        (
            "waterfox",
            "Waterfox",
            roaming.as_ref().map(|p| p.join(r"Waterfox\Profiles")),
        ),
        (
            "librewolf",
            "LibreWolf",
            roaming.as_ref().map(|p| p.join(r"librewolf\Profiles")),
        ),
    ];
    for (id, name, root) in firefox_roots {
        let Some(root) = root else { continue };
        for (profile_name, profile) in firefox_profiles(&root) {
            let has_bookmarks = profile.join("places.sqlite").exists();
            let has_history = has_bookmarks;
            let has_passwords = profile.join("logins.json").exists();
            if !has_bookmarks && !has_history && !has_passwords {
                continue;
            }
            let bookmark_count = if has_bookmarks {
                firefox_bookmarks(&profile.join("places.sqlite"))
                    .map(|v| v.len())
                    .unwrap_or(0)
            } else {
                0
            };
            let history_count = if has_history {
                firefox_history_count(&profile.join("places.sqlite")).unwrap_or(0)
            } else {
                0
            };
            let password_count = if has_passwords {
                firefox_logins_count(&profile.join("logins.json")).unwrap_or(0)
            } else {
                0
            };
            let (search_engine, search_label) = firefox_search_engine(&profile);
            let profile_id = profile_dir_id(&profile);
            out.push(Browser {
                id: format!("{id}:{profile_id}"),
                name: name.to_string(),
                profile,
                profile_name,
                kind: Kind::Firefox,
                has_bookmarks,
                has_history,
                has_passwords,
                bookmark_count,
                history_count,
                password_count,
                locked_passwords: 0,
                search_engine,
                search_label,
                password_note: if password_count > 0 {
                    Some(
                        "Firefox хранит пароли в NSS/key4.db; прямой импорт не поддерживается. Экспортируйте CSV в about:logins."
                            .to_string(),
                    )
                } else {
                    None
                },
            });
        }
    }

    out
}

fn profile_dir_id(profile: &Path) -> String {
    let raw = profile
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("root")
        .to_lowercase();
    let mut id: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    while id.contains("--") {
        id = id.replace("--", "-");
    }
    let id = id.trim_matches('-');
    if id.is_empty() {
        "root".to_string()
    } else {
        id.chars().take(48).collect()
    }
}

fn has_chromium_data(dir: &Path) -> bool {
    dir.join("Bookmarks").exists()
        || dir.join("History").exists()
        || dir.join("Login Data").exists()
        || dir.join("Preferences").exists()
}

fn chromium_profiles(root: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let add = |out: &mut Vec<(String, PathBuf)>,
                   seen: &mut HashSet<String>,
                   name: String,
                   dir: PathBuf| {
        let key = dir.to_string_lossy().to_lowercase();
        if !seen.insert(key) {
            return;
        }
        out.push((name, dir));
    };

    if has_chromium_data(root) {
        add(&mut out, &mut seen, "Основной".to_string(), root.to_path_buf());
    }

    if let Ok(raw) = std::fs::read_to_string(root.join("Local State")) {
        if let Ok(value) = serde_json::from_str::<Value>(&raw) {
            if let Some(cache) = value
                .pointer("/profile/info_cache")
                .and_then(|c| c.as_object())
            {
                for (dir, info) in cache {
                    let profile = root.join(dir);
                    if !has_chromium_data(&profile) {
                        continue;
                    }
                    let name = info
                        .get("name")
                        .and_then(|n| n.as_str())
                        .filter(|n| !n.trim().is_empty())
                        .unwrap_or(dir)
                        .to_string();
                    add(&mut out, &mut seen, name, profile);
                }
            }
        }
    }

    if let Ok(rd) = std::fs::read_dir(root) {
        for entry in rd.flatten() {
            let path = entry.path();
            if !path.is_dir() || !has_chromium_data(&path) {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Профиль")
                .to_string();
            add(&mut out, &mut seen, name, path);
        }
    }

    out.sort_by_key(|(_, p)| {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let rank = if name == "Default" {
            0
        } else if name.starts_with("Profile") {
            1
        } else {
            2
        };
        (rank, name.to_lowercase())
    });
    out
}

fn firefox_profiles(root: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf, bool)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let base = root.parent().unwrap_or(root);
    let ini = base.join("profiles.ini");

    if let Ok(text) = std::fs::read_to_string(&ini) {
        parse_profiles_ini(&text, base, &mut out);
    }

    if let Ok(rd) = std::fs::read_dir(root) {
        for entry in rd.flatten() {
            let path = entry.path();
            if !path.is_dir()
                || !(path.join("places.sqlite").exists() || path.join("logins.json").exists())
            {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Профиль")
                .to_string();
            out.push((name, path, false));
        }
    }

    out.sort_by_key(|(name, p, default)| {
        (
            !*default,
            if name.contains("default-release") {
                0
            } else if name.contains("default") {
                1
            } else {
                2
            },
            p.to_string_lossy().to_lowercase(),
        )
    });

    let mut result = Vec::new();
    for (name, path, _) in out {
        let key = path.to_string_lossy().to_lowercase();
        if seen.insert(key) {
            result.push((name, path));
        }
    }
    result
}

fn parse_profiles_ini(
    text: &str,
    base: &Path,
    out: &mut Vec<(String, PathBuf, bool)>,
) {
    let mut section = String::new();
    let mut name = String::new();
    let mut path = String::new();
    let mut relative = true;
    let mut is_default = false;

    let flush = |section: &str,
                     name: &mut String,
                     path: &mut String,
                     relative: &mut bool,
                     is_default: &mut bool,
                     out: &mut Vec<(String, PathBuf, bool)>| {
        if section.starts_with("Profile") && !path.trim().is_empty() {
            let p = PathBuf::from(path.trim());
            let full = if *relative { base.join(p) } else { p };
            let label = if name.trim().is_empty() {
                full.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Профиль")
                    .to_string()
            } else {
                name.trim().to_string()
            };
            out.push((label, full, *is_default));
        }
        name.clear();
        path.clear();
        *relative = true;
        *is_default = false;
    };

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            flush(
                &section,
                &mut name,
                &mut path,
                &mut relative,
                &mut is_default,
                out,
            );
            section = line[1..line.len() - 1].to_string();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "Name" => name = value.trim().to_string(),
            "Path" => path = value.trim().to_string(),
            "IsRelative" => relative = value.trim() != "0",
            "Default" => is_default = value.trim() == "1",
            _ => {}
        }
    }
    flush(
        &section,
        &mut name,
        &mut path,
        &mut relative,
        &mut is_default,
        out,
    );
}

/// Читает выбранные категории из профиля.
pub fn read(browser: &Browser, parts: Parts) -> Result<ImportData, String> {
    let mut data = ImportData::default();
    let mut tried = false;

    if parts.bookmarks && browser.has_bookmarks {
        tried = true;
        let result = match browser.kind {
            Kind::Chromium => chromium_bookmarks(&browser.profile.join("Bookmarks")),
            Kind::Firefox => firefox_bookmarks(&browser.profile.join("places.sqlite")),
        };
        match result {
            Ok(mut items) => {
                items = dedupe_bookmarks(items);
                data.bookmarks = items;
            }
            Err(e) => data.warnings.push(format!("закладки: {e}")),
        }
    }

    if parts.history && browser.has_history {
        tried = true;
        let result = match browser.kind {
            Kind::Chromium => chromium_history(&browser.profile.join("History")),
            Kind::Firefox => firefox_history(&browser.profile.join("places.sqlite")),
        };
        match result {
            Ok(items) => data.history = items,
            Err(e) => data.warnings.push(format!("история: {e}")),
        }
    }

    if parts.passwords && browser.has_passwords {
        tried = true;
        match browser.kind {
            Kind::Chromium => match chromium_passwords(&browser.profile) {
                Ok((rows, locked, mut warnings)) => {
                    data.passwords = rows;
                    data.locked_passwords = locked;
                    data.warnings.append(&mut warnings);
                }
                Err(e) => data.warnings.push(format!("пароли: {e}")),
            },
            Kind::Firefox => {
                if let Some(note) = &browser.password_note {
                    data.warnings.push(note.clone());
                } else {
                    data.warnings.push(
                        "Firefox: прямой импорт паролей недоступен, используйте CSV."
                            .to_string(),
                    );
                }
            }
        }
    }

    if parts.search {
        data.search_engine = browser.search_engine.clone();
        data.search_label = browser.search_label.clone();
    }

    if !tried {
        return Err("в профиле нет выбранных данных".to_string());
    }
    Ok(data)
}

fn chromium_bookmarks(file: &Path) -> Result<Vec<Bookmark>, String> {
    let raw = std::fs::read_to_string(file)
        .map_err(|e| format!("не читается файл закладок: {e}"))?;
    let value: Value =
        serde_json::from_str(&raw).map_err(|_| "файл закладок повреждён".to_string())?;
    let mut out = Vec::new();
    let Some(roots) = value.get("roots").and_then(|r| r.as_object()) else {
        return Ok(out);
    };
    for (key, node) in roots {
        let label = match key.as_str() {
            "bookmark_bar" => "Панель закладок",
            "other" => "Другие закладки",
            "synced" => "Мобильные закладки",
            _ => "",
        };
        if let Some(children) = node.get("children").and_then(|c| c.as_array()) {
            for child in children {
                walk_bookmarks(child, label, &mut out);
            }
        } else {
            walk_bookmarks(node, label, &mut out);
        }
    }
    Ok(out)
}

fn walk_bookmarks(node: &Value, folder: &str, out: &mut Vec<Bookmark>) {
    let name = node
        .get("name")
        .and_then(|n| n.as_str())
        .unwrap_or("")
        .trim();
    match node.get("type").and_then(|t| t.as_str()) {
        Some("url") => {
            let url = node.get("url").and_then(|u| u.as_str()).unwrap_or("");
            if !is_web_url(url) {
                return;
            }
            out.push(Bookmark {
                url: limit(url, 2000),
                title: clean_title(name, url),
                folder: limit(folder, 300),
            });
        }
        _ => {
            let next = if name.is_empty() {
                folder.to_string()
            } else if folder.is_empty() || folder == name {
                name.to_string()
            } else {
                format!("{folder} / {name}")
            };
            if let Some(children) = node.get("children").and_then(|c| c.as_array()) {
                for child in children {
                    walk_bookmarks(child, &next, out);
                }
            }
        }
    }
}

fn chromium_history(file: &Path) -> Result<Vec<HistoryEntry>, String> {
    let db = TempDb::copy(file)?;
    let conn = Connection::open_with_flags(
        &db.0,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("не открывается история: {e}"))?;
    let mut stmt = conn
        .prepare(
            "SELECT url, COALESCE(title, ''), last_visit_time
             FROM urls
             WHERE last_visit_time > 0
               AND (url LIKE 'http://%' OR url LIKE 'https://%')
             ORDER BY last_visit_time DESC
             LIMIT 2000",
        )
        .map_err(|e| format!("не читается история: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            let url: String = row.get(0)?;
            let title: String = row.get(1)?;
            let ts: i64 = row.get(2)?;
            Ok((url, title, ts))
        })
        .map_err(|e| format!("не читается история: {e}"))?;

    let now = crate::storage::now();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for row in rows.flatten() {
        let (url, title, ts) = row;
        if !is_web_url(&url) || !seen.insert(url.to_lowercase()) {
            continue;
        }
        let unix = chrome_time(ts);
        out.push(HistoryEntry {
            url: limit(&url, 2000),
            title: clean_title(&title, &url),
            ts: if unix == 0 { now } else { unix.min(now) },
        });
    }
    out.sort_by_key(|h| h.ts);
    Ok(out)
}

fn chromium_history_count(file: &Path) -> Result<usize, String> {
    let db = TempDb::copy(file)?;
    let conn = Connection::open_with_flags(
        &db.0,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("не открывается история: {e}"))?;
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM urls
             WHERE last_visit_time > 0
               AND (url LIKE 'http://%' OR url LIKE 'https://%')",
            [],
            |r| r.get(0),
        )
        .map_err(|e| format!("не читается история: {e}"))?;
    Ok(count.max(0) as usize)
}

fn firefox_bookmarks(file: &Path) -> Result<Vec<Bookmark>, String> {
    let db = TempDb::copy(file)?;
    let conn = Connection::open_with_flags(
        &db.0,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("не открывается база Firefox: {e}"))?;
    let mut stmt = conn
        .prepare(
            "SELECT b.id, b.parent, b.type, COALESCE(b.title, ''), p.url
             FROM moz_bookmarks b
             LEFT JOIN moz_places p ON p.id = b.fk",
        )
        .map_err(|e| format!("не читаются закладки Firefox: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            let id: i64 = row.get(0)?;
            let parent: i64 = row.get(1)?;
            let typ: i64 = row.get(2)?;
            let title: String = row.get(3)?;
            let url: Option<String> = row.get(4)?;
            Ok((id, parent, typ, title, url))
        })
        .map_err(|e| format!("не читаются закладки Firefox: {e}"))?;

    let mut folders: HashMap<i64, (i64, String)> = HashMap::new();
    let mut urls: Vec<(i64, String, String)> = Vec::new();
    for row in rows.flatten() {
        let (id, parent, typ, title, url) = row;
        if typ == 2 {
            folders.insert(id, (parent, title));
        } else if typ == 1 {
            if let Some(url) = url {
                if is_web_url(&url) {
                    urls.push((parent, url, title));
                }
            }
        }
    }

    let mut out = Vec::new();
    for (parent, url, title) in urls {
        let folder = firefox_folder_path(&folders, parent);
        out.push(Bookmark {
            url: limit(&url, 2000),
            title: clean_title(&title, &url),
            folder: limit(&folder, 300),
        });
    }
    Ok(out)
}

fn firefox_folder_path(folders: &HashMap<i64, (i64, String)>, mut parent: i64) -> String {
    let mut parts = Vec::new();
    let mut guard = 0;
    while parent != 0 && guard < 32 {
        let Some((next, title)) = folders.get(&parent) else {
            break;
        };
        let t = title.trim();
        if !t.is_empty()
            && !matches!(
                t.to_lowercase().as_str(),
                "root" | "menu" | "toolbar" | "unfiled" | "mobile" | "bookmarks menu"
            )
        {
            parts.push(t.to_string());
        }
        parent = *next;
        guard += 1;
    }
    parts.reverse();
    parts.join(" / ")
}

fn firefox_history(file: &Path) -> Result<Vec<HistoryEntry>, String> {
    let db = TempDb::copy(file)?;
    let conn = Connection::open_with_flags(
        &db.0,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("не открывается база Firefox: {e}"))?;
    let mut stmt = conn
        .prepare(
            "SELECT url, COALESCE(title, ''), last_visit_date
             FROM moz_places
             WHERE last_visit_date IS NOT NULL
               AND (url LIKE 'http://%' OR url LIKE 'https://%')
             ORDER BY last_visit_date DESC
             LIMIT 2000",
        )
        .map_err(|e| format!("не читается история Firefox: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            let url: String = row.get(0)?;
            let title: String = row.get(1)?;
            let ts: i64 = row.get(2)?;
            Ok((url, title, ts))
        })
        .map_err(|e| format!("не читается история Firefox: {e}"))?;
    let now = crate::storage::now();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for row in rows.flatten() {
        let (url, title, ts) = row;
        if !is_web_url(&url) || !seen.insert(url.to_lowercase()) {
            continue;
        }
        let unix = if ts > 0 { (ts / 1_000_000) as u64 } else { 0 };
        out.push(HistoryEntry {
            url: limit(&url, 2000),
            title: clean_title(&title, &url),
            ts: if unix == 0 { now } else { unix.min(now) },
        });
    }
    out.sort_by_key(|h| h.ts);
    Ok(out)
}

fn firefox_history_count(file: &Path) -> Result<usize, String> {
    let db = TempDb::copy(file)?;
    let conn = Connection::open_with_flags(
        &db.0,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("не открывается база Firefox: {e}"))?;
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM moz_places
             WHERE last_visit_date IS NOT NULL
               AND (url LIKE 'http://%' OR url LIKE 'https://%')",
            [],
            |r| r.get(0),
        )
        .map_err(|e| format!("не читается история Firefox: {e}"))?;
    Ok(count.max(0) as usize)
}

fn firefox_logins_count(file: &Path) -> Result<usize, String> {
    let raw = std::fs::read_to_string(file)
        .map_err(|e| format!("не читается logins.json: {e}"))?;
    let value: Value =
        serde_json::from_str(&raw).map_err(|_| "logins.json повреждён".to_string())?;
    Ok(value
        .get("logins")
        .and_then(|l| l.as_array())
        .map(|a| a.len())
        .unwrap_or(0))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BlobKind {
    V10,
    V11,
    V20,
    Unknown,
}

fn blob_kind(blob: &[u8]) -> BlobKind {
    if blob.starts_with(b"v20") {
        BlobKind::V20
    } else if blob.starts_with(b"v11") {
        BlobKind::V11
    } else if blob.starts_with(b"v10") {
        BlobKind::V10
    } else {
        BlobKind::Unknown
    }
}

fn chromium_password_stats(file: &Path) -> Result<(usize, usize), String> {
    let db = TempDb::copy(file)?;
    let conn = Connection::open_with_flags(
        &db.0,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("не открывается Login Data: {e}"))?;
    let mut stmt = conn
        .prepare("SELECT password_value FROM logins")
        .map_err(|e| format!("не читается Login Data: {e}"))?;
    let rows = stmt
        .query_map([], |row| row.get::<_, Vec<u8>>(0))
        .map_err(|e| format!("не читается Login Data: {e}"))?;
    let mut count = 0;
    let mut locked = 0;
    for blob in rows.flatten() {
        if blob.is_empty() {
            continue;
        }
        if blob_kind(&blob) == BlobKind::V20 {
            locked += 1;
        } else {
            count += 1;
        }
    }
    Ok((count, locked))
}

fn chromium_passwords(
    profile: &Path,
) -> Result<(Vec<PasswordRow>, usize, Vec<String>), String> {
    let key = chromium_key(profile).ok();
    let db = TempDb::copy(&profile.join("Login Data"))?;
    let conn = Connection::open_with_flags(
        &db.0,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("не открывается Login Data: {e}"))?;
    let mut stmt = conn
        .prepare(
            "SELECT origin_url, username_value, password_value
             FROM logins
             WHERE length(password_value) > 0",
        )
        .map_err(|e| format!("не читается Login Data: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            let origin: String = row.get(0)?;
            let username: String = row.get(1)?;
            let blob: Vec<u8> = row.get(2)?;
            Ok((origin, username, blob))
        })
        .map_err(|e| format!("не читается Login Data: {e}"))?;

    let mut out = Vec::new();
    let mut locked = 0usize;
    let mut failed = 0usize;
    for row in rows.flatten() {
        let (origin, username, mut blob) = row;
        if origin.trim().is_empty() || blob.is_empty() {
            blob.zeroize();
            continue;
        }
        match blob_kind(&blob) {
            BlobKind::V20 => {
                locked += 1;
                blob.zeroize();
                continue;
            }
            BlobKind::V10 | BlobKind::V11 => {
                let plain = key
                    .as_deref()
                    .and_then(|k| decrypt_chromium(&blob, k))
                    .or_else(|| {
                        // Старый Chrome клал DPAPI прямо после префикса v10.
                        if blob.len() > 3 {
                            vault::dpapi_unprotect_raw(&blob[3..])
                                .ok()
                                .and_then(|v| String::from_utf8(v).ok())
                        } else {
                            None
                        }
                    });
                match plain {
                    Some(mut password) if !password.is_empty() => {
                        out.push(PasswordRow {
                            origin: origin.trim().to_string(),
                            title: origin.trim().to_string(),
                            username: username.trim().to_string(),
                            password: std::mem::take(&mut password),
                        });
                        password.zeroize();
                    }
                    _ => failed += 1,
                }
            }
            BlobKind::Unknown => {
                // Совсем старый формат: DPAPI без префикса.
                if let Ok(v) = vault::dpapi_unprotect_raw(&blob) {
                    if let Ok(mut password) = String::from_utf8(v) {
                        if !password.is_empty() {
                            out.push(PasswordRow {
                                origin: origin.trim().to_string(),
                                title: origin.trim().to_string(),
                                username: username.trim().to_string(),
                                password: std::mem::take(&mut password),
                            });
                            password.zeroize();
                        }
                    }
                } else {
                    failed += 1;
                }
            }
        }
        blob.zeroize();
    }

    let mut warnings = Vec::new();
    if failed > 0 {
        warnings.push(format!(
            "часть паролей не расшифровалась ({failed}); возможно, другой ключ или формат"
        ));
    }
    if locked > 0 {
        warnings.push(format!(
            "{locked} паролей защищены App-Bound Encryption (v20) и пропущены; экспортируйте CSV в браузере"
        ));
    }
    Ok((out, locked, warnings))
}

fn chromium_key(profile: &Path) -> Result<Vec<u8>, String> {
    let mut candidates = vec![profile.join("Local State")];
    if let Some(parent) = profile.parent() {
        candidates.push(parent.join("Local State"));
    }
    for path in candidates {
        if !path.exists() {
            continue;
        }
        let raw = std::fs::read_to_string(&path)
            .map_err(|e| format!("не читается Local State: {e}"))?;
        let value: Value = serde_json::from_str(&raw)
            .map_err(|_| "Local State повреждён".to_string())?;
        let encoded = value
            .pointer("/os_crypt/encrypted_key")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "в Local State нет os_crypt.encrypted_key".to_string())?;
        let mut data = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|_| "ключ Local State повреждён".to_string())?;
        if !data.starts_with(b"DPAPI") {
            data.zeroize();
            return Err("ключ Local State не в формате DPAPI".to_string());
        }
        let mut key = vault::dpapi_unprotect_raw(&data[5..])
            .map_err(|_| "Windows не расшифровал ключ браузера".to_string())?;
        data.zeroize();
        if key.len() != 32 {
            key.zeroize();
            return Err("неожиданная длина ключа браузера".to_string());
        }
        return Ok(key);
    }
    Err("не найден Local State с ключом браузера".to_string())
}

fn decrypt_chromium(blob: &[u8], key: &[u8]) -> Option<String> {
    if blob.len() < 3 + 12 + 16 {
        return None;
    }
    let cipher = Aes256Gcm::new_from_slice(key).ok()?;
    let nonce = Nonce::from_slice(&blob[3..15]);
    let plain = cipher.decrypt(nonce, &blob[15..]).ok()?;
    String::from_utf8(plain).ok()
}

fn chromium_search_engine(profile: &Path) -> (Option<String>, String) {
    let Ok(raw) = std::fs::read_to_string(profile.join("Preferences")) else {
        return (None, String::new());
    };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return (None, String::new());
    };
    let mut label = String::new();
    if let Some(data) = value
        .pointer("/default_search_provider_data/template_url_data")
        .and_then(|v| v.as_object())
    {
        label = data
            .get("short_name")
            .and_then(|v| v.as_str())
            .or_else(|| data.get("keyword").and_then(|v| v.as_str()))
            .unwrap_or("")
            .to_string();
    }
    if label.is_empty() {
        if let Some(s) = value.get("default_search_provider").and_then(|v| v.as_str()) {
            label = s.to_string();
        } else if let Some(obj) = value
            .get("default_search_provider")
            .and_then(|v| v.as_object())
        {
            label = obj
                .get("name")
                .or_else(|| obj.get("keyword"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
        }
    }
    (map_engine(&label), label)
}

fn firefox_search_engine(profile: &Path) -> (Option<String>, String) {
    let Ok(raw) = std::fs::read_to_string(profile.join("prefs.js")) else {
        return (None, String::new());
    };
    for line in raw.lines() {
        if !line.contains("browser.search.defaultenginename") {
            continue;
        }
        if let Some(start) = line.find('"') {
            if let Some(end) = line[start + 1..].find('"') {
                let label = &line[start + 1..start + 1 + end];
                if !label.is_empty() && label != "chrome://" {
                    return (map_engine(label), label.to_string());
                }
            }
        }
    }
    (None, String::new())
}

fn map_engine(label: &str) -> Option<String> {
    let l = label.to_lowercase();
    if l.contains("duckduckgo") || l == "ddg" {
        Some("ddg".to_string())
    } else if l.contains("google") {
        Some("google".to_string())
    } else {
        None
    }
}

fn dedupe_bookmarks(items: Vec<Bookmark>) -> Vec<Bookmark> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|b| seen.insert(b.url.to_lowercase()))
        .collect()
}

fn is_web_url(url: &str) -> bool {
    let u = url.trim();
    u.starts_with("http://") || u.starts_with("https://")
}

fn clean_title(title: &str, url: &str) -> String {
    let t = title.trim();
    if t.is_empty() {
        limit(url, 300)
    } else {
        limit(t, 300)
    }
}

fn limit(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// Chrome хранит время в микросекундах с 1601-01-01.
fn chrome_time(us: i64) -> u64 {
    const EPOCH_DIFF: i64 = 11_644_473_600_000_000;
    let unix = us.saturating_sub(EPOCH_DIFF);
    if unix > 0 {
        (unix / 1_000_000) as u64
    } else {
        0
    }
}

struct TempDb(PathBuf);

impl TempDb {
    fn copy(src: &Path) -> Result<Self, String> {
        let n = TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let name = format!("orvyn-import-{}-{}.sqlite", std::process::id(), n);
        let dst = crate::storage::import_temp_dir().join(name);
        std::fs::copy(src, &dst)
            .map_err(|e| format!("не удалось скопировать базу {}: {e}", src.display()))?;
        // WAL-файлы нужны, если браузер не успел слить изменения в основной файл.
        for suffix in ["-wal", "-shm"] {
            let from = PathBuf::from(format!("{}{suffix}", src.display()));
            if from.exists() {
                let to = PathBuf::from(format!("{}{suffix}", dst.display()));
                let _ = std::fs::copy(from, to);
            }
        }
        Ok(Self(dst))
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let p = PathBuf::from(format!("{}{suffix}", self.0.display()));
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Разбирает CSV с паролями из Chrome, Edge, Firefox и других браузеров.
/// Нужны колонки url/origin, username и password.
pub fn parse_passwords_csv(text: &str) -> Result<Vec<PasswordRow>, String> {
    let text = text.trim_start_matches('\u{feff}');
    let rows = parse_csv(text);
    if rows.len() < 2 {
        return Err("CSV пустой или без строк с паролями".to_string());
    }
    let header: Vec<String> = rows[0]
        .iter()
        .map(|h| h.trim().trim_start_matches('\u{feff}').to_lowercase())
        .collect();
    let find = |names: &[&str]| header.iter().position(|h| names.iter().any(|n| h == n));
    let url_i = find(&["url", "origin", "login_uri", "website"])
        .ok_or_else(|| "в CSV нет колонки url".to_string())?;
    let user_i = find(&["username", "login_username", "user", "login"])
        .ok_or_else(|| "в CSV нет колонки username".to_string())?;
    let pass_i = find(&["password", "login_password", "pass"])
        .ok_or_else(|| "в CSV нет колонки password".to_string())?;
    let name_i = find(&["name", "title"]);

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for row in rows.iter().skip(1) {
        let get = |i: usize| row.get(i).map(|s| s.as_str()).unwrap_or("");
        let origin = get(url_i).trim();
        let username = get(user_i).trim();
        let mut password = get(pass_i).to_string();
        if origin.is_empty() || password.is_empty() {
            password.zeroize();
            continue;
        }
        let key = format!("{}\u{1f}{}", origin.to_lowercase(), username.to_lowercase());
        if !seen.insert(key) {
            password.zeroize();
            continue;
        }
        let title = name_i.map(get).unwrap_or("").trim();
        out.push(PasswordRow {
            origin: origin.to_string(),
            title: if title.is_empty() {
                origin.to_string()
            } else {
                title.to_string()
            },
            username: username.to_string(),
            password: std::mem::take(&mut password),
        });
        password.zeroize();
    }
    if out.is_empty() {
        return Err("в CSV не найдено ни одного пароля".to_string());
    }
    Ok(out)
}

fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();

    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
        } else {
            match c {
                '"' => quoted = true,
                ',' => row.push(std::mem::take(&mut field)),
                '\n' => {
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                _ => field.push(c),
            }
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows.retain(|r| !r.iter().all(|f| f.trim().is_empty()));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chromium_bookmarks_are_read_recursively_with_folders() {
        let path = std::env::temp_dir().join(format!(
            "orvyn-import-bookmarks-{}.json",
            std::process::id()
        ));
        let json = r#"{
          "roots": {
            "bookmark_bar": {
              "type": "folder",
              "children": [
                {"type": "url", "name": "Example", "url": "https://example.com/"},
                {"type": "folder", "name": "Work", "children": [
                  {"type": "url", "name": "Second", "url": "https://second.example/"}
                ]}
              ]
            },
            "other": {"type": "folder", "children": []}
          }
        }"#;
        std::fs::write(&path, json).unwrap();
        let items = chromium_bookmarks(&path).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].url, "https://example.com/");
        assert_eq!(items[0].folder, "Панель закладок");
        assert_eq!(items[1].title, "Second");
        assert_eq!(items[1].folder, "Панель закладок / Work");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn passwords_csv_supports_chrome_and_firefox() {
        let chrome = "name,url,username,password,note\n\
Example,https://example.com,user@example.com,s3cret,\n";
        let rows = parse_passwords_csv(chrome).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].origin, "https://example.com");
        assert_eq!(rows[0].password, "s3cret");

        let firefox = "url,username,password,httpRealm,formActionOrigin,guid,timeCreated,timeLastUsed,timePasswordChanged\n\
\"https://site.example/login\",\"me\",\"p,w\",\"\",\"\",\"guid\",1,2,3\n";
        let rows = parse_passwords_csv(firefox).unwrap();
        assert_eq!(rows[0].password, "p,w");
    }

    #[test]
    fn csv_bom_crlf_quotes_and_duplicates() {
        let text = "\u{feff}url,username,password\r\n\
\"https://a.example\",\"me\",\"p,1\"\r\n\
\"https://a.example\",\"me\",\"p,2\"\r\n\
\"https://b.example\",\"\",\"\"\r\n";
        let rows = parse_passwords_csv(text).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].password, "p,1");
    }

    #[test]
    fn csv_quotes_and_newlines() {
        let rows = parse_csv("a,b,c\n\"x,y\",\"he said \"\"hi\"\"\",\"line1\nline2\"\n");
        assert_eq!(rows[1][0], "x,y");
        assert_eq!(rows[1][1], "he said \"hi\"");
        assert_eq!(rows[1][2], "line1\nline2");
    }

    #[test]
    fn chrome_time_is_converted() {
        assert_eq!(chrome_time(11_644_473_600_000_000), 0);
        assert_eq!(chrome_time(11_644_473_600_000_000 + 5_000_000), 5);
    }

    #[test]
    fn history_is_read_from_chromium_db() {
        let path = std::env::temp_dir().join(format!(
            "orvyn-import-history-{}.sqlite",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE urls (url TEXT, title TEXT, last_visit_time INTEGER);
                 INSERT INTO urls VALUES ('https://example.com/', 'Example', 11644473600000000 + 1000000);",
            )
            .unwrap();
        }
        let items = chromium_history(&path).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Example");
        assert!(items[0].ts > 0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn firefox_history_is_read_from_db() {
        let path = std::env::temp_dir().join(format!(
            "orvyn-import-ff-{}.sqlite",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE moz_places (url TEXT, title TEXT, last_visit_date INTEGER);
                 INSERT INTO moz_places VALUES ('https://example.org/', 'Example', 1600000000000000);",
            )
            .unwrap();
        }
        let items = firefox_history(&path).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].ts, 1_600_000_000);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn v20_is_detected_and_never_decrypted() {
        assert_eq!(blob_kind(b"v20\x00\x01"), BlobKind::V20);
        assert_eq!(blob_kind(b"v10\x00\x01"), BlobKind::V10);
        assert_eq!(blob_kind(b"v11\x00\x01"), BlobKind::V11);
        assert_eq!(blob_kind(b"\x01\x02"), BlobKind::Unknown);
    }

    #[test]
    fn engine_labels_are_mapped_only_to_supported_engines() {
        assert_eq!(map_engine("Google"), Some("google".to_string()));
        assert_eq!(map_engine("DuckDuckGo"), Some("ddg".to_string()));
        assert_eq!(map_engine("Yandex"), None);
    }

    #[test]
    fn profiles_ini_parses_relative_and_default() {
        let base = std::env::temp_dir().join(format!(
            "orvyn-import-ini-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(base.join("Profiles/x.default-release"));
        let text = "[Profile0]\nName=default-release\nIsRelative=1\nPath=Profiles/x.default-release\nDefault=1\n";
        let mut out = Vec::new();
        parse_profiles_ini(text, &base, &mut out);
        assert_eq!(out.len(), 1);
        assert!(out[0].2);
        assert_eq!(out[0].0, "default-release");
        assert!(out[0].1.ends_with("Profiles/x.default-release"));
        let _ = std::fs::remove_dir_all(&base);
    }
}
