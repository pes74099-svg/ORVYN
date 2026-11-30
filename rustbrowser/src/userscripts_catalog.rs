//! Каталог userscripts для панели расширений.
//!
//! Greasy Fork отдаёт список скриптов обычной HTML-страницей, а JSON API
//! закрыт Cloudflare. Поэтому в сборку кладётся снимок каталога, а обновление
//! из сети — необязательная попытка: если Cloudflare не пускает, панель
//! честно показывает встроенную копию и сообщение об ошибке. Установка всегда
//! идёт по прямой ссылке `update.greasyfork.org`, которая не закрыта проверкой.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::userscripts;

const BUNDLED: &str = include_str!("../assets/userscripts-catalog.json");
const LIVE_TTL_SECS: u64 = 60 * 60 * 24 * 7;
const REFRESH_MIN_SECS: u64 = 120;
const MAX_HTML: usize = 4 * 1024 * 1024;
const MAX_CODE: usize = 8 * 1024 * 1024;
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                  (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36 ORVYN/1.2";

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CatalogScript {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub rating: f64,
    #[serde(default)]
    pub total: u64,
    #[serde(default)]
    pub daily: u64,
    #[serde(default)]
    pub created: String,
    #[serde(default)]
    pub updated: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub code_url: String,
    #[serde(default)]
    pub url: String,
}

#[derive(Clone, Debug, Deserialize)]
struct CatalogFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    source: String,
    #[serde(default)]
    generated: String,
    #[serde(default)]
    scripts: Vec<CatalogScript>,
}

#[derive(Clone, Debug, Default)]
struct LiveCatalog {
    generated: String,
    scripts: Vec<CatalogScript>,
}

/// Результат сетевой подготовки установки. Код ещё не записан на диск:
/// пользователь должен подтвердить разрешения.
#[derive(Debug)]
pub struct Prepared {
    pub catalog_id: u64,
    pub code: String,
    pub file: String,
    pub meta: userscripts::Meta,
    pub prompt: Value,
}

fn bundled() -> &'static CatalogFile {
    static CELL: OnceLock<CatalogFile> = OnceLock::new();
    CELL.get_or_init(|| {
        serde_json::from_str::<CatalogFile>(BUNDLED).unwrap_or_else(|_| CatalogFile {
            version: 1,
            source: "Greasy Fork".to_string(),
            generated: String::new(),
            scripts: Vec::new(),
        })
    })
}

fn live_cell() -> &'static RwLock<LiveCatalog> {
    static CELL: OnceLock<RwLock<LiveCatalog>> = OnceLock::new();
    CELL.get_or_init(|| RwLock::new(load_live_cache()))
}

fn live_cache_path() -> PathBuf {
    userscripts::scripts_dir().join("catalog-live.json")
}

fn load_live_cache() -> LiveCatalog {
    let Ok(text) = std::fs::read_to_string(live_cache_path()) else {
        return LiveCatalog::default();
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return LiveCatalog::default();
    };
    let generated = v["generated"].as_str().unwrap_or("").to_string();
    let fresh = v["saved"].as_u64().unwrap_or(0)
        + LIVE_TTL_SECS
        > now_secs();
    if !fresh {
        return LiveCatalog::default();
    }
    let scripts = v["scripts"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|x| serde_json::from_value::<CatalogScript>(x.clone()).ok())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    LiveCatalog { generated, scripts }
}

