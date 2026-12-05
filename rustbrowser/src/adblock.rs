//! Собственный фильтр рекламы и трекеров.
//!
//! Работает в три слоя:
//!  1) сетевой слой — WebView2 WebResourceRequested + перехват fetch/XHR/Image/Script/Iframe/window.open;
//!  2) данные YouTube — чистка ytInitialPlayerResponse/ytInitialData и ответов youtubei/v1/* до плеера;
//!  3) косметический слой — CSS + MutationObserver, вырезающий типовые рекламные блоки.
//!
//! Правила (домены, поля, селекторы) лежат в `adblock-rules.json` рядом с профилем
//! и могут обновляться без выпуска новой версии браузера.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Домены, запросы к которым блокируются (совпадение по хосту и поддоменам).
pub const BLOCKED_HOSTS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "adservice.google.com",
    "google-analytics.com",
    "googletagmanager.com",
    "googletagservices.com",
    "adnxs.com",
    "adsrvr.org",
    "advertising.com",
    "adform.net",
    "adroll.com",
    "adcolony.com",
    "adfox.ru",
    "adriver.ru",
    "ads.yahoo.com",
    "amazon-adsystem.com",
    "appnexus.com",
    "criteo.com",
    "criteo.net",
    "rubiconproject.com",
    "pubmatic.com",
    "openx.net",
    "taboola.com",
    "outbrain.com",
    "zedo.com",
    "smartadserver.com",
    "moatads.com",
    "scorecardresearch.com",
    "quantserve.com",
    "quantcount.com",
    "hotjar.com",
    "fullstory.com",
    "mouseflow.com",
    "crazyegg.com",
    "clicktale.net",
    "mc.yandex.ru",
    "an.yandex.ru",
    "yandexadexchange.net",
    "top-fwz1.mail.ru",
    "ad.mail.ru",
    "r.mail.ru",
    "ads.vk.com",
    "ad.vk.com",
    "connect.facebook.net",
    "facebook.net",
    "ads.linkedin.com",
    "px.ads.linkedin.com",
    "analytics.twitter.com",
    "static.ads-twitter.com",
    "ads.tiktok.com",
    "analytics.tiktok.com",
    "sentry-cdn.com",
    "bugsnag.com",
    "newrelic.com",
    "nr-data.net",
    "mixpanel.com",
    "segment.io",
    "segment.com",
    "amplitude.com",
    "heapanalytics.com",
    "yieldmo.com",
    "teads.tv",
    "spotxchange.com",
    "indexww.com",
    "sovrn.com",
    "lijit.com",
    "gumgum.com",
    "sharethrough.com",
    "triplelift.com",
    "1rx.io",
    "bidswitch.net",
    "casalemedia.com",
    "contextweb.com",
    "emxdgt.com",
    "faithlife-ads.com",
    "gwallet.com",
    "krxd.net",
    "mathtag.com",
    "media.net",
    "narrative.io",
    "pulsepoint.com",
    "rhythmone.com",
    "simpli.fi",
    "sonobi.com",
    "spotx.tv",
    "tapad.com",
    "tremorhub.com",
    "turn.com",
    "undertone.com",
    "vidoomy.com",
    "weborama.fr",
    "yieldlab.net",
    "zemanta.com",
    "propellerads.com",
    "popads.net",
    "popcash.net",
    "exoclick.com",
    "juicyads.com",
    "trafficjunky.com",
    "adsterra.com",
    "hilltopads.net",
    "clickadu.com",
    "onclickads.net",
    "mgid.com",
    "revcontent.com",
    "adskeeper.com",
    "pushwoosh.com",
    "onesignal.com",
    "pushengage.com",
    "histats.com",
    "statcounter.com",
    "liveinternet.ru",
    "top100.rambler.ru",
    "counter.yadro.ru",
    "mc.webvisor.org",
    "metrika.yandex.net",
    "clarity.ms",
    "bat.bing.com",
    "c.bing.com",
    "t.co",
];

/// Косметические правила: типовые рекламные контейнеры.
pub const COSMETIC_SELECTORS: &[&str] = &[
    ".adsbygoogle",
    ".ad",
    ".ads",
    ".advert",
    ".advertisement",
    ".advertising",
    ".ad-container",
    ".ad-wrapper",
    ".ad-slot",
    ".ad-banner",
    ".ad-unit",
    ".ads-container",
    ".ads-wrapper",
    ".adsbox",
    ".ad-placeholder",
    ".ad-placement",
    ".adblock-stub",
    "[id^=\"google_ads\"]",
    "[id^=\"div-gpt-ad\"]",
    "[id^=\"ad-slot\"]",
    "[id^=\"ad_banner\"]",
    "[class^=\"ad-slot\"]",
    "[class*=\"advert\"]",
    "[class*=\"sponsored-post\"]",
    "[data-ad-slot]",
    "[data-ad-unit]",
    "[data-google-query-id]",
    "iframe[src*=\"doubleclick.net\"]",
    "iframe[src*=\"googlesyndication.com\"]",
    "iframe[src*=\"adservice\"]",
    "iframe[id^=\"google_ads_iframe\"]",
    "ins.adsbygoogle",
    ".promo-banner",
    ".sponsored-content",
    ".native-ad",
    ".outbrain-widget",
    ".taboola-widget",
    "[id^=\"taboola\"]",
    "[id^=\"outbrain\"]",
    ".social-share-sticky",
    ".newsletter-popup",
    ".cookie-consent-banner ~ .ads",
];

/// Поля рекламы, которые вырезаются из ответов плеера и ленты.
pub const DEFAULT_AD_FIELDS: &[&str] = &[
    "adPlacements",
    "adSlots",
    "playerAds",
    "pausedAdBreakingPlaylist",
    "adBreakHeartbeatParams",
    "adServingData",
    "instreamAdConfig",
    "adParams",
    "adQueryParams",
    "adTagParameters",
    "adBreakParams",
    "adBreakConfig",
    "adBreakServiceParams",
    "adSlotMetadata",
    "adLayoutMetadata",
    "adSlotAndLayoutMetadata",
    "playerAdParams",
    "adClientParams",
    "adSignalsInfo",
    "adThrottled",
    "adSafetyReason",
];

/// Ключи рекламных рендереров в ответах ленты, поиска и рекомендаций.
pub const DEFAULT_AD_RENDERERS: &[&str] = &[
    "adSlotRenderer",
    "adSlotAndLayoutMetadata",
    "displayAdRenderer",
    "promotedSparklesWebRenderer",
    "promotedSparklesTextSearchRenderer",
    "compactPromotedVideoRenderer",
    "promotedVideoRenderer",
    "inFeedAdLayoutRenderer",
    "bannerPromoRenderer",
    "statementBannerRenderer",
    "carouselAdRenderer",
    "inlineSurveyRenderer",
    "videoMastheadAdV3Renderer",
    "mastheadAdV3Renderer",
    "primetimePromoRenderer",
    "brandVideoShelfRenderer",
    "brandVideoSingletonRenderer",
    "adBlockerDetectionRenderer",
];

const DEFAULT_YT_PATHS: &[(&str, &str)] = &[
    ("youtube.com", "/api/stats/ads"),
    ("youtube.com", "/api/stats/ad"),
    ("youtube.com", "/pagead/"),
    ("youtube.com", "/ptracking"),
    ("youtube.com", "/get_midroll_info"),
    ("youtube.com", "/youtubei/v1/ads"),
    ("youtube.com", "/youtubei/v1/player/ad"),
    ("youtube-nocookie.com", "/pagead/"),
    ("youtube-nocookie.com", "/ptracking"),
];

/// Обновляемый набор правил. Файл лежит в профиле и может обновляться
/// без выпуска новой версии браузера.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Rules {
    pub version: String,
    pub updated: u64,
    pub ad_fields: Vec<String>,
    pub ad_renderers: Vec<String>,
    pub cosmetic: Vec<String>,
    pub blocked_hosts: Vec<String>,
    pub youtube_paths: Vec<(String, String)>,
    /// SHA-256 канонического JSON без самого поля sha256.
    pub sha256: String,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            version: "2026.11.27".to_string(),
            updated: crate::storage::now(),
            ad_fields: DEFAULT_AD_FIELDS.iter().map(|s| s.to_string()).collect(),
            ad_renderers: DEFAULT_AD_RENDERERS.iter().map(|s| s.to_string()).collect(),
            cosmetic: COSMETIC_SELECTORS.iter().map(|s| s.to_string()).collect(),
            blocked_hosts: BLOCKED_HOSTS.iter().map(|s| s.to_string()).collect(),
            youtube_paths: DEFAULT_YT_PATHS
                .iter()
                .map(|(h, p)| (h.to_string(), p.to_string()))
                .collect(),
            sha256: String::new(),
        }
    }
}

