//! Движок пользовательских скриптов (совместимость с Tampermonkey/Violentmonkey).
//!
//! Метаданные читаются из блока `==UserScript==` в `.js`-файлах папки профиля.
//! Значения GM_* хранятся в `userscripts.db` рядом со скриптами. Внедряемый
//! бандл собирается здесь, а исполнение и GM-мост живут в
//! `assets/userscripts-runtime.js`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};

use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::storage;

pub const MAX_VALUE_BYTES: usize = 10 * 1024 * 1024;
const MAX_ERROR_LEN: usize = 500;
const CACHE_VERSION: i64 = 1;

#[derive(Clone, Debug, Default)]
pub struct Require {
    pub url: String,
    pub hash: String,
}

#[derive(Clone, Debug, Default)]
pub struct Resource {
    pub name: String,
    pub url: String,
    pub hash: String,
}

#[derive(Clone, Debug, Default)]
pub struct Meta {
    pub id: String,
    pub file: String,
    pub name: String,
    pub names: BTreeMap<String, String>,
    pub namespace: String,
    pub version: String,
    pub description: String,
    pub descriptions: BTreeMap<String, String>,
    pub author: String,
    pub matches: Vec<String>,
    pub includes: Vec<String>,
    pub excludes: Vec<String>,
    pub exclude_matches: Vec<String>,
    pub run_at: String,
    pub grants: Vec<String>,
    pub connects: Vec<String>,
    pub requires: Vec<Require>,
    pub resources: Vec<Resource>,
    pub icon: String,
    pub noframes: bool,
    pub update_url: String,
    pub download_url: String,
    pub homepage_url: String,
    pub support_url: String,
    pub license: String,
    pub header: String,
    pub legacy: bool,
    pub warnings: Vec<String>,
    pub source: String,
    pub enabled: bool,
    pub installed: u64,
    pub updated: u64,
}

#[derive(Clone, Debug)]
pub struct Script {
    pub meta: Meta,
    pub code: String,
}

impl Script {
    pub fn grants(&self, name: &str) -> bool {
        self.meta
            .grants
            .iter()
            .any(|g| g.eq_ignore_ascii_case(name) || g == "*")
    }
}

#[derive(Default)]
pub struct Registry {
    pub scripts: Vec<Script>,
}

impl Registry {
    pub fn find(&self, id: &str) -> Option<&Script> {
        self.scripts.iter().find(|s| s.meta.id == id)
    }

    pub fn enabled(&self) -> impl Iterator<Item = &Script> {
        self.scripts.iter().filter(|s| s.meta.enabled)
    }
}

static REGISTRY: OnceLock<RwLock<Registry>> = OnceLock::new();

fn registry_cell() -> &'static RwLock<Registry> {
    REGISTRY.get_or_init(|| {
        RwLock::new(if cfg!(test) {
            Registry::default()
        } else {
            load()
        })
    })
}

/// Перечитывает папку скриптов и флаги из БД. Вызывается при старте и после
/// установки/удаления/изменения настроек.
pub fn refresh() {
    let fresh = load();
    if let Ok(mut w) = registry_cell().write() {
        *w = fresh;
    }
}

pub fn with_registry<T>(f: impl FnOnce(&Registry) -> T) -> T {
    let r = registry_cell().read().unwrap_or_else(|e| e.into_inner());
    f(&r)
}

pub fn script_meta(id: &str) -> Option<Meta> {
    with_registry(|r| r.find(id).map(|s| s.meta.clone()))
}

pub fn script_matches(id: &str, url: &str) -> bool {
    with_registry(|r| r.find(id).map(|s| matches_url(&s.meta, url)).unwrap_or(false))
}

/// Скрипты, которые сработают на этом адресе. Для панели «Скрипты для этого сайта».
pub fn site_scripts(url: &str) -> Vec<Value> {
    if !(url.starts_with("http://") || url.starts_with("https://") || url.starts_with("file://")) {
        return Vec::new();
    }
    let mut items = with_registry(|r| {
        r.scripts
            .iter()
            .filter(|s| matches_url(&s.meta, url))
            .map(|s| {
                let m = &s.meta;
                json!({
                    "id": m.id,
                    "name": m.name,
                    "version": m.version,
                    "author": m.author,
                    "description": m.description,
                    "enabled": m.enabled,
                    "runAt": m.run_at,
                    "noframes": m.noframes,
                })
            })
            .collect::<Vec<_>>()
    });
    items.sort_by(|a, b| {
        let ea = a["enabled"].as_bool().unwrap_or(false);
        let eb = b["enabled"].as_bool().unwrap_or(false);
        eb.cmp(&ea).then_with(|| {
            a["name"]
                .as_str()
                .unwrap_or("")
                .to_lowercase()
                .cmp(&b["name"].as_str().unwrap_or("").to_lowercase())
        })
    });
    items
}

pub fn enabled_count() -> usize {
    with_registry(|r| r.enabled().count())
}

// ---------------------------------------------------------------------------
// Парсер метаданных
// ---------------------------------------------------------------------------