fn save_live_cache(live: &LiveCatalog) {
    let dir = userscripts::scripts_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let value = json!({
        "saved": now_secs(),
        "generated": live.generated,
        "scripts": live.scripts,
    });
    let Ok(text) = serde_json::to_string(&value) else { return };
    let path = live_cache_path();
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

fn merged_scripts() -> Vec<CatalogScript> {
    let mut out: Vec<CatalogScript> = bundled().scripts.clone();
    let live = live_cell().read().unwrap_or_else(|e| e.into_inner());
    if live.scripts.is_empty() {
        return out;
    }
    let mut index: HashMap<u64, usize> = out.iter().enumerate().map(|(i, s)| (s.id, i)).collect();
    for script in &live.scripts {
        if let Some(&i) = index.get(&script.id) {
            out[i] = script.clone();
        } else {
            index.insert(script.id, out.len());
            out.push(script.clone());
        }
    }
    out
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn source_json() -> Value {
    let live = live_cell().read().unwrap_or_else(|e| e.into_inner());
    let has_live = !live.scripts.is_empty();
    json!({
        "count": bundled().scripts.len() + live.scripts.iter().filter(|s| {
            !bundled().scripts.iter().any(|b| b.id == s.id)
        }).count(),
        "bundled": bundled().scripts.len(),
        "live": has_live,
        "source": if bundled().source.is_empty() { "Greasy Fork" } else { &bundled().source },
        "generated": if has_live { &live.generated } else { &bundled().generated },
        "catalogVersion": bundled().version,
    })
}

/// Метаданные каталога для шапки панели (без списка скриптов).
pub fn meta_json() -> Value {
    source_json()
}

fn installed_ids() -> HashSet<u64> {
    userscripts::installed_catalog_ids()
}

fn search_match(s: &CatalogScript, q: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    if let Some(tag) = q.strip_prefix("tag:") {
        return s.tags.iter().any(|t| t.eq_ignore_ascii_case(tag));
    }
    let q = q.to_lowercase();
    s.name.to_lowercase().contains(&q)
        || s.description.to_lowercase().contains(&q)
        || s.author.to_lowercase().contains(&q)
        || s.tags.iter().any(|t| t.to_lowercase().contains(&q))
}

fn sort_scripts(items: &mut [CatalogScript], sort: &str) {
    match sort {
        "daily" => items.sort_by(|a, b| b.daily.cmp(&a.daily).then(b.total.cmp(&a.total))),
        "new" => items.sort_by(|a, b| {
            b.created
                .cmp(&a.created)
                .then(b.updated.cmp(&a.updated))
                .then(b.total.cmp(&a.total))
        }),
        "updated" => items.sort_by(|a, b| {
            b.updated
                .cmp(&a.updated)
                .then(b.total.cmp(&a.total))
        }),
        "rating" => items.sort_by(|a, b| {
            b.rating
                .partial_cmp(&a.rating)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(b.total.cmp(&a.total))
        }),
        "name" => items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
        _ => items.sort_by(|a, b| b.total.cmp(&a.total).then(b.daily.cmp(&a.daily))),
    }
}

fn script_json(s: &CatalogScript, installed: &HashSet<u64>) -> Value {
    json!({
        "id": s.id,
        "name": s.name,
        "description": s.description,
        "author": s.author,
        "version": s.version,
        "rating": s.rating,
        "total": s.total,
        "daily": s.daily,
        "created": s.created,
        "updated": s.updated,
        "tags": s.tags,
        "codeUrl": s.code_url,
        "url": s.url,
        "installed": installed.contains(&s.id),
    })
}

/// Поиск и сортировка. Возвращает страницу и общее число совпадений.
pub fn search(query: &str, sort: &str, offset: usize, limit: usize) -> Value {
    let q = query.trim();
    let mut items: Vec<CatalogScript> = merged_scripts()
        .into_iter()
        .filter(|s| search_match(s, q))
        .collect();
    sort_scripts(&mut items, sort);
    let total = items.len();
    let limit = limit.clamp(1, 120);
    let installed = installed_ids();
    let page = items
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|s| script_json(&s, &installed))
        .collect::<Vec<_>>();
    let mut out = source_json();
    if let Some(obj) = out.as_object_mut() {
        obj.insert("items".to_string(), Value::Array(page));
        obj.insert("total".to_string(), json!(total));
        obj.insert("offset".to_string(), json!(offset));
        obj.insert("limit".to_string(), json!(limit));
        obj.insert("query".to_string(), json!(q));
        obj.insert("sort".to_string(), json!(sort));
    }
    out
}

/// Список установленных скриптов для вкладки «Установленные».
pub fn installed_json() -> Value {
    let installed = userscripts::installed_json();
    json!({
        "items": installed,
        "count": installed_count(),
    })
}

fn installed_count() -> usize {
    userscripts::with_registry(|r| r.scripts.len())
}

fn find(id: u64) -> Option<CatalogScript> {
    merged_scripts().into_iter().find(|s| s.id == id)
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= 40 {
            break;
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "script".to_string()
    } else {
        out
    }
}

fn http_agent(timeout_secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(timeout_secs))
        .user_agent(UA)
        .build()
}

fn read_limited(mut reader: impl Read, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .take(limit as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("чтение ответа: {e}"))?;
    Ok(bytes)
}