static RULES: OnceLock<RwLock<Rules>> = OnceLock::new();

fn rules_cell() -> &'static RwLock<Rules> {
    RULES.get_or_init(|| RwLock::new(Rules::default()))
}

/// Текущий снимок правил (копия под блокировкой чтения).
pub fn snapshot() -> Rules {
    rules_cell()
        .read()
        .map(|r| r.clone())
        .unwrap_or_else(|_| Rules::default())
}

fn canonical(r: &Rules) -> String {
    let mut c = r.clone();
    c.sha256.clear();
    serde_json::to_string(&c).unwrap_or_default()
}

fn hash_rules(r: &Rules) -> String {
    let mut h = Sha256::new();
    h.update(canonical(r).as_bytes());
    format!("{:x}", h.finalize())
}

/// Проверяет, что sha256 в файле совпадает с содержимым.
pub fn verify(r: &Rules) -> bool {
    let h = r.sha256.trim();
    !h.is_empty() && hash_rules(r).eq_ignore_ascii_case(h)
}

pub fn rules_path() -> PathBuf {
    crate::storage::data_dir().join("adblock-rules.json")
}

fn state_path() -> PathBuf {
    crate::storage::data_dir().join("adblock-rules-state.json")
}

#[derive(Serialize, Deserialize, Default)]
struct RulesState {
    last_check: u64,
    last_error: String,
}

fn read_state() -> RulesState {
    std::fs::read_to_string(state_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn write_state(s: &RulesState) {
    if let Ok(t) = serde_json::to_string_pretty(s) {
        let path = state_path();
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, t).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

pub fn last_check() -> u64 {
    read_state().last_check
}

pub fn last_error() -> String {
    read_state().last_error
}

pub fn set_last_error(e: &str) {
    let mut s = read_state();
    s.last_error = e.to_string();
    write_state(&s);
}

/// Пора ли проверять обновление правил (раз в сутки).
pub fn update_due() -> bool {
    let last = last_check();
    last == 0 || crate::storage::now().saturating_sub(last) >= 86_400
}

/// Загружает правила из профиля. Битый или чужой файл заменяется встроенными.
pub fn init() {
    let path = rules_path();
    let loaded = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<Rules>(&s).ok())
        .filter(|r| verify(r));
    let r = match loaded {
        Some(r) => r,
        None => {
            if path.exists() {
                crate::logging::warn("adblock: файл правил повреждён, использую встроенные");
            }
            let mut d = Rules::default();
            d.sha256 = hash_rules(&d);
            let _ = save_rules(&d);
            d
        }
    };
    if let Ok(mut w) = rules_cell().write() {
        *w = r;
    }
}

pub fn save_rules(r: &Rules) -> std::io::Result<()> {
    let mut c = r.clone();
    c.sha256 = hash_rules(&c);
    let s = serde_json::to_string_pretty(&c)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    let path = rules_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, s)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Скачивает и проверяет новые правила. При ошибке текущие правила не меняются,
/// но время попытки записывается, чтобы не дёргать сервер при каждом запуске.
pub fn check_update(url: &str) -> Result<Rules, String> {
    let res = fetch_rules(url);
    let mut st = read_state();
    st.last_check = crate::storage::now();
    match &res {
        Ok(_) => st.last_error.clear(),
        Err(e) => st.last_error = e.clone(),
    }
    write_state(&st);
    res
}

fn fetch_rules(url: &str) -> Result<Rules, String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("Источник правил не задан.".to_string());
    }
    let resp = ureq::get(url)
        .set("User-Agent", "ORVYN-adblock")
        .timeout(Duration::from_secs(10))
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("Сервер правил ответил кодом {code}"),
            other => format!("Нет связи с сервером правил: {other}"),
        })?;
    let text = resp
        .into_string()
        .map_err(|e| format!("Не смог прочитать правила: {e}"))?;
    let r: Rules = serde_json::from_str(&text)
        .map_err(|e| format!("Неверный JSON правил: {e}"))?;
    if r.version.trim().is_empty() {
        return Err("В правилах нет версии.".to_string());
    }
    if !verify(&r) {
        return Err("Хеш правил не совпадает.".to_string());
    }
    save_rules(&r).map_err(|e| format!("Не смог сохранить правила: {e}"))?;
    if let Ok(mut w) = rules_cell().write() {
        *w = r.clone();
    }
    Ok(r)
}

/// Публичный источник списка EasyList. Файл не входит в поставку: ORVYN
/// скачивает его только по явной команде пользователя и хранит производные
/// правила в профиле. Условия использования — на сайте источника.
pub const EASYLIST_URL: &str = "https://easylist.to/easylist/easylist.txt";

/// Импорт локального списка в формате EasyList/uBlock (подмножество:
/// сетевые `||host^` и общие косметические `##selector`).
pub fn import_filter_file(path: &std::path::Path) -> Result<Rules, String> {
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("Не смог открыть файл фильтров: {e}"))?;
    if meta.len() > 12 * 1024 * 1024 {
        return Err("Файл фильтров больше 12 МБ.".to_string());
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("Не смог прочитать файл фильтров: {e}"))?;
    import_filter_text(&text)
}

/// Скачивает список EasyList/uBlock и вливает поддерживаемые правила
/// в текущий набор. Сеть — только по кнопке, не в фоне.
pub fn import_filter_url(url: &str) -> Result<Rules, String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("Адрес списка фильтров не задан.".to_string());
    }
    let resp = ureq::get(url)
        .set("User-Agent", "ORVYN-adblock")
        .timeout(Duration::from_secs(20))
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("Сервер фильтров ответил кодом {code}"),
            other => format!("Нет связи с сервером фильтров: {other}"),
        })?;
    let text = resp
        .into_string()
        .map_err(|e| format!("Не смог прочитать список фильтров: {e}"))?;
    if text.len() > 12 * 1024 * 1024 {
        return Err("Список фильтров больше 12 МБ.".to_string());
    }
    import_filter_text(&text)
}

/// Разбирает текст EasyList/uBlock и сохраняет объединённые правила.
/// Понимает `||host^` (включая опции `$...`) и общие `##selector`.
/// Доменные косметические правила и scriptlet-ы `##+js(...)` пропускаются:
/// для них нужен отдельный движок привязки к сайту.
pub fn import_filter_text(text: &str) -> Result<Rules, String> {
    let mut r = snapshot();
    let (hosts, cosmetic) = merge_filter_list(text, &mut r);
    if hosts == 0 && cosmetic == 0 {
        return Err("В списке нет новых поддерживаемых правил EasyList/uBlock.".to_string());
    }
    r.version = format!("uBO/EasyList: +{hosts} доменов, +{cosmetic} селекторов");
    r.updated = crate::storage::now();
    // save_rules пишет копию с пересчитанным хешем; в памяти он тоже должен
    // совпадать, иначе verify(snapshot()) ложно провалится до перезапуска.
    r.sha256 = hash_rules(&r);
    save_rules(&r).map_err(|e| format!("Не смог сохранить фильтры: {e}"))?;
    if let Ok(mut w) = rules_cell().write() {
        *w = r.clone();
    }
    Ok(r)
}

fn merge_filter_list(text: &str, r: &mut Rules) -> (usize, usize) {
    let mut host_set: HashSet<String> = r
        .blocked_hosts
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .filter(|h| !h.is_empty())
        .collect();
    let mut cos_set: HashSet<String> = r.cosmetic.iter().cloned().collect();
    let (mut added_hosts, mut added_cosmetic) = (0usize, 0usize);
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty()
            || line.starts_with('!')
            || line.starts_with('[')
            || line.starts_with("@@")
            || line.starts_with("#@#")
            || line.starts_with("#?#")
        {
            continue;
        }
        if let Some(pos) = line.find("##") {
            // Доменные правила (`site.com##.ad`) пока не поддерживаются.
            if pos != 0 {
                continue;
            }
            let sel = line[2..].trim();
            // 300 селекторов — предел, после которого querySelectorAll на
            // каждой мутации DOM начинает заметно тормозить страницы.
            if !valid_cosmetic(sel) || cos_set.len() >= 300 {
                continue;
            }
            if cos_set.insert(sel.to_string()) {
                added_cosmetic += 1;
            }
            continue;
        }
        let Some(rest) = line.strip_prefix("||") else { continue };
        let end = rest
            .find(|c: char| c == '^' || c == '/' || c == '$' || c == '|' || c == '?' || c == ':')
            .unwrap_or(rest.len());
        let host = rest[..end]
            .trim()
            .trim_start_matches("*.")
            .trim_end_matches('.')
            .to_ascii_lowercase();
        // Каждый домен превращается в два фильтра WebView2 при создании
        // вкладки. 3000 — компромисс: заметно расширяет EasyList, но не
        // добавляет сотни миллисекунд к открытию каждой вкладки.
        if !valid_filter_host(&host) || host_set.len() >= 3000 {
            continue;
        }
        if host_set.insert(host) {
            added_hosts += 1;
        }
    }
    r.blocked_hosts = host_set.into_iter().collect();
    r.blocked_hosts.sort();
    r.cosmetic = cos_set.into_iter().collect();
    r.cosmetic.sort();
    (added_hosts, added_cosmetic)
}