fn is_locale(s: &str) -> bool {
    let mut it = s.split('-');
    let Some(first) = it.next() else { return false };
    if first.len() != 2 || !first.chars().all(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    it.all(|p| (2..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()))
}

fn meta_value(key: &str) -> (&str, Option<&str>) {
    match key.split_once(':') {
        Some((base, loc)) if is_locale(loc) => (base, Some(loc)),
        _ => (key, None),
    }
}

fn split_list(value: &str) -> Vec<String> {
    value
        .split(|c: char| c == ',' || c.is_whitespace())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

/// Публичный разбор для установки и тестов.
pub fn parse_meta(source: &str, file: &str, enabled: bool) -> Meta {
    let mut meta = Meta {
        file: file.to_string(),
        enabled,
        run_at: "document-idle".to_string(),
        source: "file".to_string(),
        ..Meta::default()
    };
    let text = source.trim_start_matches('\u{feff}');
    let mut in_header = false;
    let mut header = String::new();
    for line in text.lines() {
        let t = line.trim();
        let body = t
            .trim_start_matches("//")
            .trim_start_matches("/*")
            .trim_end_matches("*/")
            .trim();
        if body.contains("==UserScript==") {
            in_header = true;
            continue;
        }
        if body.contains("==/UserScript==") {
            in_header = false;
            break;
        }
        if !in_header {
            continue;
        }
        header.push_str(line);
        header.push('\n');
        let Some(rest) = body.strip_prefix('@') else { continue };
        let (key, value) = match rest.split_once(char::is_whitespace) {
            Some((k, v)) => (k.trim(), v.trim()),
            None => (rest.trim(), ""),
        };
        if key.eq_ignore_ascii_case("noframes") {
            meta.noframes = true;
            continue;
        }
        if value.is_empty() {
            continue;
        }
        let (base, locale) = meta_value(key);
        match base {
            "name" => {
                if let Some(loc) = locale {
                    meta.names.insert(loc.to_string(), value.to_string());
                } else {
                    meta.name = value.to_string();
                }
            }
            "namespace" => meta.namespace = value.to_string(),
            "version" => meta.version = value.to_string(),
            "description" => {
                if let Some(loc) = locale {
                    meta.descriptions.insert(loc.to_string(), value.to_string());
                } else {
                    meta.description = value.to_string();
                }
            }
            "author" => meta.author = value.to_string(),
            "match" => meta.matches.extend(split_list(value)),
            "include" => meta.includes.extend(split_list(value)),
            "exclude" => meta.excludes.extend(split_list(value)),
            "exclude-match" => meta.exclude_matches.extend(split_list(value)),
            "run-at" => meta.run_at = value.to_ascii_lowercase(),
            "grant" => meta.grants.extend(split_list(value)),
            "connect" => meta.connects.extend(split_list(value)),
            "require" => {
                let (url, hash) = split_hash(value);
                meta.requires.push(Require { url, hash });
            }
            "resource" => {
                let mut parts = value.splitn(2, char::is_whitespace);
                let name = parts.next().unwrap_or("").trim();
                let rest = parts.next().unwrap_or("").trim();
                let (url, hash) = split_hash(rest);
                if !name.is_empty() && !url.is_empty() {
                    meta.resources.push(Resource {
                        name: name.to_string(),
                        url,
                        hash,
                    });
                }
            }
            "icon" => meta.icon = value.to_string(),
            "noframes" => meta.noframes = true,
            "updateurl" => meta.update_url = value.to_string(),
            "downloadurl" => meta.download_url = value.to_string(),
            "homepageurl" => meta.homepage_url = value.to_string(),
            "supporturl" => meta.support_url = value.to_string(),
            "license" => meta.license = value.to_string(),
            _ => {}
        }
    }
    meta.header = header;
    if !meta.name.is_empty() {
        meta.name = localize_name(&meta);
        meta.id = script_id(&meta);
        meta.legacy = false;
        if meta.matches.is_empty() && meta.includes.is_empty() {
            meta.warnings
                .push("Нет @match или @include: скрипт не будет запускаться.".to_string());
        }
    } else {
        // Старые файлы без заголовка сохраняют прежнее поведение: запуск на всех
        // сайтах в document-start. Это совместимость, а не рекомендация.
        meta.name = file.trim_end_matches(".js").to_string();
        meta.id = file_id(file);
        meta.legacy = true;
        meta.matches = vec!["*://*/*".to_string()];
        meta.run_at = "document-start".to_string();
    }
    if meta.grants.iter().any(|g| g.eq_ignore_ascii_case("none")) {
        meta.grants.clear();
    }
    if !matches!(
        meta.run_at.as_str(),
        "document-start" | "document-body" | "document-end" | "document-idle"
    ) {
        meta.warnings
            .push(format!("Неизвестный @run-at: {}.", meta.run_at));
        meta.run_at = "document-idle".to_string();
    }
    if meta.matches.iter().any(|m| m == "<all_urls>" || m == "*://*/*") {
        meta.warnings
            .push("Скрипт запускается на всех сайтах.".to_string());
    }
    if meta.connects.iter().any(|c| c == "*") {
        meta.warnings
            .push("@connect * разрешает запросы на любой домен.".to_string());
    }
    for r in &meta.requires {
        if !r.url.starts_with("https://") {
            meta.warnings
                .push("@require должен быть https.".to_string());
        }
        if r.hash.is_empty() {
            meta.warnings
                .push("@require без #sha256: целостность не проверяется.".to_string());
        }
    }
    meta
}

fn split_hash(value: &str) -> (String, String) {
    let mut url = value.trim().to_string();
    let mut hash = String::new();
    if let Some(pos) = url.to_ascii_lowercase().find("#sha256=") {
        hash = url[pos + 8..].trim().to_ascii_lowercase();
        url.truncate(pos);
    }
    (url, hash)
}

fn localize_name(meta: &Meta) -> String {
    // Сервер не знает язык интерфейса; в UI имя выбирается из names, а здесь
    // оставляем базовое @name. Локализованные варианты уходят в JSON.
    meta.name.clone()
}

fn script_id(meta: &Meta) -> String {
    let mut h = Sha256::new();
    h.update(meta.namespace.as_bytes());
    h.update(b"\n");
    h.update(meta.name.as_bytes());
    let full = format!("{:x}", h.finalize());
    full[..16].to_string()
}

fn file_id(file: &str) -> String {
    let mut h = Sha256::new();
    h.update(file.to_ascii_lowercase().as_bytes());
    let full = format!("{:x}", h.finalize());
    format!("legacy-{}", &full[..12])
}

// ---------------------------------------------------------------------------
// Match-шаблоны Chrome и @include
// ---------------------------------------------------------------------------

fn split_url(url: &str) -> Option<(String, String, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let (host, path) = match rest.split_once('/') {
        Some((h, p)) => (h, format!("/{p}")),
        None => (rest, "/".to_string()),
    };
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = host
        .split(':')
        .next()
        .unwrap_or(host)
        .to_ascii_lowercase();
    let path = path
        .split(['?', '#'])
        .next()
        .unwrap_or("/")
        .to_string();
    Some((scheme, host, path))
}

fn glob(text: &str, pattern: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    let p: Vec<char> = pattern.chars().collect();
    let (mut ti, mut pi) = (0usize, 0usize);
    let (mut star, mut mark) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == t[ti]) {
            ti += 1;
            pi += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn host_match(pattern: &str, host: &str) -> bool {
    let p = pattern.to_ascii_lowercase();
    if p == "*" {
        return true;
    }
    if let Some(rest) = p.strip_prefix("*.") {
        return host == rest || host.ends_with(&format!(".{rest}"));
    }
    p == host
}

/// Chrome match pattern: `<scheme>://<host><path>`.
pub fn match_pattern(pattern: &str, url: &str) -> bool {
    let p = pattern.trim();
    if p == "<all_urls>" {
        return url.starts_with("http://") || url.starts_with("https://") || url.starts_with("file://");
    }
    let Some((ps, ph, pp)) = split_url(p) else {
        return false;
    };
    let Some((us, uh, up)) = split_url(url) else {
        return false;
    };
    let scheme_ok = ps == "*" && (us == "http" || us == "https") || ps == us;
    if !scheme_ok {
        return false;
    }
    if us == "file" {
        // file:///path: host пустой, путь сравниваем с шаблоном.
        return glob(&up, if pp.is_empty() { "/" } else { &pp });
    }
    host_match(&ph, &uh) && glob(&up, &pp)
}

/// @include: glob или `/регулярка/` (как в Tampermonkey).
pub fn include_match(pattern: &str, url: &str) -> bool {
    let p = pattern.trim();
    if p.len() >= 2 && p.starts_with('/') && p.ends_with('/') {
        if let Ok(re) = regex::Regex::new(&p[1..p.len() - 1]) {
            return re.is_match(url);
        }
    }
    glob(url, p)
}

pub fn matches_url(meta: &Meta, url: &str) -> bool {
    if meta.legacy {
        return url.starts_with("http://")
            || url.starts_with("https://")
            || url.starts_with("file://");
    }
    if meta.matches.is_empty() && meta.includes.is_empty() {
        return false;
    }
    let ok = meta.matches.iter().any(|m| match_pattern(m, url))
        || meta.includes.iter().any(|m| include_match(m, url));
    if !ok {
        return false;
    }
    if meta.excludes.iter().any(|m| include_match(m, url))
        || meta.exclude_matches.iter().any(|m| match_pattern(m, url))
    {
        return false;
    }
    true
}

/// Домен из @connect: `example.com`, `*.example.com`, `*`, `self`.
pub fn connect_allows(meta: &Meta, host: &str, page_host: &str) -> bool {
    connect_allows_list(&meta.connects, host, page_host)
}

pub fn connect_allows_list(connects: &[String], host: &str, page_host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    for c in connects {
        let c = c.trim().to_ascii_lowercase();
        if c == "*" {
            return true;
        }
        if c == "self" && h == page_host.to_ascii_lowercase() {
            return true;
        }
        if let Some(rest) = c.strip_prefix("*.") {
            if h == rest || h.ends_with(&format!(".{rest}")) {
                return true;
            }
        } else if c == h {
            return true;
        }
    }
    false
}

pub fn host_of(url: &str) -> String {
    split_url(url).map(|(_, h, _)| h).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Папка, БД и реестр
// ---------------------------------------------------------------------------

pub fn scripts_dir() -> PathBuf {
    crate::adblock::userscript_dir()
}

pub fn cache_dir() -> PathBuf {
    scripts_dir().join("cache")
}

fn db_path() -> PathBuf {
    scripts_dir().join("userscripts.db")
}

static DB_WARM: OnceLock<()> = OnceLock::new();

/// Создаёт схему userscripts.db в фоне, пока приложение строит окно и первую
/// вкладку. Это сокращает первый toggle на холодном профиле: схема создаётся
/// вне UI-потока, но всё ещё конкурирует с WebView2 за диск. Ошибки
/// игнорируются — open_db вернёт их при реальной операции.
pub fn warm_db() {
    if db_path().exists() {
        return;
    }
    DB_WARM.get_or_init(|| {
        std::thread::spawn(|| {
            trace("warm_db: фоновая схема");
            let _ = open_db();
        });
    });
}

fn trace_on() -> bool {
    std::env::var_os("ORVYN_STARTUP_TRACE").is_some()
}

fn trace(msg: &str) {
    if trace_on() {
        crate::logging::info(&format!("userscripts: {msg}"));
    }
}

fn open_db() -> Result<Connection, String> {
    let started = Instant::now();
    let path = db_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("каталог скриптов: {e}"))?;
    }
    let conn = Connection::open(&path).map_err(|e| format!("userscripts.db: {e}"))?;
    conn.pragma_update(None, "journal_mode", "WAL")
        .map_err(|e| format!("WAL скриптов: {e}"))?;
    conn.pragma_update(None, "synchronous", "NORMAL")
        .map_err(|e| format!("sync скриптов: {e}"))?;
    conn.pragma_update(None, "busy_timeout", 2000)
        .map_err(|e| format!("busy_timeout скриптов: {e}"))?;
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap_or(0);
    if version < CACHE_VERSION {
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS scripts (
                id TEXT PRIMARY KEY,
                file TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1,
                source TEXT NOT NULL DEFAULT 'file',
                installed INTEGER NOT NULL DEFAULT 0,
                updated INTEGER NOT NULL DEFAULT 0,
                update_url TEXT NOT NULL DEFAULT '',
                last_check INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS gm_values (
                script_id TEXT NOT NULL,
                key TEXT NOT NULL,
                value TEXT NOT NULL,
                updated INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY(script_id, key)
            );
            CREATE TABLE IF NOT EXISTS errors (
                script_id TEXT NOT NULL,
                at INTEGER NOT NULL,
                message TEXT NOT NULL
            );
            PRAGMA user_version = 1;
            "#,
        )
        .map_err(|e| format!("схема userscripts.db: {e}"))?;
    }
    trace(&format!(
        "open_db {} ms (version {}, schema {})",
        started.elapsed().as_millis(),
        version,
        if version < CACHE_VERSION { "created" } else { "ok" }
    ));
    Ok(conn)
}

#[derive(Clone, Default)]
struct Row {
    enabled: bool,
    source: String,
    update_url: String,
    installed: u64,
    updated: u64,
}

fn rows() -> HashMap<String, Row> {
    let started = Instant::now();
    let mut out = HashMap::new();
    if !db_path().exists() {
        if trace_on() {
            trace("rows: БД ещё нет, 0 записей");
        }
        return out;
    }
    let Ok(conn) = open_db() else { return out };
    let Ok(mut stmt) = conn.prepare(
        "SELECT id, enabled, source, update_url, installed, updated FROM scripts",
    ) else {
        return out;
    };
    let query_started = Instant::now();
    let Ok(iter) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            Row {
                enabled: r.get::<_, i64>(1)? != 0,
                source: r.get::<_, String>(2)?,
                update_url: r.get::<_, String>(3)?,
                installed: r.get::<_, i64>(4)?.max(0) as u64,
                updated: r.get::<_, i64>(5)?.max(0) as u64,
            },
        ))
    }) else {
        return out;
    };
    for row in iter.flatten() {
        out.insert(row.0, row.1);
    }
    if trace_on() {
        trace(&format!(
            "rows: query {} ms, всего {} ms",
            query_started.elapsed().as_millis(),
            started.elapsed().as_millis()
        ));
    }
    out
}