fn http_get_text(url: &str, limit: usize, timeout_secs: u64) -> Result<String, String> {
    if !url.starts_with("https://") {
        return Err("Разрешены только https-адреса.".to_string());
    }
    let agent = http_agent(timeout_secs);
    let resp = match agent.get(url).call() {
        Ok(r) => r,
        Err(ureq::Error::Status(code, _)) if code == 403 || code == 503 => {
            return Err(format!(
                "Greasy Fork закрыт проверкой Cloudflare (HTTP {code}). Показан встроенный каталог."
            ))
        }
        Err(ureq::Error::Status(code, _)) => {
            return Err(format!("Greasy Fork ответил кодом {code}."))
        }
        Err(e) => return Err(format!("Нет связи с Greasy Fork: {e}")),
    };
    let bytes = read_limited(resp.into_reader(), limit)?;
    String::from_utf8(bytes).map_err(|_| "Ответ Greasy Fork не в UTF-8.".to_string())
}

/// Скачивает код скрипта и разбирает метаданные. Ничего не пишет на диск.
pub fn prepare(id: u64) -> Result<Prepared, String> {
    let script = find(id).ok_or_else(|| "Скрипт не найден в каталоге.".to_string())?;
    if script.code_url.is_empty() {
        return Err("У скрипта нет прямой ссылки на код.".to_string());
    }
    let code = http_get_text(&script.code_url, MAX_CODE, 30)
        .map_err(|e| format!("Не удалось скачать код: {e}"))?;
    if !code.contains("==UserScript==") || !code.contains("==/UserScript==") {
        return Err("Greasy Fork вернул не userscript: нет блока ==UserScript==.".to_string());
    }
    let file = format!("{}-{}.user.js", id, slug(&script.name));
    let meta = userscripts::parse_meta(&code, &file, true);
    if meta.id.is_empty() {
        return Err("В скрипте нет корректных метаданных @name/@namespace.".to_string());
    }
    if let Some(existing) = userscripts::script_meta(&meta.id) {
        let same = existing.source == format!("greasyfork:{id}");
        if !same {
            return Err(
                "Скрипт с таким же внутренним ID уже установлен из другого источника. \
                 Удалите старую версию вручную."
                    .to_string(),
            );
        }
    }
    let installed_before = userscripts::script_meta(&meta.id).is_some();
    let prompt = json!({
        "token": "",
        "catalogId": id,
        "name": if meta.name.is_empty() { script.name.clone() } else { meta.name.clone() },
        "version": meta.version,
        "author": if meta.author.is_empty() { script.author.clone() } else { meta.author.clone() },
        "description": if meta.description.is_empty() { script.description.clone() } else { meta.description.clone() },
        "namespace": meta.namespace,
        "file": file,
        "size": code.len(),
        "reinstall": installed_before,
        "permissions": {
            "matches": meta.matches,
            "includes": meta.includes,
            "excludes": meta.excludes,
            "grants": meta.grants,
            "connects": meta.connects,
            "requires": meta.requires.iter().map(|r| r.url.clone()).collect::<Vec<_>>(),
            "resources": meta.resources.iter().map(|r| r.url.clone()).collect::<Vec<_>>(),
            "runAt": meta.run_at,
            "noframes": meta.noframes,
            "warnings": meta.warnings,
            "legacy": meta.legacy,
        },
        "pageUrl": script.url,
        "codeUrl": script.code_url,
    });
    Ok(Prepared {
        catalog_id: id,
        code,
        file,
        meta,
        prompt,
    })
}

/// Записывает подготовленный скрипт в профиль. Вызывается только после
/// явного подтверждения в интерфейсе.
pub fn install(prepared: &Prepared) -> Result<userscripts::Meta, String> {
    userscripts::install_catalog_script(
        prepared.catalog_id,
        &prepared.code,
        &prepared.file,
        &prepared.meta.update_url,
    )
}

/// Скачивает код скрипта в `Downloads\ORVYN` как обычный `.user.js` и сразу
/// устанавливает его, чтобы он появился в списке «Установленные».
pub fn download(id: u64) -> Result<(String, String), String> {
    let script = find(id).ok_or_else(|| "Скрипт не найден в каталоге.".to_string())?;
    if script.code_url.is_empty() {
        return Err("У скрипта нет ссылки на код.".to_string());
    }
    let code = http_get_text(&script.code_url, MAX_CODE, 30)
        .map_err(|e| format!("Не удалось скачать скрипт: {e}"))?;
    if !code.contains("==UserScript==") || !code.contains("==/UserScript==") {
        return Err("Greasy Fork вернул не userscript: нет заголовка ==UserScript==.".to_string());
    }
    let file = format!("{}-{}.user.js", id, slug(&script.name));
    let dir = crate::capture::downloads_dir();
    let path = dir.join(&file);
    std::fs::write(&path, code.as_bytes())
        .map_err(|e| format!("Не удалось сохранить файл: {e}"))?;
    let meta = userscripts::install_catalog_script(id, &code, &file, &script.code_url)?;
    Ok((path.display().to_string(), meta.name))
}