fn valid_filter_host(host: &str) -> bool {
    if host.len() < 4 || host.len() > 253 || !host.contains('.') {
        return false;
    }
    if host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}

fn valid_cosmetic(sel: &str) -> bool {
    if sel.is_empty() || sel.len() > 200 {
        return false;
    }
    let Some(first) = sel.chars().next() else { return false };
    if !(first == '.' || first == '#' || first == '[' || first.is_ascii_alphabetic()) {
        return false;
    }
    // Никаких scriptlet-ов, CSS-блоков и нестандартных расширений.
    sel.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(
                c,
                ' ' | '.' | '#' | '[' | ']' | '=' | '^' | '$' | '*' | '|' | '_' | '-'
                    | '"' | '\'' | ':' | '(' | ')' | ',' | '>' | '+' | '~'
            )
    })
}

fn split_url(u: &str) -> (String, String) {
    let lower = u.trim().to_ascii_lowercase();
    let rest = match lower.find("://") {
        Some(i) => &lower[i + 3..],
        None => lower.as_str(),
    };
    let end = rest
        .find(|c| c == '/' || c == '?' || c == '#')
        .unwrap_or(rest.len());
    let hostport = &rest[..end];
    let host = hostport.rsplit('@').next().unwrap_or(hostport);
    let host = host.split(':').next().unwrap_or(host).trim_end_matches('.');
    let path = if end < rest.len() {
        rest[end..]
            .split(|c| c == '?' || c == '#')
            .next()
            .unwrap_or("")
    } else {
        ""
    };
    (host.to_string(), path.to_string())
}

fn block_with(r: &Rules, url: &str) -> bool {
    let (host, path) = split_url(url);
    if host.is_empty() {
        return false;
    }
    for d in &r.blocked_hosts {
        let d = d.trim().to_ascii_lowercase();
        if !d.is_empty() && (host == d || host.ends_with(&format!(".{d}"))) {
            return true;
        }
    }
    for (h, frag) in &r.youtube_paths {
        let h = h.trim().to_ascii_lowercase();
        let frag = frag.to_ascii_lowercase();
        if !h.is_empty()
            && !frag.is_empty()
            && (host == h || host.ends_with(&format!(".{h}")))
            && path.contains(&frag)
        {
            return true;
        }
    }
    false
}

pub fn should_block(url: &str) -> bool {
    match rules_cell().read() {
        Ok(r) => block_with(&r, url),
        Err(_) => false,
    }
}

fn pwstr_text(p: windows::core::PWSTR) -> String {
    if p.is_null() {
        String::new()
    } else {
        unsafe { p.to_string().unwrap_or_default() }
    }
}

/// Сетевой слой WebView2: отдаёт 403 на рекламные и трекинговые запросы.
/// Вызывается один раз при создании контентного WebView.
pub fn attach_network_filter(wv: &wry::WebView, enabled: Arc<AtomicBool>) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
    };
    use webview2_com::WebResourceRequestedEventHandler;
    use windows::core::{Interface, HSTRING, PWSTR};
    use wry::WebViewExtWindows;

    let Ok(core) = wv.webview().cast::<ICoreWebView2>() else {
        return;
    };
    let env = wv.environment();

    let mut filters = vec![
        "*://*youtube.com/*".to_string(),
        "*://*youtube-nocookie.com/*".to_string(),
        // Код .user.js забирает Rust для страницы установки. Сам WebView2
        // не должен скачивать его в свой кеш даже при отменённой навигации.
        "*://*/*.user.js*".to_string(),
    ];
    if let Ok(r) = rules_cell().read() {
        for h in &r.blocked_hosts {
            let h = h.trim();
            if h.is_empty() {
                continue;
            }
            filters.push(format!("*://*.{h}/*"));
            filters.push(format!("*://{h}/*"));
        }
    }
    for f in filters {
        let h = HSTRING::from(f);
        let _ = unsafe { core.AddWebResourceRequestedFilter(&h, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL) };
    }

    let handler = WebResourceRequestedEventHandler::create(Box::new(move |_wv, args| {
        let Some(args) = args else { return Ok(()) };
        unsafe {
            let req = args.Request()?;
            let mut uri = PWSTR::null();
            req.Uri(&mut uri)?;
            let url = pwstr_text(uri);
            if crate::userscripts_install::is_install_url(&url) {
                let reason = HSTRING::from("ORVYN userscript install");
                let headers = HSTRING::from("Content-Type: text/plain");
                let resp = env.CreateWebResourceResponse(None, 204, &reason, &headers)?;
                args.SetResponse(&resp)?;
                return Ok(());
            }
            if !enabled.load(Ordering::Relaxed) || !should_block(&url) {
                return Ok(());
            }
            let reason = HSTRING::from("Blocked by ORVYN");
            let headers = HSTRING::from("Content-Type: text/plain");
            let resp = env.CreateWebResourceResponse(None, 403, &reason, &headers)?;
            args.SetResponse(&resp)?;
        }
        Ok(())
    }));
    let mut token = 0i64;
    let _ = unsafe { core.add_WebResourceRequested(&handler, &mut token) };
}

fn sanitize_report(s: &str) -> String {
    let mut out = String::new();
    for line in s.lines() {
        let mut line_out = String::new();
        for tok in line.split_whitespace() {
            if tok.contains("://") || tok.contains('@') || tok.len() > 80 {
                line_out.push_str("<redacted> ");
            } else {
                line_out.push_str(tok);
                line_out.push(' ');
            }
        }
        out.push_str(line_out.trim_end());
        out.push('\n');
    }
    out
}

/// Сохраняет отчёт для пользователя. Адреса и длинные токены вырезаются.
pub fn write_report(extra: &str) -> Result<String, String> {
    let r = snapshot();
    let st = read_state();
    let path = crate::storage::data_dir().join(format!(
        "adblock-report-{}.txt",
        crate::storage::now()
    ));
    let mut s = String::new();
    s.push_str("ORVYN: отчёт о блокировке рекламы\n");
    s.push_str(&format!("version: {}\n", env!("CARGO_PKG_VERSION")));
    s.push_str(&format!("rules_version: {}\n", r.version));
    s.push_str(&format!("rules_updated: {}\n", r.updated));
    s.push_str(&format!("rules_hash: {}\n", r.sha256));
    s.push_str(&format!("last_check: {}\n", st.last_check));
    s.push_str(&format!("last_error: {}\n", st.last_error));
    s.push_str(&format!("blocked_hosts: {}\n", r.blocked_hosts.len()));
    s.push_str(&format!("youtube_paths: {}\n", r.youtube_paths.len()));
    s.push_str("\n--- extra ---\n");
    s.push_str(&sanitize_report(extra));
    std::fs::write(&path, s).map_err(|e| format!("Не смог записать отчёт: {e}"))?;
    Ok(path.to_string_lossy().to_string())
}

fn js_owned_list(items: &[String]) -> String {
    let parts: Vec<String> = items
        .iter()
        .map(|s| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")))
        .collect();
    format!("[{}]", parts.join(","))
}

fn js_paths(items: &[(String, String)]) -> String {
    let parts: Vec<String> = items
        .iter()
        .map(|(h, p)| {
            format!(
                "[\"{}\",\"{}\"]",
                h.replace('\\', "\\\\").replace('"', "\\\""),
                p.replace('\\', "\\\\").replace('"', "\\\"")
            )
        })
        .collect();
    format!("[{}]", parts.join(","))
}

/// Скрипт, который внедряется в каждую страницу до её загрузки.
///
/// YouTube-часть включается только для youtube.com/youtube-nocookie.com и
/// учитывает общий выключатель и исключение для конкретного сайта.
static PW_BRIDGE_SECRET: OnceLock<String> = OnceLock::new();

/// Секрет моста паролей. Живёт в замыкании внедрённого скрипта и не доступен
/// странице; без него IPC-сообщения `rb:"pw"` игнорируются.
pub fn bridge_secret() -> &'static str {
    PW_BRIDGE_SECRET.get_or_init(|| {
        let mut bytes = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    })
}

pub fn inject_script(
    settings: &crate::storage::Settings,
    sites: &[crate::storage::SiteRule],
) -> String {
    inject_script_ex(settings, sites, false)
}