fn save_row(meta: &Meta) -> Result<(), String> {
    let conn = open_db()?;
    conn.execute(
        "INSERT INTO scripts(id, file, enabled, source, installed, updated, update_url)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO UPDATE SET file=?2, source=?4, installed=COALESCE(NULLIF(installed,0), ?5), update_url=?7",
        params![
            meta.id,
            meta.file,
            meta.enabled as i64,
            meta.source,
            meta.installed as i64,
            meta.updated as i64,
            meta.update_url
        ],
    )
    .map_err(|e| format!("сохранение скрипта: {e}"))?;
    Ok(())
}

pub fn load() -> Registry {
    let started = Instant::now();
    let dir = scripts_dir();
    let _ = std::fs::create_dir_all(&dir);
    let db = rows();
    if trace_on() {
        trace(&format!(
            "load: rows {} ms, {} записей",
            started.elapsed().as_millis(),
            db.len()
        ));
    }
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Registry::default();
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .map(|e| e.eq_ignore_ascii_case("js"))
                    .unwrap_or(false)
        })
        .collect();
    files.sort();
    if trace_on() {
        trace(&format!(
            "load: read_dir {} ms, {} файлов",
            started.elapsed().as_millis(),
            files.len()
        ));
    }
    let mut scripts = Vec::new();
    for path in files {
        let file_started = Instant::now();
        let read_started = Instant::now();
        let Ok(code) = std::fs::read_to_string(&path) else {
            continue;
        };
        let read_ms = read_started.elapsed().as_millis();
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let id_started = Instant::now();
        let row = db.get(&script_id_for_file(&code, &file)).cloned();
        let id_ms = id_started.elapsed().as_millis();
        let enabled = row.as_ref().map(|r| r.enabled).unwrap_or(true);
        let meta_started = Instant::now();
        let mut meta = parse_meta(&code, &file, enabled);
        let meta_ms = meta_started.elapsed().as_millis();
        if let Some(r) = row {
            meta.source = if r.source.is_empty() {
                "file".to_string()
            } else {
                r.source
            };
            meta.installed = r.installed;
            meta.updated = r.updated;
            if !r.update_url.is_empty() {
                meta.update_url = r.update_url;
            }
        }
        if meta.id.is_empty() {
            continue;
        }
        scripts.push(Script { meta, code });
        if trace_on() {
            trace(&format!(
                "load: файл {file}: чтение {read_ms} ms, id {id_ms} ms, meta {meta_ms} ms, всего {} ms",
                file_started.elapsed().as_millis()
            ));
        }
    }
    if trace_on() {
        trace(&format!(
            "load: done {} ms, {} скриптов",
            started.elapsed().as_millis(),
            scripts.len()
        ));
    }
    Registry { scripts }
}