static LAST_REFRESH: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

fn last_refresh() -> &'static Mutex<Option<Instant>> {
    LAST_REFRESH.get_or_init(|| Mutex::new(None))
}

/// Пытается обновить каталог из Greasy Fork. Возвращает число новых скриптов.
/// Не чаще раза в две минуты; ошибка не ломает локальные скрипты.
pub fn refresh_live(query: &str) -> Result<usize, String> {
    {
        let mut last = last_refresh().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = *last {
            let left = REFRESH_MIN_SECS.saturating_sub(at.elapsed().as_secs());
            if left > 0 {
                return Err(format!(
                    "Каталог уже обновлялся. Повторить можно через {left} с."
                ));
            }
        }
        *last = Some(Instant::now());
    }
    let q = query.trim();
    let url = if q.is_empty() {
        "https://greasyfork.org/en/scripts?sort=total_installs".to_string()
    } else {
        format!(
            "https://greasyfork.org/en/scripts?q={}&sort=total_installs",
            url_encode(q)
        )
    };
    let html = http_get_text(&url, MAX_HTML, 25)?;
    let lower = html.to_lowercase();
    if lower.contains("just a moment")
        || lower.contains("challenge-platform")
        || lower.contains("cf-chl")
        || lower.contains("один момент")
    {
        return Err(
            "Greasy Fork закрыт проверкой Cloudflare. Встроенный каталог остался доступен."
                .to_string(),
        );
    }
    let parsed = parse_live(&html);
    if parsed.is_empty() {
        return Err(
            "На странице Greasy Fork не нашлось карточек скриптов. Встроенный каталог не изменён."
                .to_string(),
        );
    }
    let mut live = live_cell().write().unwrap_or_else(|e| e.into_inner());
    let mut added = 0usize;
    let mut index: HashMap<u64, usize> = live
        .scripts
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id, i))
        .collect();
    for script in parsed {
        if let Some(&i) = index.get(&script.id) {
            live.scripts[i] = script;
        } else {
            index.insert(script.id, live.scripts.len());
            live.scripts.push(script);
            added += 1;
        }
    }
    live.generated = now_secs().to_string();
    save_live_cache(&live);
    Ok(added)
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn html_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c != '&' {
            out.push(c);
            continue;
        }
        let rest = &s[i + 1..];
        if let Some(end) = rest.find(';').filter(|end| *end <= 12) {
            let entity = &rest[..end];
            let decoded = match entity {
                "quot" => Some('"'),
                "apos" | "#39" => Some('\''),
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "nbsp" => Some(' '),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => entity[1..]
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                for _ in 0..=end {
                    chars.next();
                }
                continue;
            }
        }
        out.push('&');
    }
    out
}

fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn attr(block: &str, name: &str) -> Option<String> {
    let pat = format!("{name}=\"");
    let start = block.find(&pat)? + pat.len();
    let end = block[start..].find('"')? + start;
    Some(html_unescape(&block[start..end]))
}