/// Вариант для приватного окна: скрипты выключены, если пользователь не
/// разрешил их отдельной настройкой.
pub fn inject_script_private(
    settings: &crate::storage::Settings,
    sites: &[crate::storage::SiteRule],
) -> String {
    inject_script_ex(settings, sites, true)
}

fn inject_script_ex(
    settings: &crate::storage::Settings,
    sites: &[crate::storage::SiteRule],
    private: bool,
) -> String {
    let pw_secret = bridge_secret();
    let r = snapshot();
    let hosts = js_owned_list(&r.blocked_hosts);
    let selectors = js_owned_list(&r.cosmetic);
    let paths = js_paths(&r.youtube_paths);
    let ad_fields = js_owned_list(&r.ad_fields);
    let ad_renderers = js_owned_list(&r.ad_renderers);
    let yt_default = if settings.youtube_block_ads { "true" } else { "false" };
    let mut yt_sites = String::from("{");
    let mut first = true;
    for rule in sites {
        if !rule.host.contains("youtube") {
            continue;
        }
        if !first {
            yt_sites.push(',');
        }
        first = false;
        yt_sites.push_str(&format!(
            "\"{}\":{}",
            rule.host.replace('"', ""),
            rule.youtube
        ));
    }
    yt_sites.push('}');
    format!(
        r##"(function() {{
  if (window.__rbInjected) return;
  window.__rbInjected = true;
  // GPC/DNT: глобальный сигнал «не продавать и не делиться данными».
  // Ставим до кода страницы; если движок уже отдаёт свойство, не перетираем.
  try {{
    if (!("globalPrivacyControl" in navigator)) {{
      Object.defineProperty(navigator, "globalPrivacyControl", {{
        get: function () {{ return true; }}, configurable: true
      }});
    }}
    if (!("doNotTrack" in navigator)) {{
      Object.defineProperty(navigator, "doNotTrack", {{
        get: function () {{ return "1"; }}, configurable: true
      }});
    }}
  }} catch (e) {{}}
  var PW_SECRET = "{pw_secret}";
  // Захватываем мост до кода страницы: страница не должна подменить
  // JSON.stringify/postMessage и подсмотреть секрет или подделать действие.
  var orvynStringify = JSON.stringify;
  var orvynIpc = (function() {{
    try {{
      var fn = window.ipc && window.ipc.postMessage;
      return fn ? fn.bind(window.ipc) : null;
    }} catch (e) {{ return null; }}
  }})();
  function orvynPost(obj) {{
    try {{
      var text = orvynStringify(obj);
      if (orvynIpc) orvynIpc(text);
      else window.ipc.postMessage(text);
    }} catch (e) {{}}
  }}

  var HOSTS = {hosts};
  var SELECTORS = {selectors}.filter(function(s) {{
    // Импортированные списки могут содержать селекторы, которых нет в CSS
    // Chromium. Один такой ломает querySelectorAll и отключает всю косметику,
    // поэтому проверяем каждый на пустом фрагменте.
    try {{ document.createDocumentFragment().querySelector(s); return true; }} catch (e) {{ return false; }}
  }}).join(",");
  var PATHS = {paths};
  var YT_DEFAULT = {yt_default};
  var YT_SITES = {yt_sites};
  var blockedCount = 0;
  window.__orvynProtect = {protect};
  window.__orvynGestures = {gestures};
  // true, пока Rust держит поверх страницы UI-оверлей (панель/меню).
  window.__orvynOverlay = false;

  // Клик по контентному WebView закрывает панель, если ввод дошёл до страницы
  // раньше, чем до прозрачного backdrop хром-WebView. Первый такой клик
  // проглатываем: иначе он одновременно закрывал панель и срабатывал по
  // ссылке/рекламе под ней — отсюда «перекинуло на about:blank».
  var swallowNextClick = false;
  document.addEventListener("pointerdown", function(e) {{
    if (!e.isTrusted) return;
    // ПКМ не проглатываем: у него нет click-события, и флаг «съел бы»
    // следующий обычный клик. Оверлей всё равно закроется через rb:"pointer".
    if (window.__orvynOverlay && e.button === 0) {{
      swallowNextClick = true;
      e.preventDefault();
      e.stopImmediatePropagation();
    }}
    // Любой клик по странице забирает фокус у хром-слоя: Rust снимет
    // синюю обводку с омнибокса, чтобы она не висела поверх сайта.
    orvynPost({{ rb: "pointer", secret: PW_SECRET }});
  }}, true);
  document.addEventListener("mousedown", function(e) {{
    if (!swallowNextClick) return;
    e.preventDefault();
    e.stopImmediatePropagation();
  }}, true);
  document.addEventListener("mouseup", function(e) {{
    if (!swallowNextClick) return;
    e.preventDefault();
    e.stopImmediatePropagation();
  }}, true);
  document.addEventListener("click", function(e) {{
    if (!swallowNextClick) return;
    swallowNextClick = false;
    window.__orvynOverlay = false;
    e.preventDefault();
    e.stopImmediatePropagation();
  }}, true);

  // Рантайм-переключатель для правил «защита на этом сайте».
  // Меняется из Rust через evaluate_script, без перезагрузки страницы.
  window.__orvynProtectSet = function(on) {{
    window.__orvynProtect = !!on;
    try {{
      var st = document.getElementById("__rb_cosmetic");
      if (!on && st) st.remove();
      if (on) {{ paint(); sweep(); }}
    }} catch (e) {{}}
  }};
  window.__orvynGesturesSet = function(on) {{ window.__orvynGestures = !!on; }};

  function partsOf(u) {{
    try {{ var x = new URL(u, location.href); return [x.hostname.toLowerCase(), x.pathname.toLowerCase()]; }}
    catch (e) {{ return ["", ""]; }}
  }}
  function isBlocked(u) {{
    if (window.__orvynProtect === false) return false;
    if (!u) return false;
    var p = partsOf(u);
    var h = p[0];
    if (!h) return false;
    for (var i = 0; i < HOSTS.length; i++) {{
      var d = HOSTS[i];
      if (h === d || h.endsWith("." + d)) return true;
    }}
    for (var j = 0; j < PATHS.length; j++) {{
      var host = PATHS[j][0], frag = PATHS[j][1];
      if ((h === host || h.endsWith("." + host)) && p[1].indexOf(frag) >= 0) return true;
    }}
    return false;
  }}
  function report(u) {{
    blockedCount++;
    try {{ window.ipc.postMessage(JSON.stringify({{ rb: "blocked", host: partsOf(u)[0] }})); }} catch (e) {{}}
  }}

  // --- сетевой слой ---
  var origFetch = window.fetch;
  if (origFetch) {{
    window.fetch = function(input, init) {{
      var u = (typeof input === "string") ? input : (input && input.url) || "";
      if (isBlocked(u)) {{ report(u); return Promise.reject(new TypeError("Blocked by ORVYN")); }}
      return origFetch.apply(this, arguments);
    }};
  }}

  var origOpen = XMLHttpRequest.prototype.open;
  XMLHttpRequest.prototype.open = function(method, url) {{
    if (isBlocked(url)) {{
      report(url);
      this.__rbBlocked = true;
      return origOpen.call(this, "GET", "about:blank");
    }}
    return origOpen.apply(this, arguments);
  }};
  var origSend = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.send = function() {{
    if (this.__rbBlocked) return;
    return origSend.apply(this, arguments);
  }};

  function hookSrc(proto, prop) {{
    try {{
      var d = Object.getOwnPropertyDescriptor(proto, prop);
      if (!d || !d.set) return;
      Object.defineProperty(proto, prop, {{
        configurable: true,
        enumerable: d.enumerable,
        get: d.get,
        set: function(v) {{
          if (isBlocked(String(v))) {{ report(v); return; }}
          return d.set.call(this, v);
        }}
      }});
    }} catch (e) {{}}
  }}
  hookSrc(HTMLImageElement.prototype, "src");
  hookSrc(HTMLScriptElement.prototype, "src");
  hookSrc(HTMLIFrameElement.prototype, "src");
  hookSrc(HTMLSourceElement.prototype, "src");

  var origSetAttribute = Element.prototype.setAttribute;
  Element.prototype.setAttribute = function(name, value) {{
    if (/^(src|href)$/i.test(name) && isBlocked(String(value))) {{ report(value); return; }}
    return origSetAttribute.apply(this, arguments);
  }};

  var origWindowOpen = window.open;
  window.open = function(url) {{
    if (isBlocked(url)) {{ report(url); return null; }}
    return origWindowOpen.apply(this, arguments);
  }};

  // --- косметический слой ---
  function paint() {{
    if (window.__orvynProtect === false) return;
    if (!document.documentElement) return;
    if (document.getElementById("__rb_cosmetic")) return;
    var st = document.createElement("style");
    st.id = "__rb_cosmetic";
    st.textContent = SELECTORS + "{{display:none !important;visibility:hidden !important;height:0 !important;}}";
    document.documentElement.appendChild(st);
  }}
  function sweep() {{
    if (window.__orvynProtect === false) return;
    var nodes = document.querySelectorAll(SELECTORS);
    for (var i = 0; i < nodes.length; i++) {{
      var n = nodes[i];
      if (n && !n.__rbHide) {{ n.__rbHide = true; n.style.setProperty("display", "none", "important"); }}
    }}
  }}
  if (document.readyState === "loading") {{
    document.addEventListener("DOMContentLoaded", function() {{ paint(); sweep(); }});
  }} else {{ paint(); sweep(); }}
  try {{
    new MutationObserver(function(muts) {{
      for (var i = 0; i < muts.length; i++) {{
        if (muts[i].addedNodes && muts[i].addedNodes.length) {{ sweep(); break; }}
      }}
    }}).observe(document.documentElement || document, {{ childList: true, subtree: true }});
  }} catch (e) {{}}

  // --- YouTube: реклама не показывается ---
  function ytForHost(h) {{
    h = String(h || "").toLowerCase();
    for (var k in YT_SITES) {{
      if (Object.prototype.hasOwnProperty.call(YT_SITES, k) && (h === k || h.endsWith("." + k))) {{
        return !!YT_SITES[k];
      }}
    }}
    return YT_DEFAULT;
  }}
  var isYT = /(^|\.)youtube(-nocookie)?\.com$/.test(location.hostname);
  var ytOn = isYT && ytForHost(location.hostname);
  window.__orvynYTEnabled = ytOn;
  if (ytOn) {{
    var AD_FIELDS = {ad_fields};
    var AD_RENDERERS = {ad_renderers};
    var AD_RENDERER_SET = {{}};
    for (var ar = 0; ar < AD_RENDERERS.length; ar++) AD_RENDERER_SET[AD_RENDERERS[ar]] = true;
    var ytSanitized = 0;
    var ytReported = false;
    function ytReport(kind) {{
      try {{ window.ipc.postMessage(JSON.stringify({{ rb: "ytad", kind: kind }})); }} catch (e) {{}}
    }}
    function isAdRenderer(v) {{
      if (!v || typeof v !== "object" || Array.isArray(v)) return false;
      for (var k in v) {{
        if (Object.prototype.hasOwnProperty.call(v, k) && AD_RENDERER_SET[k]) return true;
      }}
      return false;
    }}
    function stripAds(v, depth) {{
      if (!v || typeof v !== "object" || depth > 22) return v;
      if (Array.isArray(v)) {{
        var out = [];
        for (var i = 0; i < v.length; i++) {{
          var item = v[i];
          if (isAdRenderer(item)) continue;
          if (item && typeof item === "object" && !Array.isArray(item)) {{
            var inner = item.content || item.item || item.renderer || item.richItemRenderer || item.richSectionRenderer;
            if (isAdRenderer(inner)) continue;
            if (inner && typeof inner === "object" && (isAdRenderer(inner.content) || isAdRenderer(inner.item))) continue;
          }}
          out.push(stripAds(item, depth + 1));
        }}
        v.length = 0;
        for (var j = 0; j < out.length; j++) v.push(out[j]);
        return v;
      }}
      for (var key in v) {{
        if (!Object.prototype.hasOwnProperty.call(v, key)) continue;
        if (AD_FIELDS.indexOf(key) >= 0) {{ delete v[key]; continue; }}
        if (AD_RENDERER_SET[key]) {{ delete v[key]; continue; }}
        v[key] = stripAds(v[key], depth + 1);
      }}
      return v;
    }}
    function cleanWindowValue(name) {{
      try {{
        var existing = window[name];
        var stored = existing ? stripAds(existing, 0) : undefined;
        Object.defineProperty(window, name, {{
          configurable: true,
          enumerable: true,
          get: function() {{ return stored; }},
          set: function(v) {{
            stored = stripAds(v, 0);
            ytSanitized++;
            if (!ytReported) {{ ytReported = true; ytReport("data"); }}
          }}
        }});
      }} catch (e) {{}}
    }}
    cleanWindowValue("ytInitialPlayerResponse");
    cleanWindowValue("ytInitialData");
    cleanWindowValue("ytInitialReelWatchSequenceResponse");
    cleanWindowValue("ytInitialGuideData");

    function isYTApi(u) {{
      return typeof u === "string" && u.indexOf("youtubei/v1/") >= 0;
    }}
    function hasAdMarker(s) {{
      return s.indexOf('"adPlacements"') >= 0 || s.indexOf('"playerAds"') >= 0 ||
             s.indexOf('"adSlots"') >= 0 || s.indexOf('"adSlotRenderer"') >= 0 ||
             s.indexOf('"bannerPromoRenderer"') >= 0 || s.indexOf('"adBreakHeartbeatParams"') >= 0;
    }}
    function maybeCleanText(s, u) {{
      if (!isYTApi(u) || typeof s !== "string" || !hasAdMarker(s)) return s;
      try {{
        var v = JSON.parse(s);
        stripAds(v, 0);
        ytSanitized++;
        if (!ytReported) {{ ytReported = true; ytReport("data"); }}
        return JSON.stringify(v);
      }} catch (e) {{ return s; }}
    }}
    function maybeCleanValue(v, u) {{
      if (!isYTApi(u) || !v || typeof v !== "object") return v;
      try {{
        stripAds(v, 0);
        ytSanitized++;
        if (!ytReported) {{ ytReported = true; ytReport("data"); }}
      }} catch (e) {{}}
      return v;
    }}

    var origJson = Response.prototype.json;
    if (origJson) {{
      Response.prototype.json = function() {{
        var self = this;
        return origJson.apply(this, arguments).then(function(v) {{ return maybeCleanValue(v, self.url); }});
      }};
    }}
    var origText = Response.prototype.text;
    if (origText) {{
      Response.prototype.text = function() {{
        var self = this;
        return origText.apply(this, arguments).then(function(s) {{ return maybeCleanText(s, self.url); }});
      }};
    }}
    try {{
      ["responseText", "response"].forEach(function(prop) {{
        var d = Object.getOwnPropertyDescriptor(XMLHttpRequest.prototype, prop);
        if (!d || !d.get) return;
        Object.defineProperty(XMLHttpRequest.prototype, prop, {{
          configurable: true, enumerable: d.enumerable,
          get: function() {{
            var v = d.get.call(this);
            var u = "";
            try {{ u = this.responseURL || ""; }} catch (e) {{}}
            return typeof v === "string" ? maybeCleanText(v, u) : maybeCleanValue(v, u);
          }}
        }});
      }});
    }} catch (e) {{}}

    var origParse = JSON.parse;
    JSON.parse = function(text, reviver) {{
      var v = origParse.apply(this, arguments);
      if (typeof text === "string" && text.length < 6000000 && hasAdMarker(text)) {{
        try {{
          stripAds(v, 0);
          ytSanitized++;
          if (!ytReported) {{ ytReported = true; ytReport("data"); }}
        }} catch (e) {{}}
      }}
      return v;
    }};

    var SKIP_BTNS = [".ytp-ad-skip-button", ".ytp-ad-skip-button-modern", ".ytp-skip-ad-button",
                     ".ytp-ad-skip-button-container button", ".ytp-ad-overlay-close-button",
                     ".ytp-ad-survey-answer-button", ".ytp-ad-survey-answers .ytp-ad-survey-answer-button",
                     ".ytp-ad-skip-button-slot button"];
    var AD_UI = ["#player-ads", "#masthead-ad", "#offer-module", ".ytp-ad-overlay-container",
                 ".ytp-ad-image-overlay", ".ytp-ad-text-overlay", ".ytp-ad-overlay-slot",
                 ".ytp-ad-player-overlay", ".ytp-ad-player-overlay-layout", ".ytp-ad-progress-list",
                 ".ytp-featured-product", ".ytp-suggested-action", ".ytp-ad-module",
                 ".ytp-ad-text", ".ytp-ad-duration-remaining", ".ytp-ad-badge",
                 ".ytp-ad-preview-container", ".ytp-ad-skip-button-container",
                 ".ytp-ad-overlay-close-container",
                 "ytd-display-ad-renderer", "ytd-promoted-sparkles-web-renderer",
                 "ytd-promoted-sparkles-text-search-renderer", "ytd-compact-promoted-video-renderer",
                 "ytd-ad-slot-renderer", "ytd-in-feed-ad-layout-renderer",
                 "ytd-banner-promo-renderer", "ytd-statement-banner-renderer",
                 "ytd-engagement-panel-section-list-renderer[target-id*=ads]",
                 "ytd-rich-item-renderer:has(ytd-ad-slot-renderer)",
                 "ytd-rich-section-renderer:has(ytd-statement-banner-renderer)",
                 "ytd-inline-survey-renderer", "ytd-carousel-ad-renderer",
                 "ytd-promoted-video-renderer", "ytd-video-masthead-ad-v3-renderer",
                 "ytd-primetime-promo-renderer", "ytd-brand-video-shelf-renderer",
                 "ytd-brand-video-singleton-renderer", "ytd-companion-slot-renderer",
                 "ytd-action-companion-ad-renderer",
                 "ytd-enforcement-message-view-model",
                 "tp-yt-paper-dialog:has(ytd-enforcement-message-view-model)"];
    function ytStyle() {{
      if (!window.__orvynYTEnabled) return;
      if (!document.documentElement || document.getElementById("__rb_yt")) return;
      var st = document.createElement("style");
      st.id = "__rb_yt";
      st.textContent = AD_UI.join(",") + "{{display:none !important;}}";
      document.documentElement.appendChild(st);
    }}
    function killEnforcement() {{
      var nodes = document.querySelectorAll("ytd-enforcement-message-view-model");
      for (var i = 0; i < nodes.length; i++) {{
        var n = nodes[i];
        var dlg = n.closest ? n.closest("tp-yt-paper-dialog, ytd-popup-container") : null;
        if (dlg) dlg.remove(); else n.remove();
      }}
      var backdrop = document.querySelector("tp-yt-iron-overlay-backdrop.opened");
      if (backdrop) backdrop.classList.remove("opened");
    }}
    var adTimer = null;
    var adBusy = false;
    var adReported = false;
    var prevRate = 1;
    var prevMuted = null;
    var prevPaused = null;
    function startAdTimer() {{
      if (adTimer === null) adTimer = setInterval(ytTick, 250);
    }}
    function stopAdTimer() {{
      if (adTimer !== null) {{ clearInterval(adTimer); adTimer = null; }}
    }}
    function ytTick() {{
      if (!window.__orvynYTEnabled) {{ stopAdTimer(); return; }}
      killEnforcement();
      var player = document.querySelector(".html5-video-player");
      if (!player) {{ stopAdTimer(); return; }}
      var v = player.querySelector("video");
      var ad = player.classList.contains("ad-showing") || player.classList.contains("ad-interrupting") ||
               !!player.querySelector(".ytp-ad-player-overlay, .ytp-ad-overlay-container, .ytp-ad-module");
      if (ad) {{
        startAdTimer();
        if (!adReported) {{ adReported = true; ytReport("skip"); }}
        for (var i = 0; i < SKIP_BTNS.length; i++) {{
          var bs = player.querySelectorAll(SKIP_BTNS[i]);
          for (var j = 0; j < bs.length; j++) {{ try {{ bs[j].click(); }} catch (e) {{}} }}
        }}
        if (v) {{
          if (!adBusy) {{
            adBusy = true;
            try {{ prevMuted = v.muted; v.muted = true; }} catch (e) {{}}
            try {{ prevRate = v.playbackRate || 1; v.playbackRate = 16; }} catch (e) {{}}
            try {{ prevPaused = v.paused; }} catch (e) {{}}
          }}
          if (isFinite(v.duration) && v.duration > 0) {{
            try {{ if (v.duration - v.currentTime > 0.15) v.currentTime = v.duration; }} catch (e) {{}}
          }}
        }}
      }} else if (adBusy) {{
        adBusy = false;
        adReported = false;
        stopAdTimer();
        try {{ if (v && prevMuted !== null) v.muted = prevMuted; }} catch (e) {{}}
        try {{ if (v) v.playbackRate = prevRate || 1; }} catch (e) {{}}
        try {{
          if (v && prevPaused === false && v.paused) {{
            var pr = v.play();
            if (pr && pr.catch) pr.catch(function() {{}});
          }}
        }} catch (e) {{}}
        prevMuted = null;
        prevRate = 1;
        prevPaused = null;
      }}
    }}
    function ytWatch() {{
      var player = document.querySelector(".html5-video-player");
      if (!player || player.__orvynYT) return;
      player.__orvynYT = true;
      try {{
        new MutationObserver(ytTick).observe(player, {{ attributes: true, attributeFilter: ["class", "style"] }});
      }} catch (e) {{}}
      ytTick();
    }}
    function ytNav() {{
      ytStyle();
      ytWatch();
      ytTick();
      killEnforcement();
      try {{
        if (window.ytInitialPlayerResponse) stripAds(window.ytInitialPlayerResponse, 0);
        if (window.ytInitialData) stripAds(window.ytInitialData, 0);
      }} catch (e) {{}}
    }}
    document.addEventListener("DOMContentLoaded", ytNav, {{ once: true }});
    window.addEventListener("yt-navigate-finish", ytNav, true);
    document.addEventListener("yt-navigate-finish", ytNav, true);
    document.addEventListener("yt-page-data-updated", ytNav, true);
    document.addEventListener("yt-page-data-fetched", ytNav, true);
    if (document.readyState !== "loading") {{ ytNav(); }}
  }}

  // --- жесты правой кнопкой мыши ---
  var gx = 0, gy = 0, gdown = false, gmoved = false, gmenu = false;
  document.addEventListener("mousedown", function(e) {{
    if (window.__orvynGestures === false || e.button !== 2) return;
    gx = e.clientX; gy = e.clientY; gdown = true; gmoved = false; gmenu = false;
  }}, true);
  document.addEventListener("mousemove", function(e) {{
    if (!gdown) return;
    // Кнопку могли отпустить вне окна: тогда mouseup не придёт и жест
    // сработал бы на следующем обычном ПКМ. Состояние сбрасываем по маске.
    if ((e.buttons & 2) === 0) {{ gdown = false; gmoved = false; return; }}
    if (window.__orvynGestures === false) return;
    if (Math.abs(e.clientX - gx) > 28 || Math.abs(e.clientY - gy) > 28) gmoved = true;
  }}, true);
  document.addEventListener("contextmenu", function(e) {{
    // ПКМ не порождает click: если флаг остался от левого клика,
    // снимаем его здесь, иначе следующий клик по странице пропадёт.
    if (swallowNextClick) {{ swallowNextClick = false; window.__orvynOverlay = false; }}
    // Меню после выполненного жеста не показываем: иначе оно всплывает
    // поверх страницы сразу после навигации назад/вперёд.
    if (gmenu) {{ gmenu = false; e.preventDefault(); e.stopImmediatePropagation(); return; }}
    if (window.__orvynGestures === false) return;
    if (gmoved) {{ e.preventDefault(); e.stopImmediatePropagation(); }}
  }}, true);
  document.addEventListener("mouseup", function(e) {{
    if (!e.isTrusted) return;
    if (e.button !== 2 || !gdown) return;
    gdown = false;
    if (window.__orvynGestures === false || !gmoved) {{ gmoved = false; return; }}
    var dx = e.clientX - gx, dy = e.clientY - gy;
    var action = "";
    if (Math.abs(dx) > Math.abs(dy)) action = dx < 0 ? "back" : "forward";
    else action = dy < 0 ? "top" : "bottom";
    gmoved = false;
    gmenu = true;
    // contextmenu приходит сразу после mouseup; страховка на случай,
    // если браузер его не пришлёт.
    setTimeout(function() {{ gmenu = false; }}, 500);
    orvynPost({{ rb: "gesture", action: action, secret: PW_SECRET }});
  }}, true);
  window.addEventListener("blur", function() {{ gdown = false; gmoved = false; }}, true);

  // --- полноэкранный элемент (видео YouTube и т.п.): убираем хром-бар,
  // чтобы не было чёрных рамок, как в других браузерах ---
  try {{
    document.addEventListener("fullscreenchange", function(e) {{
      if (!e.isTrusted) return;
      var on = !!document.fullscreenElement;
      if (window.__orvynVideoFullscreen !== on) {{
        window.__orvynVideoFullscreen = on;
        orvynPost({{ rb: "fullscreen", on: on, secret: PW_SECRET }});
      }}
    }}, true);
  }} catch (e) {{}}

  // --- активные камеры/микрофоны/демонстрация экрана: не даём выгрузить вкладку ---
  try {{
    if (!window.__orvynMediaPatched && navigator.mediaDevices) {{
      window.__orvynMediaPatched = true;
      window.__orvynMediaStreams = 0;
      var wrapStream = function(s) {{
        try {{
          window.__orvynMediaStreams++;
          var done = false;
          var dec = function() {{
            if (done) return;
            done = true;
            window.__orvynMediaStreams = Math.max(0, (window.__orvynMediaStreams || 1) - 1);
          }};
          s.getTracks().forEach(function(tr) {{
            tr.addEventListener("ended", function() {{
              if (s.getTracks().every(function(x) {{ return x.readyState === "ended"; }})) dec();
            }});
          }});
          s.addEventListener("inactive", dec);
        }} catch (e) {{}}
        return s;
      }};
      var gum = navigator.mediaDevices.getUserMedia && navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
      if (gum) navigator.mediaDevices.getUserMedia = function(c) {{ return gum(c).then(wrapStream); }};
      var gdm = navigator.mediaDevices.getDisplayMedia && navigator.mediaDevices.getDisplayMedia.bind(navigator.mediaDevices);
      if (gdm) navigator.mediaDevices.getDisplayMedia = function(c) {{ return gdm(c).then(wrapStream); }};
    }}
  }} catch (e) {{}}

  // --- пользовательские скрипты (замена расширениям) ---
  {userscripts}
  {passwords}

  // --- горячие клавиши ---
  document.addEventListener("keydown", function(e) {{
    // Синтетический keydown из кода страницы не должен управлять браузером.
    if (!e.isTrusted) return;
    var k = e.key ? e.key.toLowerCase() : "";
    // Сочетания — по физической клавише: в русской раскладке T даёт "е",
    // и Ctrl+T/Ctrl+W/Ctrl+L не доходили до Rust.
    var code = e.code || "";
    if (/^Key[A-Z]$/.test(code)) k = code.slice(3).toLowerCase();
    else if (/^Digit[0-9]$/.test(code)) k = code.slice(5);
    else if (code === "Minus" || code === "NumpadSubtract") k = "-";
    else if (code === "Equal" || code === "NumpadAdd") k = "+";
    // Escape сообщает Rust: в F11 он выходит из полноэкранного режима,
    // иначе закрывает панель/подсказки. Клавишу у страницы не отбираем.
    if (k === "escape") {{
      if (e.shiftKey) {{
        e.preventDefault();
        e.stopPropagation();
        orvynPost({{ rb: "key", combo: "shift+escape", secret: PW_SECRET }});
        return;
      }}
      orvynPost({{ rb: "escape", secret: PW_SECRET }});
      return;
    }}
    // Меню клавиатурой: Shift+F10 и клавиша Menu (Firefox открывает его
    // у выделения/поля ввода). WebView2 для клавиатуры событие не шлёт.
    if ((k === "f10" && e.shiftKey) || k === "contextmenu") {{
      e.preventDefault();
      e.stopPropagation();
      var cx = 12, cy = 12;
      try {{
        var sel = window.getSelection();
        if (sel && sel.rangeCount && !sel.isCollapsed) {{
          var rr = sel.getRangeAt(0).getBoundingClientRect();
          cx = Math.round(rr.left); cy = Math.round(rr.bottom + 4);
        }} else if (document.activeElement && document.activeElement.getBoundingClientRect) {{
          var ar = document.activeElement.getBoundingClientRect();
          cx = Math.round(ar.left + 8); cy = Math.round(ar.bottom + 4);
        }}
        if (cx < 4) cx = 4;
        if (cy < 4) cy = 4;
      }} catch (err) {{}}
      var ae = document.activeElement;
      var ed = !!(ae && (ae.tagName === "INPUT" || ae.tagName === "TEXTAREA" || ae.isContentEditable));
      var st = "";
      var link = "";
      try {{
        var s2 = window.getSelection();
        st = s2 ? String(s2) : "";
        var an = s2 && s2.anchorNode;
        var ne = an && (an.nodeType === 1 ? an : an.parentElement);
        var aa = ne && ne.closest ? ne.closest("a[href]") : null;
        if (aa) link = aa.href;
      }} catch (err) {{}}
      orvynPost({{ rb: "ctxkey", x: cx, y: cy, editable: ed, sel: st,
                  link: link, kind: st ? 2 : 0, secret: PW_SECRET }});
      return;
    }}
    var combo = "";
    if (e.ctrlKey) combo += "ctrl+";
    if (e.altKey) combo += "alt+";
    if (e.shiftKey) combo += "shift+";
    combo += k;
    var known = ["ctrl+t","ctrl+w","ctrl+l","ctrl+r","ctrl+d","ctrl+tab","ctrl+shift+tab",
                 "ctrl+shift+i","alt+arrowleft","alt+arrowright","alt+home","f5",
                 "ctrl+equal","ctrl+-","ctrl+0","ctrl+shift+t","ctrl+shift+n",
                 "ctrl+shift+d","ctrl+f","ctrl+m","ctrl+shift+m","ctrl+shift+a","ctrl+shift+b",
                 "ctrl+shift+l","alt+a","ctrl++","ctrl+=","f11"];
    if (known.indexOf(combo) >= 0) {{
      e.preventDefault();
      e.stopPropagation();
      orvynPost({{ rb: "key", combo: combo, secret: PW_SECRET }});
    }}
  }}, true);

  // --- ссылки с target=_blank открываем как вкладки ---
  document.addEventListener("click", function(e) {{
    if (!e.isTrusted) return;
    var a = e.target && e.target.closest ? e.target.closest("a") : null;
    if (!a) return;
    var href = a.getAttribute("href");
    if (a.target === "_blank" && href && href.indexOf("javascript:") !== 0) {{
      e.preventDefault();
      orvynPost({{ rb: "newtab", url: a.href, secret: PW_SECRET }});
    }}
  }}, true);
}})();
{winter}
"##,
        winter = crate::winter::light_js(settings),
        hosts = hosts,
        selectors = selectors,
        paths = paths,
        ad_fields = ad_fields,
        ad_renderers = ad_renderers,
        yt_default = yt_default,
        yt_sites = yt_sites,
        protect = if settings.protection_on { "true" } else { "false" },
        gestures = if settings.mouse_gestures { "true" } else { "false" },
        userscripts = crate::userscripts::inject_js(settings, &pw_secret, private),
        passwords = include_str!("../assets/passwords.js"),
        pw_secret = pw_secret,
    )
}