fn script_id_for_file(code: &str, file: &str) -> String {
    let m = parse_meta(code, file, true);
    m.id
}

pub fn set_enabled(id: &str, enabled: bool) -> Result<(), String> {
    let meta = script_meta(id).ok_or_else(|| "скрипт не найден".to_string())?;
    let conn = open_db()?;
    // Строки может не быть: load() больше не пишет её при каждом старте.
    conn.execute(
        "INSERT INTO scripts(id, file, enabled, source, installed, updated, update_url)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO UPDATE SET enabled=?3",
        params![
            id,
            meta.file,
            enabled as i64,
            meta.source,
            meta.installed as i64,
            meta.updated as i64,
            meta.update_url
        ],
    )
    .map_err(|e| format!("переключатель скрипта: {e}"))?;
    refresh();
    Ok(())
}

pub fn remove_script(id: &str) -> Result<(), String> {
    let meta = script_meta(id).ok_or_else(|| "скрипт не найден".to_string())?;
    let path = scripts_dir().join(&meta.file);
    if path.exists() {
        std::fs::remove_file(&path).map_err(|e| format!("удаление файла скрипта: {e}"))?;
    }
    let conn = open_db()?;
    conn.execute("DELETE FROM scripts WHERE id=?1", params![id])
        .map_err(|e| format!("удаление скрипта: {e}"))?;
    conn.execute("DELETE FROM gm_values WHERE script_id=?1", params![id])
        .map_err(|e| format!("удаление скрипта: {e}"))?;
    refresh();
    Ok(())
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Идентификаторы Greasy Fork у установленных из каталога скриптов.
pub fn installed_catalog_ids() -> HashSet<u64> {
    with_registry(|r| {
        r.scripts
            .iter()
            .filter_map(|s| {
                s.meta
                    .source
                    .strip_prefix("greasyfork:")
                    .and_then(|id| id.parse::<u64>().ok())
            })
            .collect()
    })
}

/// Компактное описание установленных скриптов для панели расширений.
pub fn installed_json() -> Vec<Value> {
    let mut items = with_registry(|r| {
        r.scripts
            .iter()
            .map(|s| {
                let m = &s.meta;
                let catalog_id = m
                    .source
                    .strip_prefix("greasyfork:")
                    .and_then(|id| id.parse::<u64>().ok());
                json!({
                    "id": m.id,
                    "catalogId": catalog_id,
                    "name": m.name,
                    "version": m.version,
                    "description": m.description,
                    "author": m.author,
                    "enabled": m.enabled,
                    "source": m.source,
                    "file": m.file,
                    "updated": m.updated,
                    "matches": m.matches,
                    "includes": m.includes,
                    "grants": m.grants,
                    "connects": m.connects,
                    "requires": m.requires.iter().map(|r| r.url.clone()).collect::<Vec<_>>(),
                    "runAt": m.run_at,
                    "noframes": m.noframes,
                    "warnings": m.warnings,
                    "legacy": m.legacy,
                })
            })
            .collect::<Vec<_>>()
    });
    items.sort_by(|a, b| {
        a["name"]
            .as_str()
            .unwrap_or("")
            .to_lowercase()
            .cmp(&b["name"].as_str().unwrap_or("").to_lowercase())
    });
    items
}

/// Устанавливает код из каталога в папку профиля. Вызывается только после
/// подтверждения пользователя; при совпадении внутреннего ID с другим
/// источником установка отклоняется, а не перезаписывает чужой скрипт.
pub fn install_catalog_script(
    catalog_id: u64,
    code: &str,
    file: &str,
    update_url: &str,
) -> Result<Meta, String> {
    let source = format!("greasyfork:{catalog_id}");
    if !code.contains("==UserScript==") {
        return Err("В коде нет блока ==UserScript==.".to_string());
    }
    let probe = parse_meta(code, file, true);
    if probe.id.is_empty() {
        return Err("Не удалось прочитать метаданные скрипта.".to_string());
    }
    if let Some(existing) = script_meta(&probe.id) {
        if existing.source != source {
            return Err(
                "Скрипт с таким же внутренним ID уже установлен из другого источника."
                    .to_string(),
            );
        }
    }
    install_code(code, file, &source, update_url, true)
}

/// Записывает скачанный скрипт в профиль. Вызывается только после явного
/// подтверждения пользователя. `enabled` сохраняет прежнее состояние при
/// обновлении, `source` фиксирует происхождение (каталог, сайт, файл).
pub fn install_code(
    code: &str,
    file: &str,
    source: &str,
    update_url: &str,
    enabled: bool,
) -> Result<Meta, String> {
    if file.is_empty() || file.contains('/') || file.contains('\\') || file.contains("..") {
        return Err("Недопустимое имя файла скрипта.".to_string());
    }
    if !code.contains("==UserScript==") {
        return Err("В коде нет блока ==UserScript==.".to_string());
    }
    let mut meta = parse_meta(code, file, enabled);
    if meta.id.is_empty() {
        return Err("Не удалось прочитать метаданные скрипта.".to_string());
    }
    let dir = scripts_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("папка скриптов: {e}"))?;
    let path = dir.join(file);
    std::fs::write(&path, code.as_bytes()).map_err(|e| format!("запись скрипта: {e}"))?;
    meta.source = source.to_string();
    if !update_url.is_empty() {
        meta.update_url = update_url.to_string();
    }
    let now = now_secs();
    meta.installed = now;
    meta.updated = now;
    save_row(&meta)?;
    refresh();
    Ok(meta)
}