fn parse_live(html: &str) -> Vec<CatalogScript> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut rest = html;
    while let Some(pos) = rest.find("data-script-id=\"") {
        let li_start = rest[..pos].rfind("<li").unwrap_or(pos);
        let block_start = li_start;
        let block_end = rest[block_start..]
            .find("</li>")
            .map(|e| block_start + e)
            .unwrap_or(rest.len());
        let block = &rest[block_start..block_end];
        rest = &rest[block_end..];
        let Some(id) = attr(block, "data-script-id").and_then(|x| x.parse::<u64>().ok()) else {
            continue;
        };
        if !seen.insert(id) {
            continue;
        }
        let name = attr(block, "data-script-name")
            .map(|s| strip_tags(&s))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let start = block.find("class=\"script-link\"")?;
                let after = &block[start..];
                let text_start = after.find('>')? + start + 1;
                let text_end = block[text_start..].find("</a>")? + text_start;
                Some(strip_tags(&block[text_start..text_end]))
            })
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let description = block
            .find("class=\"script-description\"")
            .and_then(|start| {
                let after = &block[start..];
                let text_start = after.find('>')? + start + 1;
                let text_end = block[text_start..].find("</p>")? + text_start;
                Some(strip_tags(&block[text_start..text_end]))
            })
            .unwrap_or_default();
        let authors = attr(block, "data-script-authors")
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .map(|v| {
                v.as_object()
                    .map(|o| {
                        o.values()
                            .filter_map(|x| x.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        let code_url = attr(block, "data-code-url").unwrap_or_else(|| {
            format!("https://update.greasyfork.org/scripts/{id}/script.user.js")
        });
        let page_url = block
            .find("class=\"script-link\"")
            .and_then(|start| {
                let after = &block[start..];
                let href = after.find("href=\"")? + start + 6;
                let end = block[href..].find('"')? + href;
                Some(html_unescape(&block[href..end]))
            })
            .map(|u| {
                if u.starts_with("http") {
                    u
                } else {
                    format!("https://greasyfork.org{u}")
                }
            })
            .unwrap_or_else(|| format!("https://greasyfork.org/en/scripts/{id}"));
        out.push(CatalogScript {
            id,
            name,
            description,
            author: authors,
            version: attr(block, "data-script-version").unwrap_or_default(),
            rating: attr(block, "data-script-rating-score")
                .and_then(|x| x.parse().ok())
                .unwrap_or(0.0),
            total: attr(block, "data-script-total-installs")
                .and_then(|x| x.parse().ok())
                .unwrap_or(0),
            daily: attr(block, "data-script-daily-installs")
                .and_then(|x| x.parse().ok())
                .unwrap_or(0),
            created: attr(block, "data-script-created-date").unwrap_or_default(),
            updated: attr(block, "data-script-updated-date").unwrap_or_default(),
            tags: Vec::new(),
            code_url,
            url: page_url,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_catalog_is_valid() {
        let c = bundled();
        assert!(c.scripts.len() >= 100);
        assert!(c.scripts.iter().any(|s| s.id == 30545));
    }

    #[test]
    fn search_sorts_by_popularity_and_finds_text() {
        let page = search("youtube", "popular", 0, 10);
        let items = page["items"].as_array().unwrap();
        assert!(!items.is_empty());
        let totals = items.iter().map(|x| x["total"].as_u64().unwrap()).collect::<Vec<_>>();
        assert!(totals.windows(2).all(|w| w[0] >= w[1]));
        assert!(items.iter().any(|x| x["name"].as_str().unwrap_or("").to_lowercase().contains("youtube")
            || x["description"].as_str().unwrap_or("").to_lowercase().contains("youtube")
            || x["tags"].as_array().unwrap().iter().any(|t| t.as_str().unwrap_or("") == "youtube")));
    }

    #[test]
    fn slug_is_safe() {
        assert_eq!(slug("Hello, World!"), "hello-world");
        assert_eq!(slug("中文"), "script");
        assert!(!slug("../../evil").contains(".."));
    }

    #[test]
    fn parses_greasy_fork_card() {
        let html = r#"<ol><li data-script-id="42" data-script-name="Test &amp; Script"
            data-script-authors="{&quot;1&quot;:&quot;alice&quot;}"
            data-script-daily-installs="7" data-script-total-installs="1000"
            data-script-rating-score="88.5" data-script-version="1.2.3"
            data-script-created-date="2020-01-02" data-script-updated-date="2024-03-04"
            data-code-url="https://update.greasyfork.org/scripts/42/x.user.js">
            <a class="script-link" href="/en/scripts/42-test">Test</a>
            <p class="script-description">Does <b>things</b>.</p></li></ol>"#;
        let items = parse_live(html);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, 42);
        assert_eq!(items[0].name, "Test & Script");
        assert_eq!(items[0].author, "alice");
        assert_eq!(items[0].description, "Does things.");
        assert_eq!(items[0].total, 1000);
        assert_eq!(items[0].url, "https://greasyfork.org/en/scripts/42-test");
    }

    #[test]
    fn unescapes_entities() {
        assert_eq!(html_unescape("a &amp; b &#39;c&#39; &quot;d&quot;"), "a & b 'c' \"d\"");
    }
}