/// Папка с пользовательскими скриптами — наш аналог расширений.
/// У профиля по умолчанию это прежняя `%APPDATA%\Orvyn\userscripts`.
pub fn userscript_dir() -> std::path::PathBuf {
    crate::storage::profile_dir(&crate::storage::current_profile()).join("userscripts")
}

const README: &str = "Сюда можно класть свои скрипты для сайтов — это замена расширениям.\n\n\
Файлы с расширением .js выполняются на каждой странице до её загрузки\n\
(как content script в Chrome). Порядок — по имени файла.\n\n\
Уже положены:\n\
  music-region.js      — кнопка «Регион» на музыкальных сайтах: открывает\n\
                         страницу через прокси из настроек ORVYN;\n\
  music-background.js  — музыка продолжает играть в фоновой вкладке.\n\n\
Пример своего скрипта: my-youtube.js\n\
------------------------------------------------------------\n\
(function () {\n\
\x20 // убрать предложение подписаться\n\
\x20 const kill = () => document.querySelectorAll('.ytp-pause-overlay').forEach(n => n.remove());\n\
\x20 setInterval(kill, 1000);\n\
})();\n\n\
После добавления файла перезапусти браузер (скрипты вшиваются при старте).\n";

const MUSIC_REGION_JS: &str = r##"/* ORVYN: кнопка «Регион» на музыкальных сайтах.
   Открывает текущую страницу в отдельной вкладке через прокси из настроек.
   Если прокси не настроен, ORVYN откроет панель «Музыка» с полями. */