// ---------------------------------------------------------------------------
// Значения GM_*
// ---------------------------------------------------------------------------

pub fn values_for(id: &str) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    if !db_path().exists() {
        return out;
    }
    let Ok(conn) = open_db() else { return out };
    let Ok(mut stmt) = conn.prepare("SELECT key, value FROM gm_values WHERE script_id=?1") else {
        return out;
    };
    let Ok(iter) = stmt.query_map(params![id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    }) else {
        return out;
    };
    for (k, v) in iter.flatten() {
        if let Ok(value) = serde_json::from_str::<Value>(&v) {
            out.insert(k, value);
        }
    }
    out
}

/// Маленький скрипт для `AddScriptToExecuteOnDocumentCreated`: обновляет
/// значения скрипта в уже созданных вкладках перед следующей навигацией.
/// Полный бандл при этом не пересобирается.
pub fn values_script(id: &str) -> String {
    let values = values_for(id);
    let id_json = serde_json::to_string(id).unwrap_or_else(|_| "\"\"".to_string());
    let values_json = serde_json::to_string(&values).unwrap_or_else(|_| "{}".to_string());
    format!(
        "window.__orvynGmValues=window.__orvynGmValues||{{}};window.__orvynGmValues[{id}]={values};",
        id = id_json,
        values = values_json
    )
}

fn storage_used(id: &str) -> usize {
    if !db_path().exists() {
        return 0;
    }
    let Ok(conn) = open_db() else { return 0 };
    conn.query_row(
        "SELECT COALESCE(SUM(LENGTH(key) + LENGTH(value)), 0) FROM gm_values WHERE script_id=?1",
        params![id],
        |r| r.get::<_, i64>(0),
    )
    .unwrap_or(0)
    .max(0) as usize
}

pub fn set_value(id: &str, key: &str, value: &Value, limit_bytes: usize) -> Result<(), String> {
    if key.is_empty() || key.len() > 256 {
        return Err("ключ значения: 1–256 символов".to_string());
    }
    let text = serde_json::to_string(value).map_err(|e| format!("значение: {e}"))?;
    let used = storage_used(id);
    let old: usize = {
        let Ok(conn) = open_db() else { return Err("userscripts.db недоступен".into()) };
        conn.query_row(
            "SELECT LENGTH(value) FROM gm_values WHERE script_id=?1 AND key=?2",
            params![id, key],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as usize
    };
    let limit = limit_bytes.clamp(1024 * 1024, 50 * 1024 * 1024);
    if used.saturating_sub(old) + key.len() + text.len() > limit {
        return Err(format!(
            "хранилище скрипта заполнено ({} МБ)",
            limit / (1024 * 1024)
        ));
    }
    let conn = open_db()?;
    conn.execute(
        "INSERT INTO gm_values(script_id, key, value, updated) VALUES(?1, ?2, ?3, ?4)
         ON CONFLICT(script_id, key) DO UPDATE SET value=?3, updated=?4",
        params![id, key, text, storage::now() as i64],
    )
    .map_err(|e| format!("запись значения: {e}"))?;
    Ok(())
}

pub fn delete_value(id: &str, key: &str) -> Result<(), String> {
    let conn = open_db()?;
    conn.execute(
        "DELETE FROM gm_values WHERE script_id=?1 AND key=?2",
        params![id, key],
    )
    .map_err(|e| format!("удаление значения: {e}"))?;
    Ok(())
}

pub fn clear_values(id: &str) -> Result<(), String> {
    let conn = open_db()?;
    conn.execute("DELETE FROM gm_values WHERE script_id=?1", params![id])
        .map_err(|e| format!("очистка значений: {e}"))?;
    Ok(())
}

pub fn record_error(id: &str, message: &str) {
    let msg = redact(message);
    let Ok(conn) = open_db() else { return };
    let _ = conn.execute(
        "INSERT INTO errors(script_id, at, message) VALUES(?1, ?2, ?3)",
        params![id, storage::now() as i64, msg],
    );
    let _ = conn.execute(
        "DELETE FROM errors WHERE script_id=?1 AND rowid NOT IN
         (SELECT rowid FROM errors WHERE script_id=?1 ORDER BY at DESC LIMIT 50)",
        params![id],
    );
}

pub fn errors_for(id: &str) -> Vec<(u64, String)> {
    if !db_path().exists() {
        return Vec::new();
    }
    let Ok(conn) = open_db() else { return Vec::new() };
    let Ok(mut stmt) = conn.prepare(
        "SELECT at, message FROM errors WHERE script_id=?1 ORDER BY at DESC LIMIT 50",
    ) else {
        return Vec::new();
    };
    let Ok(iter) = stmt.query_map(params![id], |r| {
        Ok((r.get::<_, i64>(0)?.max(0) as u64, r.get::<_, String>(1)?))
    }) else {
        return Vec::new();
    };
    iter.flatten().collect()
}

fn redact(message: &str) -> String {
    let mut out = String::with_capacity(message.len().min(MAX_ERROR_LEN));
    let mut rest = message;
    while !rest.is_empty() && out.len() < MAX_ERROR_LEN {
        let lower = rest.to_ascii_lowercase();
        let http = lower.find("http://");
        let https = lower.find("https://");
        let pos = match (http, https) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        match pos {
            Some(p) => {
                out.push_str(&rest[..p]);
                out.push_str("[url]");
                let tail = &rest[p..];
                let end = tail
                    .find(|c: char| c.is_whitespace() || c == '"' || c == '\'')
                    .unwrap_or(tail.len());
                rest = &tail[end..];
            }
            None => {
                out.push_str(rest);
                break;
            }
        }
    }
    out.chars().take(MAX_ERROR_LEN).collect()
}

// ---------------------------------------------------------------------------
// @require / @resource: кэш и загрузка
// ---------------------------------------------------------------------------

fn hash_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn cache_name(url: &str) -> String {
    hash_bytes(url.as_bytes())
}

fn read_cache(kind: &str, url: &str, hash: &str) -> Option<Vec<u8>> {
    let path = cache_dir().join(kind).join(cache_name(url));
    let bytes = std::fs::read(&path).ok()?;
    if !hash.is_empty() && hash_bytes(&bytes) != hash.to_ascii_lowercase() {
        let _ = std::fs::remove_file(&path);
        return None;
    }
    Some(bytes)
}

fn write_cache(kind: &str, url: &str, bytes: &[u8]) -> Result<(), String> {
    let dir = cache_dir().join(kind);
    std::fs::create_dir_all(&dir).map_err(|e| format!("кэш скриптов: {e}"))?;
    std::fs::write(dir.join(cache_name(url)), bytes).map_err(|e| format!("кэш скриптов: {e}"))
}

fn fetch_bytes(url: &str) -> Result<Vec<u8>, String> {
    if !url.starts_with("https://") {
        return Err("разрешены только https-адреса".to_string());
    }
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(25))
        .user_agent("ORVYN/1.2 userscript")
        .build();
    let resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("загрузка: {e}"))?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(8 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("чтение: {e}"))?;
    Ok(bytes)
}