(function () {
  var host = location.hostname.replace(/^www\./, "").toLowerCase();
  var music = /(^|\.)(soundcloud\.com|music\.yandex\.(ru|com|kz|by|uz)|music\.youtube\.com|open\.spotify\.com|deezer\.com|bandcamp\.com|audiomack\.com|music\.apple\.com|radio\.garden|zvuk\.com|tidal\.com)$/.test(host) ||
    ((host === "vk.com" || /\.vk\.com$/.test(host)) && /^\/(audio|music)/.test(location.pathname)) ||
    ((host === "yandex.ru" || host === "yandex.com") && /^\/music/.test(location.pathname));
  if (!music || document.getElementById("__orvyn_region")) return;

  var btn = document.createElement("button");
  btn.id = "__orvyn_region";
  btn.type = "button";
  btn.title = "Открыть эту страницу через прокси (обход блокировки по региону)";
  btn.style.cssText = "position:fixed;left:14px;bottom:14px;z-index:2147483647;display:flex;align-items:center;gap:8px;" +
    "font:600 12px/1 'Segoe UI',system-ui,sans-serif;padding:9px 13px;border-radius:999px;" +
    "background:rgba(10,16,25,.92);color:#bfe9ff;border:1px solid rgba(79,209,255,.35);" +
    "box-shadow:0 10px 28px rgba(0,0,0,.45);cursor:pointer;opacity:.72;backdrop-filter:blur(8px);";
  btn.innerHTML = '<span style="width:8px;height:8px;border-radius:50%;background:#4fd1ff;box-shadow:0 0 10px #4fd1ff"></span><span>Регион</span>';
  btn.onmouseenter = function () { btn.style.opacity = "1"; };
  btn.onmouseleave = function () { btn.style.opacity = ".72"; };
  btn.onclick = function () {
    try { window.ipc.postMessage(JSON.stringify({ rb: "proxytab", url: location.href })); } catch (e) {}
  };

  function place() {
    if (document.body && !document.getElementById("__orvyn_region")) document.body.appendChild(btn);
  }
  place();
  document.addEventListener("DOMContentLoaded", place);

  // Если на странице явно написано «недоступно в вашем регионе» — подсвечиваем.
  var LOCK = /(not available in your (country|region|location)|unavailable in your (country|region|location)|blocked in your country|geo.?block|недоступн\w* в ваш\w* (стране|регионе))/i;
  setTimeout(function () {
    try {
      var text = ((document.body && document.body.innerText) || "").slice(0, 30000);
      if (LOCK.test(text)) {
        btn.style.background = "linear-gradient(135deg,#4fd1ff,#8b7cff)";
        btn.style.borderColor = "transparent";
        btn.style.color = "#051018";
        btn.style.opacity = "1";
        btn.lastChild.textContent = "Регион: открыть через прокси";
      }
    } catch (e) {}
  }, 2500);
})();
"##;