/// Докачивает отсутствующие @require и @resource. Возвращает true, если что-то
/// изменилось и бандл нужно пересобрать.
pub fn fetch_missing_assets() -> bool {
    let mut changed = false;
    let snapshot = with_registry(|r| {
        r.scripts
            .iter()
            .map(|s| (s.meta.id.clone(), s.meta.requires.clone(), s.meta.resources.clone()))
            .collect::<Vec<_>>()
    });
    for (id, requires, resources) in snapshot {
        for req in requires {
            if req.url.is_empty() || read_cache("require", &req.url, &req.hash).is_some() {
                continue;
            }
            match fetch_bytes(&req.url) {
                Ok(bytes) => {
                    if !req.hash.is_empty() && hash_bytes(&bytes) != req.hash {
                        record_error(&id, "@require: хеш не совпал, код не установлен");
                        continue;
                    }
                    if write_cache("require", &req.url, &bytes).is_ok() {
                        changed = true;
                    }
                }
                Err(e) => record_error(&id, &format!("@require: {e}")),
            }
        }
        for res in resources {
            if res.url.is_empty() || read_cache("resource", &res.url, &res.hash).is_some() {
                continue;
            }
            match fetch_bytes(&res.url) {
                Ok(bytes) => {
                    if !res.hash.is_empty() && hash_bytes(&bytes) != res.hash {
                        record_error(&id, "@resource: хеш не совпал");
                        continue;
                    }
                    if write_cache("resource", &res.url, &bytes).is_ok() {
                        changed = true;
                    }
                }
                Err(e) => record_error(&id, &format!("@resource: {e}")),
            }
        }
    }
    changed
}

// ---------------------------------------------------------------------------
// Сборка внедряемого бандла
// ---------------------------------------------------------------------------

fn token(secret: &str, id: &str) -> String {
    let mut h = Sha256::new();
    h.update(secret.as_bytes());
    h.update(b"\n");
    h.update(id.as_bytes());
    format!("{:x}", h.finalize())[..32].to_string()
}

pub fn verify_token(secret: &str, id: &str, got: &str) -> bool {
    !id.is_empty() && !got.is_empty() && token(secret, id) == got
}

static ACTIVE_REQUESTS: OnceLock<std::sync::Mutex<HashMap<String, usize>>> = OnceLock::new();

fn active_requests() -> &'static std::sync::Mutex<HashMap<String, usize>> {
    ACTIVE_REQUESTS.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

/// Не больше 6 одновременных сетевых запросов на скрипт во вкладке.
pub fn begin_request(tab: usize, script: &str) -> bool {
    let mut map = active_requests().lock().unwrap_or_else(|e| e.into_inner());
    let n = map.entry(format!("{tab}:{script}")).or_insert(0);
    if *n >= 6 {
        return false;
    }
    *n += 1;
    true
}

pub fn end_request(tab: usize, script: &str) {
    let mut map = active_requests().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(n) = map.get_mut(&format!("{tab}:{script}")) {
        *n = n.saturating_sub(1);
    }
}

fn resources_json(meta: &Meta) -> Map<String, Value> {
    let mut out = Map::new();
    for res in &meta.resources {
        let Some(bytes) = read_cache("resource", &res.url, &res.hash) else {
            continue;
        };
        match String::from_utf8(bytes.clone()) {
            Ok(text) => {
                out.insert(res.name.clone(), json!({ "text": text }));
            }
            Err(_) => {
                use base64::Engine;
                out.insert(
                    res.name.clone(),
                    json!({ "b64": base64::engine::general_purpose::STANDARD.encode(bytes) }),
                );
            }
        }
    }
    out
}