const MUSIC_BACKGROUND_JS: &str = r##"/* ORVYN: музыка не встаёт на паузу, когда вкладка уходит в фон. */
(function () {
  var host = location.hostname.replace(/^www\./, "").toLowerCase();
  var music = /(^|\.)(soundcloud\.com|music\.yandex\.(ru|com|kz|by|uz)|music\.youtube\.com|open\.spotify\.com|deezer\.com|bandcamp\.com|audiomack\.com|music\.apple\.com|radio\.garden|zvuk\.com|tidal\.com)$/.test(host) ||
    ((host === "vk.com" || /\.vk\.com$/.test(host)) && /^\/(audio|music)/.test(location.pathname)) ||
    ((host === "yandex.ru" || host === "yandex.com") && /^\/music/.test(location.pathname));
  if (!music) return;
  try {
    Object.defineProperty(document, "hidden", { configurable: true, get: function () { return false; } });
    Object.defineProperty(document, "visibilityState", { configurable: true, get: function () { return "visible"; } });
  } catch (e) {}
  var guard = function (e) { e.stopImmediatePropagation(); };
  document.addEventListener("visibilitychange", guard, true);
  document.addEventListener("webkitvisibilitychange", guard, true);
})();
"##;

/// Создаёт папку скриптов и кладёт стандартные, если их ещё нет.
pub fn ensure_userscripts() {
    let dir = userscript_dir();
    let _ = std::fs::create_dir_all(&dir);
    let defaults = [
        ("README.txt", README),
        ("music-region.js", MUSIC_REGION_JS),
        ("music-background.js", MUSIC_BACKGROUND_JS),
    ];
    for (name, body) in defaults {
        let p = dir.join(name);
        if !p.exists() {
            let _ = std::fs::write(p, body);
        }
    }
}

fn js_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Все `*.js` из папки пользовательских скриптов, обёрнутые так, чтобы падение
/// одного скрипта не ломало страницу.
pub fn user_scripts() -> String {
    let dir = userscript_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else { return String::new() };
    let mut files: Vec<std::path::PathBuf> = rd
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

    let mut out = String::new();
    for f in files {
        let Ok(src) = std::fs::read_to_string(&f) else { continue };
        let name = f
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        out.push_str(&format!(
            "  try {{ (new Function({src}))(); }} catch (e) {{ console.warn(\"[userscript {name}]\", e); }}\n",
            src = js_quote(&src),
            name = name.replace('"', "'"),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> crate::storage::Settings {
        crate::storage::Settings::default()
    }

    #[test]
    fn script_is_valid_js() {
        let s = settings();
        let js = inject_script(&s, &[]);
        let p = std::env::temp_dir().join("rb_inject.js");
        std::fs::write(&p, &js).unwrap();
        println!("dumped to {}", p.display());
        assert!(js.contains("ytTick"));
        assert!(js.contains("__orvynProtectSet"));
        assert!(js.contains("window.__orvynProtect = true"));
        assert!(js.contains("globalPrivacyControl"));
        assert!(js.contains("doNotTrack"));
        assert!(js.contains("(function() {"), "braces must be unescaped for JS");
        assert!(!js.contains("@@"), "unreplaced template placeholder");
        assert!(js.contains("var YT_DEFAULT = true;"));

        let mut off = settings();
        off.protection_on = false;
        assert!(inject_script(&off, &[]).contains("window.__orvynProtect = false"));

        let mut no_yt = settings();
        no_yt.youtube_block_ads = false;
        assert!(inject_script(&no_yt, &[]).contains("var YT_DEFAULT = false"));
    }

    #[test]
    fn import_easylist_subset_merges_rules() {
        let mut r = Rules::default();
        let text = "! title\n[Adblock Plus 2.0]\n\
            ||ads.example.com^\n\
            ||tracker.example^$third-party\n\
            example.com##.sponsor\n\
            ##.promo-ad\n\
            ##+js(nowebrtc)\n\
            ##.bad{color:red}\n\
            @@||ok.example^\n\
            ||bad_host^\n";
        let (hosts, cosmetic) = merge_filter_list(text, &mut r);
        assert_eq!((hosts, cosmetic), (2, 1), "hosts={hosts} cosmetic={cosmetic}");
        assert!(r.blocked_hosts.iter().any(|h| h == "ads.example.com"));
        assert!(r.blocked_hosts.iter().any(|h| h == "tracker.example"));
        assert!(r.cosmetic.iter().any(|s| s == ".promo-ad"));
        assert!(!r.cosmetic.iter().any(|s| s == ".sponsor"));
        assert!(!r.blocked_hosts.iter().any(|h| h == "bad_host"));
    }

    #[test]
    fn bundled_rules_verify() {
        let text = include_str!("../assets/adblock-rules.json");
        let r: Rules = serde_json::from_str(text).expect("assets/adblock-rules.json must parse");
        assert!(verify(&r), "SHA-256 in assets/adblock-rules.json does not match");
        assert!(!r.blocked_hosts.is_empty());
        assert!(!r.ad_fields.is_empty());
        assert!(!r.youtube_paths.is_empty());
    }

    #[test]
    fn hash_roundtrip_and_tamper() {
        let mut r = Rules::default();
        r.sha256 = hash_rules(&r);
        assert!(verify(&r));
        r.version.push('x');
        assert!(!verify(&r), "changed rules must not verify with old hash");
        assert!(!verify(&Rules::default()), "empty hash must not verify");
    }

    #[test]
    fn blocks_known_hosts_only() {
        let r = Rules::default();
        assert!(block_with(&r, "https://ad.doubleclick.net/x.js"));
        assert!(block_with(&r, "https://www.googletagmanager.com/gtm.js"));
        assert!(block_with(
            &r,
            "https://www.youtube.com/api/stats/ads?x=1"
        ));
        assert!(!block_with(&r, "https://example.com/app.js"));
        assert!(!block_with(&r, "https://www.youtube.com/watch?v=1"));
        assert!(!block_with(&r, ""));
    }

    #[test]
    fn ad_cleaner_strips_placements() {
        let r = Rules::default();
        // Проверяем, что ключи полей действительно рекламные: по ним чистится
        // ytInitialPlayerResponse и ответы youtubei/v1/player.
        assert!(r.ad_fields.iter().any(|f| f == "adPlacements"));
        assert!(r.ad_fields.iter().any(|f| f == "playerAds"));
        assert!(r.ad_renderers.iter().any(|f| f == "adSlotRenderer"));
    }

    #[test]
    fn hotkeys_need_bridge_secret_and_trusted_events() {
        let js = inject_script(&settings(), &[]);
        assert!(js.contains("if (!e.isTrusted) return;"));
        assert!(js.contains("orvynStringify = JSON.stringify"));
        assert!(js.contains("orvynPost({ rb: \"key\""));
        assert!(js.contains("orvynPost({ rb: \"pointer\""));
        assert!(js.contains("orvynPost({ rb: \"gesture\""));
        assert!(js.contains("orvynPost({ rb: \"fullscreen\""));
        assert!(js.contains("secret: PW_SECRET"));
        // Прямой window.ipc.postMessage из обработчиков действий не используется.
        assert!(!js.contains("window.ipc.postMessage(JSON.stringify({ rb: \"key\""));
        assert!(!js.contains("window.ipc.postMessage(JSON.stringify({ rb: \"pointer\""));
    }
}