fn script_json(script: &Script, secret: &str) -> Value {
    let m = &script.meta;
    let requires: Vec<String> = m
        .requires
        .iter()
        .filter_map(|r| {
            read_cache("require", &r.url, &r.hash)
                .and_then(|b| String::from_utf8(b).ok())
        })
        .collect();
    let values = values_for(&m.id);
    json!({
        "id": m.id,
        "token": token(secret, &m.id),
        "name": m.name,
        "names": m.names,
        "namespace": m.namespace,
        "version": m.version,
        "description": m.description,
        "descriptions": m.descriptions,
        "author": m.author,
        "matches": m.matches,
        "includes": m.includes,
        "excludes": m.excludes,
        "excludeMatches": m.exclude_matches,
        "runAt": m.run_at,
        "grants": m.grants,
        "connects": m.connects,
        "noframes": m.noframes,
        "icon": m.icon,
        "homepage": m.homepage_url,
        "support": m.support_url,
        "license": m.license,
        "updateUrl": m.update_url,
        "downloadUrl": m.download_url,
        "header": m.header,
        "legacy": m.legacy,
        "warnings": m.warnings,
        "code": script.code,
        "requires": requires,
        "resources": resources_json(m),
        "values": values,
    })
}

/// JS-бандл для `with_initialization_script`. `secret` — общий секрет моста
/// ORVYN; токены скриптов выводятся из него и не видны странице.
pub fn inject_js(settings: &storage::Settings, secret: &str, private: bool) -> String {
    if !settings.userscripts_enabled || (private && !settings.userscripts_private) {
        return String::new();
    }
    let scripts: Vec<Value> = with_registry(|r| {
        r.enabled()
            .filter(|s| {
                s.meta
                    .requires
                    .iter()
                    .all(|req| read_cache("require", &req.url, &req.hash).is_some())
            })
            .map(|s| script_json(s, secret))
            .collect::<Vec<_>>()
    });
    if scripts.is_empty() {
        return String::new();
    }
    let payload = serde_json::to_string(&scripts).unwrap_or_else(|_| "[]".to_string());
    let sec = serde_json::to_string(secret).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        "{runtime}\n__orvynGmBoot({payload}, {sec});\n",
        runtime = include_str!("../assets/userscripts-runtime.js"),
        payload = payload,
        sec = sec
    )
}

// ---------------------------------------------------------------------------
// Тесты
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = r#"// ==UserScript==
// @name         Test Script
// @name:ru      Тестовый скрипт
// @namespace    example.test
// @version      1.2.3
// @description  Demo
// @match        https://example.com/*
// @include      https://*.example.org/path/*
// @exclude      https://example.com/private*
// @exclude-match https://example.com/admin/*
// @run-at       document-start
// @grant        GM_getValue
// @grant        GM_xmlhttpRequest
// @connect      api.example.com
// @connect      *.cdn.example.com
// @require      https://example.com/lib.js#sha256=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
// @resource     logo https://example.com/logo.png
// @noframes
// ==/UserScript==
console.log("hi");
"#;

    #[test]
    fn parses_all_metadata() {
        let m = parse_meta(SCRIPT, "test.user.js", true);
        assert_eq!(m.name, "Test Script");
        assert_eq!(m.names.get("ru").unwrap(), "Тестовый скрипт");
        assert_eq!(m.namespace, "example.test");
        assert_eq!(m.version, "1.2.3");
        assert_eq!(m.run_at, "document-start");
        assert_eq!(m.grants.len(), 2);
        assert!(m.connects.contains(&"api.example.com".to_string()));
        assert_eq!(m.requires.len(), 1);
        assert_eq!(m.requires[0].hash.len(), 64);
        assert_eq!(m.resources[0].name, "logo");
        assert!(m.noframes);
        assert!(!m.legacy);
    }

    #[test]
    fn legacy_file_runs_everywhere() {
        let m = parse_meta("console.log('x')", "old.js", true);
        assert!(m.legacy);
        assert_eq!(m.run_at, "document-start");
        assert!(matches_url(&m, "https://any.example/page"));
    }

    #[test]
    fn match_patterns_and_excludes() {
        let m = parse_meta(SCRIPT, "test.user.js", true);
        assert!(matches_url(&m, "https://example.com/page"));
        assert!(!matches_url(&m, "https://example.com/private/x"));
        assert!(!matches_url(&m, "https://example.com/admin/x"));
        assert!(matches_url(&m, "https://a.example.org/path/x"));
        assert!(!matches_url(&m, "https://a.example.org/other"));
        assert!(!matches_url(&m, "http://example.com/page"));
    }

    #[test]
    fn connect_rules() {
        let m = parse_meta(SCRIPT, "test.user.js", true);
        assert!(connect_allows(&m, "api.example.com", "example.com"));
        assert!(connect_allows(&m, "x.cdn.example.com", "example.com"));
        assert!(!connect_allows(&m, "evil.example.com", "example.com"));
        assert!(!connect_allows(&m, "api.example.com.evil.test", "example.com"));
    }

    #[test]
    fn include_globs_and_regex() {
        assert!(include_match("https://*.example.com/*", "https://a.example.com/x"));
        assert!(include_match("/^https:\\/\\/example\\.com\\//", "https://example.com/x"));
        assert!(!include_match("https://example.com/*", "https://other.com/x"));
    }

    #[test]
    fn redacts_urls_in_errors() {
        let s = redact("failed at https://secret.example/token?q=1 more");
        assert!(!s.contains("secret.example"));
        assert!(s.contains("[url]"));
    }
}
