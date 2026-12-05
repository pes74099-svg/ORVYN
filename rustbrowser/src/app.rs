use crate::{
    adblock, ai, backup, capture, cleaner, downloads, import, instance, monitor, music, search,
    security, storage, sync, update, vault, vpn,
};
use zeroize::Zeroize;

mod chrome;
mod ctx;
mod download_ui;
mod events;
mod importer;
mod install_page;
mod pages;
mod passwords;
mod scripts;
mod state;

use std::collections::{HashMap, HashSet};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Fullscreen, Icon, Window, WindowBuilder};
use tao::platform::windows::WindowExtWindows;
use windows::Win32::Foundation::{HWND, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    IsIconic, SetWindowPos, HWND_NOTOPMOST, HWND_TOPMOST, HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, WM_COPYDATA,
};
use windows::Win32::Foundation::POINT;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2Environment, ICoreWebView2Environment8, ICoreWebView2Profile2,
    ICoreWebView2Profile4, ICoreWebView2_11, ICoreWebView2_13, ICoreWebView2_16, ICoreWebView2_2,
    ICoreWebView2_3, ICoreWebView2_8, COREWEBVIEW2_BROWSING_DATA_KINDS_CACHE_STORAGE,
    COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE, COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND,
    COREWEBVIEW2_PERMISSION_KIND, COREWEBVIEW2_PERMISSION_KIND_CAMERA,
    COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION, COREWEBVIEW2_PERMISSION_KIND_MICROPHONE,
    COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS, COREWEBVIEW2_PERMISSION_STATE_ALLOW,
    COREWEBVIEW2_PERMISSION_STATE_DENY, COREWEBVIEW2_PRINT_DIALOG_KIND_SYSTEM,
};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};

// EmptyWorkingSet из psapi.h больше не вызывается: принудительный сброс
// рабочего набора живого WebView2 мог задеть TSF-контекст ctfmon.exe и
// привести к Windows fail fast. Память освобождает сам WebView2.

use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, ClearBrowsingDataCompletedHandler,
    ContextMenuRequestedEventHandler, PermissionRequestedEventHandler, ProcessFailedEventHandler,
    SetPermissionStateCompletedHandler, TrySuspendCompletedHandler,
};
use windows::core::{BOOL, Interface, PCWSTR, PWSTR};
use wry::{
    MemoryUsageLevel, NewWindowResponse, PageLoadEvent, Rect, WebContext, WebView, WebViewBuilder,
    WebViewBuilderExtWindows, WebViewExtWindows,
};

const CHROME_H: f64 = 92.0;
const TABBAR_H: f64 = 38.0;
const TOOLBAR_H: f64 = 54.0;
// Chrome 158: таб-стрип 40 + тулбар 46 (замерено по окну 1x).
const TABBAR_CHROME_H: f64 = 40.0;
const TOOLBAR_CHROME_H: f64 = 46.0;
// Firefox (Proton): таб-стрип 44 (вкладка 36 + 2*4), тулбар 40 (поле 32 + 2*4).
const TABBAR_FIREFOX_H: f64 = 44.0;
const TOOLBAR_FIREFOX_H: f64 = 40.0;
// Apple: компактная полоса вкладок и тулбар с воздухом.
const TABBAR_APPLE_H: f64 = 40.0;
const TOOLBAR_APPLE_H: f64 = 48.0;
// Helium: официальные метрики из патчей imputnet/helium/ui: полоса вкладок
// 34 px, вкладка 31 px, тулбар 34 px, кнопки 28 px, омнибокс 28 px.
const TABBAR_HELIUM_H: f64 = 34.0;
const TOOLBAR_HELIUM_H: f64 = 34.0;
const TOOLBAR_ROW_H: f64 = 88.0;
// Полоса закладок: 28px элемент + 3px воздуха сверху и снизу (см. #bookmarksbar
// и .bm в ui.html). Раньше Rust считал 32px, а CSS с 5c25986 — 34px, из-за чего
// контент начинался на 2px выше полосы.
const BOOKMARKS_H: f64 = 34.0;
/// Полоса закладок Firefox: 24px элемент + 2px воздуха сверху и снизу.
const BOOKMARKS_FIREFOX_H: f64 = 28.0;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Снимает фокус с поля ввода, включая shadow DOM и same-origin iframe.
/// Нужен перед заморозкой/выгрузкой/закрытием WebView: живой TSF-контекст
/// (ctfmon.exe) не любит, когда его text store уничтожают.
const DEFOCUS_JS: &str = r#"(() => {
  try {
    const deep = (doc) => {
      let a = doc.activeElement;
      for (let i = 0; a && i < 8; i++) {
        if (a.shadowRoot && a.shadowRoot.activeElement) a = a.shadowRoot.activeElement;
        else break;
      }
      return a;
    };
    const blur = (doc) => {
      const a = deep(doc);
      if (!a) return;
      try {
        if (a.tagName === "IFRAME" && a.contentDocument) blur(a.contentDocument);
      } catch (e) {}
      try { if (a.blur) a.blur(); } catch (e) {}
    };
    blur(document);
    const s = window.getSelection && window.getSelection();
    if (s && s.removeAllRanges) s.removeAllRanges();
  } catch (e) {}
})()"#;

/// Опрос страницы перед заморозкой/выгрузкой. Отвечает одним IPC-сообщением.
const MS_PROBE_JS: &str = r#"(() => {
  let media = false, form = false, typing = false;
  try {
    media = Array.prototype.some.call(document.querySelectorAll("video,audio"), (m) =>
      !m.paused && !m.ended && m.readyState > 2);
  } catch (e) {}
  try {
    const dirty = (el) => {
      if (!el || el.disabled || el.readOnly || el.type === "hidden") return false;
      if (el.type === "checkbox" || el.type === "radio") return el.checked !== el.defaultChecked;
      if (el.tagName === "SELECT") return el.selectedIndex > 0 && el.value !== el.defaultValue;
      return !!(el.value && el.value !== el.defaultValue);
    };
    const deepActive = (doc) => {
      let a = doc.activeElement;
      for (let i = 0; a && i < 8; i++) {
        if (a.shadowRoot && a.shadowRoot.activeElement) a = a.shadowRoot.activeElement;
        else break;
      }
      return a;
    };
    const isEdit = (el) => !!el && (el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.isContentEditable);
    const focused = !!(document.hasFocus && document.hasFocus());
    const a = deepActive(document);
    if (focused && isEdit(a)) {
      // Фокус в поле ввода держит TSF/IME-контекст. Такую вкладку нельзя
      // замораживать/выгружать: ctfmon.exe может упасть с Fail Fast.
      typing = true;
      form = a.isContentEditable ? !!(a.textContent && a.textContent.trim()) : dirty(a);
    } else if (focused && a && a.tagName === "IFRAME") {
      // Фокус мог уйти в поле внутри iframe. Для same-origin смотрим глубже,
      // для cross-origin считаем, что там может быть живой редактор.
      try {
        const d = a.contentDocument;
        if (d) {
          const b = deepActive(d);
          if (isEdit(b)) {
            typing = true;
            form = b.isContentEditable ? !!(b.textContent && b.textContent.trim()) : dirty(b);
          }
        } else {
          typing = true;
        }
      } catch (e) {
        typing = true;
      }
    }
    if (!form) {
      form = Array.prototype.some.call(document.querySelectorAll("input,textarea,select"), dirty);
    }
  } catch (e) {}
  let icon = "";
  try {
    const l = document.querySelector('link[rel~="icon"]');
    if (l && l.href) icon = l.href;
  } catch (e) {}
  if (!icon) { try { icon = location.origin + "/favicon.ico"; } catch (e) {} }
  let x = 0, y = 0;
  try { x = window.scrollX || 0; y = window.scrollY || 0; } catch (e) {}
  try {
    window.ipc.postMessage(JSON.stringify({
      rb: "msstate", media: !!media, form: !!form, typing: !!typing,
      pip: !!document.pictureInPictureElement,
      streams: window.__orvynMediaStreams || 0,
      x: x, y: y, icon: icon
    }));
  } catch (e) {}
})()"#;
/// Нужны для клип-региона chrome-слоя: панель рисуется поверх страницы.
const PANEL_W: f64 = 352.0;
const PANEL_GAP: f64 = 10.0;

// GDI-регион окна: chrome-WebView обрезается до верхней строки + прямоугольника
// панели, поэтому страница остаётся видимой и не меняет размер. Объявляем напрямую,
// чтобы не расширять фичи windows-rs ради четырёх функций.
#[link(name = "gdi32")]
extern "system" {
    fn CreateRectRgn(x1: i32, y1: i32, x2: i32, y2: i32) -> isize;
    fn CombineRgn(dst: isize, src1: isize, src2: isize, mode: i32) -> i32;
    fn SetWindowRgn(hwnd: isize, hrgn: isize, redraw: i32) -> i32;
    fn DeleteObject(obj: isize) -> i32;
    /// Цвет сплошной кисти (COLORREF = 0x00BBGGRR).
    fn CreateSolidBrush(color: u32) -> isize;
}
const RGN_OR: i32 = 2;

#[link(name = "user32")]
extern "system" {
    fn SetClassLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
    fn InvalidateRect(hwnd: isize, rect: isize, erase: i32) -> i32;
}
const GCLP_HBRBACKGROUND: i32 = -10;

/// Процентное кодирование для адреса страницы в Google Translate.
fn google_translate_url(url: &str, lang: &str) -> String {
    let lang = storage::clean_lang(lang);
    if let Some((_, rest)) = url.split_once("://") {
        let (authority, tail) = match rest.find(|c| c == '/' || c == '?' || c == '#') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        if !authority.is_empty() && !authority.contains(':') && !authority.contains('@') {
            let host = authority.to_ascii_lowercase().replace('.', "-");
            let path = if tail.starts_with('/') {
                tail.to_string()
            } else if tail.is_empty() {
                "/".to_string()
            } else {
                format!("/{tail}")
            };
            let sep = if path.contains('?') { '&' } else { '?' };
            return format!(
                "https://{host}.translate.goog{path}{sep}_x_tr_sl=auto&_x_tr_tl={lang}&_x_tr_hl=ru"
            );
        }
    }
    format!(
        "https://translate.google.com/translate?hl=ru&sl=auto&tl={lang}&u={}",
        url_encode(url)
    )
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
const NEWTAB_HTML: &str = include_str!("../assets/newtab.html");
const UI_HTML: &str = include_str!("../assets/ui.html");

/// Подставляем пресет прямо в начальную разметку: стиль применён до первой отрисовки,
/// без мигания дефолтной темой после загрузки сохранённых настроек.
fn ui_html_for(preset: &str) -> String {
    let p = match preset {
        "chrome" | "firefox" | "apple" => preset,
        // Helium использует раскладку Chrome; отличие — класс body.helium
        // (плоские поверхности) и чистая новая вкладка.
        "helium" => "chrome",
        _ => "orvyn",
    };
    let html = UI_HTML.replace("__UI_PRESET__", p);
    if preset == "helium" {
        // Класс сразу в разметке: до первого window.render() нет вспышки
        // цветов Chrome.
        html.replace(
            "<body data-ui-preset=\"chrome\">",
            "<body data-ui-preset=\"chrome\" class=\"helium\">",
        )
    } else {
        html
    }
}
const FIND_JS: &str = include_str!("../assets/findbar.js");
const READER_JS: &str = include_str!("../assets/reader.js");

/// Пишет в stderr, не падая, если консоли нет (GUI-приложение).
fn log_err(msg: &str) {
    crate::logging::error(msg);
}

fn browser_args(s: &storage::Settings) -> String {
    // Chromium применяет последнее вхождение одного и того же switch. Раньше
    // --disable-features/--enable-features задавались дважды, из-за чего второй
    // список молча отменял первый (Edge-панели, DoH, Http3). Держим ровно один
    // объединённый список каждого вида.
    let mut off = vec![
        "msEdgeSidebarV2",
        "msEdgeShoppingAssistant",
        "msEdgeSearchBar",
        "msEdgeVisualSearch",
        "msEdgeCollections",
        "msEdgeWebCapture",
        "msEdgeTranslate",
        "msEdgeAutofill",
        "CalculatedNativeWinOcclusion",
        "msWebView2BrowserHitTransparent",
        "Translate",
        "MediaRouter",
        "OptimizationHints",
        "OptimizationGuideModelDownloading",
        "AutofillServerCommunication",
        "InterestFeedContentSuggestions",
        "PaintHolding",
        "SegmentationPlatform",
        "NetworkTimeServiceQuerying",
        "CertificateTransparencyComponentUpdater",
        "HeavyAdPrivacyMitigations",
        "DecodeTilesInBackground",
    ];
    let mut on = vec!["DnsOverHttps", "NetworkService", "Http3Client", "PreferIPv6OverIPv4"];
    if s.hw_accel {
        // Аппаратное декодирование видео (DXVA/NVDEC через WebView2) и медиа-клавиши.
        off.push("DisableGpuDriverBugWorkarounds");
        on.push("VideoHardwareDecoding");
        on.push("HardwareMediaKeyHandling");
    }
    let mut a = format!(
        "--disable-features={} \
         --disable-component-update --disable-component-extensions-with-background-pages \
         --disable-default-apps --disable-breakpad \
         --disable-crash-reporter --disable-domain-reliability --no-first-run \
         --no-default-browser-check --noerrdialogs --no-pings --metrics-recording-only \
         --autoplay-policy=no-user-gesture-required \
         --enable-features={} --dns-prefetch-enable \
         --disk-cache-size=134217728 --media-cache-size=134217728",
        off.join(","),
        on.join(",")
    );
    if s.bg_limit {
        // Только фоновые задачи. Никаких жёстких лимитов процессов, GPU-памяти
        // и low-end режима: они снижают качество и изоляцию сайтов.
        a.push_str(
            " --disable-extensions --disable-sync --disable-background-networking \
             --disable-gpu-shader-disk-cache",
        );
    }
    if !s.hw_accel {
        a.push_str(" --disable-gpu --disable-gpu-compositing");
    } else {
        // GPU-растеризация и zero-copy убирают лишние копирования кадров.
        a.push_str(
            " --enable-gpu-rasterization --enable-zero-copy \
             --enable-gpu-memory-buffer-video-frames",
        );
    }
    a
}

/// Битовая маска разрешений сайтов: общие настройки + исключения по сайтам.
#[derive(Clone)]
struct Perms {
    bits: Arc<AtomicU8>,
    site: Arc<std::sync::Mutex<HashMap<String, u8>>>,
}

impl Perms {
    fn new(s: &storage::Settings) -> Self {
        let p = Self {
            bits: Arc::new(AtomicU8::new(0)),
            site: Arc::new(std::sync::Mutex::new(HashMap::new())),
        };
        p.update(s);
        p
    }

    fn update(&self, s: &storage::Settings) {
        let mut b = 0u8;
        if s.perm_notifications {
            b |= 1;
        }
        if s.perm_geolocation {
            b |= 2;
        }
        if s.perm_camera {
            b |= 4;
        }
        if s.perm_microphone {
            b |= 8;
        }
        if s.allow_multi_downloads {
            b |= 16;
        }
        self.bits.store(b, Ordering::Relaxed);
    }

    fn update_sites(&self, rules: &[storage::SiteRule]) {
        let mut map = HashMap::new();
        for r in rules {
            if let Some(b) = r.perms {
                map.insert(r.host.clone(), b & 0x0f);
            }
        }
        if let Ok(mut m) = self.site.lock() {
            *m = map;
        }
    }

    fn mask(&self) -> u8 {
        self.bits.load(Ordering::Relaxed)
    }

    fn bit_com(kind: i32) -> u8 {
        if kind == COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS.0 as i32 {
            1
        } else if kind == COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION.0 as i32 {
            2
        } else if kind == COREWEBVIEW2_PERMISSION_KIND_CAMERA.0 as i32 {
            4
        } else if kind == COREWEBVIEW2_PERMISSION_KIND_MICROPHONE.0 as i32 {
            8
        } else if kind == 7 {
            // COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS.
            // Chrome спрашивает разрешение; здесь оно выдаётся только явной
            // настройкой «Несколько скачиваний с сайта».
            16
        } else {
            0
        }
    }

    fn allows_bits(&self, host: &str, bit: u8) -> bool {
        if bit == 0 {
            return false;
        }
        // Несколько скачиваний — глобальная настройка, а не правило сайта:
        // иначе сайт с любыми другими разрешениями игнорировал бы её.
        if bit == 16 {
            return self.mask() & 16 != 0;
        }
        if let Ok(m) = self.site.lock() {
            if let Some(b) = m.get(&host.to_ascii_lowercase()) {
                return b & bit != 0;
            }
        }
        self.mask() & bit != 0
    }
}

/// Подписывается на запросы разрешений WebView2 и решает их по правилам сайта.
fn attach_permissions(wv: &WebView, perms: Perms) {
    let core = wv.webview();
    let handler = PermissionRequestedEventHandler::create(Box::new(move |_wv, args| {
        let Some(args) = args else { return Ok(()) };
        let mut kind =
            webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_PERMISSION_KIND(0);
        let _ = unsafe { args.PermissionKind(&mut kind) };
        let mut uri = PWSTR::null();
        let _ = unsafe { args.Uri(&mut uri) };
        let url = if uri.is_null() {
            String::new()
        } else {
            unsafe { uri.to_string().unwrap_or_default() }
        };
        let host = security::host_of(&url).unwrap_or_default();
        let allow = perms.allows_bits(&host, Perms::bit_com(kind.0));
        if kind.0 == 7 {
            crate::logging::info(&format!(
                "permissions: multiple downloads host={host} allow={allow}"
            ));
        }
        let state = if allow {
            COREWEBVIEW2_PERMISSION_STATE_ALLOW
        } else {
            COREWEBVIEW2_PERMISSION_STATE_DENY
        };
        let _ = unsafe { args.SetState(state) };
        Ok(())
    }));
    let mut token = 0i64;
    let _ = unsafe { core.add_PermissionRequested(&handler, &mut token) };
}

/// Включает или выключает звук вкладки на уровне WebView2.
fn set_core_muted(core: &ICoreWebView2, muted: bool) -> bool {
    let Ok(w8) = core.cast::<ICoreWebView2_8>() else { return false };
    unsafe { w8.SetIsMuted(muted) }.is_ok()
}

fn set_origin_perm(
    core: &ICoreWebView2,
    origin: &str,
    kind: COREWEBVIEW2_PERMISSION_KIND,
    allow: bool,
) {
    let Ok(w13) = core.cast::<ICoreWebView2_13>() else { return };
    let Ok(profile) = (unsafe { w13.Profile() }) else { return };
    let Ok(p4) = profile.cast::<ICoreWebView2Profile4>() else { return };
    let wide: Vec<u16> = origin.encode_utf16().chain(std::iter::once(0)).collect();
    let handler = SetPermissionStateCompletedHandler::create(Box::new(|_hr| Ok(())));
    let state = if allow {
        COREWEBVIEW2_PERMISSION_STATE_ALLOW
    } else {
        COREWEBVIEW2_PERMISSION_STATE_DENY
    };
    unsafe {
        let _ = p4.SetPermissionState(kind, PCWSTR(wide.as_ptr()), state, &handler);
    }
}

/// Записывает состояние разрешений сайта в профиль WebView2,
/// чтобы правило действовало сразу и после перезапуска.
fn apply_bits_to_core(core: &ICoreWebView2, origin: &str, bits: u8) {
    let kinds = [
        (1u8, COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS),
        (2u8, COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION),
        (4u8, COREWEBVIEW2_PERMISSION_KIND_CAMERA),
        (8u8, COREWEBVIEW2_PERMISSION_KIND_MICROPHONE),
    ];
    for (bit, kind) in kinds {
        set_origin_perm(core, origin, kind, bits & bit != 0);
    }
}

/// Канал для ссылок от второго экземпляра. Оконная подпрограмма получает
/// WM_COPYDATA на UI-потоке и кладёт строку сюда; отдельный поток переводит
/// её в событие цикла событий.
static URL_RELAY_TX: std::sync::OnceLock<std::sync::Mutex<mpsc::Sender<String>>> =
    std::sync::OnceLock::new();

unsafe extern "system" fn url_relay_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_COPYDATA && lparam.0 != 0 {
        let cds = &*(lparam.0 as *const COPYDATASTRUCT);
        if cds.dwData == instance::URL_COPYDATA_MAGIC && !cds.lpData.is_null() {
            let len = cds.cbData as usize / std::mem::size_of::<u16>();
            let data = std::slice::from_raw_parts(cds.lpData as *const u16, len);
            let url = String::from_utf16_lossy(data)
                .trim_end_matches('\0')
                .to_string();
            if !url.is_empty() {
                if let Some(tx) = URL_RELAY_TX.get() {
                    if let Ok(tx) = tx.lock() {
                        let _ = tx.send(url);
                    }
                }
            }
            return LRESULT(1);
        }
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

#[derive(Debug)]
enum UserEvent {
    Chrome(String),
    /// pane: 0 — левая/главная страница вкладки, 1 — правая панель split view.
    Page(usize, u8, String),
    Loaded { id: usize, pane: u8, url: String, done: bool },
    Title { id: usize, pane: u8, title: String },
    NewWindow { url: String, proxied: bool, incognito: bool },
    /// Ссылка от второго экземпляра ORVYN (WM_COPYDATA из другого процесса).
    ExternalUrl(String),
    SearchDone { id: usize, q: String, html: String },
    ProxyTest(String),
    BadSite { id: usize, pane: u8, url: String, reason: Option<String> },
    /// Навигация с очищенными трекинговыми параметрами (utm_*, fbclid и т.п.).
    CleanUrl { id: usize, pane: u8, url: String },
    Download(downloads::Msg),
    Usage(String, u64),
    CleanSize(u64),
    ShotSize { id: usize, width: f64, height: f64 },
    Saved { kind: String, path: String, id: usize },
    SaveError(String),
    WarpStatus(String, String),
    WarpAction(Result<String, String>),
    /// Активный локальный SOCKS-порт WARP (None — трафик идёт напрямую).
    VpnProxy(Option<u16>),
    /// Tor запущен (или ошибка запуска). Порт — SOCKS5 Tor.
    VpnTor(Result<vpn::tor::TorProcess, String>),
    AiReply(Result<ai::Reply, String>),
    AiPageText(String),
    /// Фоновая проверка утечек: список (id записи, сколько раз встречался).
    Breach(Result<Vec<(u64, u64)>, String>),
    Update(Result<update::Release, String>),
    /// Обновление правил блокировки рекламы.
    RulesUpdated(Result<adblock::Rules, String>),
    /// Ответ/событие GM-моста для вкладки.
    Gm { tab_id: usize, payload: String },
    /// @require/@resource докачаны: пересобрать внедряемый бандл.
    ScriptsChanged,
    /// Переход на `.user.js`: показать страницу установки, а не скачивать файл.
    UserscriptUrl { id: usize, pane: u8, url: String },
    /// Код для страницы установки скачан.
    UserscriptPageFetched {
        id: usize,
        token: String,
        url: String,
        result: Result<String, String>,
    },
    /// Код скрипта из каталога скачан и ждёт подтверждения разрешений.
    UserscriptFetched(Result<crate::userscripts_catalog::Prepared, String>),
    /// Установка подтверждённого скрипта завершилась.
    UserscriptInstalled(Result<String, String>),
    /// Скачивание `.user.js` из каталога в Downloads и установка.
    UserscriptDownloaded(Result<(String, String), String>),
    /// Попытка обновить каталог из Greasy Fork завершилась.
    UserscriptCatalogRefreshed(Result<usize, String>),
    /// WebView2 сообщил о падении процесса: kind по COREWEBVIEW2_PROCESS_FAILED_KIND.
    ProcessFailed { id: usize, pane: u8, kind: i32 },
    /// Запрос контекстного меню из контентной вкладки (пресет Firefox).
    /// Координаты — клиентские DIP WebView2 (x, y от левого верхнего угла
    /// страницы), в координаты окна их переводит App::show_ctx_menu.
    CtxMenu {
        id: usize,
        pane: u8,
        x: i32,
        y: i32,
        kind: i32,
        link: String,
        src: String,
        sel: String,
        editable: bool,
        page: String,
    },
    /// Завершилась попытка заморозки (TrySuspend).
    Frozen { id: usize, ok: bool },
    Quit,
}

#[derive(Clone, Debug, PartialEq)]
enum TabKind {
    Web,
    Search(String),
}

enum Target {
    Url(String),
    Search(String),
}

struct Tab {
    id: usize,
    webview: Option<WebView>,
    /// OS-процесс WebView2 вкладки (для gezble EmptyWorkingSet при спящем режиме).
    pid: u32,
    title: String,
    url: String,
    loading: bool,
    zoom: f64,
    kind: TabKind,
    /// Признак внутренней страницы ORVYN, выставленный в момент загрузки.
    /// `url` ненадёжен: `about:blank` в Loaded игнорируется и у вкладки
    /// остаётся `orvyn://newtab`, хотя внутри — обычная веб-страница.
    internal_page: bool,
    proxied: bool,
    pinned: bool,
    incognito: bool,
    muted: bool,
    last_active: Instant,
    /// Оценка JS-памяти страницы в МБ (performance.memory).
    heap_mb: f64,
    /// Приватная память процесса WebView2 вкладки в МБ (замер ОС, не только JS).
    private_mb: f64,
    /// Загрузка CPU процесса вкладки, % (как в диспетчере задач).
    cpu_pct: f32,
    /// Предыдущие тики CPU процесса вкладки.
    cpu_ticks: u64,
    /// Первый показ страницы ещё не завершён: держим WebView скрытым,
    /// пока не придёт PageLoadEvent::Finished, чтобы не показывать пустой чёрный слой.
    first_load: bool,
    /// Название группы вкладок (пусто — без группы).
    group: String,
    /// WebView2 переведён в TrySuspend (заморожен), контроллер ещё жив.
    frozen: bool,
    /// Запрос TrySuspend уже отправлен и ждёт завершения.
    freeze_pending: bool,
    /// Последняя известная позиция прокрутки (для возврата после выгрузки).
    last_scroll: (f64, f64),
    /// Куда прокрутить страницу после следующей загрузки.
    scroll_restore: Option<(f64, f64)>,
    /// Фавикон вкладки (URL) для заглушки, карточки и вкладки.
    favicon: String,
    /// Своя история навигации: URL и текущая позиция.
    nav_history: Vec<String>,
    nav_pos: usize,
    /// Когда последний раз опрашивали страницу перед заморозкой/выгрузкой.
    ms_probe_at: Option<Instant>,
    /// На странице играет видео/аудио (по данным JS).
    ms_media: bool,
    /// В форме есть неотправленный ввод.
    ms_form: bool,
    /// В документе есть поле ввода в фокусе (живой TSF/IME-контекст).
    ms_focus: bool,
    /// Открыт Picture-in-Picture.
    ms_pip: bool,
    /// Активные потоки камеры/микрофона/экрана.
    ms_streams: u32,
    /// Почему вкладку нельзя трогать (для карточки/отладки).
    ms_block: String,
    /// Вторая страница split view. None — обычная вкладка.
    split: Option<Box<SplitPane>>,
    /// Поменять панели местами: главный WebView показывается справа.
    split_flipped: bool,
    /// Доля ширины левой панели split view (0..1). Меняется ручкой-разделителем.
    split_ratio: f64,
}

/// Вторая (правая) страница split view. Владелец — `Tab`; отдельного
/// элемента в списке вкладок нет, поэтому Ctrl+Tab и сессия видят одну вкладку.
struct SplitPane {
    webview: Option<WebView>,
    pid: u32,
    url: String,
    title: String,
    loading: bool,
    /// Первый кадр ещё не показан — WebView скрыт до Loaded/ready.
    first_load: bool,
    favicon: String,
    nav_history: Vec<String>,
    nav_pos: usize,
    zoom: f64,
    heap_mb: f64,
}

/// Клип-регион chrome-WebView в физических пикселях. Верхняя строка всегда
/// видна; `pop` — карточка панели/подсказки/меню, `handle` — полоса
/// drag-разделителя split view, `bubble` — панель загрузок Chrome у нижнего
/// края. -1,-1,-1,-1 означает отсутствие прямоугольника.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct ChromeRegion {
    width: i32,
    bar_h: i32,
    pop: (i32, i32, i32, i32),
    card: (i32, i32, i32, i32),
    handle: (i32, i32, i32, i32),
    bubble: (i32, i32, i32, i32),
}

/// Минимальная ширина панели split view в логических пикселях.
const SPLIT_MIN: f64 = 240.0;
/// Ширина полосы захвата ручки-разделителя. Она же — зазор между панелями:
/// контент не покрывает эту полосу, поэтому chrome-слой получает мышь даже
/// под WebView2 (не зависит от асинхронного z-order после показа панели).
const SPLIT_HANDLE: f64 = 7.0;
const SPLIT_GAP: f64 = SPLIT_HANDLE;
/// Высота всплывающей панели загрузок Chrome. Обязана совпадать с
/// `#downloadBubble { height }` в ui.html: по ней Rust вырезает полосу
/// из окна chrome-слоя, чтобы панель была видна поверх страницы.
const DOWNLOAD_BUBBLE_H: f64 = 44.0;

impl SplitPane {
    fn new(url: String, title: String) -> Self {
        Self {
            webview: None,
            pid: 0,
            url,
            title,
            loading: false,
            first_load: true,
            favicon: String::new(),
            nav_history: Vec::new(),
            nav_pos: 0,
            zoom: 1.0,
            heap_mb: 0.0,
        }
    }
}

/// Возвращает PID процесса WebView2 по его окну (hwnd).
fn webview_pid_by_hwnd(hwnd: *mut std::ffi::c_void) -> u32 {
    let mut pid: u32 = 0;
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
            windows::Win32::Foundation::HWND(hwnd as *mut _),
            Some(&mut pid),
        );
    }
    pid
}

/// Имя исполняемого файла по pid в нижнем регистре (пусто — процесс уже завершился).
/// Нужно, чтобы не завершить чужой процесс после переиспользования PID.
pub(super) fn process_image_name(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    let Ok(handle) = (unsafe {
        windows::Win32::System::Threading::OpenProcess(
            windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        )
    }) else {
        return String::new();
    };
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        windows::Win32::System::Threading::QueryFullProcessImageNameW(
            handle,
            windows::Win32::System::Threading::PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .is_ok();
    let _ = unsafe { windows::Win32::Foundation::CloseHandle(handle) };
    if !ok || len == 0 {
        return String::new();
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

struct ClosedTab {
    url: String,
    title: String,
    kind: TabKind,
    incognito: bool,
    group: String,
}

struct DownloadItem {
    id: u64,
    url: String,
    name: String,
    path: String,
    bytes: u64,
    total: i64,
    speed: u64,
    state: String,
    /// Почему загрузка придержана (пусто — обычная загрузка).
    reason: String,
    /// Вкладка, из которой началась загрузка (0 — неизвестно).
    tab: usize,
    /// Начало загрузки (unix-время, секунды).
    created: u64,
    /// Конец загрузки (unix-время, секунды; 0 — ещё идёт).
    finished: u64,
}

struct App {
    window: Window,
    maximized: bool,
    /// Окно свёрнуто (WM_SIZE/SIZE_MINIMIZED). В этом состоянии layout() не трогает
    /// WebView: нулевые размеры ломают раскладку страниц и дают вспышку при возврате.
    minimized: bool,
    /// Приостановка частиц по настройке: true, когда открыты настройки.
    particle_pause_active: bool,
    /// Кэш приглушения украшений (полноэкранное видео).
    particle_dim_active: bool,
    /// Момент сворачивания — отсчёт для режимов «Экономия»/«Максимальная экономия».
    minimized_since: Option<Instant>,
    /// Экономия при сворачивании уже применена (одна серия, без повторов).
    minimize_handled: bool,
    /// Вкладки опрошены перед экономией; действие выполняется через тик.
    minimize_probed: bool,
    /// Окно развёрнуто на весь экран (F11).
    fullscreen: bool,
    /// F11: верхняя строка временно выехала поверх страницы (наведение на
    /// верхний край или подсказка при входе). Контент при этом не двигается.
    fullbar: bool,
    /// Обычное окно было развёрнуто до входа в fullscreen (для корректного выхода F11).
    maximized_before_fullscreen: bool,
    /// ID вкладки, чьё видео сейчас в полноэкранном режиме элемента (YouTube F и т.п.).
    video_fullscreen_tab: Option<usize>,
    /// Окно переведено в borderless-fullscreen ради видео (F11 при этом не включён).
    /// Нужен отдельный флаг: иначе выход из видео оставил бы окно без панели задач.
    video_window_fullscreen: bool,
    /// Было ли окно развёрнуто до входа в видео-полноэкран.
    video_was_maximized: bool,
    /// Кэш видимости хром-бара для video fullscreen (чтобы не дёргать set_visible зря).
    last_video_fullscreen: bool,
    /// Последний размер chrome-WebView: put_Bounds с тем же rect заставляет
    /// WebView2 перерисовывать слой и на кадр может показать фон окна.
    last_chrome_size: (f64, f64),
    chrome: WebView,
    web_context: WebContext,
    music_context: Option<(String, WebContext)>,
    /// Отдельный WebView2-контекст для активного VPN: только он создаётся
    /// с `--proxy-server`, поэтому через прокси идут все вкладки, а не только музыка.
    vpn_context: Option<(u16, WebContext)>,
    /// ID профиля: "default" — существующие данные в корне, иначе %APPDATA%\Orvyn\profiles\<id>.
    profile_id: String,
    /// Гостевой режим: данные во временной папке, профили не показываем.
    guest: bool,
    /// Кэш списка профилей. state() вызывается часто; чтение profiles.json
    /// и обход profiles/ на каждый рендер — лишний диск и лаги.
    profiles_cache: Vec<storage::ProfileInfo>,
    /// Профили, открытые в других окнах (по именованным мьютексам).
    profiles_running: std::collections::HashSet<String>,
    tabs: Vec<Tab>,
    active: usize,
    /// Какая панель активной вкладки принимает адресную строку и Ctrl+W:
    /// 0 — главная, 1 — правая (split view).
    active_pane: u8,
    /// Последний активный индекс, для которого применена видимость/уровень памяти.
    /// usize::MAX означает «ещё не инициализирован», чтобы первая смена активной вкладки
    /// всегда применяла set_visible/set_memory_usage_level.
    last_active_idx: usize,
    /// id вкладки, чей WebView сейчас реально показан. Новая вкладка показывается
    /// только после первого кадра, и старая скрывается строго после показа новой —
    /// иначе между ними просвечивает фон окна (белая/чёрная вспышка).
    shown_tab: Option<usize>,
    /// Вкладка, которую показали «под» старой, чтобы она отрисовала первый кадр.
    /// Если пользователь переключился дальше, её нужно скрыть: иначе WebView2
    /// продолжает считать её видимой и крутить анимации в фоне.
    preload_tab: Option<usize>,
    /// Вкладка, которую нужно скрыть после того, как новая уже отрисовалась.
    /// Убирает «дыру» и чёрную вспышку при переключении: старая остаётся
    /// видимой под новой до следующего тика.
    hide_after: Vec<(usize, Instant)>,
    next_id: usize,
    store: storage::Store,
    panel: Option<String>,
    /// Последний режим z-order: 0 — контент сверху, 1 — открыта панель,
    /// 2 — подсказки омнибокса (chrome сверху). u8::MAX — «пересчитать».
    last_overlay: u8,
    /// Chrome-WebView обрезан регионом (верхняя строка + панель).
    chrome_clipped: bool,
    /// Последний применённый клип-регион chrome-WebView. None — регион снят.
    chrome_region: Option<ChromeRegion>,
    /// Открыт список подсказок адресной строки: chrome-слой занимает всё окно.
    suggesting: bool,
    /// Прямоугольник списка подсказок в логических пикселях: (x, y, w, h).
    /// Chrome-слой обрезается до верхней строки + этого прямоугольника.
    suggest_rect: Option<(f64, f64, f64, f64)>,
    /// Прямоугольник карточки открытой панели в логических пикселях: (x, y, w, h).
    /// Приходит из ui.html после рендера панели. Chrome-слой обрезается до верхней
    /// строки + этого прямоугольника, а не всей колонки под панелью.
    panel_rect: Option<(f64, f64, f64, f64)>,
    /// Свернутые группы вкладок: множество имён групп, которые показываются только
    /// через чип (вкладки внутри группы скрыты в таб-баре).
    collapsed_groups: HashSet<String>,
    blocked: u32,
    /// Заблокировано на конкретной странице (ключ — хост страницы).
    blocked_site: HashMap<String, u32>,
    /// Какие сторонние домены чаще всего резались (для панели щита).
    blocked_domains: HashMap<String, u32>,
    /// Сколько раз данные YouTube очищены от рекламы (для страницы состояния).
    yt_blocked: u32,
    last_blocked: Instant,
    inject: String,
    /// Вариант внедрения для приватного окна: скрипты выключены по умолчанию.
    inject_private: String,
    /// Свет гирлянды сейчас включён на страницах. Нужен, чтобы смена сезона
    /// в полночь обновляла открытые вкладки без перезапуска.
    winter_light_on: bool,
    /// Готовый HTML новой вкладки: 50+ подстановок в 160 КБ не делаем на каждый Ctrl+T.
    newtab_cache: Option<String>,
    /// Подписи последних отправленных в UI истории/закладок. Неизменённые массивы
    /// не сериализуем в каждый refresh: у профиля с 1000 закладок state ~120 КБ.
    history_sig: u64,
    bookmarks_sig: u64,
    downloads_sig: u64,
    lists_sent: bool,
    proxy_status: String,
    proxy: EventLoopProxy<UserEvent>,
    /// Канал в высокоприоритетный IPC-поток для событий активной вкладки (исключает микрофризы при 4K/60fps).
    ipc_tx: mpsc::Sender<UserEvent>,
    args: String,
    guard: security::Guard,
    perms: Perms,
    downloads: Vec<DownloadItem>,
    /// ID загрузки, для которой показан download bubble (панель «строка загрузки» в футере окна).
    download_bubble: Option<u64>,
    last_dl_ui: Instant,
    closed: Vec<ClosedTab>,
    status: String,
    /// Сколько вкладок можно восстановить после аварийного завершения.
    recovery: usize,
    /// Снимок сессии на момент сбоя: кнопка «Восстановить» открывает его
    /// даже если периодическое сохранение уже перезаписало store.session.
    recovery_session: Vec<storage::SessionTab>,
    recovery_active: usize,
    /// Вкладка, которой сейчас показана страница предупреждения об опасном сайте.
    /// Только она имеет право прислать `allowbad`; обычная веб-страница — нет.
    bad_override: Option<usize>,
    /// Панель, которой показана страница предупреждения (0/1).
    bad_override_pane: u8,
    /// WebView, снятые с вкладки, но уничтожаемые с задержкой: даём blur/TSF
    /// контексту отвалиться, иначе ctfmon.exe может упасть с Fail Fast.
    pending_destroy: Vec<(Instant, WebView)>,
    ram_mb: f64,
    cpu_pct: f32,
    procs: u32,
    last_sample: monitor::Sample,
    last_sample_at: Instant,
    /// Время последнего снимка сессии (для восстановления после сбоя).
    last_snapshot: Instant,
    /// Отпечаток вкладок на момент снимка.
    last_session_sig: String,
    restoring: bool,
    /// Общая проверка опасных загрузок (меняется без пересоздания вкладок).
    dl_guard: Arc<AtomicBool>,
    /// Сетевой фильтр рекламы: общий выключатель для WebResourceRequested.
    net_guard: Arc<AtomicBool>,
    /// Путь к последнему отчёту о проблеме блокировки.
    adblock_report: String,
    /// Ошибка обновления правил.
    adblock_error: String,
    adblock_busy: bool,
    last_heap: Instant,
    /// Замер до выгрузки: (время, сколько МБ было).
    freed_pending: Option<(Instant, f64)>,
    last_freed: f64,
    /// Единый планировщик Memory Saver: следующий проход.
    ms_last_sweep: Instant,
    /// Когда последний раз обновляли память/питание системы.
    last_sys: Instant,
    /// Состояние физической памяти системы (обновляется на проходе).
    sys_mem: monitor::SystemMemory,
    /// Питание: (заряд %, идёт зарядка). None — нет батареи/данных.
    battery: Option<(u32, bool)>,
    /// Действующие пороги Memory Saver в этом проходе: (заморозка, выгрузка), мин.
    ms_effective: (u32, u32),
    /// Уровень агрессивности Авто: 0 — не трогать, 1–4 — от мягкого к жёсткому.
    ms_auto_level: u8,
    /// Открытое контекстное меню вкладки (id вкладки).
    tab_menu: Option<usize>,
    /// Меню, которое рисует сам ui.html (например, меню закладки). Прямоугольник
    /// в логических пикселях нужен, чтобы chrome-слой был выше страницы и не
    /// обрезался регионом: иначе виден только верхний край меню над строкой.
    dom_overlay: Option<(f64, f64, f64, f64)>,
    /// Карточка вкладки при наведении (#tabcard). Она рисуется в chrome-слое
    /// и может выходить ниже верхней строки, поэтому её прямоугольник входит
    /// в клип-регион вместе с панелью.
    tab_card_rect: Option<(f64, f64, f64, f64)>,
    /// Вкладка, для которой сейчас открыто наше контекстное меню (пресет Firefox).
    ctx_menu_tab: Option<usize>,
    /// Пресет Firefox активен — обработчик ContextMenuRequested заменяет меню Chromium.
    /// Флаг общий для всех WebView, значение обновляет state().
    ff_ctx: Arc<AtomicBool>,
    /// Время последнего жеста правой кнопкой (мс Unix): после него меню не открываем.
    gesture_at: Arc<AtomicU64>,
    clean_size: u64,
    clean_scanning: bool,
    usage: Vec<(String, u64)>,
    usage_pending: usize,
    usage_scanning: bool,
    /// URL и готовый SVG QR-кода для панели.
    qr: Option<(String, String)>,
    warp_status: String,
    warp_error: String,
    warp_busy: bool,
    warp_since: Option<Instant>,
    warp_last_check: Instant,
    warp_auto_pending: bool,
    /// Порт локального SOCKS-прокси WARP, через который идёт трафик ORVYN.
    vpn_proxy_port: Option<u16>,
    /// Локальный SOCKS5-форвардер: один порт на все маршруты.
    vpn: vpn::VpnManager,
    /// "off", "warp" или "tor" — выбранный пользователем маршрут.
    vpn_route: String,
    vpn_error: String,
    vpn_busy: bool,
    /// Запущенный tor.exe (если маршрут Tor).
    vpn_tor: Option<vpn::tor::TorProcess>,
    /// tor.exe найден при старте или после смены пути.
    vpn_tor_available: bool,
    /// Когда текущий маршрут успешно включён.
    vpn_started_at: Option<Instant>,
    /// Страна выхода Tor (двухбуквенный код) или пусто.
    vpn_country: String,
    /// Приватное окно Tor: только Tor, без direct-маршрута.
    private_tor: bool,
    /// URL, который нужно открыть после подключения приватного Tor.
    vpn_pending_url: Option<String>,
    startup_ms: u64,
    /// Тайминги фаз старта (Stage 2.B). Пишут только при ORVYN_STARTUP_TRACE.
    start_trace: StartTrace,
    /// Первый Finished уже отмечен в start_trace (чтобы не дублировать).
    start_trace_load: bool,
    /// Первый кадр контента уже отмечен в start_trace.
    start_trace_frame: bool,
    /// Открытый сейф паролей (None — закрыт).
    vault: Option<vault::Vault>,
    vault_exists: bool,
    vault_error: String,
    vault_last_use: Instant,
    /// Предложение сохранить/обновить пароль после отправки формы.
    vault_prompt: Option<vault::SavePrompt>,
    /// Когда появилось предложение (для переноса на следующую страницу и срока жизни).
    vault_prompt_at: Instant,
    /// Пароль, показанный после подтверждения Windows Hello: (id, пароль, до).
    vault_revealed: Option<(u64, String, Instant)>,
    /// Последние удалённые записи для кнопки «Отменить» (в том числе пачкой).
    vault_undo: Vec<vault::Credential>,
    /// Результат локальной проверки утечек: (id, сколько раз встречался).
    vault_breach: Vec<(u64, u64)>,
    vault_breach_busy: bool,
    vault_breach_error: String,
    /// Кэш списка «никогда не сохранять» (без обращения к SQLite на каждый рендер).
    vault_never: Vec<String>,
    /// Сколько записей сохранено для каждого origin — для значка и подсказки,
    /// даже когда хранилище закрыто (только в памяти, на диск не пишется).
    vault_counts: HashMap<String, usize>,
    /// GM_registerMenuCommand по вкладкам: (id скрипта, id команды, подпись).
    gm_menus: HashMap<usize, Vec<(String, String, String)>>,
    /// Окно частоты GM_xmlhttpRequest: (вкладка, скрипт) -> времена запросов.
    gm_rate: HashMap<(usize, String), Vec<Instant>>,
    /// Скачанные из каталога скрипты, ожидающие подтверждения разрешений.
    pending_userscripts: HashMap<String, crate::userscripts_catalog::Prepared>,
    /// Страницы установки `.user.js` по одноразовому токену.
    userscript_pages: HashMap<String, crate::userscripts_install::Pending>,
    /// Счётчик для одноразовых токенов подтверждения установки.
    userscript_token: u64,
    /// Пользователь заблокировал хранилище вручную: не открывать его самовольно.
    vault_manual_lock: bool,
    /// Следующая проверка блокировки сеанса Windows.
    pw_lock_check: Instant,
    /// Найденные профили других браузеров для импорта.
    import_targets: Vec<import::Browser>,
    /// История ORVYN AI.
    ai_history: Vec<storage::AiMessage>,
    ai_context: Option<String>,
    ai_busy: bool,
    ai_error: String,
    ai_model: String,
    /// Проверка обновлений через GitHub Releases.
    update_checking: bool,
    update_result: Option<Result<update::Release, String>>,
}

/// Стандартные быстрые сайты новой вкладки.
fn default_shortcuts() -> Vec<storage::Shortcut> {
    let pairs = [
        ("Gmail", "https://mail.google.com"),
        ("YouTube", "https://www.youtube.com"),
        ("Карты", "https://maps.google.com"),
        ("Переводчик", "https://translate.google.com"),
        ("ВКонтакте", "https://vk.com"),
        ("GitHub", "https://github.com"),
        ("Steam", "https://store.steampowered.com"),
        ("Википедия", "https://ru.wikipedia.org"),
        ("Музыка", "#music"),
    ];
    pairs
        .iter()
        .map(|(title, url)| storage::Shortcut {
            title: (*title).to_string(),
            url: (*url).to_string(),
        })
        .collect()
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect {
        position: LogicalPosition::new(x, y).into(),
        size: LogicalSize::new(w.max(1.0), h.max(1.0)).into(),
    }
}

fn encode_query(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match *b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn is_local_host(s: &str) -> bool {
    let host = s.split('/').next().unwrap_or(s);
    let no_port = match host.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') && !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => h,
        _ => host,
    };
    let bare = no_port.trim_start_matches('[').trim_end_matches(']');
    bare == "localhost"
        || bare == "::1"
        || bare.parse::<std::net::Ipv4Addr>().is_ok()
        || (no_port.starts_with('[') && no_port.ends_with(']'))
}

fn warp_cli_path() -> Option<PathBuf> {
    let base = std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".to_string());
    let p = PathBuf::from(base)
        .join("Cloudflare")
        .join("Cloudflare WARP")
        .join("warp-cli.exe");
    p.exists().then_some(p)
}

fn warp_run(args: &[&str]) -> Result<String, String> {
    let exe = warp_cli_path().ok_or_else(|| "Cloudflare WARP не установлен".to_string())?;
    let mut cmd = Command::new(exe);
    cmd.arg("--accept-tos").args(args);
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd.output().map_err(|e| format!("не удалось запустить warp-cli: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let msg = if err.is_empty() {
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        } else {
            err
        };
        Err(if msg.is_empty() {
            "warp-cli вернул ошибку".to_string()
        } else {
            msg
        })
    }
}

/// Приводит WARP в режим SOCKS-прокси на 127.0.0.1:40000.
/// Новый CLI: `mode proxy` + `proxy port`; старый: `set-mode` + `set-proxy-port`.
/// Возвращает порт, который реально слушает WARP.
fn warp_ensure_proxy_mode() -> Result<u16, String> {
    const PORT: u16 = 40000;
    if let Ok(out) = warp_run(&["-j", "settings"]) {
        if let Ok(v) = serde_json::from_str::<Value>(&out) {
            let set = v.get("settings").unwrap_or(&v);
            let mode = set.get("operation_mode").and_then(Value::as_str).unwrap_or("");
            if !mode.eq_ignore_ascii_case("proxy") {
                warp_run(&["mode", "proxy"])
                    .map_err(|e| format!("не удалось включить режим прокси WARP: {e}"))?;
            }
            let current = set
                .get("proxy_port")
                .and_then(Value::as_u64)
                .and_then(|p| u16::try_from(p).ok())
                .unwrap_or(PORT);
            if current != PORT {
                warp_run(&["proxy", "port", &PORT.to_string()])
                    .map_err(|e| format!("не удалось задать порт прокси WARP: {e}"))?;
            }
            return Ok(PORT);
        }
    }
    // Старые версии warp-cli не понимают `settings` — пробуем оба варианта.
    let _ = warp_run(&["set-mode", "proxy"]);
    let _ = warp_run(&["set-proxy-port", &PORT.to_string()]);
    Ok(PORT)
}

/// Проверка доступности прокси: просто TCP-коннект с таймаутом.
fn probe_proxy(host: &str, port: &str) -> String {
    use std::net::{TcpStream, ToSocketAddrs};
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let Ok(addrs) = format!("{host}:{port}").to_socket_addrs() else {
        return "Не удалось разобрать адрес прокси.".to_string();
    };
    for addr in addrs {
        if TcpStream::connect_timeout(&addr, Duration::from_secs(4)).is_ok() {
            return format!("Прокси отвечает ({addr}).");
        }
    }
    "Прокси не отвечает. Проверь адрес, порт и что сервер включён.".to_string()
}

/// Текущее время в миллисекундах Unix — для отметки последнего жеста.
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Создаёт webview вкладки. Вынесено из App, чтобы не путаться с заимствованиями
/// контекстов (обычный и музыкальный прокси-профиль).
#[allow(clippy::too_many_arguments)]
fn spawn_webview(
    window: &Window,
    ctx: &mut WebContext,
    env: Option<ICoreWebView2Environment>,
    args: &str,
    incognito: bool,
    proxied: bool,
    url: Option<&str>,
    html: Option<&str>,
    bounds: Rect,
    inject: &str,
    proxy: EventLoopProxy<UserEvent>,
    ipc_tx: mpsc::Sender<UserEvent>,
    guard: security::Guard,
    perms: Perms,
    dl_guard: Arc<AtomicBool>,
    net_guard: Arc<AtomicBool>,
    id: usize,
    pane: u8,
    background: (u8, u8, u8, u8),
    ff_ctx: Arc<AtomicBool>,
    gesture_at: Arc<AtomicU64>,
) -> wry::Result<WebView> {
    let p1 = proxy.clone();
    let p2 = proxy.clone();
    let p3 = proxy.clone();
    let p4 = ipc_tx;
    let p5 = proxy.clone();
    let p6 = proxy.clone();
    let g = guard.clone();

    let mut b = WebViewBuilder::new_with_web_context(ctx);
    if let Some(e) = env {
        b = b.with_environment(e);
    } else {
        b = b.with_additional_browser_args(args.to_string());
    }
    if incognito {
        b = b.with_incognito(true);
    }
    // Фон вебвью = цвет активной темы (--bg), чтобы до первой отрисовки страницы
    // не было чёрной/белой вспышки. Цвет считает App::theme_bg().
    let b = b
        .with_bounds(bounds)
        .with_visible(false)
        .with_initialization_script(inject)
        .with_devtools(true)
        .with_background_color(background)
        .with_navigation_handler(move |u| {
            // Чистим трекинговые параметры до загрузки: ссылка с utm_*/fbclid
            // не должна уходить на сервер. Навигацию отменяем и запускаем
            // очищенный адрес отдельным событием (иначе цикл).
            let clean = crate::security::strip_tracking(&u);
            if clean != u {
                let _ = p5.send_event(UserEvent::CleanUrl { id, pane, url: clean });
                return false;
            }
            if g.blocks(&u) {
                let _ = p5.send_event(UserEvent::BadSite { id, pane, url: u, reason: None });
                false
            } else if let Some(reason) = g.warn(&u) {
                let _ = p5.send_event(UserEvent::BadSite {
                    id,
                    pane,
                    url: u.clone(),
                    reason: Some(reason),
                });
                false
            } else if crate::userscripts_install::is_install_url(&u) {
                // .user.js не скачиваем: показываем страницу установки ORVYN.
                let _ = p5.send_event(UserEvent::UserscriptUrl { id, pane, url: u });
                false
            } else {
                true
            }
        })
        .with_new_window_req_handler(move |u, _f| {
            // Пустые popup-окна (window.open(""), плееры, рекламные заглушки)
            // не превращаем в новую вкладку about:blank: пользователь видит
            // «перекинуло на пустую страницу» и теряет текущую.
            let t = u.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("about:blank") {
                return NewWindowResponse::Deny;
            }
            let _ = p1.send_event(UserEvent::NewWindow {
                url: u,
                proxied,
                incognito,
            });
            NewWindowResponse::Deny
        })
        .with_on_page_load_handler(move |ev, u| {
            let done = matches!(ev, PageLoadEvent::Finished);
            let _ = p2.send_event(UserEvent::Loaded { id, pane, url: u, done });
        })
        .with_document_title_changed_handler(move |t| {
            let _ = p3.send_event(UserEvent::Title { id, pane, title: t });
        })
        .with_ipc_handler(move |req| {
            let _ = p4.send(UserEvent::Page(id, pane, req.body().clone()));
        });

    // HTML новой вкладки отдаём сразу в NavigateToString: без промежуточного
    // about:blank. Иначе Finished от about:blank приходит раньше, вкладка
    // показывается с пустым документом (#121212 в тёмной теме) — это и было
    // «чёрное мерцание» при открытии новой вкладки.
    let b = match url {
        Some(u) if !u.is_empty() => b.with_url(u),
        _ => match html {
            Some(h) if !h.is_empty() => b.with_html(h),
            _ => b.with_url("about:blank"),
        },
    };
    let wv = b.build_as_child(window)?;
    // Падение процесса WebView2: логируем и перезагружаем вкладку, если жив её рендерер-процесс.
    if let Ok(core) = wv.webview().cast::<ICoreWebView2>() {
        let handler = ProcessFailedEventHandler::create(Box::new(move |_wv, args| {
            let Some(args) = args else { return Ok(()) };
            let mut k = webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_PROCESS_FAILED_KIND(0);
            let _ = unsafe { args.ProcessFailedKind(&mut k) };
            let kind = k.0;
            let _ = p6.send_event(UserEvent::ProcessFailed { id, pane, kind });
            Ok(())
        }));
        let mut token = 0i64;
        let _ = unsafe { core.add_ProcessFailed(&handler, &mut token) };
    }
    // Пресет Firefox: вместо меню Chromium рисуем своё в chrome-слое
    // (ui.html #ctxmenu). В остальных пресетах событие не трогаем.
    if let Ok(core) = wv.webview().cast::<ICoreWebView2_11>() {
        let p = proxy.clone();
        let ff = ff_ctx.clone();
        let ga = gesture_at.clone();
        let handler = ContextMenuRequestedEventHandler::create(Box::new(move |_wv, args| {
            let Some(args) = args else { return Ok(()) };
            if !ff.load(Ordering::Relaxed) {
                return Ok(());
            }
            // Жест правой кнопкой (назад/вперёд/верх/низ) не должен
            // открывать меню поверх только что выполненной навигации.
            let last = ga.load(Ordering::Relaxed);
            if last != 0 && now_ms().saturating_sub(last) < 700 {
                let _ = unsafe { args.SetHandled(true) };
                return Ok(());
            }
            let mut pt = POINT { x: 0, y: 0 };
            let _ = unsafe { args.Location(&mut pt) };
            let mut kind = COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND(0);
            let mut editable = false;
            let mut link = String::new();
            let mut src = String::new();
            let mut sel = String::new();
            let mut page = String::new();
            if let Ok(t) = unsafe { args.ContextMenuTarget() } {
                let _ = unsafe { t.Kind(&mut kind) };
                let mut b = BOOL(0);
                if unsafe { t.IsEditable(&mut b) }.is_ok() {
                    editable = b.as_bool();
                }
                let mut has = BOOL(0);
                if unsafe { t.HasLinkUri(&mut has) }.is_ok() && has.as_bool() {
                    let mut s = PWSTR::null();
                    if unsafe { t.LinkUri(&mut s) }.is_ok() {
                        link = webview2_com::take_pwstr(s);
                    }
                }
                let mut has = BOOL(0);
                if unsafe { t.HasSourceUri(&mut has) }.is_ok() && has.as_bool() {
                    let mut s = PWSTR::null();
                    if unsafe { t.SourceUri(&mut s) }.is_ok() {
                        src = webview2_com::take_pwstr(s);
                    }
                }
                let mut has = BOOL(0);
                if unsafe { t.HasSelection(&mut has) }.is_ok() && has.as_bool() {
                    let mut s = PWSTR::null();
                    if unsafe { t.SelectionText(&mut s) }.is_ok() {
                        sel = webview2_com::take_pwstr(s);
                    }
                }
                let mut s = PWSTR::null();
                if unsafe { t.PageUri(&mut s) }.is_ok() {
                    page = webview2_com::take_pwstr(s);
                }
            }
            // Своё меню показываем только для обычных веб-страниц: внутренние
            // страницы ORVYN и about:blank оставляем с меню Chromium.
            if page.starts_with("http://")
                || page.starts_with("https://")
                || page.starts_with("file://")
                || page.is_empty()
            {
                let _ = unsafe { args.SetHandled(true) };
                let _ = p.send_event(UserEvent::CtxMenu {
                    id,
                    pane,
                    x: pt.x,
                    y: pt.y,
                    kind: kind.0,
                    link,
                    src,
                    sel,
                    editable,
                    page,
                });
            }
            Ok(())
        }));
        let mut token = 0i64;
        let _ = unsafe { core.add_ContextMenuRequested(&handler, &mut token) };
    }
    attach_permissions(&wv, perms);
    let sink: downloads::Sink = Arc::new(move |msg| {
        let _ = proxy.send_event(UserEvent::Download(msg));
    });
    downloads::attach(&wv, sink, dl_guard, id);
    adblock::attach_network_filter(&wv, net_guard);
    Ok(wv)
}

/// Базовый цвет newtab.html — первый кадр страницы и фон окна новой вкладки.
/// Должен совпадать с {{BASE}} в newtab.html и с --load-bg в ui.html.
fn newtab_base_for(s: &storage::Settings) -> ((u8, u8, u8, u8), &'static str) {
    let theme = s.theme.as_str();
    let style = s.ui_style.as_str();
    let wall_none = s.wallpaper == "none";
    let (hex, rgb) = match (style, theme) {
        ("chrome", "light") if wall_none => ("#f8f9fa", (0xf8, 0xf9, 0xfa)),
        ("chrome", _) if wall_none => ("#202124", (0x20, 0x21, 0x24)),
        ("firefox", "amoled") if wall_none => ("#000000", (0x00, 0x00, 0x00)),
        ("firefox", "light") if wall_none => ("#f9f9fb", (0xf9, 0xf9, 0xfb)),
        ("firefox", _) if wall_none => ("#2b2a33", (0x2b, 0x2a, 0x33)),
        (_, "amoled") => ("#000000", (0x00, 0x00, 0x00)),
        ("apple", "light") if wall_none => ("#f5f5f7", (0xf5, 0xf5, 0xf7)),
        ("apple", _) if wall_none => ("#1c1c1e", (0x1c, 0x1c, 0x1e)),
        // Helium: нейтральный тёмный/светлый фон без синевы.
        ("helium", "light") if wall_none => ("#f4f4f4", (0xf4, 0xf4, 0xf4)),
        ("helium", _) if wall_none => ("#2a2c2e", (0x2a, 0x2c, 0x2e)),
        _ if theme == "light" => ("#ffffff", (0xff, 0xff, 0xff)),
        _ => ("#070a10", (0x07, 0x0a, 0x10)),
    };
    ((rgb.0, rgb.1, rgb.2, 255), hex)
}

impl App {
    fn new(
        window: Window,
        proxy: EventLoopProxy<UserEvent>,
        ipc_tx: mpsc::Sender<UserEvent>,
        args: String,
        store: storage::Store,
        profile_id: &str,
        trace: StartTrace,
    ) -> wry::Result<Self> {
        let ensure_started = Instant::now();
        adblock::ensure_userscripts();
        if std::env::var_os("ORVYN_STARTUP_TRACE").is_some() {
            crate::logging::info(&format!(
                "startup: ensure_userscripts {} ms",
                ensure_started.elapsed().as_millis()
            ));
        }
        trace.mark("app: userscripts on disk ready");
        let guest = profile_id == storage::GUEST_PROFILE_ID;
        let private_tor = std::env::var("ORVYN_PRIVATE_TOR")
            .map(|v| v == "1")
            .unwrap_or(false);
        let vpn_route = if private_tor {
            "tor".to_string()
        } else {
            match store.settings.vpn_route.trim() {
                "warp" => "warp".to_string(),
                "tor" => "tor".to_string(),
                "proxy" => "proxy".to_string(),
                _ => "off".to_string(),
            }
        };
        let vpn_country = store.settings.vpn_country.trim().to_ascii_uppercase();
        let vpn_tor_available = vpn::tor::find_tor(&store.settings.vpn_tor_path).is_some();
        // Глобальные имена/цвета профилей: переносим старые цвета из store.json
        // один раз, чтобы меню профилей выглядело одинаково из любого профиля.
        // Гость не пишет в глобальный profiles.json.
        if !guest {
            storage::merge_profile_colors(&store.profile_colors);
        }
        let profiles_cache = if guest {
            vec![storage::ProfileInfo {
                id: storage::GUEST_PROFILE_ID.to_string(),
                name: storage::profile_display_name(storage::GUEST_PROFILE_ID),
                color: storage::profile_color(storage::GUEST_PROFILE_ID),
                is_default: false,
            }]
        } else {
            storage::list_profiles()
        };
        trace.mark("app: profiles listed");
        let sf = window.scale_factor();
        let size = window.inner_size();
        let w = size.width as f64 / sf;
        let dark = store.settings.theme != "light";

        let profile_web_dir = storage::profile_dir(profile_id).join("webview");
        let mut web_context = WebContext::new(Some(profile_web_dir));
        let p = proxy.clone();
        let _ = dark; // CSS paints chrome bar; transparent avoids white flash on bounds changes.
        let chrome = WebViewBuilder::new_with_web_context(&mut web_context)
            .with_bounds(rect(0.0, 0.0, w, CHROME_H))
            .with_html(ui_html_for(&store.settings.ui_style))
            .with_additional_browser_args(args.clone())
            .with_devtools(true)
            .with_background_color((0, 0, 0, 0))
            .with_ipc_handler(move |req| {
                let _ = p.send_event(UserEvent::Chrome(req.body().clone()));
            })
            .build_as_child(&window)?;
        trace.mark("app: chrome WebView built");

        let status = if store.settings.proxy_ready() {
            "Прокси включён для музыки.".to_string()
        } else {
            String::new()
        };
        let perms = Perms::new(&store.settings);
        perms.update_sites(&store.site_rules);
        let guard = security::Guard::default();
        guard.set_strict(store.settings.redirect_guard);
        let dl_guard = Arc::new(AtomicBool::new(store.settings.download_guard));
        let net_guard = Arc::new(AtomicBool::new(store.settings.protection_on));
        let ipc_tx = ipc_tx.clone();
        adblock::init();
        trace.mark("app: adblock init");
        crate::userscripts::refresh();
        trace.mark("app: userscripts registry");
        {
            let p = proxy.clone();
            let pid = profile_id.to_string();
            std::thread::spawn(move || {
                crate::storage::set_current_profile(&pid);
                if crate::userscripts::fetch_missing_assets() {
                    let _ = p.send_event(UserEvent::ScriptsChanged);
                }
            });
        }
        let inject = adblock::inject_script(&store.settings, &store.site_rules);
        let inject_private = adblock::inject_script_private(&store.settings, &store.site_rules);
        let winter_light_on =
            storage::winter_active(&store.settings) && store.settings.garland_mode != "off";
        trace.mark("app: inject scripts built");
        let ai_history = store.ai_history.clone();
        let rules_url = store.settings.adblock_rules_url.clone();
        let rules_auto = store.settings.adblock_rules_auto_update;

        // Тихая проверка обновлений при старте: сеть в отдельном потоке, UI не ждёт.
        {
            let p = proxy.clone();
            std::thread::spawn(move || {
                let _ = p.send_event(UserEvent::Update(update::check()));
            });
        }
        // Обновление правил блокировки — не чаще раза в сутки и только при согласии.
        if rules_auto && !rules_url.trim().is_empty() && adblock::update_due() {
            let p = proxy.clone();
            std::thread::spawn(move || {
                let _ = p.send_event(UserEvent::RulesUpdated(adblock::check_update(&rules_url)));
            });
        }
        Ok(Self {
            profile_id: profile_id.to_string(),
            guest,
            profiles_cache,
            profiles_running: std::collections::HashSet::new(),
            window,
            maximized: false,
            minimized: false,
            particle_pause_active: false,
            particle_dim_active: false,
            minimized_since: None,
            minimize_handled: false,
            minimize_probed: false,
            fullscreen: false,
            fullbar: false,
            maximized_before_fullscreen: false,
            video_fullscreen_tab: None,
            video_window_fullscreen: false,
            video_was_maximized: false,
            last_video_fullscreen: false,
            last_chrome_size: (0.0, 0.0),
            chrome,
            web_context,
            music_context: None,
            vpn_context: None,
            tabs: Vec::new(),
            active: 0,
            active_pane: 0,
            last_active_idx: usize::MAX,
            shown_tab: None,
            preload_tab: None,
            hide_after: Vec::new(),
            next_id: 1,
            store,
            panel: None,
            suggesting: false,
            suggest_rect: None,
            panel_rect: None,
            collapsed_groups: HashSet::new(),
            last_overlay: u8::MAX,
            chrome_clipped: false,
            chrome_region: None,
            blocked: 0,
            blocked_site: HashMap::new(),
            blocked_domains: HashMap::new(),
            yt_blocked: 0,
            last_blocked: Instant::now(),
            inject,
            inject_private,
            winter_light_on,
            newtab_cache: None,
            history_sig: 0,
            bookmarks_sig: 0,
            downloads_sig: 0,
            lists_sent: false,
            proxy_status: status,
            proxy,
            ipc_tx,
            args,
            guard,
            perms,
            downloads: downloads::load_downloads()
                .into_iter()
                .map(|e| DownloadItem {
                    id: e.id,
                    url: e.url,
                    name: e.name,
                    path: e.path,
                    bytes: e.bytes,
                    total: e.total,
                    speed: e.speed,
                    state: e.state,
                    reason: e.reason,
                    tab: e.tab,
                    created: e.created,
                    finished: e.finished,
                })
                .collect(),
            last_dl_ui: Instant::now(),
            download_bubble: None,
            closed: Vec::new(),
            status: String::new(),
            recovery: 0,
            recovery_session: Vec::new(),
            recovery_active: 0,
            bad_override: None,
            bad_override_pane: 0,
            pending_destroy: Vec::new(),
            ram_mb: 0.0,
            cpu_pct: 0.0,
            procs: 0,
            last_sample: monitor::Sample::default(),
            last_sample_at: Instant::now(),
            last_snapshot: Instant::now(),
            last_session_sig: String::new(),
            restoring: false,
            dl_guard,
            net_guard,
            adblock_report: String::new(),
            adblock_error: String::new(),
            adblock_busy: false,
            last_heap: Instant::now(),
            freed_pending: None,
            last_freed: 0.0,
            ms_last_sweep: Instant::now(),
            last_sys: Instant::now(),
            sys_mem: monitor::system_memory(),
            battery: monitor::power_status(),
            ms_effective: (5, 30),
            ms_auto_level: 0,
            tab_menu: None,
            dom_overlay: None,
            tab_card_rect: None,
            ctx_menu_tab: None,
            ff_ctx: Arc::new(AtomicBool::new(false)),
            gesture_at: Arc::new(AtomicU64::new(0)),
            clean_size: 0,
            clean_scanning: false,
            usage: Vec::new(),
            usage_pending: 0,
            usage_scanning: false,
            qr: None,
            warp_status: "Unknown".to_string(),
            warp_error: String::new(),
            warp_busy: false,
            warp_since: None,
            warp_last_check: Instant::now() - Duration::from_secs(60),
            warp_auto_pending: false,
            vpn_proxy_port: None,
            vpn: vpn::VpnManager::new(),
            vpn_route,
            vpn_error: String::new(),
            vpn_busy: false,
            vpn_tor: None,
            vpn_tor_available,
            vpn_started_at: None,
            vpn_country,
            private_tor,
            vpn_pending_url: None,
            startup_ms: 0,
            start_trace: trace,
            start_trace_load: false,
            start_trace_frame: false,
            vault: None,
            vault_exists: vault::exists(),
            vault_error: String::new(),
            vault_last_use: Instant::now(),
            vault_prompt: None,
            vault_prompt_at: Instant::now(),
            vault_revealed: None,
            vault_undo: Vec::new(),
            gm_menus: HashMap::new(),
            userscript_pages: HashMap::new(),
            gm_rate: HashMap::new(),
            pending_userscripts: HashMap::new(),
            userscript_token: 0,
            vault_breach: Vec::new(),
            vault_breach_busy: false,
            vault_breach_error: String::new(),
            vault_never: vault::never_list(),
            vault_counts: HashMap::new(),
            vault_manual_lock: false,
            pw_lock_check: Instant::now(),
            import_targets: Vec::new(),
            ai_history,
            ai_context: None,
            ai_busy: false,
            ai_error: String::new(),
            ai_model: ai::MODEL_LABEL.to_string(),
            update_checking: false,
            update_result: None,
        })
    }

    fn logical_size(&self) -> (f64, f64) {
        // F11: tao может отдать промежуточный inner_size (наблюдали 28 px)
        // сразу после set_fullscreen, и chrome-слой остаётся сжатым, пока
        // не придёт следующий resize. Borderless-fullscreen всегда занимает
        // весь текущий монитор, поэтому берём его размер — раскладка
        // получается корректной с первого кадра.
        if self.fullscreen {
            if let Some(m) = self.window.current_monitor() {
                let s = m.size();
                let sf = m.scale_factor();
                return (s.width as f64 / sf, s.height as f64 / sf);
            }
        }
        let sf = self.window.scale_factor();
        let s = self.window.inner_size();
        (s.width as f64 / sf, s.height as f64 / sf)
    }

    /// Цвет фона WebView2 до первой отрисовки страницы — ровно --bg активной темы.
    /// Для URL-вкладок: учитывает каскад ui.html (style-chrome/style-firefox/amoled).
    fn theme_bg(&self) -> (u8, u8, u8, u8) {
        let light = self.store.settings.light();
        let theme = self.store.settings.theme.as_str();
        let style = self.store.settings.ui_style.as_str();
        let (r, g, b) = match (style, theme) {
            ("chrome", "light") => (0xde, 0xe1, 0xe6), // #dee1e6
            ("chrome", _) => (0x20, 0x21, 0x24),        // #202124
            ("firefox", "light") => (0xf0, 0xf0, 0xf4), // #f0f0f4
            ("firefox", _) => (0x1c, 0x1b, 0x22),       // #1c1b22
            (_, "amoled") => (0x00, 0x00, 0x00),        // #000000
            ("apple", "light") => (0xf5, 0xf5, 0xf7),   // #f5f5f7
            ("apple", _) => (0x1c, 0x1c, 0x1e),         // #1c1c1e
            ("helium", "light") => (0xf4, 0xf4, 0xf4),  // #f4f4f4
            ("helium", _) => (0x20, 0x21, 0x24),        // #202124
            _ if light => (0xf2, 0xf5, 0xfa),           // #f2f5fa
            _ => (0x0c, 0x10, 0x18),                    // #0c1018
        };
        (r, g, b, 255)
    }

    /// Базовый цвет newtab.html — первый кадр страницы и фон WebView2 новой вкладки.
    /// Должен совпадать с {{BASE}} в newtab.html и с --load-bg в ui.html.
    fn newtab_base(&self) -> ((u8, u8, u8, u8), &'static str) {
        newtab_base_for(&self.store.settings)
    }

    /// Обновляет DefaultBackgroundColor всех WebView2 при смене темы/пресета/обоев.
    /// WebView2 красит этим цветом область до первого кадра страницы.
    fn refresh_webview_backgrounds(&mut self) {
        self.newtab_cache = None;
        let nt = self.newtab_base().0;
        let url_bg = self.theme_bg();
        for t in self.tabs.iter() {
            let bg = if t.url.is_empty() || t.url == "orvyn://newtab" {
                nt
            } else {
                url_bg
            };
            if let Some(wv) = t.webview.as_ref() {
                let _ = wv.set_background_color(bg);
            }
        }
        // Фон HWND окна под прозрачным chrome-WebView должен совпадать с темой,
        // иначе при смене темы/пресстве под панелями и пустыми Areas виден старый цвет.
        let hwnd = self.chrome.hwnd().0 as isize;
        Self::apply_window_bg_color(hwnd, nt);
    }

    /// Перекрашивает фон клиентской области окна HWND в цвет темы (сплошная кисть).
    /// Используется при смене темы/пресета, чтобы под прозрачным chrome-слоем не
    /// просвечивал цвет предыдущей темы (мерцание / чёрная или белая полоса).
    fn apply_window_bg_color(hwnd: isize, color: (u8, u8, u8, u8)) {
        // COLORREF = 0x00BBGGRR
        let colorref = ((color.2 as u32) << 16) | ((color.1 as u32) << 8) | (color.0 as u32);
        let brush = unsafe { CreateSolidBrush(colorref) };
        if brush != 0 {
            let old = unsafe { SetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND, brush) };
            if old != 0 {
                let _ = unsafe { DeleteObject(old) };
            }
            let _ = unsafe { InvalidateRect(hwnd, 0, 1) };
        }
    }

    /// Видео активной вкладки в полноэкранном режиме элемента (F на YouTube).
    fn in_video_fullscreen(&self) -> bool {
        self.video_fullscreen_tab
            .and_then(|id| self.tabs.get(self.active).map(|t| t.id == id))
            .unwrap_or(false)
    }

    /// Ставит окно поверх панели задач. Borderless-fullscreen сам по себе
    /// растягивает окно на монитор, но taskbar остаётся topmost и перекрывает
    /// нижние 48 px; Chrome/Firefox в полноэкранном видео поднимают окно выше.
    fn set_window_topmost(&self, on: bool) {
        let hwnd =
            windows::Win32::Foundation::HWND(self.window.hwnd() as *mut std::ffi::c_void);
        let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
        // Одного topmost мало: оболочка Windows продолжает рисовать панель
        // задач поверх. MarkFullscreenWindow — штатный сигнал shell'у, который
        // используют браузеры и игры; он прячет taskbar, пока окно в fullscreen.
        self.mark_taskbar_fullscreen(on);
    }

    fn mark_taskbar_fullscreen(&self, on: bool) {
        use windows::core::{GUID, IUnknown};
        use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
        use windows::Win32::UI::Shell::ITaskbarList2;
        // CLSID_TaskbarList: {56FDF344-FD6D-11d0-958A-006097C9A090}.
        const CLSID_TASKBAR_LIST: GUID = GUID::from_u128(0x56FDF344_FD6D_11D0_958A_006097C9A090);
        let hwnd =
            windows::Win32::Foundation::HWND(self.window.hwnd() as *mut std::ffi::c_void);
        unsafe {
            if let Ok(tb) =
                CoCreateInstance::<_, ITaskbarList2>(&CLSID_TASKBAR_LIST, None::<&IUnknown>, CLSCTX_ALL)
            {
                let _ = tb.HrInit();
                let _ = tb.MarkFullscreenWindow(hwnd, on);
            }
        }
    }

    /// Видео попросило полный экран: убираем панель задач так же, как Firefox,
    /// через borderless-fullscreen окна. Если F11 уже включён, окно не трогаем.
    fn enter_video_window_fullscreen(&mut self) {
        if self.video_window_fullscreen || self.fullscreen {
            return;
        }
        self.video_was_maximized = self.window.is_maximized();
        self.video_window_fullscreen = true;
        self.window
            .set_fullscreen(Some(Fullscreen::Borderless(self.window.current_monitor())));
        self.set_window_topmost(true);
    }

    /// Видео вышло из полного экрана: возвращаем окно в прежний режим.
    /// Если полноэкранное окно включил пользователь через F11, его не трогаем.
    fn exit_video_window_fullscreen(&mut self) {
        if !self.video_window_fullscreen {
            return;
        }
        self.video_window_fullscreen = false;
        self.set_window_topmost(false);
        self.window.set_fullscreen(None);
        if self.video_was_maximized {
            self.window.set_maximized(true);
        }
        self.video_was_maximized = false;
    }

    /// Контент всегда занимает всю область под chrome-баром. Панель рисуется
    /// поверх страницы через клип-регион chrome-слоя, а не сжатием WebView2.
    fn content_rect(&self) -> Rect {
        let (w, h) = self.logical_size();
        let top = if self.in_video_fullscreen() { 0.0 } else { self.chrome_bar_height() };
        rect(0.0, top, w, (h - top).max(1.0))
    }

    /// Ширина левой панели и остатка для split view. Ручка не даёт панелям
    /// стать уже SPLIT_MIN; в очень узком окне минимум уменьшается до половины.
    fn split_widths(usable: f64, ratio: f64) -> (f64, f64) {
        let usable = usable.max(2.0);
        let min = SPLIT_MIN.min(usable / 2.0).max(1.0);
        let max = (usable - min).max(min);
        let first = (usable * ratio.clamp(0.0, 1.0))
            .round()
            .clamp(min, max);
        (first, (usable - first).max(1.0))
    }

    /// Прямоугольники двух панелей split view в логических пикселях.
    /// Возвращает (место главной страницы, место правой панели) с учётом swap.
    /// Между ними SPLIT_GAP фона окна — без наложения WebView2.
    fn split_rects(&self, flipped: bool, ratio: f64) -> (Rect, Rect) {
        let (w, h) = self.logical_size();
        let top = if self.in_video_fullscreen() {
            0.0
        } else {
            self.chrome_bar_height()
        };
        let (first_w, second_w) = Self::split_widths((w - SPLIT_GAP).max(2.0), ratio);
        let (main_x, main_w, split_x, split_w) = if flipped {
            (first_w + SPLIT_GAP, second_w, 0.0, first_w)
        } else {
            (0.0, first_w, first_w + SPLIT_GAP, second_w)
        };
        (
            rect(main_x, top, main_w, (h - top).max(1.0)),
            rect(split_x, top, split_w, (h - top).max(1.0)),
        )
    }

    /// Полоса захвата ручки split view в логических пикселях: (x, y, w, h).
    /// Ручка стоит по центру зазора и не зависит от swap — панели меняются
    /// местами, а линия остаётся на том же месте.
    fn split_handle_rect(&self) -> Option<(f64, f64, f64, f64)> {
        if self.in_video_fullscreen() {
            return None;
        }
        let t = self.tabs.get(self.active)?;
        if t.split.is_none() {
            return None;
        }
        let (w, h) = self.logical_size();
        let top = self.chrome_bar_height();
        let (first, _) = Self::split_widths((w - SPLIT_GAP).max(2.0), t.split_ratio);
        let line = first + SPLIT_GAP / 2.0;
        let x0 = (line - SPLIT_HANDLE / 2.0).max(0.0);
        let x1 = (line + SPLIT_HANDLE / 2.0).min(w.max(1.0));
        Some((x0, top, (x1 - x0).max(1.0), (h - top).max(1.0)))
    }

    /// Обрезает chrome-WebView до верхней строки + прямоугольников оверлея
    /// (карточка панели, подсказки) и ручки split view. Так контент остаётся
    /// видимым и принимает клики вокруг оверлея, а не под пустым chrome-слоем.
    fn apply_overlay_region(&mut self, overlay: u8, vf: bool) {
        let (w, h) = self.logical_size();
        // F11: страница занимает всё окно, а верхняя строка выезжает поверх
        // неё по наведению. Клип-регион в этот момент равен полной высоте
        // строки, но content_rect() не меняется — страница не прыгает.
        // Когда строка спрятана, chrome всё равно остаётся сверху узкой
        // полосой 5 px: иначе контент перекрыл бы её и наведение на верхний
        // край никогда бы не сработало.
        let hot = self.fullscreen && !vf;
        let fullbar = hot && self.fullbar;
        let top = if fullbar {
            let (a, b, c) = self.chrome_rows();
            a + b + c
        } else if hot {
            5.0
        } else {
            self.chrome_bar_height()
        };
        let sf = self.window.scale_factor();
        let hwnd = self.chrome.hwnd();
        // Меню вкладки (3) — нативное окно поверх всего: регион не нужен.
        if vf || overlay == 3 {
            if self.chrome_clipped {
                self.chrome_clipped = false;
                self.chrome_region = None;
                let _ = unsafe { SetWindowRgn(hwnd.0 as isize, 0, 1) };
            }
            return;
        }
        let clamp_box = |px: f64, py: f64, pw: f64, ph: f64| {
            let x_max = w.max(1.0);
            let y_max = h.max(1.0);
            let x_last = (x_max - 1.0).max(0.0);
            let y_last = (y_max - 1.0).max(0.0);
            // Без clamp(min, max): если окно внезапно стало крошечным,
            // min мог оказаться больше max и Rust паниковал (fail fast).
            let x0 = px.max(0.0).min(x_last);
            let y0 = py.max(top.min(y_last)).min(y_last);
            let x1 = (px + pw).max(x0).min(x_max);
            let y1 = (py + ph).max(y0).min(y_max);
            (x0, y0, x1, y1)
        };
        // Прямоугольник оверлея в логических пикселях: карточка панели,
        // список подсказок или меню, нарисованное в ui.html (#bmmenu).
        // При overlay == 0 подсказки уже закрыты: их старый прямоугольник
        // не должен оставлять лишнюю полосу.
        let pop = if overlay == 0 {
            None
        } else if overlay == 1 {
            // Панель: клипим только по реальной высоте карточки, а не всей колонке до низа окна.
            self.panel_rect.map(|(px, py, pw, ph)| clamp_box(px, py, pw, ph))
        } else if overlay == 4 {
            // Меню закладки: клипим строку + его реальный прямоугольник.
            self.dom_overlay.map(|(px, py, pw, ph)| clamp_box(px, py, pw, ph))
        } else if overlay == 5 {
            // Карточка вкладки: её прямоугольник добавляется ниже отдельно.
            None
        } else {
            // Подсказки: верхняя строка + список. 24 px запаса — тень списка.
            self.suggest_rect.map(|(x, y, rw, rh)| {
                let pad = 24.0;
                let x0 = (x - pad).max(0.0);
                let y0 = (y - pad).max(0.0);
                let x1 = (x + rw + pad).min(w);
                let y1 = (y + rh + pad).min(h);
                (x0, y0, x1, y1)
            })
        };
        // Карточка вкладки может висеть ниже верхней строки. Она живёт в
        // chrome-слое и должна быть видна поверх контента, поэтому входит в
        // регион независимо от того, открыта ли ещё и панель.
        let card = self
            .tab_card_rect
            .map(|(px, py, pw, ph)| clamp_box(px, py, pw, ph));
        // Ручка-разделитель живёт в chrome-слое и должна получать мышь,
        // поэтому её полоса входит в регион даже без открытой панели.
        let handle = self
            .split_handle_rect()
            .map(|(px, py, pw, ph)| clamp_box(px, py, pw, ph));
        // Панель загрузок Chrome живёт у нижнего края окна и перекрывает
        // страницу без изменения размеров content WebView2.
        let bubble = self
            .download_bubble
            .map(|_| clamp_box(0.0, h - DOWNLOAD_BUBBLE_H, w, DOWNLOAD_BUBBLE_H));
        let to_px = |r: (f64, f64, f64, f64)| {
            (
                (r.0 * sf).round() as i32,
                (r.1 * sf).round() as i32,
                (r.2 * sf).round() as i32,
                (r.3 * sf).round() as i32,
            )
        };
        let pop_px = pop.map(to_px).unwrap_or((-1, -1, -1, -1));
        let card_px = card.map(to_px).unwrap_or((-1, -1, -1, -1));
        let handle_px = handle.map(to_px).unwrap_or((-1, -1, -1, -1));
        let bubble_px = bubble.map(to_px).unwrap_or((-1, -1, -1, -1));
        if !hot
            && pop_px.0 == -1
            && card_px.0 == -1
            && handle_px.0 == -1
            && bubble_px.0 == -1
        {
            if self.chrome_clipped {
                self.chrome_clipped = false;
                self.chrome_region = None;
                let _ = unsafe { SetWindowRgn(hwnd.0 as isize, 0, 1) };
            }
            return;
        }
        // Ключ дедупликации: верхняя строка + все прямоугольники.
        let key = ChromeRegion {
            width: (w * sf).round() as i32,
            bar_h: (top * sf).round() as i32,
            pop: pop_px,
            card: card_px,
            handle: handle_px,
            bubble: bubble_px,
        };
        if self.chrome_clipped && self.chrome_region == Some(key) {
            return;
        }
        self.chrome_clipped = true;
        self.chrome_region = Some(key);
        unsafe {
            let bar = CreateRectRgn(0, 0, key.width, key.bar_h);
            for (x0, y0, x1, y1) in [pop_px, card_px, handle_px, bubble_px] {
                if x0 != -1 {
                    let r = CreateRectRgn(x0, y0, x1, y1);
                    CombineRgn(bar, bar, r, RGN_OR);
                    DeleteObject(r);
                }
            }
            if SetWindowRgn(hwnd.0 as isize, bar, 1) == 0 {
                // Не удалось — снимаем регион, chrome останется полноэкранным.
                self.chrome_clipped = false;
                self.chrome_region = None;
                DeleteObject(bar);
            }
        }
    }

    /// Реальные высоты трёх рядов верхней строки в логических пикселях.
    /// Это единственный источник истины: ui.html выставляет эти значения
    /// напрямую, а content_rect() отдаёт их сумму контентному WebView2.
    /// Ноль означает, что ряд скрыт (скрытый тулбар/полоса закладок).
    fn chrome_rows(&self) -> (f64, f64, f64) {
        // Высота полос зависит от пресета. ui.html получает эти числа в
        // состоянии и ставит их inline, поэтому CSS-значения пресетов — только
        // запасные для самого первого кадра до window.render().
        let (tabbar, toolbar) = match self.store.settings.ui_style.as_str() {
            "chrome" => (TABBAR_CHROME_H, TOOLBAR_CHROME_H),
            "helium" => (TABBAR_HELIUM_H, TOOLBAR_HELIUM_H),
            "firefox" => (TABBAR_FIREFOX_H, TOOLBAR_FIREFOX_H),
            "apple" => (TABBAR_APPLE_H, TOOLBAR_APPLE_H),
            _ => (TABBAR_H, TOOLBAR_H),
        };
        let toolbar = if self.store.settings.toolbar_hidden {
            0.0
        } else if self.store.settings.address_row {
            TOOLBAR_ROW_H
        } else {
            toolbar
        };
        let bookmarks = if self.bookmarks_bar_visible() {
            if self.store.settings.ui_style == "firefox" {
                BOOKMARKS_FIREFOX_H
            } else {
                BOOKMARKS_H
            }
        } else {
            0.0
        };
        (tabbar, toolbar, bookmarks)
    }

    fn chrome_bar_height(&self) -> f64 {
        if self.fullscreen {
            // Полный экран как в Chrome: остаётся только страница. Высоты рядов
            // при этом не обнуляем — их получает ui.html, чтобы после выхода
            // из fullscreen не было кадра с нулевой верхней строкой.
            return 0.0;
        }
        let (tabbar, toolbar, bookmarks) = self.chrome_rows();
        tabbar + toolbar + bookmarks
    }

    /// Полоса закладок включена настройкой и видна, пока не скрыт весь тулбар.
    /// Пустой список закладок не скрывает полосу: ui.html рисует её с кнопкой
    /// «+», и высота в Rust обязана совпадать с тем, что реально видно.
    fn bookmarks_bar_visible(&self) -> bool {
        self.store.settings.bookmarks_bar && !self.store.settings.toolbar_hidden
    }

    fn layout(&mut self) {
        let (w, h) = self.logical_size();
        // Full-size chrome avoids WebView2 white flash on resize. Z-order controls input.
        // Размер меняем только при реальном изменении: лишний put_Bounds — это
        // перерисовка всего chrome-слоя и возможный кадр фона окна.
        if (w, h) != self.last_chrome_size {
            self.last_chrome_size = (w, h);
            let _ = self.chrome.set_bounds(rect(0.0, 0.0, w, h));
        }
        let vf = self.in_video_fullscreen();
        // Split view: главная страница получает свою половину, правая панель —
        // вторую. Без split (и в полноэкранном видео) cr совпадает с полным
        // content_rect(), как раньше.
        let split_meta = if vf {
            None
        } else {
            self.tabs
                .get(self.active)
                .and_then(|t| t.split.as_ref().map(|_| (t.split_flipped, t.split_ratio)))
        };
        let (cr, split_cr) = match split_meta {
            Some((flipped, ratio)) => self.split_rects(flipped, ratio),
            None => {
                let full = self.content_rect();
                (full, full)
            }
        };
        // Видео в fullscreen: хром скрыт, контент занимает всё окно и лежит сверху.
        if vf != self.last_video_fullscreen {
            self.last_video_fullscreen = vf;
            let _ = self.chrome.set_visible(!vf);
            // Форсируем повторную укладку z-порядка ниже.
            self.last_overlay = u8::MAX;
        }

        // URL-вкладка готова по Finished. Новая вкладка ждёт {rb:"ready"} из
        // newtab.html (после реального первого кадра): WebView2 иначе успевает
        // показать пустой документ (#121212 в тёмной теме) до отрисовки страницы.
        for t in self.tabs.iter_mut() {
            let newtab = t.url.is_empty() || t.url == "orvyn://newtab";
            if t.first_load && !t.loading && !newtab {
                t.first_load = false;
            }
        }
        let active_ready = !self.store.settings.minimize_placeholder
            || self
                .tabs
                .get(self.active)
                .map(|t| !t.first_load)
                .unwrap_or(true);
        let active_id = self.tabs.get(self.active).map(|t| t.id);

        // Preload-вкладку показывали «под» старой только ради первого кадра.
        // Если активной стала другая, прежнюю прячем сразу: иначе она навсегда
        // остаётся видимой для WebView2 и продолжает крутить rAF в фоне.
        if let Some(pid) = self.preload_tab {
            if Some(pid) != active_id && Some(pid) != self.shown_tab {
                if let Some(t) = self.tabs.iter().find(|t| t.id == pid) {
                    if let Some(wv) = t.webview.as_ref() {
                        let _ = wv.set_visible(false);
                        let _ = wv.set_memory_usage_level(MemoryUsageLevel::Low);
                    }
                }
                self.preload_tab = None;
            }
        }

        // Готовящуюся вкладку показываем сразу, но ПОД уже видимой: контроллер
        // видим для Chromium (страница получает кадры и присылает ready), а глаз
        // всё ещё видит старую вкладку — или theme-фон, если она первая.
        if !active_ready {
            if self.tabs.get(self.active).map(|t| t.first_load).unwrap_or(false) {
                self.preload_tab = active_id;
            }
            if let Some(t) = self.tabs.get(self.active) {
                if t.first_load {
                    if let Some(wv) = t.webview.as_ref() {
                        let _ = wv.set_bounds(cr);
                        let _ = wv.set_visible(true);
                        let _ = wv.set_memory_usage_level(MemoryUsageLevel::Normal);
                        let below = self
                            .shown_tab
                            .filter(|pid| Some(*pid) != active_id)
                            .and_then(|pid| self.tabs.iter().find(|x| x.id == pid))
                            .and_then(|x| x.webview.as_ref())
                            .map(|x| x.hwnd())
                            .unwrap_or_else(|| self.chrome.hwnd());
                        let _ = unsafe {
                            SetWindowPos(wv.hwnd(), Some(below), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)
                        };
                    }
                }
            }
        }

        // Показываем активную только когда её первый кадр готов. Старую скрываем
        // строго после показа новой: без «дыры» между кадрами нечему просвечивать.
        if active_ready {
            if let Some(wv) = self.tabs.get(self.active).and_then(|t| t.webview.as_ref()) {
                // Размер задаём до показа: иначе первый кадр может уйти старым/нулевым.
                let _ = wv.set_bounds(cr);
                let _ = wv.set_visible(true);
                let _ = wv.set_memory_usage_level(MemoryUsageLevel::Normal);
                if self.active != self.last_active_idx {
                    let _ = wv.focus();
                }
                if let Some(t) = self.tabs.get(self.active) {
                    let _ = wv.zoom(t.zoom);
                }
            }
            if self.shown_tab != active_id {
                // Новая вкладка поверх старой. Старую не скрываем сразу: пока новая
                // не отрисовала первый кадр, под ней видна старая, а не чёрный слой.
                if let Some(wv) = self.tabs.get(self.active).and_then(|t| t.webview.as_ref()) {
                    let _ = unsafe {
                        SetWindowPos(wv.hwnd(), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)
                    };
                    // Вкладка стала видимой (в т.ч. после ready) — ввод должен идти в страницу.
                    let _ = wv.focus();
                }
                if let Some(prev_id) = self.shown_tab {
                    if Some(prev_id) != active_id
                        && !self.hide_after.iter().any(|(id, _)| *id == prev_id)
                    {
                        // Очередь, а не одно поле: при быстром переключении вкладок
                        // иначе терялись промежуточные и оставались видимыми в фоне.
                        self.hide_after.push((prev_id, Instant::now()));
                    }
                }
                self.shown_tab = active_id;
            }
        }
        if active_ready && self.preload_tab == active_id {
            self.preload_tab = None;
        }
        self.last_active_idx = self.active;

        // Bounds только активной вкладке: скрытые получат актуальные размеры при выборе.
        // Раньше здесь был цикл по всем WebView2 — лишние синхронные COM-вызовы в горячем пути.
        if !active_ready {
            if let Some(wv) = self.tabs.get(self.active).and_then(|t| t.webview.as_ref()) {
                let _ = wv.set_bounds(cr);
            }
        }

        // Z-order перекладываем только при смене режима, а не при каждом ресайзе.
        // 0 — контент сверху, 1 — боковая панель, 2 — подсказки омнибокса,
        // 3 — меню вкладки, 4 — меню из ui.html с известным прямоугольником,
        // 7 — нижняя панель загрузок Chrome.
        let overlay = if self.tab_menu.is_some() {
            3
        } else if self.suggesting {
            2
        } else if self.panel.is_some() {
            1
        } else if self.dom_overlay.is_some() {
            4
        } else if self.tab_card_rect.is_some() {
            5
        } else if self.download_bubble.is_some() {
            // 7 — панель загрузок Chrome: не модальная, фокус у страницы.
            7
        } else {
            0
        };
        // Панель/подсказки: chrome обрезается до строки + прямоугольника оверлея
        // и остаётся сверху. Контент не меняет размер и виден вокруг.
        self.apply_overlay_region(overlay, vf);
        // 6 — F11-строка выехала поверх страницы. Для z-order это тот же
        // «chrome сверху», но без модального флага и без перехвата фокуса.
        let mode = if overlay == 0 && self.fullscreen && !vf {
            6
        } else {
            overlay
        };
        // Если открыт оверлей, chrome обязан быть выше контента: layout мог поднять
        // только что показанную вкладку наверх (без этого панель уходит под страницу).
        if mode != 0 && !vf {
            let _ = unsafe {
                SetWindowPos(self.chrome.hwnd(), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)
            };
        }
        if mode != self.last_overlay {
            self.last_overlay = mode;
            // Флаг для страницы: клик/Escape по контенту закрывает оверлей.
            // Карточка вкладки и F11-строка — не модальные: флаг не ставим.
            let overlay_open = mode != 0 && mode != 5 && mode != 6 && mode != 7;
            if let Some(wv) = self.tabs.get(self.active).and_then(|t| t.webview.as_ref()) {
                let flag = if overlay_open { "true" } else { "false" };
                let _ = wv.evaluate_script(&format!("window.__orvynOverlay = {};", flag));
            }
            if mode != 0 {
                // Панель, подсказки, карточка вкладки и F11-строка рисуются
                // в chrome-слое поверх страницы.
                let _ = unsafe {
                    SetWindowPos(self.chrome.hwnd(), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)
                };
                // Фокус chrome нужен панели и подсказкам для Escape/кликов;
                // ховер-карточке, F11-строке и панели загрузок он не нужен.
                if mode != 5 && mode != 6 && mode != 7 {
                    let _ = self.chrome.focus();
                }
            } else if let Some(wv) = self
                .tabs
                .get(self.active)
                .filter(|t| !t.first_load)
                .and_then(|t| t.webview.as_ref())
            {
                // Контент наверх: страница снова принимает ввод.
                // Неподготовленную (first_load) вкладку не поднимаем — её покажет
                // ветка shown_tab, когда придёт ready.
                let _ = unsafe {
                    SetWindowPos(wv.hwnd(), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)
                };
                let _ = wv.focus();
            }
        }

        // Правая панель активной вкладки. Размер задаём всегда (в т.ч. пока
        // скрыта), показываем только после первого кадра — как главную.
        let split_state = self.tabs.get(self.active).and_then(|t| {
            t.split
                .as_ref()
                .map(|sp| (sp.first_load, sp.webview.is_some()))
        });
        if let Some((first_load, alive)) = split_state {
            if alive {
                if let Some(wv) = self
                    .tabs
                    .get(self.active)
                    .and_then(|t| t.split.as_ref())
                    .and_then(|sp| sp.webview.as_ref())
                {
                    let _ = wv.set_bounds(split_cr);
                    if !first_load && !vf {
                        let _ = wv.set_visible(true);
                        let _ = wv.set_memory_usage_level(MemoryUsageLevel::Normal);
                        if overlay != 0 || self.fullscreen {
                            let _ = unsafe {
                                SetWindowPos(self.chrome.hwnd(), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)
                            };
                        } else {
                            let _ = unsafe {
                                SetWindowPos(wv.hwnd(), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)
                            };
                            if self.active_pane == 1 {
                                let _ = wv.focus();
                            }
                        }
                    } else {
                        let _ = wv.set_visible(false);
                    }
                }
            }
        }

        // Полоса ручки split view — это зазор между панелями, поэтому она
        // никогда не перекрыта WebView2. Без оверлея поднимаем контент:
        // chrome-слой остаётся снизу и не перехватывает клики по странице.
        // В F11 chrome, наоборот, всегда сверху: он обрезан до полосы 5 px
        // (или до выехавшей строки), и именно она ловит наведение у края.
        if !vf && overlay == 0 && !self.fullscreen {
            if let Some(wv) = self
                .tabs
                .get(self.active)
                .filter(|t| !t.first_load)
                .and_then(|t| t.webview.as_ref())
            {
                let _ = unsafe {
                    SetWindowPos(wv.hwnd(), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)
                };
            }
        }
        if !vf && self.fullscreen {
            let _ = unsafe {
                SetWindowPos(self.chrome.hwnd(), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)
            };
        }
    }

    /// Аргументы WebView2 для активного маршрута: VPN (WARP) имеет приоритет
    /// над обычным прокси из настроек. WebRTC не должен выходить напрямую.
    fn proxy_extra_args(&self, args: &str) -> String {
        if let Some(port) = self.vpn_proxy_port {
            return format!(
                "{args} --proxy-server=socks5://127.0.0.1:{port} \
                 --disable-quic \
                 --force-webrtc-ip-handling-policy=disable_non_proxied_udp"
            );
        }
        match self.store.settings.proxy_parts() {
            Some((k, h, p)) => format!("{args} --proxy-server={k}://{h}:{p}"),
            None => args.to_string(),
        }
    }

    fn newtab_html(&mut self) -> String {
        if let Some(html) = &self.newtab_cache {
            return html.clone();
        }
        let s = &self.store.settings;
        let shortcuts = if self.store.shortcuts.is_empty() {
            default_shortcuts()
        } else {
            self.store.shortcuts.clone()
        };
        let list: Vec<Value> = shortcuts
            .iter()
            .map(|x| json!({ "title": x.title, "url": x.url }))
            .collect();
        let shortcuts_json = serde_json::to_string(&list)
            .unwrap_or_else(|_| "[]".to_string())
            .replace("</", "<\\/");
        let font = match s.ui_font.as_str() {
            "system" => "system-ui, \"Segoe UI\", sans-serif",
            "arial" => "Arial, sans-serif",
            "georgia" => "Georgia, serif",
            "consolas" => "Consolas, monospace",
            _ => "\"Segoe UI\", system-ui, sans-serif",
        };
        // Класс есть всегда (в т.ч. wall-none) — так пресеты могут различать
        // «плоский фон» и пользовательские обои.
        let wall = format!("wall-{}", s.wallpaper);
        let base = self.newtab_base().1;
        // На батарее ниже порога частицы не запускаем — экономия энергии.
        let particles_on = (s.particles || s.snow) && !self.energy_low();
        // Новогодний режим на страницах включается отдельным переключателем.
        // По умолчанию выключен, поэтому даже выбранный тип newyear не рисуется.
        let particles_type = if s.particles_type == "newyear" && !s.particles_newyear_pages {
            if s.snow { "snow" } else { "stars" }
        } else if s.particles {
            s.particles_type.as_str()
        } else if s.snow {
            "snow"
        } else {
            s.particles_type.as_str()
        };
        let html = NEWTAB_HTML
            .replace("{{BASE}}", base)
            .replace("{{PARTICLES}}", if particles_on { "true" } else { "false" })
            .replace("{{PARTICLES_TYPE}}", particles_type)
            .replace("{{PARTICLES_COUNT}}", &s.particles_count.clamp(10, 5000).to_string())
            .replace("{{PARTICLES_COLOR}}", &s.particles_color)
            .replace("{{PARTICLES_COLOR_MODE}}", &s.particles_color_mode)
            .replace("{{PARTICLES_NEWYEAR_COLOR}}", &s.particles_newyear_color)
            .replace("{{PARTICLES_AUTOOPT}}", if s.particles_auto_optimize { "true" } else { "false" })
            .replace("{{PARTICLES_SCALE}}", &s.particles_scale.to_string())
            .replace("{{PARTICLES_MIXED}}", if s.particles_mixed { "true" } else { "false" })
            .replace("{{PARTICLES_SPEED}}", &s.particles_speed.to_string())
            .replace("{{PARTICLES_WIND}}", &s.particles_wind.to_string())
            .replace("{{PARTICLES_DIR}}", &s.particles_dir)
            .replace("{{PARTICLES_OPACITY}}", &s.particles_opacity.to_string())
            .replace("{{PARTICLES_TURB}}", &s.particles_turbulence.to_string())
            .replace("{{PARTICLES_GRAVITY}}", &s.particles_gravity.to_string())
            .replace("{{PARTICLES_LAYERS}}", &s.particles_layers.to_string())
            .replace("{{PARTICLES_GUSTS}}", &s.particles_gusts.to_string())
            .replace("{{PARTICLES_FOCUS_DIM}}", if s.particles_focus_dim { "true" } else { "false" })
            // Зимние украшения новой вкладки: активность, накопление на
            // поиске/плитках, отсчёт, иней, салют.
            .replace("{{WINTER_ACTIVE}}", if storage::winter_active(s) { "true" } else { "false" })
            .replace("{{NTP_SETTLE}}", if s.ntp_settle { "true" } else { "false" })
            .replace("{{NTP_SEARCH_RING}}", if s.ntp_search_ring { "true" } else { "false" })
            .replace("{{COUNTDOWN_ON}}", if s.countdown_on { "true" } else { "false" })
            .replace("{{FROST_ON}}", if s.frost_on { "true" } else { "false" })
            .replace("{{FIREWORKS_ON}}", if s.fireworks_on { "true" } else { "false" })
            .replace("{{TREE_ON}}", if s.tree_on { "true" } else { "false" })
            .replace("{{TREE_POS}}", &s.tree_pos)
            .replace("{{TREE_SIZE}}", &s.tree_size.to_string())
            .replace("{{TREE_TOYS}}", &s.tree_toys.to_string())
            .replace("{{TREE_SNOW}}", if s.tree_snow { "true" } else { "false" })
            .replace("{{TREE_STAR}}", if s.tree_star { "true" } else { "false" })
            .replace("{{TREE_GIFTS}}", if s.tree_gifts { "true" } else { "false" })
            .replace("{{TREE_WIND}}", &s.tree_wind.to_string())
            .replace("{{TREE_GARLAND}}", if s.tree_garland { "true" } else { "false" })
            .replace("{{TREE_COLORS}}", &s.tree_colors)
            .replace("{{GLOW}}", if s.glow { "true" } else { "false" })
            .replace("{{ANIM}}", if s.anim { "true" } else { "false" })
            .replace("{{THEME}}", &s.theme)
            .replace(
                "{{SEARCH_ENGINE}}",
                match s.search_engine.as_str() {
                    "google" => "google",
                    "own" => "own",
                    _ => "ddg",
                },
            )
            .replace("{{SEARCH_STYLE}}", &format!("search-{}", s.newtab_search_style))
            .replace(
                "{{STYLE}}",
                if s.ui_style == "orvyn" {
                    "style-orvyn"
                } else if s.ui_style == "firefox" {
                    "style-firefox"
                } else if s.ui_style == "apple" {
                    "style-apple"
                } else if s.ui_style == "helium" {
                    // Раскладка Chrome + собственные плоские цвета и чистая NTP.
                    "style-chrome style-helium"
                } else {
                    "style-chrome"
                },
            )
            .replace("{{ACCENT}}", &s.accent)
            .replace("{{ACCENT2}}", &s.accent2)
            .replace("{{FONT}}", font)
            .replace("{{WALL}}", &wall)
            .replace("{{SHORTCUTS}}", &shortcuts_json);
        self.newtab_cache = Some(html.clone());
        html
    }

    fn new_tab(&mut self, url: Option<String>, activate: bool) {
        self.new_tab_full(url, activate, false, false, false);
    }

    fn new_incognito(&mut self) {
        self.new_tab_full(None, true, false, false, true);
    }

    /// Готовит WebView2-контекст, который создаётся с аргументами VPN-прокси.
    /// Контекст нельзя переиспользовать с другим прокси: WebView2 фиксирует
    /// параметры окружения при первом создании, поэтому при смене порта он новый.
    fn prepare_vpn_ctx(&mut self, port: u16) -> bool {
        let stale = self
            .vpn_context
            .as_ref()
            .map(|(p, _)| *p != port)
            .unwrap_or(true);
        if stale {
            let dir = storage::data_dir().join(format!("webview-vpn-{port}"));
            self.vpn_context = Some((port, WebContext::new(Some(dir))));
        }
        true
    }

    fn prepare_music_ctx(&mut self) -> bool {
        if !self.store.settings.proxy_ready() {
            return false;
        }
        let tag = music::proxy_tag(&self.store.settings);
        let stale = self
            .music_context
            .as_ref()
            .map(|(t, _)| t != &tag)
            .unwrap_or(true);
        if stale {
            let dir = storage::data_dir().join(format!("webview-music-{tag}"));
            self.music_context = Some((tag, WebContext::new(Some(dir))));
        }
        true
    }

    fn new_tab_full(
        &mut self,
        url: Option<String>,
        activate: bool,
        force_proxy: bool,
        pinned: bool,
        incognito: bool,
    ) {
        self.start_trace.mark("tab: new_tab_full enter");
        let id = self.next_id;
        self.next_id += 1;

        let raw_url = url.clone();
        let target = raw_url.as_deref().filter(|u| !u.is_empty() && *u != "orvyn://newtab");
        // HTML новой вкладки строим только когда он реально нужен: для URL-вкладки
        // это лишняя сборка большой строки в горячем пути.
        let newtab = if target.is_none() { self.newtab_html() } else { String::new() };
        let html = if target.is_none() { Some(newtab.as_str()) } else { None };
        let background = if target.is_none() { self.newtab_base().0 } else { self.theme_bg() };
        let auto_music = raw_url.as_deref().map(music::is_music_url).unwrap_or(false);
        self.start_trace.mark("tab: NTP html ready");
        let initial_url = raw_url.clone().unwrap_or_else(|| "orvyn://newtab".to_string());
        let internal_page = target.is_none() || initial_url.starts_with("orvyn://");
        if !activate && self.store.settings.lazy_tabs && !auto_music && !incognito {
            let pos = if pinned {
                self.tabs
                    .iter()
                    .rposition(|t| t.pinned)
                    .map(|i| i + 1)
                    .unwrap_or(0)
            } else {
                self.tabs.len()
            };
            self.tabs.insert(
                pos,
                Tab {
                    id,
                    webview: None,
                    pid: 0,
                    title: "Новая вкладка".to_string(),
                    url: initial_url,
                    loading: false,
                    zoom: 1.0,
                    kind: TabKind::Web,
                    internal_page: target.is_none(),
                    proxied: false,
                    pinned,
                    incognito: false,
                    muted: false,
                    last_active: Instant::now(),
                    heap_mb: 0.0,
                    private_mb: 0.0,
            cpu_pct: 0.0,
            cpu_ticks: 0,
                    first_load: true,
                    group: String::new(),
                    frozen: false,
                    freeze_pending: false,
                    last_scroll: (0.0, 0.0),
                    scroll_restore: None,
                    favicon: String::new(),
                    nav_history: Vec::new(),
                    nav_pos: 0,
                    ms_probe_at: None,
                    ms_media: false,
                    ms_form: false,
                    ms_focus: false,
                    ms_pip: false,
                    ms_streams: 0,
                    ms_block: String::new(),
                    split: None,
                    split_flipped: false,
                    split_ratio: 0.5,
                },
            );
            self.layout();
            self.save_session();
            self.refresh();
            return;
        }
        let want_proxy = !incognito
            && (force_proxy || auto_music)
            && self.store.settings.proxy_ready();
        let proxied = want_proxy && self.prepare_music_ctx();

        let bounds = self.content_rect();
        let env = self.chrome.environment();
        let args = self.args.clone();
        let inject = if incognito {
            self.inject_private.clone()
        } else {
            self.inject.clone()
        };
        let proxy = self.proxy.clone();
        let guard = self.guard.clone();
        let perms = self.perms.clone();
        let dl_guard = self.dl_guard.clone();
        let net_guard = self.net_guard.clone();
        let ff_ctx = self.ff_ctx.clone();
        let gesture_at = self.gesture_at.clone();

        let vpn_port = self.vpn_proxy_port;
        let built = if proxied {
            let extra = self.proxy_extra_args(&args);
            let ctx = &mut self.music_context.as_mut().unwrap().1;
            spawn_webview(
                &self.window, ctx, None, &extra, incognito, true, target, html, bounds,
                &inject, proxy, self.ipc_tx.clone(), guard, perms, dl_guard, net_guard, id, 0, background,
                ff_ctx.clone(), gesture_at.clone(),
            )
        } else if let Some(port) = vpn_port {
            let extra = self.proxy_extra_args(&args);
            self.prepare_vpn_ctx(port);
            let ctx = &mut self.vpn_context.as_mut().unwrap().1;
            spawn_webview(
                &self.window, ctx, None, &extra, incognito, false, target, html, bounds,
                &inject, proxy, self.ipc_tx.clone(), guard, perms, dl_guard, net_guard, id, 0, background,
                ff_ctx.clone(), gesture_at.clone(),
            )
        } else {
            spawn_webview(
                &self.window,
                &mut self.web_context,
                Some(env),
                &args,
                incognito,
                false,
                target,
                html,
                bounds,
                &inject,
                proxy,
                self.ipc_tx.clone(),
                guard,
                perms,
                dl_guard,
                net_guard,
                id,
                0,
                background,
                ff_ctx.clone(),
                gesture_at.clone(),
            )
        };

        let wv = match built {
            Ok(w) => w,
            Err(e) => {
                log_err(&format!("не удалось создать вкладку: {e}"));
                return;
            }
        };
        // До первого Finished держим WebView скрытым: показываем theme-фон, не чёрный слой.
        let _ = wv.set_visible(false);
        self.start_trace.mark("tab: webview created");

        let initial_url = raw_url.unwrap_or_else(|| "orvyn://newtab".to_string());
        let tab_pid = webview_pid_by_hwnd(wv.hwnd().0);
        let tab = Tab {
            id,
            webview: Some(wv),
            pid: tab_pid,
            title: "Новая вкладка".to_string(),
            url: initial_url,
            loading: true,
            zoom: 1.0,
            kind: TabKind::Web,
            internal_page,
            proxied,
            pinned,
            incognito,
            muted: false,
            last_active: Instant::now(),
            heap_mb: 0.0,
            private_mb: 0.0,
            cpu_pct: 0.0,
            cpu_ticks: 0,
            first_load: true,
            group: String::new(),
            frozen: false,
            freeze_pending: false,
            last_scroll: (0.0, 0.0),
            scroll_restore: None,
            favicon: String::new(),
            nav_history: Vec::new(),
            nav_pos: 0,
            ms_probe_at: None,
            ms_media: false,
            ms_form: false,
            ms_focus: false,
            ms_pip: false,
            ms_streams: 0,
            ms_block: String::new(),
            split: None,
            split_flipped: false,
            split_ratio: 0.5,
        };

        let pos = if pinned {
            self.tabs
                .iter()
                .rposition(|t| t.pinned)
                .map(|i| i + 1)
                .unwrap_or(0)
        } else {
            self.tabs.len()
        };
        self.tabs.insert(pos, tab);
        if activate || self.tabs.len() == 1 {
            let idx = self.tabs.iter().position(|t| t.id == id).unwrap_or(0);
            self.select(idx);
        } else {
            self.layout();
        }
        self.start_trace.mark("tab: selected");
        if !self.restoring {
            self.save_session();
        }
    }

    /// Восстанавливает webview выгруженной вкладки.
    fn ensure_loaded(&mut self, idx: usize) {
        if self.tabs.get(idx).map(|t| t.webview.is_some()).unwrap_or(false) {
            return;
        }
        let Some(t) = self.tabs.get(idx) else { return };
        if let TabKind::Search(_) = t.kind {
            return;
        }
        let id = t.id;
        let url = t.url.clone();
        let zoom = t.zoom;
        let incognito = t.incognito;
        let mut proxied = t.proxied && self.store.settings.proxy_ready();
        if proxied && !self.prepare_music_ctx() {
            proxied = false;
        }
        if let Some(t) = self.tabs.get_mut(idx) {
            t.proxied = proxied;
        }

        let target = if url.is_empty() || url == "orvyn://newtab" {
            None
        } else {
            Some(url.as_str())
        };
        let newtab = if target.is_none() { self.newtab_html() } else { String::new() };
        let html = if target.is_none() { Some(newtab.as_str()) } else { None };
        let background = if target.is_none() { self.newtab_base().0 } else { self.theme_bg() };
        let bounds = self.content_rect();
        let env = self.chrome.environment();
        let args = self.args.clone();
        let inject = if incognito {
            self.inject_private.clone()
        } else {
            self.inject.clone()
        };
        let proxy = self.proxy.clone();
        let guard = self.guard.clone();
        let perms = self.perms.clone();
        let dl_guard = self.dl_guard.clone();
        let net_guard = self.net_guard.clone();
        let ff_ctx = self.ff_ctx.clone();
        let gesture_at = self.gesture_at.clone();

        let vpn_port = self.vpn_proxy_port;
        let built = if proxied {
            let extra = self.proxy_extra_args(&args);
            let ctx = &mut self.music_context.as_mut().unwrap().1;
            spawn_webview(
                &self.window, ctx, None, &extra, incognito, true, target, html, bounds,
                &inject, proxy, self.ipc_tx.clone(), guard, perms, dl_guard, net_guard, id, 0, background,
                ff_ctx.clone(), gesture_at.clone(),
            )
        } else if let Some(port) = vpn_port {
            let extra = self.proxy_extra_args(&args);
            self.prepare_vpn_ctx(port);
            let ctx = &mut self.vpn_context.as_mut().unwrap().1;
            spawn_webview(
                &self.window, ctx, None, &extra, incognito, false, target, html, bounds,
                &inject, proxy, self.ipc_tx.clone(), guard, perms, dl_guard, net_guard, id, 0, background,
                ff_ctx.clone(), gesture_at.clone(),
            )
        } else {
            spawn_webview(
                &self.window,
                &mut self.web_context,
                Some(env),
                &args,
                incognito,
                false,
                target,
                html,
                bounds,
                &inject,
                proxy,
                self.ipc_tx.clone(),
                guard,
                perms,
                dl_guard,
                net_guard,
                id,
                0,
                background,
                ff_ctx.clone(),
                gesture_at.clone(),
            )
        };

        match built {
            Ok(wv) => {
                let tab_pid = webview_pid_by_hwnd(wv.hwnd().0);
                // Скрыт до первого Finished — без чёрной вспышки.
                let _ = wv.set_visible(false);
                let _ = wv.zoom(zoom);
                let muted = self.tabs.get(idx).map(|t| t.muted).unwrap_or(false);
                if muted {
                    set_core_muted(&wv.webview(), true);
                }
                if let Some(t) = self.tabs.get_mut(idx) {
                    t.webview = Some(wv);
                    t.pid = tab_pid;
                    t.loading = true;
                    // Пробуждённая вкладка тоже стартует скрытой до первого Finished.
                    t.first_load = true;
                    t.frozen = false;
                    t.freeze_pending = false;
                    t.ms_probe_at = None;
                }
            }
            Err(e) => {
                log_err(&format!("не удалось разбудить вкладку: {e}"));
                if let Some(t) = self.tabs.get_mut(idx) {
                    t.loading = false;
                }
            }
        }
    }

    /// Создаёт WebView правой панели split view. Зеркалит `ensure_loaded`,
    /// но с pane=1 и половинным прямоугольником.
    fn ensure_split_loaded(&mut self, idx: usize) {
        let (id, url, zoom, incognito, mut proxied, flipped, ratio) = {
            let Some(t) = self.tabs.get(idx) else { return };
            let Some(sp) = t.split.as_ref() else { return };
            if sp.webview.is_some() {
                return;
            }
            (
                t.id,
                sp.url.clone(),
                sp.zoom,
                t.incognito,
                t.proxied && self.store.settings.proxy_ready(),
                t.split_flipped,
                t.split_ratio,
            )
        };
        if proxied && !self.prepare_music_ctx() {
            proxied = false;
        }
        if let Some(t) = self.tabs.get_mut(idx) {
            if let Some(sp) = t.split.as_mut() {
                sp.loading = true;
            }
        }
        let target = if url.is_empty() || url == "orvyn://newtab" {
            None
        } else {
            Some(url.as_str())
        };
        let newtab = if target.is_none() { self.newtab_html() } else { String::new() };
        let html = if target.is_none() { Some(newtab.as_str()) } else { None };
        let background = if target.is_none() {
            self.newtab_base().0
        } else {
            self.theme_bg()
        };
        let bounds = self.split_rects(flipped, ratio).1;
        let env = self.chrome.environment();
        let args = self.args.clone();
        let inject = if incognito {
            self.inject_private.clone()
        } else {
            self.inject.clone()
        };
        let proxy = self.proxy.clone();
        let guard = self.guard.clone();
        let perms = self.perms.clone();
        let dl_guard = self.dl_guard.clone();
        let net_guard = self.net_guard.clone();
        let ff_ctx = self.ff_ctx.clone();
        let gesture_at = self.gesture_at.clone();
        let vpn_port = self.vpn_proxy_port;

        let built = if proxied {
            let extra = self.proxy_extra_args(&args);
            let ctx = &mut self.music_context.as_mut().unwrap().1;
            spawn_webview(
                &self.window, ctx, None, &extra, incognito, true, target, html, bounds,
                &inject, proxy, self.ipc_tx.clone(), guard, perms, dl_guard, net_guard, id, 1,
                background, ff_ctx.clone(), gesture_at.clone(),
            )
        } else if let Some(port) = vpn_port {
            let extra = self.proxy_extra_args(&args);
            self.prepare_vpn_ctx(port);
            let ctx = &mut self.vpn_context.as_mut().unwrap().1;
            spawn_webview(
                &self.window, ctx, None, &extra, incognito, false, target, html, bounds,
                &inject, proxy, self.ipc_tx.clone(), guard, perms, dl_guard, net_guard, id, 1,
                background, ff_ctx.clone(), gesture_at.clone(),
            )
        } else {
            spawn_webview(
                &self.window,
                &mut self.web_context,
                Some(env),
                &args,
                incognito,
                false,
                target,
                html,
                bounds,
                &inject,
                proxy,
                self.ipc_tx.clone(),
                guard,
                perms,
                dl_guard,
                net_guard,
                id,
                1,
                background,
                ff_ctx.clone(),
                gesture_at.clone(),
            )
        };

        match built {
            Ok(wv) => {
                let pid = webview_pid_by_hwnd(wv.hwnd().0);
                let _ = wv.set_visible(false);
                let _ = wv.zoom(zoom);
                if self.tabs.get(idx).map(|t| t.muted).unwrap_or(false) {
                    set_core_muted(&wv.webview(), true);
                }
                if let Some(t) = self.tabs.get_mut(idx) {
                    if let Some(sp) = t.split.as_mut() {
                        sp.webview = Some(wv);
                        sp.pid = pid;
                        sp.loading = true;
                        sp.first_load = true;
                    }
                }
            }
            Err(e) => {
                log_err(&format!("не удалось создать правую панель: {e}"));
                if let Some(t) = self.tabs.get_mut(idx) {
                    if let Some(sp) = t.split.as_mut() {
                        sp.loading = false;
                    }
                }
            }
        }
    }

    /// Перемещает вкладку на новую позицию (перетаскивание, как в Chrome).
    fn move_tab(&mut self, id: usize, index: usize) {
        let Some(from) = self.tabs.iter().position(|t| t.id == id) else { return };
        if self.tabs.len() < 2 {
            return;
        }
        let to = index.min(self.tabs.len() - 1);
        if from == to {
            return;
        }
        let active_id = self.tabs.get(self.active).map(|t| t.id);
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        if let Some(aid) = active_id {
            if let Some(pos) = self.tabs.iter().position(|t| t.id == aid) {
                self.active = pos;
            }
        }
        self.layout();
        self.refresh();
        self.save_session();
    }

    fn select(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        if idx != self.active && self.ctx_menu_tab.is_some() {
            self.close_ctx_menu();
        }
        if idx != self.active {
            // Уходящая вкладка могла держать поле ввода/TSF-контекст.
            // Снимаем фокус до скрытия, иначе ctfmon.exe может упасть.
            // Правую панель прячем сразу: иначе она остаётся видимой поверх
            // новой вкладки, у которой split нет.
            if let Some(wv) = self
                .tabs
                .get(self.active)
                .and_then(|t| t.split.as_ref())
                .and_then(|sp| sp.webview.as_ref())
            {
                let _ = wv.set_visible(false);
                let _ = wv.evaluate_script(DEFOCUS_JS);
                let _ = wv.focus_parent();
            }
            if let Some(wv) = self.tabs.get(self.active).and_then(|t| t.webview.as_ref()) {
                let _ = wv.focus_parent();
                let _ = wv.evaluate_script(DEFOCUS_JS);
            }
            // Запоминаем прокрутку/фавикон уходящей вкладки, если она жива.
            self.probe_tab(self.active);
        }
        // Если уходящая вкладка была в video fullscreen — выходим из него,
        // иначе хром останется скрытым на другой вкладке.
        if self.in_video_fullscreen() {
            if let Some(wv) = self.tabs.get(self.active).and_then(|t| t.webview.as_ref()) {
                let _ = wv.evaluate_script(
                    "if (document.fullscreenElement) { try { document.exitFullscreen(); } catch (e) {} }",
                );
            }
            self.video_fullscreen_tab = None;
            self.exit_video_window_fullscreen();
        }
        self.resume_tab(idx);
        self.active = idx;
        self.active_pane = 0;
        self.panel = None;
        self.tab_menu = None;
        self.ensure_loaded(idx);
        self.ensure_split_loaded(idx);
        if let Some(t) = self.tabs.get_mut(idx) {
            t.last_active = Instant::now();
        }
        self.layout();
        self.refresh();
    }

    fn close_tab(&mut self, id: usize) {
        let Some(pos) = self.tabs.iter().position(|t| t.id == id) else { return };
        if self.bad_override == Some(id) {
            self.bad_override = None;
        }
        let active_id = self.tabs.get(self.active).map(|t| t.id);
        self.forget_userscript_pages(id);
        let mut tab = self.tabs.remove(pos);
        if self.video_fullscreen_tab == Some(tab.id) {
            self.video_fullscreen_tab = None;
            self.exit_video_window_fullscreen();
        }
        if tab.webview.is_some() || tab.url.starts_with("http") {
            self.closed.push(ClosedTab {
                url: tab.url.clone(),
                title: tab.title.clone(),
                kind: tab.kind.clone(),
                incognito: tab.incognito,
                group: tab.group.clone(),
            });
            if self.closed.len() > 25 {
                self.closed.remove(0);
            }
        }
        if let Some(wv) = tab.webview.take() {
            // Закрытие вкладки тоже не должно рвать живой TSF-контекст:
            // уводим фокус и уничтожаем WebView с небольшой задержкой.
            self.retire_webview(wv);
        }
        if let Some(mut sp) = tab.split.take() {
            if let Some(wv) = sp.webview.take() {
                self.retire_webview(wv);
            }
        }
        drop(tab);
        if self.tabs.is_empty() {
            self.new_tab(None, true);
            return;
        }
        self.active = active_id
            .and_then(|aid| self.tabs.iter().position(|t| t.id == aid))
            .unwrap_or_else(|| self.active.min(self.tabs.len() - 1));
        self.select(self.active);
        self.save_session();
    }

    /// Открывает вторую страницу справа от текущей. Без URL — новая вкладка.
    /// Если правая панель уже открыта, URL навигирует её (выбор вкладки из
    /// меню), а не открывает третью.
    fn split_open(&mut self, url: Option<String>, title: Option<String>) {
        let Some(idx) = self.tabs.get(self.active).map(|_| self.active) else { return };
        if self.tabs[idx].split.is_some() {
            match url.filter(|u| !u.trim().is_empty()) {
                Some(u) => {
                    self.navigate_split_titled(&u, title);
                    self.save_session();
                }
                None => {
                    self.active_pane = 1;
                    self.layout();
                    self.refresh();
                }
            }
            return;
        }
        if matches!(self.tabs[idx].kind, TabKind::Search(_)) {
            self.status = "Разделить можно обычную вкладку, не поиск.".to_string();
            self.refresh();
            return;
        }
        let url = url.filter(|u| !u.trim().is_empty()).unwrap_or_else(|| "orvyn://newtab".to_string());
        let title = match title.filter(|t| !t.trim().is_empty()) {
            Some(t) => t,
            None if url == "orvyn://newtab" => "Новая вкладка".to_string(),
            None => url.clone(),
        };
        if let Some(t) = self.tabs.get_mut(idx) {
            t.split = Some(Box::new(SplitPane::new(url, title)));
        }
        self.active_pane = 1;
        self.ensure_split_loaded(idx);
        self.layout();
        self.refresh();
        self.save_session();
    }

    /// Закрывает правую панель вкладки `id` (не обязательно активной).
    fn split_close_for(&mut self, id: usize) {
        let Some(pos) = self.tabs.iter().position(|t| t.id == id) else { return };
        let Some(mut sp) = self.tabs[pos].split.take() else { return };
        if let Some(wv) = sp.webview.take() {
            self.retire_webview(wv);
        }
        if pos == self.active {
            self.active_pane = 0;
            self.layout();
        }
        self.refresh();
        self.save_session();
    }

    fn split_close(&mut self) {
        if let Some(id) = self.current_tab().map(|t| t.id) {
            self.split_close_for(id);
        }
    }

    /// Меняет панели местами без пересоздания WebView.
    fn split_swap_for(&mut self, id: usize) {
        let Some(pos) = self.tabs.iter().position(|t| t.id == id) else { return };
        if self.tabs[pos].split.is_none() {
            return;
        }
        self.tabs[pos].split_flipped = !self.tabs[pos].split_flipped;
        if pos == self.active {
            self.layout();
        }
        self.refresh();
        self.save_session();
    }

    fn split_swap(&mut self) {
        if let Some(id) = self.current_tab().map(|t| t.id) {
            self.split_swap_for(id);
        }
    }

    /// Двигает ручку split view. Пока идёт drag, сохраняем только геометрию:
    /// `layout()` переставляет WebView2, а session/store не трогаем на каждом
    /// кадре. `commit` приходит на pointerup — тогда пишем сессию и состояние.
    fn set_split_ratio(&mut self, value: f64, commit: bool) {
        let Some(idx) = self.tabs.get(self.active).map(|_| self.active) else { return };
        if self.tabs[idx].split.is_none() {
            return;
        }
        let next = value.clamp(0.05, 0.95);
        if (self.tabs[idx].split_ratio - next).abs() < f64::EPSILON {
            if commit {
                self.save_session();
                self.refresh();
            }
            return;
        }
        self.tabs[idx].split_ratio = next;
        self.layout();
        if commit {
            self.save_session();
            self.refresh();
        }
    }

    /// Возвращает фокус на страницу активной панели после drag ручки split view.
    fn focus_active_page(&mut self) {
        let Some(t) = self.tabs.get(self.active) else { return };
        let wv = if self.active_pane == 1 {
            t.split.as_ref().and_then(|sp| sp.webview.as_ref())
        } else {
            t.webview.as_ref()
        };
        if let Some(wv) = wv {
            let _ = wv.focus();
        }
    }

    /// Навигация в правой панели (адресная строка, ссылка, разрешение сайта).
    fn navigate_split(&mut self, url: &str) {
        self.navigate_split_titled(url, None);
    }

    /// То же, но с готовым заголовком: при выборе вкладки из меню показываем
    /// его сразу, не дожидаясь page-load события WebView2.
    fn navigate_split_titled(&mut self, url: &str, title: Option<String>) {
        let Some(idx) = self.tabs.get(self.active).map(|_| self.active) else { return };
        if self.tabs[idx].split.is_none() {
            return;
        }
        self.ensure_split_loaded(idx);
        if let Some(t) = self.tabs.get_mut(idx) {
            if let Some(sp) = t.split.as_mut() {
                sp.url = url.to_string();
                sp.title = title
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| "Загрузка…".to_string());
                sp.loading = true;
                if let Some(wv) = sp.webview.as_ref() {
                    let _ = wv.load_url(url);
                }
            }
        }
        self.active_pane = 1;
        self.layout();
        self.refresh();
    }

    /// WebView активной панели: главной или правой (split).
    fn active_webview(&self) -> Option<&WebView> {
        let t = self.current_tab()?;
        if self.active_pane == 1 {
            t.split.as_ref().and_then(|sp| sp.webview.as_ref())
        } else {
            t.webview.as_ref()
        }
    }

    fn reopen_closed(&mut self) {
        self.reopen_closed_idx(None);
    }

    fn reopen_closed_idx(&mut self, idx: Option<usize>) {
        let Some(i) = idx.or_else(|| self.closed.len().checked_sub(1)) else { return };
        if i >= self.closed.len() {
            return;
        }
        let c = self.closed.remove(i);
        let before = self.next_id;
        match c.kind {
            TabKind::Search(q) => {
                self.new_tab_full(None, true, false, false, c.incognito);
                self.start_search(&q);
            }
            TabKind::Web => {
                let url = if c.url.is_empty() { None } else { Some(c.url.clone()) };
                self.new_tab_full(url, true, false, false, c.incognito);
            }
        }
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == before) {
            t.group = c.group;
        }
        let _ = c.title;
    }

    fn toggle_pin(&mut self, id: usize) {
        let Some(pos) = self.tabs.iter().position(|t| t.id == id) else { return };
        let active_id = self.tabs.get(self.active).map(|t| t.id);
        let mut tab = self.tabs.remove(pos);
        tab.pinned = !tab.pinned;
        let pinned = tab.pinned;
        let pos = if pinned {
            self.tabs
                .iter()
                .rposition(|t| t.pinned)
                .map(|i| i + 1)
                .unwrap_or(0)
        } else {
            self.tabs.len()
        };
        self.tabs.insert(pos, tab);
        self.active = active_id
            .and_then(|aid| self.tabs.iter().position(|t| t.id == aid))
            .unwrap_or(0);
        self.layout();
        self.refresh();
        self.save_session();
    }

    fn duplicate_tab(&mut self, id: usize) {
        let Some(t) = self.tabs.iter().find(|t| t.id == id) else { return };
        let url = t.url.clone();
        let incognito = t.incognito;
        let proxied = t.proxied;
        let group = t.group.clone();
        let before = self.next_id;
        self.new_tab_full(Some(url), true, proxied, false, incognito);
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == before) {
            t.group = group;
        }
        self.status = "Вкладка продублирована.".to_string();
        self.refresh();
    }

    /// Нужно ли спросить перед закрытием окна.
    fn should_warn_close(&self) -> bool {
        self.store.settings.close_warn
            && (self.tabs.len() > 1
                || self
                    .downloads
                    .iter()
                    .any(|d| d.state == "progress" || d.state == "paused" || d.state == "blocked"))
    }

    fn show_close_warning(&mut self) {
        self.panel = Some("close".to_string());
        self.layout();
        self.refresh();
    }

    fn request_close(&mut self) {
        if self.should_warn_close() {
            self.show_close_warning();
        } else {
            let _ = self.proxy.send_event(UserEvent::Quit);
        }
    }

    fn toggle_maximize(&mut self) {
        let maximize = !self.window.is_maximized();
        self.maximized = maximize;
        self.window.set_maximized(maximize);
        self.refresh();
    }

    /// Полноэкранный режим: F11 или меню «⋮».
    fn toggle_fullscreen(&mut self) {
        // F11 во время видео-полноэкрана ведёт себя как в Firefox: сначала
        // выходим из видео, а если окно уже было в F11 — выходим и из него.
        if self.video_fullscreen_tab.is_some() {
            if let Some(wv) = self.tabs.get(self.active).and_then(|t| t.webview.as_ref()) {
                let _ = wv.evaluate_script(
                    "if (document.fullscreenElement) { try { document.exitFullscreen(); } catch (e) {} }",
                );
            }
            self.video_fullscreen_tab = None;
            self.exit_video_window_fullscreen();
            if self.fullscreen {
                self.fullscreen = false;
                self.fullbar = false;
                self.window.set_fullscreen(None);
                if self.maximized_before_fullscreen {
                    self.window.set_maximized(true);
                }
            }
            self.status = "Полный экран видео закрыт".to_string();
            self.layout();
            self.refresh();
            return;
        }
        if !self.fullscreen {
            self.maximized_before_fullscreen = self.window.is_maximized();
        }
        self.fullscreen = !self.fullscreen;
        // На входе показываем строку с подсказкой «F11 — выйти»; ui.html
        // уберёт её через несколько секунд, если мышь не у верхнего края.
        self.fullbar = self.fullscreen;
        let mode = if self.fullscreen {
            Some(Fullscreen::Borderless(self.window.current_monitor()))
        } else {
            None
        };
        self.window.set_fullscreen(mode);
        // Как в Chrome/Firefox: F11 тоже прячет панель задач и поднимает окно
        // над ней. Дополнительный SetWindowPos заодно обновляет композицию
        // WebView2, чтобы поверхность не осталась старого размера.
        self.set_window_topmost(self.fullscreen);
        if !self.fullscreen && self.maximized_before_fullscreen {
            self.window.set_maximized(true);
        }
        if self.fullscreen {
            self.status = "Полный экран · F11 — выйти".to_string();
        } else {
            self.status = "Обычный режим окна".to_string();
        }
        self.layout();
        self.refresh();
    }

    fn sync_maximized(&mut self) {
        let maximized = self.window.is_maximized();
        if maximized != self.maximized {
            self.maximized = maximized;
            self.refresh();
        }
    }

    /// Сворачивание/возврат окна. Пока окно свёрнуто, layout() не вызывается:
    /// tao приходит с нулевым inner_size, и set_bounds(0×0) заставляет WebView2
    /// пересчитывать раскладку страницы — отсюда задержка и перерисовка при возврате.
    /// Контентные WebView скрываем через SetIsVisible(false): WebView2 перестаёт
    /// рисовать и крутить rAF у страниц, поэтому анимации не жгут ЦП в свёрнутом
    /// окне. Chrome остаётся видимым, чтобы не терять готовую поверхность UI.
    fn set_minimized(&mut self, min: bool) {
        if min == self.minimized {
            return;
        }
        self.minimized = min;
        if min {
            self.minimized_since = Some(Instant::now());
            self.minimize_handled = false;
            self.minimize_probed = false;
            self.set_content_visible(false);
            // Останавливаем частицы новой вкладки сразу, не дожидаясь, пока
            // WebView2 сам решит, что документ скрыт.
            self.refresh();
            return;
        }
        self.minimized_since = None;
        self.minimize_handled = false;
        self.minimize_probed = false;
        self.set_content_visible(true);
        // Частицы/анимации новой вкладки сами останавливаются по visibilitychange;
        // будим активную вкладку, если её успели заморозить перед сном/сворачиванием.
        self.resume_tab(self.active);
        self.layout();
        self.refresh();
    }

    /// Показывает/скрывает контентные WebView (вкладки и правые панели split).
    /// При возврате окна показываем только активную вкладку: фоновые вкладки
    /// должны остаться скрытыми, иначе их поверхности перекроют активную.
    /// Chrome не трогаем: он рисует UI и должен быть готов к возврату окна.
    fn set_content_visible(&self, visible: bool) {
        for (i, t) in self.tabs.iter().enumerate() {
            let show = visible && i == self.active;
            if let Some(wv) = t.webview.as_ref() {
                let _ = wv.set_visible(show);
            }
            if let Some(sp) = t.split.as_ref() {
                if let Some(wv) = sp.webview.as_ref() {
                    let _ = wv.set_visible(show);
                }
            }
        }
    }

    /// Мгновенное возобновление — режим по умолчанию: ничего не трогаем.
    /// «Экономия» замораживает неактивные вкладки, «Максимальная» — выгружает их
    /// по тем же правилам, что Memory Saver (звук, звонки, загрузки, формы, закреплённые).
    fn minimize_saver_tick(&mut self) {
        if !self.minimized || self.minimize_handled {
            return;
        }
        let mode = self.store.settings.minimize_mode.clone();
        if mode == "instant" {
            self.minimize_handled = true;
            return;
        }
        let Some(since) = self.minimized_since else { return };
        let mins = self.store.settings.minimize_minutes.clamp(1, 120) as u64;
        if since.elapsed() < Duration::from_secs(mins * 60) {
            return;
        }
        let keep_media = self.store.settings.minimize_keep_media;
        let mut ids = Vec::new();
        for i in 0..self.tabs.len() {
            if i == self.active {
                continue;
            }
            let t = &self.tabs[i];
            if t.webview.is_none() || t.frozen || t.freeze_pending {
                continue;
            }
            let reason = self.ms_block_reason(i);
            let allowed = if reason.is_empty() {
                true
            } else if keep_media {
                false
            } else {
                matches!(
                    reason.as_str(),
                    "идёт загрузка" | "играет звук" | "играет видео" | "камера/микрофон/экран"
                )
            };
            if allowed {
                ids.push(i);
            }
        }
        if ids.is_empty() {
            self.minimize_handled = true;
            return;
        }
        // Сначала свежий опрос страниц — без него нельзя надёжно определить форму/видео.
        if !self.minimize_probed {
            for i in ids {
                self.probe_tab(i);
            }
            self.minimize_probed = true;
            return;
        }
        let mut done = 0u32;
        for i in ids {
            let ok = if mode == "max" {
                self.discard_tab_ms(i)
            } else {
                self.freeze_tab(i)
            };
            if ok {
                done += 1;
            }
        }
        self.minimize_handled = true;
        if done > 0 {
            self.sample_stats();
            self.refresh();
        }
    }

    fn apply_window_mode(&mut self) {
        match self.store.settings.window_mode.as_str() {
            "fullscreen" => {
                if !self.fullscreen {
                    self.maximized_before_fullscreen = self.window.is_maximized();
                    self.fullscreen = true;
                    self.window
                        .set_fullscreen(Some(Fullscreen::Borderless(self.window.current_monitor())));
                    self.set_window_topmost(true);
                }
            }
            "maximized" => {
                if self.fullscreen {
                    self.fullscreen = false;
                    self.window.set_fullscreen(None);
                    self.set_window_topmost(false);
                }
                self.window.set_maximized(true);
                self.maximized = true;
            }
            _ => {
                if self.fullscreen {
                    self.fullscreen = false;
                    self.window.set_fullscreen(None);
                    self.set_window_topmost(false);
                }
                self.window.set_maximized(false);
                self.maximized = false;
            }
        }
        self.layout();
    }

    fn toggle_mute(&mut self, id: usize) {
        let Some(idx) = self.tabs.iter().position(|t| t.id == id) else { return };
        if self.tabs[idx].webview.is_none() {
            self.status = "Вкладка спит. Открой её и повтори.".to_string();
            self.refresh();
            return;
        }
        let muted = !self.tabs[idx].muted;
        let ok = self.tabs[idx]
            .webview
            .as_ref()
            .map(|w| set_core_muted(&w.webview(), muted))
            .unwrap_or(false);
        if ok {
            self.tabs[idx].muted = muted;
            self.status = if muted {
                "Звук вкладки выключен.".to_string()
            } else {
                "Звук вкладки включён.".to_string()
            };
        } else {
            self.status = "Не удалось переключить звук вкладки.".to_string();
        }
        self.refresh();
    }

    fn find_in_page(&mut self) {
        if let Some(wv) = self.active_webview() {
            let _ = wv.evaluate_script(FIND_JS);
        } else {
            self.status = "Сначала открой страницу.".to_string();
        }
        self.panel = None;
        self.layout();
        self.refresh();
    }

    fn open_downloads_folder(&mut self) {
        let dir = capture::downloads_dir();
        if let Err(e) = std::process::Command::new("explorer").arg(&dir).spawn() {
            crate::logging::warn(&format!("open downloads folder failed: {e}"));
            self.status = "Не удалось открыть папку загрузок.".to_string();
            self.refresh();
        }
    }

    fn show_qr(&mut self) {
        let Some(url) = self.current_tab().map(|t| t.url.clone()) else {
            self.status = "Сначала открой страницу.".to_string();
            self.refresh();
            return;
        };
        if url.is_empty() || url.starts_with("orvyn://") || url == "about:blank" {
            self.status = "Для внутренней страницы QR не нужен.".to_string();
            self.refresh();
            return;
        }
        let svg = qrcode::QrCode::new(url.as_bytes()).ok().map(|code| {
            code.render::<qrcode::render::svg::Color>()
                .min_dimensions(240, 240)
                .dark_color(qrcode::render::svg::Color("#0b1019"))
                .light_color(qrcode::render::svg::Color("#ffffff"))
                .build()
        });
        match svg {
            Some(svg) => {
                self.qr = Some((url, svg));
                self.panel = Some("qr".to_string());
                self.layout();
                self.status = "QR-код готов. Наведи камеру телефона.".to_string();
            }
            None => {
                self.status = "Не удалось собрать QR-код: адрес слишком длинный.".to_string();
            }
        }
        self.refresh();
    }

    fn reader_mode(&mut self) {
        if let Some(wv) = self.current_tab().and_then(|t| t.webview.as_ref()) {
            let _ = wv.evaluate_script(READER_JS);
        } else {
            self.status = "Сначала открой страницу.".to_string();
            self.refresh();
        }
        self.panel = None;
        self.layout();
        self.refresh();
    }

    fn translate_page(&mut self, lang: &str) {
        let Some(url) = self.current_tab().map(|t| t.url.clone()) else {
            self.status = "Сначала открой страницу.".to_string();
            self.refresh();
            return;
        };
        if !url.starts_with("http://") && !url.starts_with("https://") {
            self.status = "Перевод работает только для обычных сайтов.".to_string();
            self.refresh();
            return;
        }
        let lang = storage::clean_lang(lang);
        if self.store.settings.translate_lang != lang {
            self.store.settings.translate_lang = lang.clone();
            storage::save(&self.store);
        }
        let link = google_translate_url(&url, &lang);
        self.panel = None;
        self.new_tab_full(Some(link), true, false, false, false);
        self.status = format!("Открываю перевод ({lang}) в Google Translate.");
        self.refresh();
    }

    fn copy_selection(&mut self) {
        let Some(wv) = self.current_tab().and_then(|t| t.webview.as_ref()) else {
            self.status = "Сначала открой страницу.".to_string();
            self.refresh();
            return;
        };
        let _ = wv.evaluate_script(
            r#"(() => {
  const text = String(window.getSelection ? window.getSelection().toString() : "").trim();
  const toast = (m) => {
    let d = document.getElementById("__orvyn_toast");
    if (!d) {
      d = document.createElement("div");
      d.id = "__orvyn_toast";
      d.style.cssText = "position:fixed;left:50%;bottom:26px;transform:translateX(-50%);z-index:2147483647;padding:9px 14px;border-radius:10px;background:#111826;color:#e9eefb;border:1px solid #2a3850;font:13px system-ui;box-shadow:0 10px 30px rgba(0,0,0,.5);opacity:0;transition:opacity .15s";
      document.documentElement.appendChild(d);
    }
    d.textContent = m;
    d.style.opacity = "1";
    clearTimeout(window.__orvynToastT);
    window.__orvynToastT = setTimeout(() => { d.style.opacity = "0"; }, 1600);
  };
  if (!text) { toast("Нет выделенного текста"); return; }
  const ok = () => toast("Выделенное скопировано");
  const fallback = () => {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.cssText = "position:fixed;left:-9999px;top:0";
    document.body.appendChild(ta);
    ta.select();
    try { document.execCommand("copy"); } catch (e) {}
    ta.remove();
    ok();
  };
  if (navigator.clipboard && navigator.clipboard.writeText) {
    navigator.clipboard.writeText(text).then(ok, fallback);
  } else fallback();
})();"#,
        );
        self.panel = None;
        self.layout();
        self.refresh();
    }

    fn copy_links(&mut self) {
        let Some(wv) = self.current_tab().and_then(|t| t.webview.as_ref()) else {
            self.status = "Сначала открой страницу.".to_string();
            self.refresh();
            return;
        };
        let _ = wv.evaluate_script(
            r#"(() => {
  const seen = new Set();
  const lines = [];
  for (const a of document.querySelectorAll("a[href]")) {
    const href = a.href;
    if (!/^https?:/i.test(href) || seen.has(href)) continue;
    seen.add(href);
    const label = (a.textContent || "").replace(/\s+/g, " ").trim().slice(0, 120);
    lines.push((label ? label + " — " : "") + href);
  }
  const text = lines.join("\n");
  const toast = (m) => {
    let d = document.getElementById("__orvyn_toast");
    if (!d) {
      d = document.createElement("div");
      d.id = "__orvyn_toast";
      d.style.cssText = "position:fixed;left:50%;bottom:26px;transform:translateX(-50%);z-index:2147483647;padding:9px 14px;border-radius:10px;background:#111826;color:#e9eefb;border:1px solid #2a3850;font:13px system-ui;box-shadow:0 10px 30px rgba(0,0,0,.5);opacity:0;transition:opacity .15s";
      document.documentElement.appendChild(d);
    }
    d.textContent = m;
    d.style.opacity = "1";
    clearTimeout(window.__orvynToastT);
    window.__orvynToastT = setTimeout(() => { d.style.opacity = "0"; }, 1600);
  };
  if (!lines.length) { toast("На странице нет ссылок"); return; }
  const ok = () => toast("Скопировано ссылок: " + lines.length);
  const fallback = () => {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.cssText = "position:fixed;left:-9999px;top:0";
    document.body.appendChild(ta);
    ta.select();
    try { document.execCommand("copy"); } catch (e) {}
    ta.remove();
    ok();
  };
  if (navigator.clipboard && navigator.clipboard.writeText) {
    navigator.clipboard.writeText(text).then(ok, fallback);
  } else fallback();
})();"#,
        );
        self.panel = None;
        self.layout();
        self.refresh();
    }

    /// Просит страницу сообщить размеры, затем снимает её целиком.
    fn screenshot(&mut self) {
        let Some((id, wv)) = self
            .current_tab()
            .and_then(|t| t.webview.as_ref().map(|w| (t.id, w)))
        else {
            self.status = "Сначала открой страницу.".to_string();
            self.refresh();
            return;
        };
        let p = self.proxy.clone();
        let _ = wv.evaluate_script_with_callback(
            "({width: Math.max(document.documentElement.scrollWidth, window.innerWidth, 1), height: Math.max(document.documentElement.scrollHeight, window.innerHeight, 1)})",
            move |raw| {
                let Ok(v) = serde_json::from_str::<Value>(&raw) else { return };
                let width = v.get("width").and_then(|x| x.as_f64()).unwrap_or(0.0);
                let height = v.get("height").and_then(|x| x.as_f64()).unwrap_or(0.0);
                if width > 0.0 && height > 0.0 {
                    let _ = p.send_event(UserEvent::ShotSize { id, width, height });
                }
            },
        );
        self.status = "Готовлю скриншот страницы…".to_string();
        self.panel = None;
        self.layout();
        self.refresh();
    }

    fn capture_page(&self, id: usize, width: f64, height: f64) {
        let Some(wv) = self
            .tabs
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| t.webview.as_ref())
        else {
            return;
        };
        let core = wv.webview();
        let w = width.clamp(1.0, 30000.0);
        let h = height.clamp(1.0, 30000.0);
        let params = json!({
            "format": "png",
            "captureBeyondViewport": true,
            "clip": { "x": 0, "y": 0, "width": w, "height": h, "scale": 1 }
        })
        .to_string();
        let method: Vec<u16> = "Page.captureScreenshot\0".encode_utf16().collect();
        let wide: Vec<u16> = params.encode_utf16().chain(std::iter::once(0)).collect();
        let p = self.proxy.clone();
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
            move |_hr, json| {
                let parsed = serde_json::from_str::<Value>(&json).ok();
                let data = parsed
                    .as_ref()
                    .and_then(|v| v.get("data"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                match capture::save_png(data) {
                    Ok(path) => {
                        let _ = p.send_event(UserEvent::Saved {
                            kind: "Скриншот".to_string(),
                            path: path.display().to_string(),
                            id,
                        });
                    }
                    Err(e) => {
                        let _ = p.send_event(UserEvent::SaveError(format!(
                            "Не удалось сохранить скриншот: {e}"
                        )));
                    }
                }
                Ok(())
            },
        ));
        let _ = unsafe {
            core.CallDevToolsProtocolMethod(PCWSTR(method.as_ptr()), PCWSTR(wide.as_ptr()), &handler)
        };
    }

    /// Сохраняет страницу в один файл MHTML для офлайн-просмотра.
    fn save_page(&mut self) {
        let Some((id, wv)) = self
            .current_tab()
            .and_then(|t| t.webview.as_ref().map(|w| (t.id, w)))
        else {
            self.status = "Сначала открой страницу.".to_string();
            self.refresh();
            return;
        };
        let core = wv.webview();
        let method: Vec<u16> = "Page.captureSnapshot\0".encode_utf16().collect();
        let params = json!({ "format": "mhtml" }).to_string();
        let wide: Vec<u16> = params.encode_utf16().chain(std::iter::once(0)).collect();
        let p = self.proxy.clone();
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
            move |_hr, json| {
                let parsed = serde_json::from_str::<Value>(&json).ok();
                let data = parsed
                    .as_ref()
                    .and_then(|v| v.get("data"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                match capture::save_mhtml(data) {
                    Ok(path) => {
                        let _ = p.send_event(UserEvent::Saved {
                            kind: "Страница сохранена".to_string(),
                            path: path.display().to_string(),
                            id,
                        });
                    }
                    Err(e) => {
                        let _ = p.send_event(UserEvent::SaveError(format!(
                            "Не удалось сохранить страницу: {e}"
                        )));
                    }
                }
                Ok(())
            },
        ));
        let _ = unsafe {
            core.CallDevToolsProtocolMethod(PCWSTR(method.as_ptr()), PCWSTR(wide.as_ptr()), &handler)
        };
        self.status = "Сохраняю страницу…".to_string();
        self.panel = None;
        self.layout();
        self.refresh();
    }

    /// Небольшое сообщение поверх страницы.
    fn page_toast(&self, id: usize, msg: &str) {
        let Some(wv) = self
            .tabs
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| t.webview.as_ref())
        else {
            return;
        };
        let text = serde_json::to_string(msg).unwrap_or_else(|_| "\"\"".to_string());
        let _ = wv.evaluate_script(&format!(
            r#"(() => {{
  let d = document.getElementById("__orvyn_toast");
  if (!d) {{
    d = document.createElement("div");
    d.id = "__orvyn_toast";
    d.style.cssText = "position:fixed;left:50%;bottom:26px;transform:translateX(-50%);z-index:2147483647;max-width:80vw;padding:9px 14px;border-radius:10px;background:#111826;color:#e9eefb;border:1px solid #2a3850;font:13px system-ui;box-shadow:0 10px 30px rgba(0,0,0,.5);opacity:0;transition:opacity .15s;overflow:hidden;text-overflow:ellipsis;white-space:nowrap";
    document.documentElement.appendChild(d);
  }}
  d.textContent = {text};
  d.style.opacity = "1";
  clearTimeout(window.__orvynToastT);
  window.__orvynToastT = setTimeout(() => {{ d.style.opacity = "0"; }}, 2800);
}})();"#
        ));
    }

    fn discard(&mut self, idx: usize) -> bool {
        self.discard_tab_ms(idx)
    }

    fn can_discard(&self, idx: usize) -> bool {
        let Some(t) = self.tabs.get(idx) else { return false };
        if t.webview.is_none() {
            return false;
        }
        if t.url.is_empty() || t.url == "orvyn://newtab" {
            return false;
        }
        if !self.ms_block_reason(idx).is_empty() {
            return false;
        }
        // Замороженную вкладку можно выгрузить без нового опроса: состояние
        // (прокрутка, форма, медиа) уже зафиксировано до заморозки.
        t.frozen
            || t.ms_probe_at
                .map(|at| at.elapsed() < Duration::from_secs(120))
                .unwrap_or(false)
    }

    /// Просит каждую загруженную вкладку прислать оценку JS-памяти.
    /// Дешёвая операция: выполняется только при открытом мониторе.
    fn collect_heap(&self) {
        if !self.store.settings.tab_metrics {
            return;
        }
        for t in &self.tabs {
            let Some(wv) = t.webview.as_ref() else { continue };
            let _ = wv.evaluate_script(
                "try { var m = performance.memory; var v = m ? m.usedJSHeapSize / 1048576 : 0; \
                 window.ipc.postMessage(JSON.stringify({ rb: \"heap\", mb: Math.round(v * 10) / 10 })); } catch (e) {}",
            );
        }
    }

    /// Применяет правило защиты сайта к уже загруженной вкладке.
    fn apply_site_policy(&self, id: usize) {
        let Some(t) = self.tabs.iter().find(|t| t.id == id) else { return };
        let Some(wv) = t.webview.as_ref() else { return };
        let Some(host) = security::host_of(&t.url) else { return };
        let on = self.store.protection_for(&host);
        let gestures = self.store.settings.mouse_gestures;
        let _ = wv.evaluate_script(&format!(
            "window.__orvynProtectSet && window.__orvynProtectSet({on}); \
             window.__orvynGesturesSet && window.__orvynGesturesSet({gestures});"
        ));
        if let Some(bits) = self
            .store
            .site_rules
            .iter()
            .find(|r| r.host.eq_ignore_ascii_case(&host))
            .and_then(|r| r.perms)
        {
            if let Some(origin) = security::origin_of(&t.url) {
                apply_bits_to_core(&wv.webview(), &origin, bits);
            }
        }
    }

    fn apply_all_site_policies(&self) {
        for t in &self.tabs {
            self.apply_site_policy(t.id);
        }
    }

    /// Пересоздаёт WebView YouTube-вкладок, чтобы применить новый скрипт
    /// (глобальный выключатель или обновлённые правила) без перезапуска ORVYN.
    fn reload_youtube_tabs(&mut self) {
        let idxs: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                t.webview.is_some()
                    && !matches!(&t.kind, TabKind::Search(_))
                    && security::host_of(&t.url)
                        .map(|h| {
                            h == "youtube.com"
                                || h.ends_with(".youtube.com")
                                || h.ends_with(".youtube-nocookie.com")
                        })
                        .unwrap_or(false)
            })
            .map(|(i, _)| i)
            .collect();
        for i in idxs {
            // Не уничтожаем WebView «в лоб»: если в нём был фокус/IME, TSF-поток
            // ctfmon.exe может получить Fail Fast. retire_webview снимает фокус
            // и откладывает destroy (тот же путь, что у закрытия вкладки).
            if let Some(wv) = self.tabs[i].webview.take() {
                self.retire_webview(wv);
            }
            self.ensure_loaded(i);
        }
        self.refresh();
    }

    fn toggle_site_protection(&mut self) {
        let Some(t) = self.current_tab() else { return };
        let Some(host) = security::host_of(&t.url) else {
            self.status = "У этой страницы нет сайта для правила.".to_string();
            return;
        };
        let current = self.store.protection_for(&host);
        self.store.set_protection(&host, !current);
        storage::save(&self.store);
        self.apply_all_site_policies();
        self.status = if !current {
            format!("Защита включена для {host}.")
        } else {
            format!("Защита выключена для {host}.")
        };
        self.refresh();
    }

    fn is_youtube_host(host: &str) -> bool {
        host == "youtube.com"
            || host == "youtube-nocookie.com"
            || host.ends_with(".youtube.com")
            || host.ends_with(".youtube-nocookie.com")
    }

    /// Выключатель YouTube-рекламы для текущего сайта. Перезагружает вкладку,
    /// чтобы новый скрипт применился до загрузки страницы.
    fn toggle_site_youtube(&mut self) {
        let Some(t) = self.current_tab() else { return };
        let Some(host) = security::host_of(&t.url) else {
            self.status = "У этой страницы нет сайта для правила.".to_string();
            return;
        };
        if !Self::is_youtube_host(&host) {
            self.status = "Правило YouTube действует только на youtube.com и youtube-nocookie.com.".to_string();
            self.refresh();
            return;
        }
        let current = self.store.youtube_for(&host);
        self.store.set_youtube(&host, !current);
        storage::save(&self.store);
        self.rebuild_inject();
        let idxs: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                t.webview.is_some()
                    && security::host_of(&t.url)
                        .map(|h| h.eq_ignore_ascii_case(&host))
                        .unwrap_or(false)
            })
            .map(|(i, _)| i)
            .collect();
        for i in idxs {
            // См. reload_youtube_tabs: фокус снимаем до destroy, иначе ctfmon
            // может упасть с 0xC0000409.
            if let Some(wv) = self.tabs[i].webview.take() {
                self.retire_webview(wv);
            }
            self.ensure_loaded(i);
        }
        self.status = if !current {
            format!("Реклама YouTube включена для {host}.")
        } else {
            format!("Реклама YouTube отключена для {host}.")
        };
        self.refresh();
    }

    fn adblock_check(&mut self) {
        let url = self.store.settings.adblock_rules_url.clone();
        if url.trim().is_empty() {
            self.adblock_error = "Источник правил не задан.".to_string();
            self.status = self.adblock_error.clone();
            self.refresh();
            return;
        }
        self.adblock_busy = true;
        self.status = "Проверяю правила блокировки…".to_string();
        let p = self.proxy.clone();
        std::thread::spawn(move || {
            let _ = p.send_event(UserEvent::RulesUpdated(adblock::check_update(&url)));
        });
        self.refresh();
    }

    fn adblock_import_file(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Импорт фильтров EasyList / uBlock")
            .add_filter("EasyList / uBlock", &["txt", "list"])
            .pick_file()
        else {
            self.status = "Импорт фильтров отменён.".to_string();
            self.refresh();
            return;
        };
        self.adblock_busy = true;
        self.status = "Читаю список фильтров…".to_string();
        let p = self.proxy.clone();
        std::thread::spawn(move || {
            let _ = p.send_event(UserEvent::RulesUpdated(adblock::import_filter_file(&path)));
        });
        self.refresh();
    }

    fn adblock_easylist(&mut self) {
        self.adblock_busy = true;
        self.status = "Загружаю EasyList…".to_string();
        let p = self.proxy.clone();
        std::thread::spawn(move || {
            let _ = p.send_event(UserEvent::RulesUpdated(adblock::import_filter_url(
                adblock::EASYLIST_URL,
            )));
        });
        self.refresh();
    }

    fn adblock_report(&mut self) {
        let extra = format!(
            "blocked_total: {}\nyt_blocked: {}\nprotection: {}\nyoutube_block: {}\nsite_rules: {}\nlast_error: {}\n",
            self.blocked,
            self.yt_blocked,
            self.store.settings.protection_on,
            self.store.settings.youtube_block_ads,
            self.store.site_rules.len(),
            self.adblock_error
        );
        match adblock::write_report(&extra) {
            Ok(path) => {
                self.adblock_report = path.clone();
                self.status = format!("Отчёт сохранён: {path}");
            }
            Err(e) => {
                self.adblock_error = e.clone();
                self.status = e;
            }
        }
        self.refresh();
    }

    fn toggle_site_perm(&mut self, name: &str, on: bool) {
        let Some(t) = self.current_tab() else { return };
        let Some(host) = security::host_of(&t.url) else {
            self.status = "У этой страницы нет сайта для разрешений.".to_string();
            return;
        };
        let bit = match name {
            "notif" => 1,
            "geo" => 2,
            "cam" => 4,
            "mic" => 8,
            _ => return,
        };
        let base = self.perms.mask();
        self.store.set_site_perm(&host, bit, on, base);
        storage::save(&self.store);
        self.perms.update_sites(&self.store.site_rules);
        let bits = self.store.perm_bits_for(&host, base);
        for t in &self.tabs {
            if security::host_of(&t.url).as_deref() == Some(host.as_str()) {
                if let (Some(wv), Some(origin)) =
                    (t.webview.as_ref(), security::origin_of(&t.url))
                {
                    apply_bits_to_core(&wv.webview(), &origin, bits);
                }
            }
        }
        let human = match name {
            "notif" => "уведомления",
            "geo" => "геолокация",
            "cam" => "камера",
            _ => "микрофон",
        };
        self.status = format!(
            "{human} для {host}: {}",
            if on { "разрешено" } else { "запрещено" }
        );
        self.refresh();
    }

    fn discard_idle_now(&mut self) {
        let idle = self.store.settings.idle_minutes as u64;
        let max = Duration::from_secs(idle.max(1) * 60);
        let now = Instant::now();
        let mut targets = Vec::new();
        for i in 0..self.tabs.len() {
            if self.can_discard(i) && now.duration_since(self.tabs[i].last_active) >= max {
                targets.push(i);
            }
        }
        if targets.is_empty() {
            self.status = "Нет неактивных вкладок для выгрузки.".to_string();
            self.refresh();
            return;
        }
        self.sample_stats();
        let before = self.ram_mb;
        let mut n = 0;
        for i in targets.into_iter().rev() {
            if self.discard(i) {
                n += 1;
            }
        }
        if n > 0 {
            self.freed_pending = Some((Instant::now(), before));
            self.status = format!("Выгружено вкладок: {n}. Считаю освобождённую память…");
        }
        self.refresh();
    }

    /// Удаляет cookies, localStorage, IndexedDB и кэш текущего сайта.
    fn clear_site_data(&mut self) {
        let Some((url, core)) = self
            .current_tab()
            .and_then(|t| t.webview.as_ref().map(|w| (t.url.clone(), w.webview())))
        else {
            self.status = "Сайт ещё не загружен.".to_string();
            self.refresh();
            return;
        };
        let Some(origin) = security::origin_of(&url) else {
            self.status = "У этой страницы нет данных сайта.".to_string();
            self.refresh();
            return;
        };
        let host = security::host_of(&url).unwrap_or_default();
        let params = json!({ "origin": origin, "storageTypes": "all" }).to_string();
        let method: Vec<u16> = "Storage.clearDataForOrigin\0".encode_utf16().collect();
        let wide: Vec<u16> = params.encode_utf16().chain(std::iter::once(0)).collect();
        let handler =
            CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_hr, _json| Ok(())));
        let ok = unsafe {
            core.CallDevToolsProtocolMethod(PCWSTR(method.as_ptr()), PCWSTR(wide.as_ptr()), &handler)
        }
        .is_ok();

        let before = self.store.history.len();
        self.store
            .history
            .retain(|h| security::host_of(&h.url).as_deref() != Some(host.as_str()));
        if self.store.history.len() != before {
            storage::save(&self.store);
        }
        self.status = if ok {
            format!("Данные {host} удалены. История по этому сайту тоже очищена.")
        } else {
            format!("Не удалось удалить данные {host}.")
        };
        self.refresh();
    }

    /// Короткая проверка открытого сайта: HTTPS, подозрительность, защита, счётчик.
    fn quick_check(&mut self) {
        let Some(t) = self.current_tab() else { return };
        let url = t.url.clone();
        let host = security::host_of(&url).unwrap_or_default();
        if host.is_empty() || url.starts_with("orvyn://") {
            self.status = format!("Это внутренняя страница {}, проверять нечего.", crate::instance::BRAND);
            self.refresh();
            return;
        }
        let mut parts = Vec::new();
        parts.push(if url.starts_with("https://") {
            "HTTPS есть".to_string()
        } else {
            "без HTTPS".to_string()
        });
        if security::is_punycode_host(&host) {
            parts.push("punycode-домен".to_string());
        }
        if security::is_public_ip_host(&host) {
            parts.push("открыт по IP".to_string());
        }
        if security::is_bad_host(&host) {
            parts.push("в списке угроз".to_string());
        }
        if !self.store.protection_for(&host) {
            parts.push("защита выключена".to_string());
        }
        let n = self.blocked_site.get(&host).copied().unwrap_or(0);
        if n > 0 {
            parts.push(format!("заблокировано {n}"));
        }
        self.status = format!("Проверка {host}: {}.", parts.join(", "));
        self.refresh();
    }

    /// Собирает сохраняемый набор вкладок: (вкладки, позиция активной).
    fn current_session_tabs(&self) -> (Vec<storage::SessionTab>, usize) {
        let active_id = self.tabs.get(self.active).map(|t| t.id);
        let mut session = Vec::new();
        let mut active_pos = 0usize;
        for t in &self.tabs {
            if t.incognito || matches!(t.kind, TabKind::Search(_)) {
                continue;
            }
            if t.url.is_empty() {
                continue;
            }
            if t.id == active_id.unwrap_or(0) {
                active_pos = session.len();
            }
            session.push(storage::SessionTab {
                url: t.url.clone(),
                title: t.title.clone(),
                pinned: t.pinned,
                group: t.group.clone(),
                scroll_x: t.last_scroll.0,
                scroll_y: t.last_scroll.1,
                nav_history: t.nav_history.clone(),
                nav_pos: t.nav_pos,
                favicon: t.favicon.clone(),
                split_url: t
                    .split
                    .as_ref()
                    .map(|sp| sp.url.clone())
                    .unwrap_or_default(),
                split_title: t
                    .split
                    .as_ref()
                    .map(|sp| sp.title.clone())
                    .unwrap_or_default(),
                split_flipped: t.split_flipped,
                split_ratio: t.split_ratio,
            });
        }
        (session, active_pos)
    }

    fn save_session(&mut self) {
        // Снимок аварийной сессии лежит отдельно в recovery_session, поэтому
        // текущие вкладки сохраняем как обычно: кнопка «Восстановить» всё
        // равно возьмёт снимок из памяти, даже если session.json обновился.
        let (full, active_pos) = self.current_session_tabs();
        // Снимок пишем в session.json текущего профиля, иначе нестандартные
        // профили не восстанавливались: load_profile читает profiles/<id>/.
        storage::write_session_file_profile(&storage::current_profile(), &full, active_pos);
        if let Some(id) = self.store.workspace_active {
            if let Some(w) = self.store.workspaces.iter_mut().find(|w| w.id == id) {
                w.tabs = full.clone();
                w.active = active_pos;
            }
        }
        self.store.session = if self.store.settings.restore_session {
            full
        } else {
            Vec::new()
        };
        self.store.session_active = active_pos;
        storage::save(&self.store);
    }

    /// Короткий отпечаток вкладок, чтобы не переписывать store.json без изменений.
    fn session_signature(&self) -> String {
        let mut s = String::with_capacity(self.tabs.len() * 48);
        s.push_str(&self.active.to_string());
        s.push('|');
        for t in &self.tabs {
            s.push_str(&t.id.to_string());
            s.push(',');
            s.push(if t.pinned { '1' } else { '0' });
            s.push(',');
            s.push(if t.incognito { '1' } else { '0' });
            s.push(',');
            s.push_str(&t.group);
            s.push(',');
            s.push_str(&t.url);
            s.push('|');
            if let Some(sp) = t.split.as_ref() {
                s.push('1');
                s.push_str(&sp.url);
            } else {
                s.push('0');
            }
            s.push('\n');
        }
        s
    }

    /// Сообщает, что прошлый запуск не завершился штатно.
    fn report_crash(&mut self, recovered: usize) {
        crate::logging::warn(&format!(
            "прошлый запуск завершился аварийно, вкладок в сохранённой сессии: {recovered}"
        ));
        self.status = if recovered == 0 {
            "Прошлый запуск завершился аварийно. Вкладок для восстановления не было.".to_string()
        } else {
            format!("Прошлый запуск завершился аварийно. Можно восстановить вкладок: {recovered}.")
        };
        self.panel = Some("recovered".to_string());
        self.recovery = recovered;
        self.layout();
        self.refresh();
    }

    fn workspace_new(&mut self, name: &str, icon: &str) {
        let name = name.trim().chars().take(40).collect::<String>();
        if name.is_empty() {
            self.status = "Дай пространству название.".to_string();
            self.refresh();
            return;
        }
        let icon = match icon {
            "work" | "study" | "game" | "home" | "globe" => icon,
            _ => "star",
        };
        let (tabs, active) = self.current_session_tabs();
        let id = self.store.workspaces.iter().map(|w| w.id).max().unwrap_or(0) + 1;
        self.store.workspaces.push(storage::Workspace {
            id,
            name: name.clone(),
            icon: icon.to_string(),
            tabs,
            active,
        });
        self.store.workspace_active = Some(id);
        storage::save(&self.store);
        self.status = format!("Пространство «{name}» создано из текущих вкладок.");
        self.refresh();
    }

    fn workspace_save(&mut self) {
        let Some(id) = self.store.workspace_active else {
            self.status = "Сначала открой рабочее пространство.".to_string();
            self.refresh();
            return;
        };
        let (tabs, active) = self.current_session_tabs();
        if let Some(w) = self.store.workspaces.iter_mut().find(|w| w.id == id) {
            w.tabs = tabs;
            w.active = active;
            self.status = format!("Пространство «{}» сохранено.", w.name);
        }
        storage::save(&self.store);
        self.refresh();
    }

    fn workspace_open(&mut self, id: u64) {
        if self.store.workspace_active == Some(id) {
            self.status = "Это пространство уже открыто.".to_string();
            self.refresh();
            return;
        }
        self.save_session();
        let Some(ws) = self.store.workspaces.iter().find(|w| w.id == id).cloned() else {
            return;
        };
        for t in &mut self.tabs {
            if let Some(wv) = t.webview.take() {
                let _ = wv.set_visible(false);
                drop(wv);
            }
        }
        self.tabs.clear();
        self.active = 0;
        self.closed.clear();
        self.store.workspace_active = Some(id);
        if ws.tabs.is_empty() {
            self.new_tab(None, true);
        } else {
            for s in &ws.tabs {
                let tab_id = self.next_id;
                self.next_id += 1;
                let pos = if s.pinned {
                    self.tabs
                        .iter()
                        .rposition(|t| t.pinned)
                        .map(|i| i + 1)
                        .unwrap_or(0)
                } else {
                    self.tabs.len()
                };
                self.tabs.insert(
                    pos,
                    Tab {
                        id: tab_id,
                        webview: None,
                        pid: 0,
                        title: if s.title.is_empty() {
                            "Новая вкладка".into()
                        } else {
                            s.title.clone()
                        },
                        url: s.url.clone(),
                        loading: false,
                        zoom: 1.0,
                        kind: TabKind::Web,
                        internal_page: s.url.is_empty() || s.url.starts_with("orvyn://"),
                        proxied: false,
                        pinned: s.pinned,
                        incognito: false,
                        muted: false,
                        last_active: Instant::now(),
                        heap_mb: 0.0,
                        private_mb: 0.0,
            cpu_pct: 0.0,
            cpu_ticks: 0,
                        first_load: true,
                        group: s.group.clone(),
                        frozen: false,
                        freeze_pending: false,
                        last_scroll: (s.scroll_x, s.scroll_y),
                        scroll_restore: if s.scroll_x > 0.0 || s.scroll_y > 0.0 {
                            Some((s.scroll_x, s.scroll_y))
                        } else {
                            None
                        },
                        favicon: s.favicon.clone(),
                        nav_history: s.nav_history.clone(),
                        nav_pos: s.nav_pos,
                        ms_probe_at: None,
                        ms_media: false,
                        ms_form: false,
                        ms_focus: false,
                        ms_pip: false,
                        ms_streams: 0,
                        ms_block: String::new(),
                        split: if s.split_url.is_empty() {
                            None
                        } else {
                            Some(Box::new(SplitPane::new(
                                s.split_url.clone(),
                                if s.split_title.is_empty() {
                                    s.split_url.clone()
                                } else {
                                    s.split_title.clone()
                                },
                            )))
                        },
                        split_flipped: s.split_flipped,
                        split_ratio: s.split_ratio.clamp(0.05, 0.95),
                    },
                );
            }
            let idx = ws.active.min(self.tabs.len().saturating_sub(1));
            self.select(idx);
        }
        storage::save(&self.store);
        self.status = format!("Открыто пространство «{}».", ws.name);
        self.panel = None;
        self.layout();
        self.refresh();
    }

    fn workspace_rename(&mut self, id: u64, name: &str) {
        let name = name.trim().chars().take(40).collect::<String>();
        if name.is_empty() {
            return;
        }
        if let Some(w) = self.store.workspaces.iter_mut().find(|w| w.id == id) {
            w.name = name;
        }
        storage::save(&self.store);
        self.refresh();
    }

    fn workspace_cycle_icon(&mut self, id: u64) {
        const ICONS: [&str; 6] = ["star", "work", "study", "game", "home", "globe"];
        if let Some(w) = self.store.workspaces.iter_mut().find(|w| w.id == id) {
            let i = ICONS.iter().position(|x| *x == w.icon).unwrap_or(0);
            w.icon = ICONS[(i + 1) % ICONS.len()].to_string();
        }
        storage::save(&self.store);
        self.refresh();
    }

    fn workspace_delete(&mut self, id: u64) {
        self.store.workspaces.retain(|w| w.id != id);
        if self.store.workspace_active == Some(id) {
            self.store.workspace_active = None;
        }
        storage::save(&self.store);
        self.status = "Рабочее пространство удалено. Вкладки остались открытыми.".to_string();
        self.refresh();
    }

    fn set_tab_group(&mut self, id: usize, name: &str) {
        let name = storage::clean_group(name);
        if !self.tabs.iter().any(|t| t.id == id) {
            return;
        }
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
            t.group = name.clone();
        }
        self.save_session();
        self.status = if name.is_empty() {
            "Метка группы снята.".to_string()
        } else {
            format!("Вкладка в группе «{name}».")
        };
        self.refresh();
    }

    /// Сворачивает или разворачивает группу: убирает/возвращает вкладки группы в таб-бар,
    /// оставляя только чип группы (первую вкладку группы).
    fn group_toggle_collapse(&mut self, name: &str) {
        let name = storage::clean_group(name);
        if name.is_empty() { return; }
        if self.collapsed_groups.contains(&name) {
            self.collapsed_groups.remove(&name);
            self.status = format!("Группа «{name}» развёрнута.");
        } else {
            self.collapsed_groups.insert(name.clone());
            self.status = format!("Группа «{name}» свёрнута.");
        }
        self.refresh();
    }

    /// Добавляет новую вкладку в указанную группу.
    fn group_new_tab(&mut self, name: &str) {
        let name = storage::clean_group(name);
        if name.is_empty() { return; }
        self.new_tab_full(Some("orvyn://newtab".to_string()), true, false, false, false);
        if let Some(t) = self.tabs.iter_mut().last() {
            t.group = name.clone();
        }
        self.save_session();
        self.status = format!("Новая вкладка в группе «{name}».");
        self.refresh();
    }

    /// Разгруппировывает все вкладки группы (снимает метку).
    fn group_ungroup(&mut self, name: &str) {
        let name = storage::clean_group(name);
        if name.is_empty() { return; }
        let mut n = 0usize;
        for t in &mut self.tabs {
            if t.group.eq_ignore_ascii_case(&name) {
                t.group.clear();
                n += 1;
            }
        }
        self.collapsed_groups.remove(&name);
        if n > 0 { self.save_session(); }
        self.status = format!("Из группы «{name}» снята метка: {n} вкладок.");
        self.refresh();
    }

    /// Закрывает все вкладки группы.
    fn group_close(&mut self, name: &str) {
        let name = storage::clean_group(name);
        if name.is_empty() { return; }
        let ids: Vec<usize> = self.tabs.iter().filter(|t| t.group.eq_ignore_ascii_case(&name)).map(|t| t.id).collect();
        for id in &ids { let _ = self.close_tab(*id); }
        self.collapsed_groups.remove(&name);
        self.status = format!("Группа «{name}» закрыта: {} вкладок.", ids.len());
        self.refresh();
    }

    fn rename_group(&mut self, old: &str, new: &str) {
        let old = storage::clean_group(old);
        let new = storage::clean_group(new);
        if old.is_empty() {
            return;
        }
        if new.is_empty() {
            self.clear_group(&old);
            return;
        }
        let mut n = 0usize;
        for t in &mut self.tabs {
            if t.group.eq_ignore_ascii_case(&old) {
                t.group = new.clone();
                n += 1;
            }
        }
        if n > 0 {
            self.save_session();
        }
        self.status = format!("Группа «{old}» переименована в «{new}»: {n} вкладок.");
        self.refresh();
    }

    fn clear_group(&mut self, name: &str) {
        let name = storage::clean_group(name);
        if name.is_empty() {
            return;
        }
        let mut n = 0usize;
        for t in &mut self.tabs {
            if t.group.eq_ignore_ascii_case(&name) {
                t.group.clear();
                n += 1;
            }
        }
        if n > 0 {
            self.save_session();
        }
        self.status = format!("С группы «{name}» снято меток: {n}.");
        self.refresh();
    }

    fn focus_group(&mut self, name: &str) {
        let name = storage::clean_group(name);
        if let Some(idx) = self
            .tabs
            .iter()
            .position(|t| t.group.eq_ignore_ascii_case(&name))
        {
            self.select(idx);
        } else {
            self.status = format!("В группе «{name}» нет вкладок.");
            self.refresh();
        }
    }

    fn saved_set_save(&mut self, name: &str) {
        let name = name.trim().chars().take(40).collect::<String>();
        if name.is_empty() {
            self.status = "Дай набору название.".to_string();
            self.refresh();
            return;
        }
        let (tabs, _) = self.current_session_tabs();
        if tabs.is_empty() {
            self.status = "Нет вкладок, которые можно сохранить.".to_string();
            self.refresh();
            return;
        }
        let n = tabs.len();
        let set = storage::SavedSet {
            name: name.clone(),
            tabs,
            created: storage::now(),
        };
        if let Some(old) = self
            .store
            .saved_sets
            .iter_mut()
            .find(|s| s.name.eq_ignore_ascii_case(&name))
        {
            *old = set;
        } else {
            self.store.saved_sets.push(set);
        }
        storage::save(&self.store);
        self.status = format!("Набор «{name}» сохранён: {n} вкладок.");
        self.panel = Some("sets".to_string());
        self.layout();
        self.refresh();
    }

    fn saved_set_open(&mut self, name: &str) {
        let Some(set) = self
            .store
            .saved_sets
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(name))
            .cloned()
        else {
            return;
        };
        let before = self.next_id;
        for s in &set.tabs {
            let id = self.next_id;
            self.new_tab_full(Some(s.url.clone()), false, false, s.pinned, false);
            if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                t.group = s.group.clone();
                if !s.title.is_empty() {
                    t.title = s.title.clone();
                }
            }
        }
        if let Some(idx) = self.tabs.iter().position(|t| t.id >= before) {
            self.select(idx);
        }
        self.status = format!("Набор «{}» открыт: {} вкладок.", set.name, set.tabs.len());
        self.refresh();
    }

    fn saved_set_rename(&mut self, old: &str, new: &str) {
        let new = new.trim().chars().take(40).collect::<String>();
        if new.is_empty() {
            return;
        }
        if self
            .store
            .saved_sets
            .iter()
            .any(|s| !s.name.eq_ignore_ascii_case(old) && s.name.eq_ignore_ascii_case(&new))
        {
            self.status = format!("Набор «{new}» уже есть.");
            self.refresh();
            return;
        }
        if let Some(s) = self
            .store
            .saved_sets
            .iter_mut()
            .find(|s| s.name.eq_ignore_ascii_case(old))
        {
            s.name = new.clone();
        }
        storage::save(&self.store);
        self.status = format!("Набор переименован в «{new}».");
        self.refresh();
    }

    fn saved_set_delete(&mut self, name: &str) {
        self.store
            .saved_sets
            .retain(|s| !s.name.eq_ignore_ascii_case(name));
        storage::save(&self.store);
        self.status = "Набор вкладок удалён.".to_string();
        self.refresh();
    }

    fn ai_persist(&mut self) {
        if self.store.settings.ai_save {
            self.store.ai_history = self.ai_history.clone();
        } else {
            self.store.ai_history.clear();
        }
        storage::save(&self.store);
    }

    fn ai_send(&mut self, text: &str) {
        if !self.store.settings.ai_on {
            self.ai_error = "ORVYN AI выключен в настройках.".to_string();
            self.panel = Some("ai".to_string());
            self.layout();
            self.refresh();
            return;
        }
        if self.ai_busy {
            return;
        }
        let mut text = text.trim().chars().take(8_000).collect::<String>();
        if text.is_empty() {
            return;
        }
        self.ai_history.push(storage::AiMessage {
            role: "user".to_string(),
            content: text.clone(),
        });
        if self.ai_history.len() > 40 {
            let cut = self.ai_history.len() - 40;
            self.ai_history.drain(0..cut);
        }
        self.ai_persist();
        self.ai_busy = true;
        self.ai_error.clear();
        self.panel = Some("ai".to_string());
        self.layout();
        self.status = format!("{} AI думает…", crate::instance::BRAND);
        let messages = self.ai_request_messages();
        let provider = ai::Provider {
            endpoint: self.store.settings.ai_endpoint.trim().to_string(),
            key: self.store.settings.ai_key.trim().to_string(),
            model: self.store.settings.ai_model_custom.trim().to_string(),
        };
        if !provider.endpoint.is_empty() && provider.model.is_empty() {
            self.status = "Для своего провайдера укажи модель в настройках AI.".to_string();
            self.ai_busy = false;
            self.refresh();
            return;
        }
        let p = self.proxy.clone();
        std::thread::spawn(move || {
            let res = ai::ask_with(&provider, &messages);
            let _ = p.send_event(UserEvent::AiReply(res));
        });
        text.clear();
        self.refresh();
    }

    fn ai_request_messages(&self) -> Vec<ai::Message> {
        let mut out = vec![ai::Message {
            role: "system".to_string(),
            content: format!("Ты {} AI — быстрый встроенный помощник браузера {}. Отвечай кратко и по делу на языке пользователя; код и шаги — только когда просят. Не выдумывай факты и не проси пароли.", crate::instance::BRAND, crate::instance::BRAND),
        }];
        if let Some(ctx) = &self.ai_context {
            out.push(ai::Message {
                role: "system".to_string(),
                content: format!(
                    "Пользователь явно разрешил использовать текст открытой страницы как контекст. Вот этот текст:\n\n{ctx}"
                ),
            });
        }
        let start = self.ai_history.len().saturating_sub(18);
        for m in &self.ai_history[start..] {
            out.push(ai::Message {
                role: m.role.clone(),
                content: m.content.clone(),
            });
        }
        out
    }

    fn ai_context_grab(&mut self) {
        let Some(wv) = self.current_tab().and_then(|t| t.webview.as_ref()) else {
            self.ai_error = "Сначала открой страницу.".to_string();
            self.refresh();
            return;
        };
        let p = self.proxy.clone();
        let _ = wv.evaluate_script_with_callback(
            "document.body ? document.body.innerText.slice(0, 10000) : ''",
            move |raw| {
                let text = serde_json::from_str::<String>(&raw).unwrap_or(raw);
                let _ = p.send_event(UserEvent::AiPageText(text));
            },
        );
        self.status = "Беру текст страницы…".to_string();
        self.refresh();
    }

    fn ai_clear(&mut self) {
        self.ai_history.clear();
        self.ai_error.clear();
        self.store.ai_history.clear();
        storage::save(&self.store);
        self.status = format!("История {} AI очищена.", crate::instance::BRAND);
        self.refresh();
    }

    fn ai_clear_context(&mut self) {
        self.ai_context = None;
        self.status = "Контекст страницы убран.".to_string();
        self.refresh();
    }

    fn theme_profile(&self, name: &str) -> storage::ThemeProfile {
        let s = &self.store.settings;
        storage::ThemeProfile {
            version: 2,
            name: name.to_string(),
            theme: s.theme.clone(),
            accent: s.accent.clone(),
            accent2: s.accent2.clone(),
            tab_shape: s.tab_shape.clone(),
            ui_radius: s.ui_radius,
            ui_font: s.ui_font.clone(),
            ui_opacity: s.ui_opacity,
            ui_blur: s.ui_blur,
            wallpaper: s.wallpaper.clone(),
        }
    }

    fn appearance_json(&self) -> String {
        serde_json::to_string_pretty(&self.theme_profile("ORVYN theme")).unwrap_or_default()
    }

    fn apply_theme_profile(&mut self, p: &storage::ThemeProfile) {
        let s = &mut self.store.settings;
        s.theme = p.theme.clone();
        s.accent = p.accent.clone();
        s.accent2 = p.accent2.clone();
        s.tab_shape = p.tab_shape.clone();
        s.ui_radius = p.ui_radius;
        s.ui_font = p.ui_font.clone();
        s.ui_opacity = p.ui_opacity;
        s.ui_blur = p.ui_blur;
        s.wallpaper = p.wallpaper.clone();
        s.sanitize_appearance();
        self.reload_newtabs();
        self.layout();
        self.refresh();
    }

    fn theme_save(&mut self, name: &str) {
        let name = name.trim().chars().take(40).collect::<String>();
        if name.is_empty() {
            self.status = "Дай профилю название.".to_string();
            self.refresh();
            return;
        }
        let p = self.theme_profile(&name);
        if let Some(old) = self
            .store
            .themes
            .iter_mut()
            .find(|x| x.name.eq_ignore_ascii_case(&name))
        {
            *old = p;
        } else {
            self.store.themes.push(p);
        }
        storage::save(&self.store);
        self.status = format!("Профиль «{name}» сохранён.");
        self.refresh();
    }

    fn theme_preset_apply(&mut self, id: &str) {
        let Some(p) = storage::theme_preset(id) else {
            self.status = "Неизвестный пресет оформления.".to_string();
            self.refresh();
            return;
        };
        self.apply_theme_profile(&p);
        storage::save(&self.store);
        self.status = format!(
            "Пресет «{}» применён. Сохрани как профиль, если хочешь оставить его в списке.",
            p.name
        );
        self.refresh();
    }

    fn theme_apply(&mut self, name: &str) {
        let Some(p) = self
            .store
            .themes
            .iter()
            .find(|x| x.name.eq_ignore_ascii_case(name))
            .cloned()
        else {
            return;
        };
        self.apply_theme_profile(&p);
        storage::save(&self.store);
        self.status = format!("Профиль «{}» применён.", p.name);
        self.refresh();
    }

    fn theme_delete(&mut self, name: &str) {
        self.store.themes.retain(|x| !x.name.eq_ignore_ascii_case(name));
        storage::save(&self.store);
        self.status = "Профиль оформления удалён.".to_string();
        self.refresh();
    }

    fn theme_reset(&mut self) {
        let d = storage::Settings::default();
        let s = &mut self.store.settings;
        s.theme = d.theme;
        s.accent = d.accent;
        s.accent2 = d.accent2;
        s.tab_shape = d.tab_shape;
        s.ui_radius = d.ui_radius;
        s.ui_font = d.ui_font;
        s.ui_opacity = d.ui_opacity;
        s.ui_blur = d.ui_blur;
        s.wallpaper = d.wallpaper;
        s.toolbar_hidden = d.toolbar_hidden;
        s.panel_left = d.panel_left;
        s.address_row = d.address_row;
        self.reload_newtabs();
        self.layout();
        storage::save(&self.store);
        self.status = "Оформление сброшено.".to_string();
        self.refresh();
    }

    fn theme_export(&mut self) {
        let mut p = self.theme_profile("ORVYN theme");
        p.name = "ORVYN theme".to_string();
        let Some(path) = rfd::FileDialog::new()
            .set_title("Сохранить оформление ORVYN")
            .set_file_name("orvyn-theme.json")
            .add_filter("ORVYN theme", &["json"])
            .save_file()
        else {
            self.status = "Экспорт оформления отменён.".to_string();
            self.refresh();
            return;
        };
        self.status = match serde_json::to_string_pretty(&p)
            .map_err(|e| e.to_string())
            .and_then(|text| std::fs::write(&path, text).map_err(|e| e.to_string()))
        {
            Ok(()) => format!("Оформление сохранено: {}", path.display()),
            Err(e) => format!("Не удалось сохранить оформление: {e}"),
        };
        self.refresh();
    }

    fn theme_import(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Открыть оформление ORVYN")
            .add_filter("ORVYN theme", &["json"])
            .pick_file()
        else {
            self.status = "Импорт оформления отменён.".to_string();
            self.refresh();
            return;
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                self.status = format!("Не удалось прочитать файл: {e}");
                self.refresh();
                return;
            }
        };
        let mut p: storage::ThemeProfile = match serde_json::from_str(&text) {
            Ok(p) => p,
            Err(e) => {
                self.status = format!("Это не файл оформления ORVYN: {e}");
                self.refresh();
                return;
            }
        };
        p.name = "Импорт".to_string();
        let name = format!("Импорт {}", storage::now() % 10000);
        p.name = name;
        storage::normalize_theme(&mut p);
        self.apply_theme_profile(&p);
        if !self.store.themes.iter().any(|x| x.name == p.name) {
            self.store.themes.push(p.clone());
        }
        storage::save(&self.store);
        self.status = format!("Оформление «{}» применено.", p.name);
        self.refresh();
    }

    fn vpn_persist(&mut self) {
        self.store.settings.vpn_route = self.vpn_route.clone();
        self.store.settings.vpn_country = self.vpn_country.clone();
        storage::save(&self.store);
    }

    fn vpn_set_proxy(&mut self, host: &str, port: &str) {
        self.store.settings.vpn_proxy_host = host.trim().to_string();
        self.store.settings.vpn_proxy_port = port.trim().to_string();
        if self.vpn_route == "proxy" {
            self.vpn_select("proxy");
        } else {
            self.vpn_persist();
            self.refresh();
        }
    }

    /// Переключить все открытые вкладки на новый SOCKS-порт (или обратно).
    /// WebView2 нельзя поменять прокси у живой среды, поэтому вкладки
    /// пересоздаются без потери URL — так же, как это делал старый WARP.
    fn apply_vpn_port(&mut self, port: Option<u16>) {
        if self.vpn_proxy_port == port {
            return;
        }
        self.vpn_proxy_port = port;
        let idxs: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.webview.is_some() && !matches!(&t.kind, TabKind::Search(_)))
            .map(|(i, _)| i)
            .collect();
        for i in idxs {
            if let Some(wv) = self.tabs[i].webview.take() {
                self.retire_webview(wv);
            }
            self.ensure_loaded(i);
        }
        if let Some(p) = port {
            self.prepare_vpn_ctx(p);
        } else {
            self.vpn_context = None;
        }
        self.refresh();
    }

    fn vpn_apply_forwarder(&mut self, route: vpn::Route, label: &str) {
        match self.vpn.set_route(route) {
            Ok(port) => {
                self.apply_vpn_port(Some(port));
                self.vpn_started_at = Some(Instant::now());
                self.vpn_error.clear();
                self.status = format!(
                    "VPN: {label}. Новые вкладки идут через локальный форвардер 127.0.0.1:{port}."
                );
            }
            Err(e) => {
                self.vpn_error = e.to_string();
                self.status = self.vpn_error.clone();
            }
        }
        self.refresh();
    }

    fn vpn_stop_tor(&mut self) {
        if let Some(mut tor) = self.vpn_tor.take() {
            tor.shutdown();
        }
    }

    fn vpn_start_tor(&mut self) {
        if let Some(tor) = self.vpn_tor.as_mut() {
            if tor.is_running() {
                let port = tor.port();
                self.vpn_busy = false;
                self.vpn_apply_forwarder(vpn::Route::Tor { port }, "Tor");
                return;
            }
        }
        self.vpn_stop_tor();
        let Some(exe) = vpn::tor::find_tor(&self.store.settings.vpn_tor_path) else {
            self.vpn_busy = false;
            self.vpn_tor_available = false;
            self.vpn_error = "Tor не найден. Установите Tor Expert Bundle или Tor Browser, \
                              либо укажите путь к tor.exe в настройках VPN."
                .to_string();
            self.status = self.vpn_error.clone();
            self.refresh();
            return;
        };
        self.vpn_tor_available = true;
        self.vpn_busy = true;
        self.vpn_error.clear();
        let country = self.vpn_country.clone();
        let temp = self.private_tor;
        let data_dir = storage::data_dir().join("tor-data");
        let proxy = self.proxy.clone();
        self.status = "Tor: подключение к сети…".to_string();
        std::thread::spawn(move || {
            let res = vpn::tor::start(&exe, &data_dir, &country, temp);
            let _ = proxy.send_event(UserEvent::VpnTor(res));
        });
        self.refresh();
    }

    fn vpn_select(&mut self, route: &str) {
        match route {
            "off" => {
                self.vpn_route = "off".to_string();
                self.vpn_busy = false;
                self.vpn_error.clear();
                self.vpn_started_at = None;
                self.vpn_stop_tor();
                // Форвардер не останавливаем: старые вкладки в VPN-среде
                // должны продолжить работать. Новые пойдут напрямую.
                let _ = self.vpn.set_route(vpn::Route::Direct);
                self.apply_vpn_port(None);
                self.status = "VPN выключен. Новые вкладки открываются напрямую.".to_string();
            }
            "warp" => {
                if warp_cli_path().is_none() {
                    self.vpn_error = "Cloudflare WARP не установлен.".to_string();
                    self.status = self.vpn_error.clone();
                    self.refresh();
                    return;
                }
                self.vpn_route = "warp".to_string();
                self.vpn_busy = true;
                self.vpn_error.clear();
                self.vpn_stop_tor();
                self.warp_action("connect");
            }
            "tor" => {
                self.vpn_route = "tor".to_string();
                self.vpn_busy = true;
                self.vpn_error.clear();
                self.vpn_start_tor();
            }
            "proxy" => {
                let host = self.store.settings.vpn_proxy_host.trim().to_string();
                let port = self.store.settings.vpn_proxy_port.trim().parse::<u16>().ok();
                let (Some(port), false) = (port, host.is_empty()) else {
                    self.vpn_error =
                        "Укажи адрес и порт SOCKS5-прокси, например 127.0.0.1:1080."
                            .to_string();
                    self.status = self.vpn_error.clone();
                    self.refresh();
                    return;
                };
                self.vpn_route = "proxy".to_string();
                self.vpn_busy = true;
                self.vpn_error.clear();
                self.vpn_stop_tor();
                self.vpn_apply_forwarder(
                    vpn::Route::Proxy { host, port },
                    "свой SOCKS5-прокси",
                );
                self.vpn_busy = false;
            }
            _ => {
                self.vpn_error = "Неизвестный VPN-маршрут.".to_string();
            }
        }
        self.vpn_persist();
        self.refresh();
    }

    fn vpn_set_country(&mut self, raw: &str) {
        match vpn::tor::normalize_country(raw) {
            Some(code) => {
                self.vpn_country = code;
                self.vpn_error.clear();
                if self.vpn_route == "tor" {
                    self.vpn_stop_tor();
                    self.vpn_start_tor();
                }
                self.vpn_persist();
            }
            None => {
                self.vpn_error =
                    "Страна Tor — две латинские буквы, например DE, US или NL.".to_string();
            }
        }
        self.refresh();
    }

    fn vpn_set_tor_path(&mut self, path: &str) {
        let path = path.trim().to_string();
        self.store.settings.vpn_tor_path = path.clone();
        self.vpn_tor_available = vpn::tor::find_tor(&path).is_some();
        if self.vpn_route == "tor" {
            self.vpn_stop_tor();
            self.vpn_start_tor();
        }
        self.vpn_persist();
        self.refresh();
    }

    fn vpn_open_private_tor(&mut self) {
        let Ok(exe) = std::env::current_exe() else {
            self.vpn_error = "Не удалось найти ORVYN.exe.".to_string();
            self.refresh();
            return;
        };
        let mut cmd = Command::new(exe);
        cmd.arg("--private-tor");
        if let Some(tab) = self.tabs.get(self.active) {
            if tab.url.starts_with("http://") || tab.url.starts_with("https://") {
                cmd.arg(&tab.url);
            }
        }
        match cmd.spawn() {
            Ok(_) => {
                self.status = "Открываю приватное окно Tor…".to_string();
            }
            Err(e) => {
                self.vpn_error = format!("Не удалось открыть приватное окно Tor: {e}");
            }
        }
        self.refresh();
    }

    fn vpn_resume(&mut self) {
        if self.private_tor {
            self.vpn_select("tor");
            return;
        }
        match self.vpn_route.clone().as_str() {
            "warp" => {
                self.vpn_busy = true;
                self.warp_action("connect");
            }
            "tor" => self.vpn_start_tor(),
            "proxy" => self.vpn_select("proxy"),
            _ => {}
        }
    }

    fn vpn_apply_pending_url(&mut self) {
        if let Some(url) = self.vpn_pending_url.take() {
            self.navigate(&url);
        }
    }

    fn warp_check(&mut self) {
        if warp_cli_path().is_none() {
            self.warp_status = "Missing".to_string();
            self.warp_error = "Cloudflare WARP не установлен".to_string();
            self.refresh();
            return;
        }
        self.warp_last_check = Instant::now();
        let p = self.proxy.clone();
        std::thread::spawn(move || {
            match warp_run(&["-j", "status"]) {
                Ok(out) => {
                    let v: Value = serde_json::from_str(&out).unwrap_or(Value::Null);
                    let raw = v
                        .get("status")
                        .and_then(|x| x.as_str())
                        .unwrap_or_else(|| out.trim())
                        .to_string();
                    let reason = v
                        .get("reason")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    let label = match raw.as_str() {
                        "Connected" | "Disconnected" | "Connecting" | "Disconnecting" => raw,
                        other if other.contains("Connected") => "Connected".to_string(),
                        other if other.contains("Disconnected") => "Disconnected".to_string(),
                        _ => "Unknown".to_string(),
                    };
                    // Если WARP уже подключён в режиме прокси, ORVYN сразу идёт через него.
                    let mut vpn = None;
                    if label == "Connected" {
                        if let Ok(sout) = warp_run(&["-j", "settings"]) {
                            if let Ok(sv) = serde_json::from_str::<Value>(&sout) {
                                let set = sv.get("settings").unwrap_or(&sv);
                                let mode = set.get("operation_mode").and_then(Value::as_str).unwrap_or("");
                                if mode.eq_ignore_ascii_case("proxy") {
                                    vpn = set
                                        .get("proxy_port")
                                        .and_then(Value::as_u64)
                                        .and_then(|n| u16::try_from(n).ok());
                                }
                            }
                        }
                    }
                    let _ = p.send_event(UserEvent::VpnProxy(vpn));
                    let _ = p.send_event(UserEvent::WarpStatus(label, reason));
                }
                Err(e) => {
                    let _ = p.send_event(UserEvent::WarpStatus("Error".to_string(), e));
                }
            }
        });
    }

    fn warp_action(&mut self, action: &str) {
        if warp_cli_path().is_none() {
            self.warp_error = "Cloudflare WARP не установлен".to_string();
            self.warp_status = "Missing".to_string();
            self.refresh();
            return;
        }
        if self.warp_busy {
            return;
        }
        if action == "disconnect" {
            // Явное отключение WARP пользователем — это не падение:
            // после него можно вернуться к прямому соединению.
            self.vpn_route = "off".to_string();
            self.vpn_persist();
        }
        self.warp_busy = true;
        self.warp_error.clear();
        self.status = match action {
            "connect" => "Подключаю WARP…".to_string(),
            "disconnect" => "Отключаю WARP…".to_string(),
            "reconnect" => "Переподключаю WARP…".to_string(),
            _ => String::new(),
        };
        let action = action.to_string();
        let p = self.proxy.clone();
        std::thread::spawn(move || {
            let mut vpn_port = None;
            let res = match action.as_str() {
                "connect" => match warp_ensure_proxy_mode()
                    .and_then(|port| warp_run(&["connect"]).map(|_| port))
                {
                    Ok(port) => {
                        vpn_port = Some(port);
                        Ok("WARP подключён через локальный прокси.".to_string())
                    }
                    Err(e) => Err(e),
                },
                "disconnect" => warp_run(&["disconnect"]).map(|_| "WARP отключён.".to_string()),
                "reconnect" => {
                    let _ = warp_run(&["disconnect"]);
                    std::thread::sleep(Duration::from_millis(900));
                    match warp_ensure_proxy_mode()
                        .and_then(|port| warp_run(&["connect"]).map(|_| port))
                    {
                        Ok(port) => {
                            vpn_port = Some(port);
                            Ok("WARP переподключён через локальный прокси.".to_string())
                        }
                        Err(e) => Err(e),
                    }
                }
                _ => Err("неизвестное действие WARP".to_string()),
            };
            let _ = p.send_event(UserEvent::VpnProxy(if action == "disconnect" { None } else { vpn_port }));
            let _ = p.send_event(UserEvent::WarpAction(res));
        });
        self.refresh();
    }

    fn warp_open(&self) {
        let base = std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".to_string());
        let exe = PathBuf::from(base)
            .join("Cloudflare")
            .join("Cloudflare WARP")
            .join("Cloudflare WARP.exe");
        if exe.exists() {
            let _ = Command::new(exe).spawn();
        } else {
            self.warp_install();
        }
    }

    fn warp_install(&self) {
        let _ = Command::new("explorer")
            .arg("https://1.1.1.1/warp/")
            .spawn();
    }

    fn auto_warp_if_due(&mut self) {
        if self.vpn_route != "off" || !self.store.settings.warp_auto || warp_cli_path().is_none() {
            return;
        }
        self.warp_auto_pending = true;
        self.warp_check();
    }

    fn drop_all_tabs(&mut self) {
        for t in &mut self.tabs {
            if let Some(wv) = t.webview.take() {
                let _ = wv.set_visible(false);
                drop(wv);
            }
        }
        self.tabs.clear();
        self.active = 0;
        self.closed.clear();
    }

    /// Синхронизация v1: выбрать общую папку.
    fn sync_pick(&mut self) {
        let Some(dir) = rfd::FileDialog::new()
            .set_title("Папка синхронизации ORVYN")
            .pick_folder()
        else {
            self.status = "Выбор папки отменён.".to_string();
            self.refresh();
            return;
        };
        self.store.settings.sync_folder = dir.display().to_string();
        storage::save(&self.store);
        self.sync_now();
    }

    /// Синхронизация v1: объединить закладки и историю с файлом в папке.
    fn sync_now(&mut self) {
        let dir = self.store.settings.sync_folder.trim().to_string();
        if dir.is_empty() {
            self.status = "Сначала выбери папку синхронизации.".to_string();
            self.refresh();
            return;
        }
        let path = sync::path_in(&dir);
        let remote = match sync::load(&path) {
            Ok(Some(f)) => f,
            Ok(None) => sync::SyncFile {
                app: "ORVYN".to_string(),
                version: 1,
                ..sync::SyncFile::default()
            },
            Err(e) => {
                self.status = format!("Синхронизация не удалась: {e}");
                self.refresh();
                return;
            }
        };
        let (bookmarks, history, added_bm, added_hist) =
            sync::merge(&self.store.bookmarks, &self.store.history, &remote);
        self.store.bookmarks = bookmarks;
        self.store.history = history;
        crate::db::replace_bookmarks(&self.store.bookmarks);
        crate::db::replace_history(&self.store.history);

        let outgoing = sync::SyncFile::from_store(&self.store);
        self.status = match sync::save(&path, &outgoing) {
            Ok(()) => format!(
                "Синхронизировано: +{added_bm} закладок, +{added_hist} записей истории. Файл: {}",
                path.display()
            ),
            Err(e) => format!("Данные объединены, но файл не записан: {e}"),
        };
        storage::save(&self.store);
        self.refresh();
    }

    fn backup_export(&mut self) {
        let s = &self.store.settings;
        let mut b = backup::Backup::new();
        if s.backup_bookmarks {
            b.bookmarks = Some(self.store.bookmarks.clone());
        }
        if s.backup_settings {
            b.settings = Some(self.store.settings.clone());
        }
        if s.backup_history {
            b.history = Some(self.store.history.clone());
        }
        if s.backup_session {
            b.session = Some(self.store.session.clone());
        }
        if s.backup_spaces {
            b.workspaces = Some(self.store.workspaces.clone());
        }
        if s.backup_sets {
            b.saved_sets = Some(self.store.saved_sets.clone());
        }
        if b.is_empty() {
            self.status = "Отметь хотя бы один пункт для копии.".to_string();
            self.refresh();
            return;
        }
        let name = format!("orvyn-backup-{}.json", storage::now());
        let Some(path) = rfd::FileDialog::new()
            .set_title("Сохранить резервную копию ORVYN")
            .set_file_name(&name)
            .add_filter("ORVYN JSON", &["json"])
            .save_file()
        else {
            self.status = "Экспорт отменён.".to_string();
            self.refresh();
            return;
        };
        self.status = match backup::write(&path, &b) {
            Ok(()) => format!("Копия сохранена: {}", path.display()),
            Err(e) => format!("Не удалось сохранить копию: {e}"),
        };
        self.refresh();
    }

    fn backup_import(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Открыть резервную копию ORVYN")
            .add_filter("ORVYN JSON", &["json"])
            .pick_file()
        else {
            self.status = "Импорт отменён.".to_string();
            self.refresh();
            return;
        };
        let b = match backup::read(&path) {
            Ok(b) => b,
            Err(e) => {
                self.status = format!("Не удалось прочитать копию: {e}");
                self.refresh();
                return;
            }
        };
        let replace = self.store.settings.backup_replace;
        let mut parts: Vec<String> = Vec::new();

        if let Some(bm) = b.bookmarks {
            if replace {
                let n = bm.len();
                self.store.bookmarks = bm;
                parts.push(format!("закладки: {n}"));
            } else {
                let mut n = 0usize;
                for x in bm {
                    if !self.store.bookmarks.iter().any(|y| y.url == x.url) {
                        self.store.bookmarks.push(x);
                        n += 1;
                    }
                }
                parts.push(format!("закладки: +{n}"));
            }
        }

        if let Some(h) = b.history {
            if replace {
                let n = h.len();
                self.store.history = h;
                parts.push(format!("история: {n}"));
            } else {
                let mut n = 0usize;
                for x in h {
                    if !self
                        .store
                        .history
                        .iter()
                        .any(|y| y.url == x.url && y.ts == x.ts)
                    {
                        self.store.history.push(x);
                        n += 1;
                    }
                }
                parts.push(format!("история: +{n}"));
            }
            self.store.history.retain(|e| !e.url.is_empty());
            self.store.history.sort_by_key(|e| e.ts);
            if self.store.history.len() > 2000 {
                let cut = self.store.history.len() - 2000;
                self.store.history.drain(0..cut);
            }
        }

        // История и закладки живут в SQLite: переносим итог импорта.
        crate::db::replace_bookmarks(&self.store.bookmarks);
        crate::db::replace_history(&self.store.history);

        if let Some(ws) = b.workspaces {
            if replace {
                let n = ws.len();
                self.store.workspaces = ws;
                self.store.workspace_active = None;
                parts.push(format!("пространства: {n}"));
            } else {
                let mut next = self.store.workspaces.iter().map(|w| w.id).max().unwrap_or(0) + 1;
                let mut n = 0usize;
                for mut w in ws {
                    if let Some(old) = self
                        .store
                        .workspaces
                        .iter_mut()
                        .find(|x| x.name.eq_ignore_ascii_case(&w.name))
                    {
                        for t in w.tabs {
                            if !old.tabs.iter().any(|x| x.url == t.url) {
                                old.tabs.push(t);
                            }
                        }
                    } else {
                        w.id = next;
                        next += 1;
                        self.store.workspaces.push(w);
                        n += 1;
                    }
                }
                parts.push(format!("пространства: +{n}"));
            }
        }

        if let Some(sets) = b.saved_sets {
            if replace {
                let n = sets.len();
                self.store.saved_sets = sets;
                parts.push(format!("наборы вкладок: {n}"));
            } else {
                let mut n = 0usize;
                for s in sets {
                    if let Some(old) = self
                        .store
                        .saved_sets
                        .iter_mut()
                        .find(|x| x.name.eq_ignore_ascii_case(&s.name))
                    {
                        for t in s.tabs {
                            if !old.tabs.iter().any(|x| x.url == t.url) {
                                old.tabs.push(t);
                            }
                        }
                    } else {
                        self.store.saved_sets.push(s);
                        n += 1;
                    }
                }
                parts.push(format!("наборы вкладок: +{n}"));
            }
        }

        if let Some(st) = b.settings {
            self.store.settings = st;
            self.apply_imported_settings();
            parts.push("настройки".to_string());
        }

        if let Some(sess) = b.session {
            if replace && !sess.is_empty() {
                self.drop_all_tabs();
                self.store.workspace_active = None;
                self.load_session_tabs(sess, 0);
                parts.push("вкладки открыты".to_string());
            } else if !replace {
                let mut n = 0usize;
                for t in sess {
                    if !self.store.session.iter().any(|x| x.url == t.url) {
                        self.store.session.push(t);
                        n += 1;
                    }
                }
                parts.push(format!("сессия: +{n}"));
            }
        }

        storage::save(&self.store);
        self.status = if parts.is_empty() {
            "В копии не было отмеченных данных.".to_string()
        } else {
            format!("Восстановлено: {}.", parts.join(", "))
        };
        self.panel = Some("backup".to_string());
        self.layout();
        self.refresh();
    }

    fn apply_imported_settings(&mut self) {
        self.store.settings.translate_lang =
            storage::clean_lang(&self.store.settings.translate_lang);
        self.rebuild_inject();
        self.guard.set_strict(self.store.settings.redirect_guard);
        self.dl_guard
            .store(self.store.settings.download_guard, Ordering::Relaxed);
        self.perms.update(&self.store.settings);
        self.perms.update_sites(&self.store.site_rules);
        self.apply_all_site_policies();
        self.reload_newtabs();
    }

    fn restore_session(&mut self) -> bool {
        if !self.store.settings.restore_session {
            return false;
        }
        let saved = self.store.session.clone();
        if saved.is_empty() {
            return false;
        }
        let active = self.store.session_active;
        self.load_session_tabs(saved, active);
        true
    }

    fn load_session_tabs(&mut self, saved: Vec<storage::SessionTab>, active: usize) -> bool {
        self.restoring = true;
        for s in saved {
            if s.url.is_empty() {
                continue;
            }
            let id = self.next_id;
            self.next_id += 1;
            let internal_page = s.url.starts_with("orvyn://");
            let pos = if s.pinned {
                self.tabs
                    .iter()
                    .rposition(|t| t.pinned)
                    .map(|i| i + 1)
                    .unwrap_or(0)
            } else {
                self.tabs.len()
            };
            self.tabs.insert(
                pos,
                Tab {
                    id,
                    webview: None,
                    pid: 0,
                    title: if s.title.is_empty() { "Новая вкладка".into() } else { s.title },
                    url: s.url,
                    loading: false,
                    zoom: 1.0,
                    kind: TabKind::Web,
                    internal_page,
                    proxied: false,
                    pinned: s.pinned,
                    incognito: false,
                    muted: false,
                    last_active: Instant::now(),
                    heap_mb: 0.0,
                    private_mb: 0.0,
            cpu_pct: 0.0,
            cpu_ticks: 0,
                    first_load: true,
                    group: s.group.clone(),
                    frozen: false,
                    freeze_pending: false,
                    last_scroll: (s.scroll_x, s.scroll_y),
                    scroll_restore: if s.scroll_x > 0.0 || s.scroll_y > 0.0 {
                        Some((s.scroll_x, s.scroll_y))
                    } else {
                        None
                    },
                    favicon: s.favicon.clone(),
                    nav_history: s.nav_history.clone(),
                    nav_pos: s.nav_pos,
                    ms_probe_at: None,
                    ms_media: false,
                    ms_form: false,
                    ms_focus: false,
                    ms_pip: false,
                    ms_streams: 0,
                    ms_block: String::new(),
                    split: if s.split_url.is_empty() {
                        None
                    } else {
                        Some(Box::new(SplitPane::new(
                            s.split_url.clone(),
                            if s.split_title.is_empty() {
                                s.split_url.clone()
                            } else {
                                s.split_title.clone()
                            },
                        )))
                    },
                    split_flipped: s.split_flipped,
                    split_ratio: s.split_ratio.clamp(0.05, 0.95),
                },
            );
        }
        self.restoring = false;
        if self.tabs.is_empty() {
            return false;
        }
        let idx = active.min(self.tabs.len() - 1);
        self.select(idx);
        true
    }

    fn resolve(&self, text: &str) -> Target {
        let t = text.trim();
        if t.is_empty() {
            return Target::Url(self.store.settings.homepage.clone());
        }
        let lower = t.to_ascii_lowercase();
        for (prefix, host) in [
            ("!g ", "https://www.google.com/search?q="),
            ("!d ", "https://duckduckgo.com/?q="),
            ("!y ", "https://yandex.ru/search/?text="),
            ("!b ", "https://www.bing.com/search?q="),
            ("!w ", "https://ru.wikipedia.org/w/index.php?search="),
        ] {
            if lower.starts_with(prefix) {
                let q = t[prefix.len()..].trim();
                if !q.is_empty() {
                    return Target::Url(format!("{host}{}", encode_query(q)));
                }
            }
        }
        for scheme in [
            "http://",
            "https://",
            "file://",
            "about:",
            "data:",
            "view-source:",
            "orvyn://",
            "orbit:",
            "rustbrowser://",
        ] {
            if lower.starts_with(scheme) {
                let fixed = if lower.starts_with("rustbrowser://") {
                    format!("orvyn://{}", &t["rustbrowser://".len()..])
                } else if lower.starts_with("orbit://") {
                    format!("orvyn://{}", &t["orbit://".len()..])
                } else if lower.starts_with("orbit:") {
                    format!("orvyn:{}", &t["orbit:".len()..])
                } else {
                    t.to_string()
                };
                return Target::Url(fixed);
            }
        }
        if t.contains(char::is_whitespace) {
            return Target::Search(t.to_string());
        }
        if is_local_host(t) {
            return Target::Url(format!("http://{t}"));
        }
        let host = t.split('/').next().unwrap_or(t);
        let tld = host.rsplit('.').next().unwrap_or("");
        let has_tld = host.contains('.')
            && tld.len() >= 2
            && tld.chars().all(|c| c.is_ascii_alphabetic());
        if has_tld {
            Target::Url(format!("https://{t}"))
        } else {
            Target::Search(t.to_string())
        }
    }

    fn navigate(&mut self, text: &str) {
        self.panel = None;
        self.bad_override = None;
        // Адресная строка работает с той панелью, где последний раз был клик.
        if self.active_pane == 1
            && self.current_tab().and_then(|t| t.split.as_ref()).is_some()
        {
            match self.resolve(text) {
                Target::Url(url) => self.navigate_split(&url),
                Target::Search(q) => {
                    let url = format!(
                        "https://duckduckgo.com/?q={}",
                        encode_query(&q)
                    );
                    self.navigate_split(&url);
                }
            }
            return;
        }
        match self.resolve(text) {
            Target::Url(url) => {
                let is_music = music::is_music_url(&url);
                let proxy_ready = self.store.settings.proxy_ready();
                let current_proxied = self
                    .tabs
                    .get(self.active)
                    .map(|t| t.proxied)
                    .unwrap_or(false);
                let current_blank = self
                    .tabs
                    .get(self.active)
                    .map(|t| t.url == "orvyn://newtab" || t.url.is_empty())
                    .unwrap_or(false);
                let current_incognito = self
                    .tabs
                    .get(self.active)
                    .map(|t| t.incognito)
                    .unwrap_or(false);
                let old_id = self.tabs.get(self.active).map(|t| t.id);

                if (is_music && proxy_ready && !current_proxied && !current_incognito)
                    || (current_proxied && !is_music && !url.starts_with("orvyn://"))
                {
                    let proxied = is_music && proxy_ready;
                    self.new_tab_full(Some(url), true, proxied, false, current_incognito);
                    if current_blank {
                        if let Some(id) = old_id {
                            self.close_tab(id);
                        }
                    }
                    self.layout();
                    self.refresh();
                    return;
                }

                self.ensure_loaded(self.active);
                let newtab = if url == "orvyn://newtab" {
                    Some(self.newtab_html())
                } else {
                    None
                };
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.kind = TabKind::Web;
                    t.loading = true;
                    t.internal_page = newtab.is_some() || url.starts_with("orvyn://");
                    if let Some(wv) = t.webview.as_ref() {
                        if let Some(html) = newtab {
                            t.url = url;
                            t.title = "Новая вкладка".to_string();
                            let _ = wv.load_html(&html);
                        } else {
                            let _ = wv.load_url(&url);
                        }
                    }
                }
                self.layout();
                self.refresh();
            }
            Target::Search(q) => {
                self.layout();
                self.start_search(&q);
            }
        }
    }

    fn start_search(&mut self, q: &str) {
        self.start_search_at(self.active, q);
    }

    fn start_search_at(&mut self, mut idx: usize, q: &str) {
        if self.tabs.get(idx).map(|t| t.proxied).unwrap_or(false) {
            self.new_tab_full(None, true, false, false, false);
            idx = self.active;
        }
        let Some(id) = self.tabs.get(idx).map(|t| t.id) else { return };
        self.ensure_loaded(idx);

        let engine = self.store.settings.engine().to_string();
        if engine != "own" {
            let url = if engine == "google" {
                format!("https://www.google.com/search?q={}", encode_query(q))
            } else {
                format!("https://duckduckgo.com/?q={}", encode_query(q))
            };
            if let Some(t) = self.tabs.get_mut(idx) {
                t.kind = TabKind::Web;
                t.url = url.clone();
                t.title = format!("Поиск: {q}");
                t.loading = true;
                t.internal_page = false;
                if let Some(wv) = t.webview.as_ref() {
                    let _ = wv.load_url(&url);
                }
            }
            self.panel = None;
            self.layout();
            self.refresh();
            return;
        }

        let url = format!("orvyn://search?q={}", encode_query(q));
        if let Some(t) = self.tabs.get_mut(idx) {
            t.kind = TabKind::Search(q.to_string());
            t.url = url.clone();
            t.title = format!("Поиск: {q}");
            t.loading = true;
            t.internal_page = true;
            if let Some(wv) = t.webview.as_ref() {
                let _ = wv.load_html(&search::loading_page(q));
            }
        }
        self.refresh();

        let proxy = self.proxy.clone();
        let query = q.to_string();
        let light = self.store.settings.light();
        std::thread::spawn(move || {
            let html = match search::search(&query) {
                Ok(hits) => search::results_page(&query, &hits, None, light),
                Err(e) => search::results_page(&query, &[], Some(&e), light),
            };
            let _ = proxy.send_event(UserEvent::SearchDone { id, q: query, html });
        });
    }

    fn cycle(&mut self, delta: i64) {
        if self.tabs.is_empty() {
            return;
        }
        let n = self.tabs.len() as i64;
        let next = ((self.active as i64 + delta) % n + n) % n;
        self.select(next as usize);
    }

    fn reload_active(&mut self) {
        if self.active_pane == 1 {
            if let Some(t) = self.tabs.get(self.active) {
                if let Some(sp) = t.split.as_ref() {
                    if let Some(wv) = sp.webview.as_ref() {
                        let _ = wv.reload();
                        return;
                    }
                    self.ensure_split_loaded(self.active);
                    self.layout();
                    return;
                }
            }
            self.active_pane = 0;
        }
        let Some(t) = self.tabs.get(self.active) else { return };
        if let TabKind::Search(q) = t.kind.clone() {
            self.start_search(&q);
            return;
        }
        if let Some(wv) = t.webview.as_ref() {
            let _ = wv.reload();
        } else {
            self.ensure_loaded(self.active);
            self.layout();
        }
    }

    /// Перезагружает конкретную вкладку из контекстного меню.
    fn reload_tab(&mut self, id: usize) {
        let Some(pos) = self.tabs.iter().position(|t| t.id == id) else { return };
        if pos != self.active {
            self.select(pos);
        }
        self.reload_active();
        self.refresh();
    }

    /// Закрывает все вкладки, кроме указанной (закреплённые остаются).
    fn close_other_tabs(&mut self, keep: usize) {
        // Если вкладку уже закрыли, пока меню было открыто, ничего не трогаем:
        // иначе «Закрыть другие» с устаревшим id снесло бы все вкладки.
        if !self.tabs.iter().any(|t| t.id == keep) {
            return;
        }
        let ids: Vec<usize> = self
            .tabs
            .iter()
            .filter(|t| t.id != keep && !t.pinned)
            .map(|t| t.id)
            .collect();
        for id in ids {
            self.close_tab(id);
        }
        if let Some(pos) = self.tabs.iter().position(|t| t.id == keep) {
            self.select(pos);
        }
    }

    /// Закрывает вкладки справа от указанной (закреплённые остаются).
    fn close_tabs_right(&mut self, id: usize) {
        let Some(pos) = self.tabs.iter().position(|t| t.id == id) else { return };
        let ids: Vec<usize> = self.tabs[pos + 1..]
            .iter()
            .filter(|t| !t.pinned)
            .map(|t| t.id)
            .collect();
        for x in ids {
            self.close_tab(x);
        }
        if let Some(p) = self.tabs.iter().position(|t| t.id == id) {
            self.select(p);
        }
    }

    fn is_bookmarked(&self, url: &str) -> bool {
        self.store.bookmarks.iter().any(|b| b.url == url)
    }

    fn current_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    fn toggle_bookmark(&mut self) {
        let Some(tab) = self.current_tab() else { return };
        let url = tab.url.clone();
        let title = tab.title.clone();
        if url.is_empty() || url.starts_with("orvyn://") || url.starts_with("rustbrowser://") {
            return;
        }
        if self.is_bookmarked(&url) {
            self.store.bookmarks.retain(|b| b.url != url);
            crate::db::remove_bookmark(&url);
        } else {
            crate::db::upsert_bookmark(&url, &title);
            self.store.bookmarks.push(storage::Bookmark { url, title });
        }
        storage::save(&self.store);
        self.refresh();
    }

    fn webview_pids(&self) -> Vec<u32> {
        let env = self.chrome.environment();
        let Ok(e8) = env.cast::<ICoreWebView2Environment8>() else {
            return Vec::new();
        };
        let Ok(col) = (unsafe { e8.GetProcessInfos() }) else {
            return Vec::new();
        };
        let mut count = 0u32;
        let _ = unsafe { col.Count(&mut count) };
        let mut out = Vec::with_capacity(count as usize);
        for i in 0..count {
            if let Ok(pi) = unsafe { col.GetValueAtIndex(i) } {
                let mut pid = 0i32;
                if unsafe { pi.ProcessId(&mut pid) }.is_ok() && pid > 0 {
                    out.push(pid as u32);
                }
            }
        }
        out
    }

    fn sample_stats(&mut self) {
        let now = Instant::now();
        let s = monitor::sample(&self.webview_pids());
        let dt = now.duration_since(self.last_sample_at);
        if s.cpu_ticks > 0 {
            self.cpu_pct = monitor::cpu_percent(self.last_sample.cpu_ticks, s.cpu_ticks, dt);
        }
        self.ram_mb = s.ram_bytes as f64 / (1024.0 * 1024.0);
        self.procs = s.procs;
        self.last_sample = s;
        self.last_sample_at = now;

        // Приватная память и CPU каждого таба по его PID процесса WebView2.
        for t in self.tabs.iter_mut() {
            if t.pid > 0 && t.webview.is_some() {
                let (bytes, ticks) = monitor::process_usage(t.pid);
                t.private_mb = bytes as f64 / (1024.0 * 1024.0);
                if t.cpu_ticks > 0 && ticks > t.cpu_ticks {
                    t.cpu_pct = monitor::cpu_percent(t.cpu_ticks, ticks, dt);
                } else {
                    t.cpu_pct = 0.0;
                }
                t.cpu_ticks = ticks;
            } else {
                t.private_mb = 0.0;
                t.cpu_pct = 0.0;
                t.cpu_ticks = 0;
            }
        }
    }

    /// Действующий режим Memory Saver с учётом выключенного флажка.
    fn ms_mode(&self) -> &str {
        let s = &self.store.settings;
        if !s.memory_saver {
            "off"
        } else {
            s.memory_saver_mode.as_str()
        }
    }

    /// Питание от батареи ниже порога (или нет зарядки).
    fn energy_low(&self) -> bool {
        let s = &self.store.settings;
        if !s.energy_saver {
            return false;
        }
        match self.battery {
            Some((pct, charging)) => !charging && pct < s.energy_threshold_pct,
            None => false,
        }
    }

    fn ms_refresh_system(&mut self) {
        self.sys_mem = monitor::system_memory();
        self.battery = monitor::power_status();
    }

    /// Пороги (заморозка, выгрузка, уровень Авто) на текущий проход.
    fn ms_thresholds(&self) -> (u32, u32, u8) {
        let s = &self.store.settings;
        let (mut freeze, mut discard, level) = match self.ms_mode() {
            "moderate" => (10, 60, 0),
            "balanced" => (5, 30, 0),
            "max" => (2, 10, 0),
            "custom" => (s.freeze_minutes.max(1), s.discard_minutes.max(1), 0),
            "auto" => {
                // AUTO: чем меньше свободной физической памяти и больше вкладок,
                // тем агрессивнее. При запасе памяти вкладки не трогаем.
                let free = self.sys_mem.free_pct;
                let tabs = self.tabs.len();
                let mut level = if free < 5.0 {
                    4
                } else if free < 10.0 {
                    3
                } else if free < 15.0 || tabs >= 60 {
                    2
                } else if free < 25.0 || tabs >= 30 {
                    1
                } else {
                    0
                };
                if self.energy_low() {
                    level = (level + 1).clamp(1, 4);
                }
                let (f, d) = match level {
                    1 => (5, 30),
                    2 => (3, 20),
                    3 => (2, 10),
                    4 => (1, 5),
                    _ => (0, 0),
                };
                (f, d, level)
            }
            _ => (0, 0, 0),
        };
        // На батарее ниже порога сокращаем сроки вдвое (но не ниже минуты).
        if self.energy_low() && freeze > 0 {
            freeze = (freeze / 2).max(1);
            discard = (discard / 2).max(freeze);
        }
        (freeze, discard, level)
    }

    /// Нужно ли выгружать из-за давления на память.
    fn ms_pressure(&self) -> bool {
        let s = &self.store.settings;
        let low_free = self.sys_mem.free_pct > 0.0
            && self.sys_mem.free_pct < s.memory_pressure_pct as f64;
        let over_limit = s.ram_limit_mb > 0 && self.ram_mb > s.ram_limit_mb as f64;
        low_free || over_limit
    }

    /// В документе реально играет звук (WebView2, ICoreWebView2_8).
    fn tab_audio_playing(&self, wv: &WebView) -> bool {
        let Ok(w8) = wv.webview().cast::<ICoreWebView2_8>() else {
            return false;
        };
        let mut b = windows::core::BOOL(0);
        unsafe { w8.IsDocumentPlayingAudio(&mut b) }.is_ok() && b.as_bool()
    }

    /// Почему вкладку нельзя трогать сейчас (пусто — можно).
    fn ms_block_reason(&self, idx: usize) -> String {
        let Some(t) = self.tabs.get(idx) else { return "нет вкладки".into() };
        if idx == self.active {
            return "активная".into();
        }
        if t.incognito {
            return "инкогнито".into();
        }
        if t.kind != TabKind::Web || !t.url.starts_with("http") {
            return "не веб-страница".into();
        }
        if t.pinned && self.store.settings.keep_pinned {
            return "закреплена".into();
        }
        if music::is_music_url(&t.url) {
            return "музыка".into();
        }
        let host = security::host_of(&t.url).unwrap_or_default();
        if storage::site_list_matches(&self.store.settings.ms_exceptions, &host) {
            return "всегда активен".into();
        }
        if self.video_fullscreen_tab == Some(t.id) {
            return "видео на весь экран".into();
        }
        if self
            .downloads
            .iter()
            .any(|d| d.tab == t.id && matches!(d.state.as_str(), "progress" | "paused" | "blocked"))
        {
            return "идёт загрузка".into();
        }
        if let Some(wv) = t.webview.as_ref() {
            if self.tab_audio_playing(wv) {
                return "играет звук".into();
            }
        }
        if t.ms_media {
            return "играет видео".into();
        }
        if t.ms_pip {
            return "картинка в картинке".into();
        }
        if t.ms_streams > 0 {
            return "камера/микрофон/экран".into();
        }
        if t.ms_form {
            return "неотправленный ввод".into();
        }
        if t.ms_focus {
            // Живой TSF/IME-контекст: TrySuspend/уничтожение WebView может
            // уронить ctfmon.exe с Fail Fast.
            return "поле ввода в фокусе".into();
        }
        if t.loading || t.first_load {
            return "загружается".into();
        }
        String::new()
    }

    fn can_freeze(&self, idx: usize) -> bool {
        let Some(t) = self.tabs.get(idx) else { return false };
        if t.webview.is_none() || t.frozen || t.freeze_pending {
            return false;
        }
        if !self.ms_block_reason(idx).is_empty() {
            return false;
        }
        // Свежий опрос страницы обязателен: без него не знаем про форму/видео.
        t.ms_probe_at
            .map(|at| at.elapsed() < Duration::from_secs(120))
            .unwrap_or(false)
    }

    /// Перед выходом снимаем фокус и откладываем уничтожение всех WebView:
    /// ctfmon.exe/TSF должен успеть отпустить text store, иначе Windows
    /// показывает Fail Fast (0xC0000409).
    fn begin_shutdown(&mut self) {
        self.save_session();
        let webviews: Vec<WebView> = self
            .tabs
            .iter_mut()
            .filter_map(|t| t.webview.take())
            .collect();
        for wv in webviews {
            self.retire_webview(wv);
        }
        let _ = self.chrome.focus_parent();
        let _ = self.chrome.evaluate_script(DEFOCUS_JS);
    }

    /// Снимает фокус и откладывает уничтожение WebView: ctfmon.exe/TSF
    /// должен успеть отпустить text store, иначе возможен Fail Fast.
    fn retire_webview(&mut self, wv: WebView) {
        let _ = wv.focus_parent();
        let _ = wv.evaluate_script(DEFOCUS_JS);
        let _ = wv.set_visible(false);
        self.pending_destroy.push((Instant::now(), wv));
    }

    /// Уничтожает отложенные WebView, когда blur уже точно выполнился.
    fn drain_pending_destroy(&mut self) {
        if self.pending_destroy.is_empty() {
            return;
        }
        let now = Instant::now();
        self.pending_destroy
            .retain(|(at, _)| now.duration_since(*at) < Duration::from_millis(450));
    }

    /// Замораживает вкладку (TrySuspend + низкий уровень памяти).
    fn freeze_tab(&mut self, idx: usize) -> bool {
        let Some(t) = self.tabs.get_mut(idx) else { return false };
        let Some(wv) = t.webview.as_ref() else { return false };
        if t.frozen || t.freeze_pending {
            return false;
        }
        // Снимаем фокус/IME с WebView до TrySuspend: иначе ctfmon.exe может
        // получить мёртвый TSF-контекст и упасть с Fail Fast.
        let _ = wv.focus_parent();
        let _ = wv.evaluate_script(DEFOCUS_JS);
        let _ = wv.set_memory_usage_level(MemoryUsageLevel::Low);
        let Ok(core) = wv.webview().cast::<ICoreWebView2_3>() else {
            return false;
        };
        let id = t.id;
        t.freeze_pending = true;
        let proxy = self.proxy.clone();
        let handler = TrySuspendCompletedHandler::create(Box::new(move |res, suspended| {
            let ok = res.is_ok() && suspended;
            let _ = proxy.send_event(UserEvent::Frozen { id, ok });
            Ok(())
        }));
        match unsafe { core.TrySuspend(&handler) } {
            Ok(()) => true,
            Err(e) => {
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                    t.freeze_pending = false;
                    t.ms_block = format!("заморозка недоступна: {e}");
                }
                false
            }
        }
    }

    /// Мгновенно будит замороженную вкладку.
    fn resume_tab(&mut self, idx: usize) {
        let Some(t) = self.tabs.get_mut(idx) else { return };
        if !t.frozen && !t.freeze_pending {
            return;
        }
        if let Some(wv) = t.webview.as_ref() {
            if let Ok(core) = wv.webview().cast::<ICoreWebView2_3>() {
                let _ = unsafe { core.Resume() };
            }
            let _ = wv.set_memory_usage_level(MemoryUsageLevel::Normal);
        }
        t.frozen = false;
        t.freeze_pending = false;
    }

    /// Просит страницу прислать состояние (видео, форма, PiP, потоки, прокрутка, фавикон).
    fn probe_tab(&mut self, idx: usize) {
        let Some(t) = self.tabs.get_mut(idx) else { return };
        let Some(wv) = t.webview.as_ref() else { return };
        if t.frozen || t.freeze_pending {
            return;
        }
        t.ms_probe_at = Some(Instant::now());
        let _ = wv.evaluate_script(MS_PROBE_JS);
    }

    /// Опрашивает активную вкладку и те, что близки к порогу.
    fn ms_probe_candidates(&mut self, freeze_min: u32, discard_min: u32) {
        let now = Instant::now();
        let near = freeze_min.min(discard_min).max(1) as u64 * 60;
        let mut ids = Vec::new();
        for i in 0..self.tabs.len() {
            let t = &self.tabs[i];
            if t.webview.is_none() || t.frozen || t.freeze_pending {
                continue;
            }
            let idle = now.duration_since(t.last_active).as_secs();
            let due = t
                .ms_probe_at
                .map(|at| now.duration_since(at) >= Duration::from_secs(10))
                .unwrap_or(true);
            if !due {
                continue;
            }
            // Активную опрашиваем редко (прокрутка/фавикон), кандидатов — у порога.
            if i == self.active || idle + 5 >= near {
                ids.push(i);
            }
        }
        for i in ids {
            self.probe_tab(i);
        }
    }

    /// Выгружает вкладку: закрывает контроллер, сохраняя URL/заголовок/прокрутку/историю.
    fn discard_tab_ms(&mut self, idx: usize) -> bool {
        let active_id = self.tabs.get(self.active).map(|x| x.id).unwrap_or(0);
        let block = self.ms_block_reason(idx);
        let Some(t) = self.tabs.get_mut(idx) else { return false };
        if t.id == active_id {
            return false;
        }
        if block != "" && !t.frozen {
            return false;
        }
        let Some(wv) = t.webview.take() else { return false };
        // Уводим фокус и уничтожаем контроллер с задержкой: ctfmon.exe
        // должен успеть отпустить TSF text store. EmptyWorkingSet не трогаем:
        // он мог задеть живой TSF-контекст и вызвать fail fast.
        let _ = wv.focus_parent();
        let _ = wv.evaluate_script(DEFOCUS_JS);
        let _ = wv.set_visible(false);
        self.pending_destroy.push((Instant::now(), wv));
        let freed = t.private_mb.max(0.0);
        if t.last_scroll.0 > 0.0 || t.last_scroll.1 > 0.0 {
            t.scroll_restore = Some(t.last_scroll);
        }
        t.loading = false;
        t.frozen = false;
        t.freeze_pending = false;
        t.pid = 0;
        t.heap_mb = 0.0;
        t.private_mb = 0.0;
        t.ms_probe_at = None;
        // Правая панель тоже освобождается, иначе Memory Saver экономит
        // только половину вкладки. URL/история остаются в SplitPane.
        if let Some(sp) = t.split.as_mut() {
            if let Some(wv) = sp.webview.take() {
                let _ = wv.focus_parent();
                let _ = wv.evaluate_script(DEFOCUS_JS);
                let _ = wv.set_visible(false);
                self.pending_destroy.push((Instant::now(), wv));
            }
            sp.pid = 0;
            sp.heap_mb = 0.0;
            sp.loading = false;
        }
        self.store.settings.ms_evicted_total = self.store.settings.ms_evicted_total.saturating_add(1);
        self.store.settings.ms_freed_total_mb = self
            .store
            .settings
            .ms_freed_total_mb
            .saturating_add(freed.round().max(0.0) as u64);
        true
    }

    /// Единый проход Memory Saver. Вызывается из tick(), без потоков и таймеров.
    fn memory_saver_tick(&mut self) {
        if !self.store.settings.memory_saver || self.ms_mode() == "off" {
            return;
        }
        let now = Instant::now();
        // На батарее фоновые задачи реже: 10 с вместо 4 с.
        let every = if self.energy_low() { 10 } else { 4 };
        if now.duration_since(self.ms_last_sweep) < Duration::from_secs(every) {
            return;
        }
        self.ms_last_sweep = now;
        self.ms_refresh_system();
        self.sample_stats();

        let (freeze_min, discard_min, level) = self.ms_thresholds();
        self.ms_effective = (freeze_min, discard_min);
        self.ms_auto_level = level;
        self.ms_probe_candidates(freeze_min, discard_min);

        let mut changed = false;
        let mut evicted = false;
        let len = self.tabs.len();

        // 1. Время: сначала выгрузка, затем заморозка.
        if discard_min > 0 {
            for i in 0..len {
                if self.can_discard(i)
                    && now.duration_since(self.tabs[i].last_active)
                        >= Duration::from_secs(discard_min as u64 * 60)
                    && self.discard_tab_ms(i)
                {
                    changed = true;
                    evicted = true;
                }
            }
        }
        if freeze_min > 0 {
            for i in 0..len {
                if self.can_freeze(i)
                    && now.duration_since(self.tabs[i].last_active)
                        >= Duration::from_secs(freeze_min as u64 * 60)
                    && self.freeze_tab(i)
                {
                    changed = true;
                }
            }
        }

        // 2. Давление на память и лимит одновременно открытых вкладок.
        let max_live = self.store.settings.max_active_tabs as usize;
        let mut live = self.tabs.iter().filter(|t| t.webview.is_some()).count();
        let pressure = self.ms_pressure();
        if pressure || (max_live > 0 && live > max_live) {
            // Самые давние и самые тяжёлые — первыми.
            let mut order: Vec<usize> = (0..len).filter(|&i| self.can_discard(i)).collect();
            order.sort_by(|&a, &b| {
                let ta = &self.tabs[a];
                let tb = &self.tabs[b];
                let sa = ta.last_active.elapsed().as_secs_f64() / 60.0 + ta.private_mb * 0.5;
                let sb = tb.last_active.elapsed().as_secs_f64() / 60.0 + tb.private_mb * 0.5;
                sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
            });
            let mut budget = 6usize;
            for i in order {
                if budget == 0 {
                    break;
                }
                if max_live > 0 && live <= max_live && !pressure {
                    break;
                }
                if self.discard_tab_ms(i) {
                    live = live.saturating_sub(1);
                    budget -= 1;
                    changed = true;
                    evicted = true;
                }
            }
        }

        if changed {
            self.refresh();
            if evicted {
                self.save_session();
            }
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        // Зимний сезон может начаться/закончиться в полночь: обновляем свет
        // на открытых страницах, не дожидаясь перезапуска.
        let winter_on =
            storage::winter_active(&self.store.settings) && self.store.settings.garland_mode != "off";
        if winter_on != self.winter_light_on {
            self.garland_changed();
        }
        self.drain_pending_destroy();
        // Надёжное определение сворачивания: WM_SIZE/WM_WINDOWPOSCHANGED приходят
        // не для всех путей (Win+D, панель задач, ShowWindow), а IsIconic — всегда.
        let iconic = unsafe {
            IsIconic(windows::Win32::Foundation::HWND(self.window.hwnd() as *mut std::ffi::c_void))
                .as_bool()
        };
        if iconic != self.minimized {
            self.set_minimized(iconic);
        }
        // Страховка: newtab не прислала ready (ошибка JS, отключённые скрипты) —
        // показываем вкладку по таймауту, чтобы не залипнуть на старой.
        let fallback = self.tabs.get(self.active).and_then(|t| {
            let idle = t.last_active.elapsed() >= Duration::from_millis(800);
            let main_stuck = t.first_load && !t.loading && idle;
            // Правая панель: newtab может не прислать ready (ошибка JS,
            // отключённые скрипты) — показываем её по таймауту.
            let split_stuck = t
                .split
                .as_ref()
                .map(|sp| sp.first_load && !sp.loading && idle)
                .unwrap_or(false);
            (main_stuck || split_stuck).then_some((t.id, main_stuck, split_stuck))
        });
        if let Some((id, main_stuck, split_stuck)) = fallback {
            if let Some(t) = self.tabs.iter_mut().find(|x| x.id == id) {
                if main_stuck {
                    t.first_load = false;
                }
                if split_stuck {
                    if let Some(sp) = t.split.as_mut() {
                        sp.first_load = false;
                    }
                }
            }
            self.layout();
            self.refresh();
        }
        // Старую вкладку скрываем только когда новая уже показана (см. layout).
        // Очередь важна: при серии переключений скрыться должны все предыдущие,
        // иначе они остаются «видимыми» для WebView2 и продолжают крутить rAF.
        if !self.hide_after.is_empty() {
            let active_id = self.tabs.get(self.active).map(|t| t.id);
            let mut keep = Vec::new();
            for (id, at) in std::mem::take(&mut self.hide_after) {
                if active_id == Some(id) {
                    continue;
                }
                if now.duration_since(at) < Duration::from_millis(250) {
                    keep.push((id, at));
                    continue;
                }
                if let Some(t) = self.tabs.iter().find(|t| t.id == id) {
                    if let Some(wv) = t.webview.as_ref() {
                        let _ = wv.set_visible(false);
                        let _ = wv.set_memory_usage_level(MemoryUsageLevel::Low);
                    }
                }
            }
            self.hide_after = keep;
        }
        if matches!(self.panel.as_deref(), Some("monitor") | Some("performance") | Some("tasks"))
            && now.duration_since(self.last_sample_at) >= Duration::from_millis(900)
        {
            self.sample_stats();
            self.refresh();
        }
        if self.panel.as_deref() == Some("monitor")
            && self.store.settings.tab_metrics
            && now.duration_since(self.last_heap) >= Duration::from_millis(2500)
        {
            self.last_heap = now;
            self.collect_heap();
        }
        if self.panel.as_deref() == Some("warp") {
            if !self.warp_busy
                && now.duration_since(self.warp_last_check) >= Duration::from_secs(4)
            {
                self.warp_check();
            }
            self.refresh();
        }
        if let Some((_, _, at)) = &self.vault_revealed {
            if at.elapsed() >= Duration::from_secs(30) {
                self.vault_revealed = None;
                if self.panel.as_deref() == Some("passwords") {
                    self.refresh();
                }
            }
        }
        if let Some(prompt) = &self.vault_prompt {
            if !self.tabs.iter().any(|t| t.id == prompt.tab_id)
                || self.vault_prompt_at.elapsed() >= Duration::from_secs(180)
            {
                self.vault_prompt = None;
            }
        }
        let autolock = self.store.settings.password_autolock_min;
        let master_open = self.vault.as_ref().map(|v| v.is_master()).unwrap_or(false);
        if master_open
            && autolock > 0
            && now.duration_since(self.vault_last_use) >= Duration::from_secs(autolock as u64 * 60)
        {
            self.vault = None;
            self.vault_revealed = None;
            self.status = format!("Хранилище паролей заблокировано после {autolock} мин бездействия.");
            if self.panel.as_deref() == Some("passwords") {
                self.refresh();
            }
        }
        if now.duration_since(self.pw_lock_check) >= Duration::from_secs(2) {
            self.pw_lock_check = now;
            if self.vault.is_some() && vault::session_locked() {
                self.vault = None;
                self.vault_revealed = None;
                self.vault_manual_lock = false;
                self.status = "Хранилище паролей заблокировано вместе с Windows.".to_string();
                if matches!(self.panel.as_deref(), Some("passwords") | Some("pwmenu")) {
                    self.refresh();
                }
            }
        }
        if let Some((at, before)) = self.freed_pending {
            if now.duration_since(at) >= Duration::from_millis(2200) {
                self.sample_stats();
                let freed = (before - self.ram_mb).max(0.0);
                self.last_freed = freed;
                self.status = format!(
                    "Освобождено примерно {:.0} МБ. Сейчас браузер занимает {:.0} МБ.",
                    freed, self.ram_mb
                );
                self.freed_pending = None;
                self.refresh();
            }
        }
        self.memory_saver_tick();
        self.minimize_saver_tick();
        if now.duration_since(self.last_sys) >= Duration::from_secs(30) {
            self.last_sys = now;
            self.ms_refresh_system();
        }
        if now.duration_since(self.last_snapshot) >= Duration::from_secs(20) {
            self.last_snapshot = now;
            let sig = self.session_signature();
            if sig != self.last_session_sig {
                self.last_session_sig = sig;
                self.save_session();
            }
        }
    }

    fn apply_toggle(&mut self, name: &str, v: bool) {
        let s = &mut self.store.settings;
        match name {
            "snow" => {
                s.snow = v;
                if v {
                    s.particles = false;
                    s.particles_type = "snow".to_string();
                }
            }
            "particles" => {
                s.particles = v;
                s.snow = false;
            }
            "particlesMixed" => s.particles_mixed = v,
            "keepPinned" => s.keep_pinned = v,
            "energySaver" => s.energy_saver = v,
            "minimizeKeepMedia" => s.minimize_keep_media = v,
            "minimizePlaceholder" => s.minimize_placeholder = v,
            "particlesPauseSettings" => s.particles_pause_settings = v,
            "particlesAutoOptimize" => s.particles_auto_optimize = v,
            "particlesNewyearPages" => s.particles_newyear_pages = v,
            "particlesNewyearChrome" => s.particles_newyear_chrome = v,
            // Новые C/D-переключатели: фокус, пауза, зимний набор.
            "particlesFocusDim" => s.particles_focus_dim = v,
            "particlesPauseMinimized" => s.particles_pause_minimized = v,
            "particlesPauseBattery" => s.particles_pause_battery = v,
            "winterAuto" => s.winter_auto = v,
            "winterOn" => s.winter_on = v,
            "decorSettle" => s.decor_settle = v,
            "plowOn" => s.plow_on = v,
            "countdownOn" => s.countdown_on = v,
            "frostOn" => s.frost_on = v,
            "fireworksOn" => s.fireworks_on = v,
            "ntpSettle" => s.ntp_settle = v,
            "ntpSearchRing" => s.ntp_search_ring = v,
            "treeOn" => s.tree_on = v,
            "treeSnow" => s.tree_snow = v,
            "treeStar" => s.tree_star = v,
            "treeGifts" => s.tree_gifts = v,
            "treeGarland" => s.tree_garland = v,
            "msHoverCards" => s.ms_hover_cards = v,
            "glow" => s.glow = v,
            "anim" => s.anim = v,
            "restore" => s.restore_session = v,
            "memSaver" => {
                s.memory_saver = v;
                s.memory_saver_mode = if v { "balanced".to_string() } else { "off".to_string() };
            }
            "hw" => s.hw_accel = v,
            "bg" => s.bg_limit = v,
            "permNotif" => s.perm_notifications = v,
            "permGeo" => s.perm_geolocation = v,
            "permCam" => s.perm_camera = v,
            "permMic" => s.perm_microphone = v,
            "protection" => s.protection_on = v,
            "youtubeBlockAds" => s.youtube_block_ads = v,
            "adblockRulesAuto" => s.adblock_rules_auto_update = v,
            "redirectGuard" => s.redirect_guard = v,
            "dlGuard" => s.download_guard = v,
            "allowMultiDl" => s.allow_multi_downloads = v,
            "tabMetrics" => s.tab_metrics = v,
            "lazyTabs" => s.lazy_tabs = v,
            "autoClean" => s.auto_clean = v,
            "cleanHistory" => s.clean_history = v,
            "cleanCache" => s.clean_cache = v,
            "cleanCookies" => s.clean_cookies = v,
            "closeWarn" => s.close_warn = v,
            "bkBookmarks" => s.backup_bookmarks = v,
            "bkSettings" => s.backup_settings = v,
            "bkHistory" => s.backup_history = v,
            "bkSession" => s.backup_session = v,
            "bkSpaces" => s.backup_spaces = v,
            "bkSets" => s.backup_sets = v,
            "bkReplace" => s.backup_replace = v,
            "toolbarHidden" => s.toolbar_hidden = v,
            "panelLeft" => s.panel_left = v,
            "addressRow" => s.address_row = v,
            "warpAuto" => s.warp_auto = v,
            "aiOn" => s.ai_on = v,
            "aiSave" => s.ai_save = v,
            "mouseGestures" => s.mouse_gestures = v,
            "bookmarksBar" => s.bookmarks_bar = v,
            "passwordSaveOffer" => s.password_save_offer = v,
            "passwordAutofill" => s.password_autofill = v,
            "passwordGenerator" => s.password_generator = v,
            "passwordPrivateFill" => s.password_private_fill = v,
            "passwordBreachCheck" => s.password_breach_check = v,
            "passwordAutofillSingle" => s.password_autofill_single = v,
            "passwordSubdomains" => s.password_subdomains = v,
            "userscriptsEnabled" => s.userscripts_enabled = v,
            "userscriptsPrivate" => s.userscripts_private = v,
            "userscriptsCookies" => s.userscripts_cookies = v,
            "userscriptsCatalogSleazy" => s.userscripts_catalog_sleazy = v,
            _ => return,
        }
        if matches!(
            name,
            "userscriptsEnabled"
                | "userscriptsPrivate"
                | "userscriptsCookies"
                | "userscriptsCatalogSleazy"
        ) {
            crate::userscripts::refresh();
            self.rebuild_inject();
            self.status = if self.store.settings.userscripts_enabled {
                "Пользовательские скрипты включены. Перезагрузи страницы, чтобы применить."
                    .to_string()
            } else {
                "Пользовательские скрипты выключены.".to_string()
            };
        }
        if matches!(name, "hw" | "bg") {
            self.status = "Применится после перезапуска браузера.".to_string();
        }
        if name == "protection" || name == "mouseGestures" || name == "youtubeBlockAds" {
            self.rebuild_inject();
            self.apply_all_site_policies();
            if name == "youtubeBlockAds" {
                self.reload_youtube_tabs();
                self.status = if v {
                    "Блокировка рекламы на YouTube включена.".to_string()
                } else {
                    "Блокировка рекламы на YouTube выключена.".to_string()
                };
            }
            if name == "protection" {
                self.net_guard.store(v, Ordering::Relaxed);
                self.status = if v {
                    "Защита включена. Реклама и трекеры блокируются.".to_string()
                } else {
                    "Защита выключена. Сайты будут открываться как есть.".to_string()
                };
            }
        }
        if name == "adblockRulesAuto" {
            if v && !self.store.settings.adblock_rules_url.trim().is_empty() {
                self.adblock_check();
            } else {
                self.status = if v {
                    "Автообновление правил включено.".to_string()
                } else {
                    "Автообновление правил выключено.".to_string()
                };
            }
        }
        if name == "redirectGuard" {
            self.guard.set_strict(v);
            self.status = if v {
                "Предупреждения о подозрительных переходах включены.".to_string()
            } else {
                "Предупреждения о подозрительных переходах выключены.".to_string()
            };
        }
        if name == "dlGuard" {
            self.dl_guard.store(v, Ordering::Relaxed);
            self.status = if v {
                "Опасные загрузки будут придерживаться до подтверждения.".to_string()
            } else {
                "Проверка опасных загрузок выключена.".to_string()
            };
        }
        if name == "tabMetrics" {
            self.status = if v {
                "Оценка памяти по вкладкам включена.".to_string()
            } else {
                "Оценка памяти по вкладкам выключена.".to_string()
            };
            if v {
                self.last_heap = Instant::now() - Duration::from_secs(10);
            }
        }
        self.perms.update(&self.store.settings);
        self.perms.update_sites(&self.store.site_rules);
        if name == "aiSave" && !v {
            self.store.ai_history.clear();
        }
        storage::save(&self.store);
        if matches!(name, "toolbarHidden" | "addressRow" | "bookmarksBar") {
            self.layout();
        }
        if matches!(
            name,
            "snow" | "particles" | "particlesMixed" | "particlesAutoOptimize"
                | "particlesNewyearPages" | "particlesFocusDim" | "glow" | "anim"
                // Эти флаги зашиты в HTML новой вкладки.
                | "winterAuto" | "winterOn" | "countdownOn" | "frostOn"
                | "fireworksOn" | "ntpSettle" | "ntpSearchRing"
                | "treeOn" | "treeSnow" | "treeStar" | "treeGifts" | "treeGarland"
        ) {
            self.reload_newtabs();
        }
        self.refresh();
    }

    /// Пересобирает внедряемый скрипт для обычных и приватных вкладок.
    fn rebuild_inject(&mut self) {
        self.inject = adblock::inject_script(&self.store.settings, &self.store.site_rules);
        self.inject_private =
            adblock::inject_script_private(&self.store.settings, &self.store.site_rules);
    }

    /// Пересчитать слой света на всех открытых вкладках (обе панели split view).
    fn refresh_winter_light(&mut self) {
        self.winter_light_on =
            storage::winter_active(&self.store.settings) && self.store.settings.garland_mode != "off";
        let js = crate::winter::light_js(&self.store.settings);
        for t in &self.tabs {
            if let Some(wv) = &t.webview {
                let _ = wv.evaluate_script(&js);
            }
            if let Some(sp) = &t.split {
                if let Some(wv) = &sp.webview {
                    let _ = wv.evaluate_script(&js);
                }
            }
        }
    }

    /// Настройки гирлянды меняют и хром, и свет на страницах.
    fn garland_changed(&mut self) {
        self.rebuild_inject();
        self.refresh_winter_light();
        self.refresh();
    }

    /// Обновить свет на одной вкладке после загрузки документа: стартовый
    /// скрипт вкладки мог быть собран до последней смены настроек.
    fn refresh_winter_light_tab(&self, id: usize, pane: u8) {
        let js = crate::winter::light_js(&self.store.settings);
        if let Some(t) = self.tabs.iter().find(|t| t.id == id) {
            let wv = if pane == 1 {
                t.split.as_ref().and_then(|s| s.webview.as_ref())
            } else {
                t.webview.as_ref()
            };
            if let Some(wv) = wv {
                let _ = wv.evaluate_script(&js);
            }
        }
    }

    fn set_setting(&mut self, key: &str, v: &Value) {        match key {
            "searchEngine" => {
                let e = v.as_str().unwrap_or("google");
                self.store.settings.search_engine = match e {
                    "google" => "google",
                    "own" => "own",
                    _ => "ddg",
                }
                .to_string();
                self.store.settings.search_engine_migrated = true;
                // Плейсхолдер страницы новой вкладки зависит от поисковика.
                self.newtab_cache = None;
                self.status = "Поисковик сохранён.".to_string();
            }
            "newtabSearchStyle" => {
                let style = v.as_str().unwrap_or("chrome");
                self.store.settings.newtab_search_style = match style {
                    "orvyn" => "orvyn",
                    "firefox" => "firefox",
                    _ => "chrome",
                }
                .to_string();
                self.reload_newtabs();
            }
            "adblockRulesUrl" => {
                let u = v.as_str().unwrap_or("").trim().to_string();
                self.store.settings.adblock_rules_url =
                    if u.is_empty() || u.starts_with("https://") || u.starts_with("http://") {
                        u
                    } else {
                        String::new()
                    };
                self.status = "Источник правил сохранён.".to_string();
            }
            "homepage" => {
                self.store.settings.homepage = storage::normalize_home(v.as_str().unwrap_or(""));
                self.status = "Стартовая страница сохранена.".to_string();
            }
            "theme" => {
                self.store.settings.theme = match v.as_str() {
                    Some("light") => "light".to_string(),
                    Some("amoled") => "amoled".to_string(),
                    _ => "dark".to_string(),
                };
                // Обновляем все открытые новые вкладки, а не только активную.
                self.reload_newtabs();
            }
            "idle" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(30);
                self.store.settings.idle_minutes = (n as u32).min(240);
            }
            "ramLimit" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(2048);
                self.store.settings.ram_limit_mb = if n == 0 {
                    0
                } else {
                    (n as u32).clamp(256, 16384)
                };
            }
            "memorySaverMode" | "msMode" => {
                let mode = v.as_str().unwrap_or("balanced");
                let mode = match mode {
                    "off" | "moderate" | "balanced" | "max" | "auto" | "custom" => mode,
                    _ => "balanced",
                };
                self.store.settings.memory_saver = mode != "off";
                self.store.settings.memory_saver_mode = mode.to_string();
                let (f, d) = match mode {
                    "moderate" => (10, 60),
                    "balanced" => (5, 30),
                    "max" => (2, 10),
                    "off" => (0, 0),
                    _ => (self.store.settings.freeze_minutes, self.store.settings.discard_minutes),
                };
                if f > 0 {
                    self.store.settings.freeze_minutes = f;
                    self.store.settings.discard_minutes = d;
                }
                self.ms_last_sweep = Instant::now() - Duration::from_secs(60);
                self.status = match mode {
                    "off" => "Memory Saver выключен.".to_string(),
                    "auto" => "Memory Saver: Авто — по свободной памяти и числу вкладок.".to_string(),
                    "custom" => "Memory Saver: свои пороги.".to_string(),
                    _ => format!("Memory Saver: режим «{mode}»."),
                };
            }
            "freezeMinutes" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(5);
                self.store.settings.freeze_minutes = (n as u32).clamp(1, 1440);
                self.store.settings.discard_minutes = self
                    .store
                    .settings
                    .discard_minutes
                    .max(self.store.settings.freeze_minutes);
                self.store.settings.memory_saver_mode = "custom".to_string();
                self.store.settings.memory_saver = true;
            }
            "discardMinutes" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(30);
                self.store.settings.discard_minutes = (n as u32)
                    .max(self.store.settings.freeze_minutes.max(1))
                    .min(1440);
                self.store.settings.memory_saver_mode = "custom".to_string();
                self.store.settings.memory_saver = true;
            }
            "memoryPressure" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(12);
                self.store.settings.memory_pressure_pct = (n as u32).clamp(3, 50);
            }
            "maxActiveTabs" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
                self.store.settings.max_active_tabs = (n as u32).min(200);
            }
            "keepPinned" => self.store.settings.keep_pinned = v.as_bool().unwrap_or(true),
            "energySaver" => self.store.settings.energy_saver = v.as_bool().unwrap_or(true),
            "energyThreshold" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(20);
                self.store.settings.energy_threshold_pct = (n as u32).clamp(5, 50);
            }
            "msHoverCards" => self.store.settings.ms_hover_cards = v.as_bool().unwrap_or(true),
            "minimizeMode" => {
                let m = v.as_str().unwrap_or("instant");
                self.store.settings.minimize_mode = match m {
                    "save" => "save".to_string(),
                    "max" => "max".to_string(),
                    _ => "instant".to_string(),
                };
                self.minimize_handled = false;
                self.minimize_probed = false;
            }
            "minimizeMinutes" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(5);
                self.store.settings.minimize_minutes = (n as u32).clamp(1, 120);
            }
            "minimizeKeepMedia" => self.store.settings.minimize_keep_media = v.as_bool().unwrap_or(true),
            "minimizePlaceholder" => self.store.settings.minimize_placeholder = v.as_bool().unwrap_or(true),
            "msTipDismissed" => self.store.settings.ms_tip_dismissed = v.as_bool().unwrap_or(true),
            "msExceptionAdd" | "msFastAdd" => {
                let raw = v.as_str().unwrap_or("");
                if let Some(h) = storage::clean_site(raw) {
                    let list = if key == "msExceptionAdd" {
                        &mut self.store.settings.ms_exceptions
                    } else {
                        &mut self.store.settings.ms_fast
                    };
                    if !list.contains(&h) {
                        list.push(h.clone());
                        list.sort();
                        list.dedup();
                    }
                    self.status = if key == "msExceptionAdd" {
                        format!("{h} всегда активен.")
                    } else {
                        format!("{h} будет выгружаться быстрее.")
                    };
                }
                self.ms_last_sweep = Instant::now() - Duration::from_secs(60);
            }
            "msExceptionRemove" | "msFastRemove" => {
                let raw = v.as_str().unwrap_or("");
                let h = storage::clean_site(raw).unwrap_or_else(|| raw.to_ascii_lowercase());
                let list = if key == "msExceptionRemove" {
                    &mut self.store.settings.ms_exceptions
                } else {
                    &mut self.store.settings.ms_fast
                };
                list.retain(|x| x != &h);
                self.ms_last_sweep = Instant::now() - Duration::from_secs(60);
            }
            "msResetStats" => {
                self.store.settings.ms_evicted_total = 0;
                self.store.settings.ms_freed_total_mb = 0;
                self.last_freed = 0.0;
                self.status = "Статистика Memory Saver сброшена.".to_string();
            }
            "autoCleanDays" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(7);
                self.store.settings.auto_clean_days = (n as u32).clamp(1, 90);
            }
            "accent" | "accent2" => {
                let t = v.as_str().unwrap_or("").trim();
                if t.len() == 7 && t.starts_with('#') && t[1..].chars().all(|c| c.is_ascii_hexdigit()) {
                    if key == "accent" {
                        self.store.settings.accent = t.to_ascii_lowercase();
                    } else {
                        self.store.settings.accent2 = t.to_ascii_lowercase();
                    }
                }
                self.reload_newtabs();
            }
            "tabShape" => {
                let shape = v.as_str().unwrap_or("rounded");
                self.store.settings.tab_shape = match shape {
                    "pill" | "square" => shape,
                    _ => "rounded",
                }
                .to_string();
            }
            "uiRadius" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(10);
                self.store.settings.ui_radius = (n as u32).min(18);
            }
            "uiFont" => {
                let f = v.as_str().unwrap_or("segoe");
                self.store.settings.ui_font = match f {
                    "system" | "arial" | "georgia" | "consolas" => f,
                    _ => "segoe",
                }
                .to_string();
            }
            "aiEndpoint" => {
                self.store.settings.ai_endpoint = v.as_str().unwrap_or("").trim().to_string();
            }
            "aiKey" => {
                self.store.settings.ai_key = v.as_str().unwrap_or("").trim().to_string();
            }
            "aiModelCustom" => {
                self.store.settings.ai_model_custom =
                    v.as_str().unwrap_or("").trim().to_string();
            }
            "uiStyle" => {
                self.store.settings.ui_style = match v.as_str() {
                    Some("chrome") => "chrome".to_string(),
                    Some("firefox") => "firefox".to_string(),
                    Some("apple") => "apple".to_string(),
                    Some("helium") => "helium".to_string(),
                    _ => "orvyn".to_string(),
                };
                self.layout();
                self.reload_newtabs();
            }
            "downloadStyle" => {
                self.store.settings.download_style = match v.as_str() {
                    Some("bubble") => "bubble".to_string(),
                    _ => "panel".to_string(),
                };
                if self.store.settings.download_style == "panel" && self.download_bubble.is_some() {
                    self.download_bubble = None;
                    self.layout();
                }
                self.status = if self.store.settings.download_style == "bubble" {
                    "Стиль загрузок: Chrome — панель внизу окна.".to_string()
                } else {
                    "Стиль загрузок: Firefox — боковая панель.".to_string()
                };
            }
            "windowMode" => {
                let mode = match v.as_str() {
                    Some("maximized") => "maximized",
                    Some("fullscreen") => "fullscreen",
                    _ => "normal",
                };
                self.store.settings.window_mode = mode.to_string();
                self.apply_window_mode();
            }
            "bookmarksBar" => {
                self.store.settings.bookmarks_bar = v.as_bool().unwrap_or(false);
                self.layout();
            }
            "syncFolder" => {
                self.store.settings.sync_folder =
                    v.as_str().unwrap_or("").trim().to_string();
            }
            "uiOpacity" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(100);
                self.store.settings.ui_opacity = (n as u32).clamp(60, 100);
            }
            "uiBlur" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
                self.store.settings.ui_blur = (n as u32).min(24);
            }
            "wallpaper" => {
                let w = v.as_str().unwrap_or("none");
                self.store.settings.wallpaper = match w {
                    "aurora" | "chrome" | "firefox" | "orvyn" | "solid" | "gradient" | "grid"
                    | "dots" | "paper" | "soft" | "sunset" | "mountains" | "dunes" | "waves"
                    | "forest" | "space" | "shapes" => w,
                    _ => "none",
                }
                .to_string();
                self.reload_newtabs();
            }
            "particlesType" => {
                let t = v.as_str().unwrap_or("stars");
                self.store.settings.particles_type = match t {
                    "stars" | "snow" | "leaves" | "sakura" | "rain" | "firefly" | "sparks"
                    | "bubbles" | "confetti" | "dust" | "newyear" => t,
                    _ => "stars",
                }
                .to_string();
                self.store.settings.particles = true;
                self.store.settings.snow = false;
                if self.store.settings.particles_type == "newyear" {
                    self.store.settings.particles_newyear_pages = true;
                }
                self.reload_newtabs();
            }
            "particlesCount" => {
                let n = v
                    .as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                    .unwrap_or(60);
                self.store.settings.particles_count = (n as u32).clamp(10, 5000);
                self.reload_newtabs();
            }
            "particlesScale" => {
                let n = v
                    .as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                    .unwrap_or(100);
                self.store.settings.particles_scale = (n as u32).clamp(40, 200);
                self.reload_newtabs();
            }
            "particlesSpeed" => {
                let n = v
                    .as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                    .unwrap_or(100);
                self.store.settings.particles_speed = (n as u32).clamp(20, 200);
                self.reload_newtabs();
            }
            "particlesWind" => {
                let n = v
                    .as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                    .unwrap_or(0);
                self.store.settings.particles_wind = (n as i32).clamp(-100, 100);
                self.reload_newtabs();
            }
            "particlesOpacity" => {
                let n = v
                    .as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                    .unwrap_or(100);
                self.store.settings.particles_opacity = (n as u32).clamp(20, 100);
                self.reload_newtabs();
            }
            "particlesTurbulence" => {
                let n = v
                    .as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                    .unwrap_or(35);
                self.store.settings.particles_turbulence = (n as u32).min(100);
                self.reload_newtabs();
            }
            "particlesGravity" => {
                let n = v
                    .as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                    .unwrap_or(55);
                self.store.settings.particles_gravity = (n as u32).min(100);
                self.reload_newtabs();
            }
            "particlesLayers" => {
                let n = v
                    .as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                    .unwrap_or(4);
                self.store.settings.particles_layers = (n as u32).clamp(3, 4);
                self.reload_newtabs();
            }
            "particlesGusts" => {
                let n = v
                    .as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                    .unwrap_or(35);
                self.store.settings.particles_gusts = (n as u32).min(100);
                self.reload_newtabs();
            }
            "particlesFocusDim" => {
                self.store.settings.particles_focus_dim = v.as_bool().unwrap_or(true);
                self.reload_newtabs();
            }
            "particlesPauseMinimized" => {
                self.store.settings.particles_pause_minimized = v.as_bool().unwrap_or(true);
                self.refresh();
            }
            "particlesPauseBattery" => {
                self.store.settings.particles_pause_battery = v.as_bool().unwrap_or(true);
                self.refresh();
            }
            // ---- Зимний набор. Настройки хрома (снег на кромках, гирлянда,
            // машина) применяются на лету через refresh. Настройки, зашитые в
            // HTML новой вкладки (отсчёт, иней, салют, снег на поиске),
            // требуют перезагрузки NTP — их шлём через decor_changed_ntp.
            "winterAuto" => {
                self.store.settings.winter_auto = v.as_bool().unwrap_or(true);
                self.decor_changed_ntp();
                self.garland_changed();
            }
            "winterOn" => {
                self.store.settings.winter_on = v.as_bool().unwrap_or(false);
                self.decor_changed_ntp();
                self.garland_changed();
            }
            "winterStart" => {
                if let Some(s) = v.as_str().filter(|x| storage::parse_md(x).is_some()) {
                    self.store.settings.winter_start = s.to_string();
                    self.decor_changed_ntp();
                    self.garland_changed();
                }
            }
            "winterEnd" => {
                if let Some(s) = v.as_str().filter(|x| storage::parse_md(x).is_some()) {
                    self.store.settings.winter_end = s.to_string();
                    self.decor_changed_ntp();
                    self.garland_changed();
                }
            }
            "decorSettle" => {
                self.store.settings.decor_settle = v.as_bool().unwrap_or(true);
                self.decor_changed();
            }
            "decorThickness" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(3);
                self.store.settings.decor_thickness = (n as u32).clamp(1, 6);
                self.decor_changed();
            }
            "decorMelt" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(20);
                self.store.settings.decor_melt = (n as u32).min(100);
                self.decor_changed();
            }
            "plowOn" => {
                self.store.settings.plow_on = v.as_bool().unwrap_or(true);
                self.decor_changed();
            }
            "plowInterval" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(90);
                self.store.settings.plow_interval = (n as u32).clamp(20, 600);
                self.decor_changed();
            }
            "plowSpeed" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(100);
                self.store.settings.plow_speed = (n as u32).clamp(50, 200);
                self.decor_changed();
            }
            "plowSize" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(100);
                self.store.settings.plow_size = (n as u32).clamp(60, 140);
                self.decor_changed();
            }
            "plowColor" => {
                let c = v.as_str().unwrap_or("auto").trim().to_ascii_lowercase();
                let ok = c == "auto"
                    || (c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit()));
                self.store.settings.plow_color = if ok { c } else { "auto".to_string() };
                self.decor_changed();
            }
            "garlandMode" => {
                let m = v.as_str().unwrap_or("off");
                self.store.settings.garland_mode = match m {
                    "warm" | "cold" | "multi" => m.to_string(),
                    _ => "off".to_string(),
                };
                self.garland_changed();
            }
            "garlandShape" => {
                let m = v.as_str().unwrap_or("classic");
                self.store.settings.garland_shape = match m {
                    "classic" | "star" | "candle" | "snowflake" | "ball" => m.to_string(),
                    _ => "classic".to_string(),
                };
                self.decor_changed();
            }
            "garlandAnim" => {
                let m = v.as_str().unwrap_or("steady");
                self.store.settings.garland_anim = match m {
                    "steady" | "blink" | "chase" | "fade" | "random" => m.to_string(),
                    _ => "steady".to_string(),
                };
                self.garland_changed();
            }
            "garlandBright" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(55);
                self.store.settings.garland_bright = (n as u32).clamp(20, 100);
                self.garland_changed();
            }
            "garlandSize" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(100);
                self.store.settings.garland_size = (n as u32).clamp(60, 160);
                self.garland_changed();
            }
            "garlandStep" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(48);
                self.store.settings.garland_step = (n as u32).clamp(24, 72);
                self.garland_changed();
            }
            "treePos" => {
                let p = v.as_str().unwrap_or("right");
                self.store.settings.tree_pos = match p {
                    "left" => "left",
                    _ => "right",
                }.to_string();
                self.reload_newtabs();
            }
            "treeSize" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(100);
                self.store.settings.tree_size = (n as u32).clamp(60, 160);
                self.reload_newtabs();
            }
            "treeToys" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(12);
                self.store.settings.tree_toys = (n as u32).min(24);
                self.reload_newtabs();
            }
            "treeWind" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(35);
                self.store.settings.tree_wind = (n as u32).min(100);
                self.reload_newtabs();
            }
            "treeColors" => {
                let c = v.as_str().unwrap_or("multi");
                self.store.settings.tree_colors = match c {
                    "warm" | "cold" => c,
                    _ => "multi",
                }.to_string();
                self.reload_newtabs();
            }
            "countdownOn" => {
                self.store.settings.countdown_on = v.as_bool().unwrap_or(true);
                self.decor_changed_ntp();
            }
            "frostOn" => {
                self.store.settings.frost_on = v.as_bool().unwrap_or(false);
                self.decor_changed_ntp();
            }
            "fireworksOn" => {
                self.store.settings.fireworks_on = v.as_bool().unwrap_or(true);
                self.decor_changed_ntp();
            }
            "ntpSettle" => {
                self.store.settings.ntp_settle = v.as_bool().unwrap_or(true);
                self.decor_changed_ntp();
            }
            // Пресеты «Частицы и украшения» (E). Один вызов меняет набор
            // частиц и зимних украшений; тема и обои не трогаются.
            "decorPreset" => {
                let id = v.as_str().unwrap_or("custom");
                if storage::apply_decor_preset(&mut self.store.settings, id) {
                    self.status = "Пресет оформления применён.".to_string();
                    self.decor_changed_ntp();
                }
            }
            // Сброс только зимнего набора: тема, обои, частицы и остальные
            // настройки оформления остаются как были.
            "decorReset" => {
                let d = storage::Settings::default();
                self.store.settings.winter_auto = d.winter_auto;
                self.store.settings.winter_start = d.winter_start;
                self.store.settings.winter_end = d.winter_end;
                self.store.settings.winter_on = d.winter_on;
                self.store.settings.decor_settle = d.decor_settle;
                self.store.settings.decor_thickness = d.decor_thickness;
                self.store.settings.decor_melt = d.decor_melt;
                self.store.settings.plow_on = d.plow_on;
                self.store.settings.plow_interval = d.plow_interval;
                self.store.settings.plow_speed = d.plow_speed;
                self.store.settings.plow_size = d.plow_size;
                self.store.settings.plow_color = d.plow_color;
                self.store.settings.garland_mode = d.garland_mode;
                self.store.settings.garland_bright = d.garland_bright;
                self.store.settings.countdown_on = d.countdown_on;
                self.store.settings.frost_on = d.frost_on;
                self.store.settings.fireworks_on = d.fireworks_on;
                self.store.settings.ntp_settle = d.ntp_settle;
                self.status = "Зимние украшения сброшены к стандартным.".to_string();
                self.decor_changed_ntp();
            }
            "particlesMixed" => {
                self.store.settings.particles_mixed = v.as_bool().unwrap_or(true);
                self.reload_newtabs();
            }
            "particlesDir" => {
                self.store.settings.particles_dir = match v.as_str() {
                    Some("down") => "down",
                    Some("up") => "up",
                    _ => "auto",
                }
                .to_string();
                self.reload_newtabs();
            }
            "particlesColorMode" => {
                self.store.settings.particles_color_mode = match v.as_str() {
                    Some("single") => "single",
                    Some("rainbow") => "rainbow",
                    Some("theme") => "theme",
                    _ => "auto",
                }
                .to_string();
                self.reload_newtabs();
            }
            "particlesReset" => {
                let d = storage::Settings::default();
                self.store.settings.particles = d.particles;
                self.store.settings.snow = d.snow;
                self.store.settings.particles_type = d.particles_type;
                self.store.settings.particles_count = d.particles_count;
                self.store.settings.particles_color = d.particles_color;
                self.store.settings.particles_color_mode = d.particles_color_mode;
                self.store.settings.particles_scale = d.particles_scale;
                self.store.settings.particles_mixed = d.particles_mixed;
                self.store.settings.particles_speed = d.particles_speed;
                self.store.settings.particles_wind = d.particles_wind;
                self.store.settings.particles_dir = d.particles_dir;
                self.store.settings.particles_opacity = d.particles_opacity;
                self.store.settings.particles_turbulence = d.particles_turbulence;
                self.store.settings.particles_gravity = d.particles_gravity;
                self.store.settings.particles_layers = d.particles_layers;
                self.store.settings.particles_gusts = d.particles_gusts;
                self.store.settings.particles_focus_dim = d.particles_focus_dim;
                self.store.settings.particles_pause_minimized = d.particles_pause_minimized;
                self.store.settings.particles_pause_battery = d.particles_pause_battery;
                self.store.settings.particles_auto_optimize = d.particles_auto_optimize;
                self.store.settings.particles_newyear_color = d.particles_newyear_color.clone();
                self.store.settings.particles_newyear_pages = d.particles_newyear_pages;
                self.store.settings.particles_newyear_chrome = d.particles_newyear_chrome;
                self.status = "Частицы сброшены к стандартным.".to_string();
                self.reload_newtabs();
            }
            "particlesColor" => {
                let c = v.as_str().unwrap_or("auto").trim().to_ascii_lowercase();
                self.store.settings.particles_color = if c == "auto"
                    || (c.len() == 7
                        && c.starts_with('#')
                        && c[1..].chars().all(|ch| ch.is_ascii_hexdigit()))
                {
                    c
                } else {
                    "auto".to_string()
                };
                self.reload_newtabs();
            }
            "particlesNewyearColor" => {
                let c = v.as_str().unwrap_or("#ff5f6d").trim().to_ascii_lowercase();
                self.store.settings.particles_newyear_color = if c.len() == 7
                    && c.starts_with('#')
                    && c[1..].chars().all(|ch| ch.is_ascii_hexdigit())
                {
                    c
                } else {
                    "#ff5f6d".to_string()
                };
                self.reload_newtabs();
            }
            "particlesAutoOptimize" => {
                self.store.settings.particles_auto_optimize = v.as_bool().unwrap_or(false);
                self.reload_newtabs();
            }
            "particlesNewyearPages" => {
                self.store.settings.particles_newyear_pages = v.as_bool().unwrap_or(false);
                self.reload_newtabs();
            }
            "particlesNewyearChrome" => {
                self.store.settings.particles_newyear_chrome = v.as_bool().unwrap_or(false);
            }
            "passwordAutolockMin" => {
                let n = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(10);
                self.store.settings.password_autolock_min = (n as u32).min(120);
            }
            "userscriptsUpdateMode" => {
                let mode = v.as_str().unwrap_or("ask");
                self.store.settings.userscripts_update_mode = match mode {
                    "auto" => "auto",
                    "off" => "off",
                    _ => "ask",
                }
                .to_string();
            }
            "userscriptsMaxStorageMb" => {
                let n = v
                    .as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                    .unwrap_or(10);
                self.store.settings.userscripts_max_storage_mb = (n as u32).clamp(1, 50);
            }
            "userscriptsEnabled" => self.store.settings.userscripts_enabled = v.as_bool().unwrap_or(true),
            "userscriptsPrivate" => self.store.settings.userscripts_private = v.as_bool().unwrap_or(false),
            "userscriptsCookies" => self.store.settings.userscripts_cookies = v.as_bool().unwrap_or(false),
            "userscriptsCatalogSleazy" => {
                self.store.settings.userscripts_catalog_sleazy = v.as_bool().unwrap_or(false)
            }
            _ => return,
        }
        if key.starts_with("userscripts") {
            crate::userscripts::refresh();
            self.rebuild_inject();
        }
        storage::save(&self.store);
        self.refresh();
    }

    fn clear_data(&mut self, what: &str) {
        match what {
            "history" => {
                self.store.history.clear();
                crate::db::clear_history();
                storage::save(&self.store);
                self.status = "История очищена.".to_string();
            }
            "cache" => {
                self.status = if self.clear_cache() {
                    "Кэш очищен.".to_string()
                } else {
                    "Не удалось очистить кэш.".to_string()
                };
            }
            "cookies" => {
                self.status = if self.clear_cookies() {
                    "Cookies удалены.".to_string()
                } else {
                    "Не удалось удалить cookies.".to_string()
                };
            }
            "all" => {
                self.store.history.clear();
                crate::db::clear_history();
                storage::save(&self.store);
                let a = self.clear_cache();
                let b = self.clear_cookies();
                self.status = if a && b {
                    "История, кэш и cookies очищены.".to_string()
                } else {
                    "История очищена, но не всё удалось удалить.".to_string()
                };
            }
            _ => {}
        }
        self.refresh();
    }

    fn clear_cookies(&self) -> bool {
        let core = self.chrome.webview();
        let Ok(w2) = core.cast::<ICoreWebView2_2>() else { return false };
        let Ok(cm) = (unsafe { w2.CookieManager() }) else { return false };
        unsafe { cm.DeleteAllCookies() }.is_ok()
    }

    fn clear_cache(&self) -> bool {
        let core = self.chrome.webview();
        let Ok(w13) = core.cast::<ICoreWebView2_13>() else { return false };
        let Ok(profile) = (unsafe { w13.Profile() }) else { return false };
        let Ok(p2) = profile.cast::<ICoreWebView2Profile2>() else { return false };
        let handler = ClearBrowsingDataCompletedHandler::create(Box::new(|_hr| Ok(())));
        let kinds = COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE
            | COREWEBVIEW2_BROWSING_DATA_KINDS_CACHE_STORAGE;
        unsafe { p2.ClearBrowsingData(kinds, &handler) }.is_ok()
    }

    /// Перечитывает профили и их запущенные окна. Вызывается при открытии
    /// панели и после add/edit/delete, а не на каждый рендер.
    pub(super) fn refresh_profiles_cache(&mut self) {
        if self.guest {
            self.profiles_cache = vec![storage::ProfileInfo {
                id: storage::GUEST_PROFILE_ID.to_string(),
                name: storage::profile_display_name(storage::GUEST_PROFILE_ID),
                color: storage::profile_color(storage::GUEST_PROFILE_ID),
                is_default: false,
            }];
            self.profiles_running.clear();
            return;
        }
        self.profiles_cache = storage::list_profiles();
        self.refresh_profiles_running();
    }

    /// Проверяет, открыт ли каждый профиль в другом окне. Отдельно от
    /// refresh_profiles_cache: после смены имени/цвета список окон не меняется.
    pub(super) fn refresh_profiles_running(&mut self) {
        if self.guest {
            self.profiles_running.clear();
            return;
        }
        let running: Vec<String> = self
            .profiles_cache
            .iter()
            .filter(|p| p.id != self.profile_id && crate::instance::is_profile_running(&p.id))
            .map(|p| p.id.clone())
            .collect();
        self.profiles_running = running.into_iter().collect();
    }

    /// Запускает подсчёт размера профиля и места сайтов.
    fn scan_profile_size(&mut self) {
        if self.clean_scanning {
            return;
        }
        self.clean_scanning = true;
        let p = self.proxy.clone();
        std::thread::spawn(move || {
            let n = cleaner::profiles_size();
            let _ = p.send_event(UserEvent::CleanSize(n));
        });
        self.refresh();
    }

    /// Считает место, занятое данными сайтов, через DevTools протокол.
    fn scan_usage(&mut self) {
        if self.usage_scanning {
            return;
        }
        let mut seen = HashSet::new();
        let mut list: Vec<(String, String)> = Vec::new();
        {
            let mut add = |url: &str| {
                if list.len() >= 20 {
                    return;
                }
                let (Some(origin), Some(host)) =
                    (security::origin_of(url), security::host_of(url))
                else {
                    return;
                };
                if seen.insert(origin.clone()) {
                    list.push((host, origin));
                }
            };
            if let Some(t) = self.current_tab() {
                add(&t.url);
            }
            for h in self.store.history.iter().rev() {
                add(&h.url);
            }
        }
        if list.is_empty() {
            self.status = "Нет сайтов, по которым можно посчитать место.".to_string();
            self.refresh();
            return;
        }
        self.usage.clear();
        self.usage_scanning = true;
        self.usage_pending = 0;
        let mut started = 0usize;
        for (host, origin) in list {
            if self.call_usage(&host, &origin) {
                started += 1;
            }
        }
        self.usage_pending = started;
        if started == 0 {
            self.usage_scanning = false;
            self.status = "Не удалось запустить подсчёт места сайтов.".to_string();
        } else {
            self.status = "Считаю место сайтов…".to_string();
        }
        self.refresh();
    }

    fn call_usage(&self, host: &str, origin: &str) -> bool {
        let core = self.chrome.webview();
        let method: Vec<u16> = "Storage.getUsageAndQuota\0".encode_utf16().collect();
        let params = json!({ "origin": origin }).to_string();
        let wide: Vec<u16> = params.encode_utf16().chain(std::iter::once(0)).collect();
        let p = self.proxy.clone();
        let host = host.to_string();
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
            move |_hr, json| {
                let n = serde_json::from_str::<Value>(&json)
                    .ok()
                    .and_then(|v| v.get("usage").and_then(|u| u.as_u64()))
                    .unwrap_or(0);
                let _ = p.send_event(UserEvent::Usage(host.clone(), n));
                Ok(())
            },
        ));
        unsafe {
            core.CallDevToolsProtocolMethod(PCWSTR(method.as_ptr()), PCWSTR(wide.as_ptr()), &handler)
        }
        .is_ok()
    }

    /// Чистит выбранные пользователем данные: история, кэш, cookies.
    fn clean_selected(&mut self) {
        let (h, c, k) = (
            self.store.settings.clean_history,
            self.store.settings.clean_cache,
            self.store.settings.clean_cookies,
        );
        if !(h || c || k) {
            self.status = "Выбери, что чистить: историю, кэш или cookies.".to_string();
            self.refresh();
            return;
        }
        if h {
            self.store.history.clear();
            crate::db::clear_history();
        }
        let cache_ok = if c { self.clear_cache() } else { true };
        let cookies_ok = if k { self.clear_cookies() } else { true };
        self.store.last_clean = storage::now();
        storage::save(&self.store);
        let mut parts = Vec::new();
        if h {
            parts.push("история");
        }
        if c {
            parts.push("кэш");
        }
        if k {
            parts.push("cookies");
        }
        self.status = if cache_ok && cookies_ok {
            format!("Очищено: {}.", parts.join(", "))
        } else {
            format!("Частично очищено: {}. Повтори ещё раз.", parts.join(", "))
        };
        self.refresh();
    }

    /// Автоочистка при запуске, если расписание сработало.
    fn auto_clean_if_due(&mut self) {
        let s = &self.store.settings;
        if !s.auto_clean
            || !cleaner::clean_due(self.store.last_clean, s.auto_clean_days, storage::now())
        {
            return;
        }
        let (h, c, k) = (s.clean_history, s.clean_cache, s.clean_cookies);
        if !(h || c || k) {
            return;
        }
        if h {
            self.store.history.clear();
            crate::db::clear_history();
        }
        if c {
            self.clear_cache();
        }
        if k {
            self.clear_cookies();
        }
        self.store.last_clean = storage::now();
        storage::save(&self.store);
        self.status = "Автоочистка выполнена при запуске.".to_string();
    }

    fn reset_settings(&mut self) {
        self.store.settings = storage::Settings::default();
        self.store.site_rules.clear();
        self.rebuild_inject();
        self.guard.set_strict(self.store.settings.redirect_guard);
        self.dl_guard
            .store(self.store.settings.download_guard, Ordering::Relaxed);
        self.perms.update(&self.store.settings);
        self.perms.update_sites(&self.store.site_rules);
        self.apply_all_site_policies();
        storage::save(&self.store);
        self.status = "Настройки сброшены.".to_string();
        self.reload_newtabs();
        self.refresh();
    }

    /// Сбрасывает один раздел настроек и заново применяет то, что от него зависит.
    fn reset_settings_section(&mut self, section: &str) {
        if !storage::reset_section(&mut self.store.settings, section) {
            self.status = "Неизвестный раздел настроек.".to_string();
            self.refresh();
            return;
        }
        self.rebuild_inject();
        self.guard.set_strict(self.store.settings.redirect_guard);
        self.dl_guard
            .store(self.store.settings.download_guard, Ordering::Relaxed);
        self.perms.update(&self.store.settings);
        self.perms.update_sites(&self.store.site_rules);
        self.apply_all_site_policies();
        storage::save(&self.store);
        if section == "look" || section == "search" {
            self.reload_newtabs();
        }
        let name = storage::SETTINGS_SECTIONS
            .iter()
            .find(|(id, _)| *id == section)
            .map(|(_, name)| *name)
            .unwrap_or(section);
        self.status = format!("Раздел «{name}» сброшен. Остальные настройки не тронуты.");
        self.refresh();
    }

    fn save_proxy_form(&mut self, v: &Value) {
        let s = &mut self.store.settings;
        if let Some(k) = v["kind"].as_str() {
            s.proxy_kind = if k.eq_ignore_ascii_case("http") {
                "http".to_string()
            } else {
                "socks5".to_string()
            };
        }
        if let Some(h) = v["host"].as_str() {
            let raw = h.trim();
            let raw = raw.split("://").last().unwrap_or(raw);
            let mut host = raw.to_string();
            let mut found_port: Option<String> = None;
            if let Some((hh, pp)) = raw.rsplit_once(':') {
                if !hh.contains(':') && !pp.is_empty() && pp.chars().all(|c| c.is_ascii_digit()) {
                    host = hh.to_string();
                    found_port = Some(pp.chars().take(5).collect());
                }
            }
            s.proxy_host = host
                .chars()
                .filter(|c| !c.is_whitespace())
                .take(200)
                .collect();
            if s.proxy_port.trim().is_empty() {
                if let Some(p) = found_port {
                    s.proxy_port = p;
                }
            }
        }
        if let Some(p) = v["port"].as_str() {
            let p: String = p.chars().filter(|c| c.is_ascii_digit()).take(5).collect();
            if !p.is_empty() {
                s.proxy_port = p;
            }
        }
        if let Some(on) = v["on"].as_bool() {
            s.proxy_on = on;
        }
        self.music_context = None;
        storage::save(&self.store);
    }

}

fn app_icon() -> Option<Icon> {
    let bytes = include_bytes!("../assets/orvyn-256.png");
    let decoder = png::Decoder::new(std::io::Cursor::new(&bytes[..]));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba {
        return None;
    }
    let rgba = buf[..info.buffer_size()].to_vec();
    Icon::from_rgba(rgba, info.width, info.height).ok()
}

/// Тайминги фаз старта (Stage 2.B). Включаются только переменной окружения
/// ORVYN_STARTUP_TRACE=1: в обычном запуске mark() ничего не пишет, поэтому
/// инструментирование не меняет поведение и не засоряет журнал.
struct StartTrace {
    t0: Instant,
    on: bool,
}

impl StartTrace {
    fn new() -> Self {
        Self {
            t0: Instant::now(),
            on: std::env::var_os("ORVYN_STARTUP_TRACE").is_some(),
        }
    }

    fn mark(&self, phase: &str) {
        if self.on {
            crate::logging::info(&format!(
                "startup: {} ms  {}",
                self.t0.elapsed().as_millis(),
                phase
            ));
        }
    }
}

pub fn run(profile_id: &str) {
    let started = Instant::now();
    let trace = StartTrace::new();
    trace.mark("run: enter");
    storage::set_current_profile(profile_id);
    crate::userscripts::warm_db();
    let crashed = storage::begin_run();
    if let Some(m) = &crashed {
        crate::logging::warn(&format!(
            "найден маркер незавершённого запуска профиля {profile_id}: pid {}, версия {}",
            m.pid, m.version
        ));
    }
    let store = storage::load_profile(profile_id);
    trace.mark("run: store loaded");
    // Снимок для кнопки «Восстановить»: после сбоя не открываем вкладки
    // автоматически, а ждём решения. Копия нужна потому, что периодическое
    // сохранение сессии может перезаписать store.session до клика.
    let crash_session = if crashed.is_some() && store.settings.restore_session {
        store.session.clone()
    } else {
        Vec::new()
    };
    let crash_active = store.session_active;
    let mut args = browser_args(&store.settings);
    // Отладочный доступ к DevTools протоколу (только если явно попросили).
    if let Ok(port) = std::env::var("ORVYN_CDP_PORT").or_else(|_| std::env::var("ORBIT_CDP_PORT")) {
        if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) {
            args.push_str(&format!(" --remote-debugging-port={port}"));
        }
    }
    std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", &args);

    // Второй экземпляр присылает ссылку как WM_COPYDATA. Оконная подпрограмма
    // перекладывает её в канал, чтобы вкладку создал уже этот процесс через
    // обычное событие цикла событий.
    let (url_tx, url_rx) = mpsc::channel::<String>();
    let _ = URL_RELAY_TX.set(std::sync::Mutex::new(url_tx));
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let proxy_url = proxy.clone();
    std::thread::spawn(move || {
        for url in url_rx {
            let _ = proxy_url.send_event(UserEvent::ExternalUrl(url));
        }
    });

    // Высокоприоритетный IPC-поток для событий активной вкладки — исключает микрофризы при 4K/60fps.
    let (ipc_tx, ipc_rx) = mpsc::channel();
    let proxy_ipc = proxy.clone();
    std::thread::spawn(move || {
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
        for event in ipc_rx {
            let _ = proxy_ipc.send_event(event);
        }
    });

    let window = WindowBuilder::new()
        .with_title(format!("{} [{}]", instance::WINDOW_TITLE, profile_id))
        .with_decorations(false)
        .with_window_icon(app_icon())
        .with_inner_size(LogicalSize::new(1360.0, 860.0))
        .with_min_inner_size(LogicalSize::new(720.0, 480.0))
        // Непрозрачная подложка окна: WM_ERASEBKGND красится цветом темы,
        // а не системным белым/Mica — иначе при скрытом WebView видна вспышка.
        .with_background_color(newtab_base_for(&store.settings).0)
        .build(&event_loop)
        .expect("не удалось создать окно");
    trace.mark("run: window built");
    // Подпрограмма окна принимает ссылки от второго экземпляра. Ставим её
    // сразу после создания окна, до показа, чтобы не потерять ранний запуск.
    unsafe {
        let _ = SetWindowSubclass(
            HWND(window.hwnd() as *mut std::ffi::c_void),
            Some(url_relay_proc),
            1,
            0,
        );
    }

    // DWM Glass/Mica/Acrylic — полупрозрачный фон окна через Win32 DWM API.
    // DWMWA_MICA_ENABLED = 1019.
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: *mut std::ffi::c_void, attribute: u32, pv_attribute: *const std::ffi::c_void, cb_attribute: u32) -> u32;
    }
    let _ = unsafe {
        DwmSetWindowAttribute(
            window.hwnd() as *mut std::ffi::c_void,
            1019u32, // DWMWA_MICA_ENABLED
            &1u32 as *const u32 as *const std::ffi::c_void,
            4u32,
        )
    };

    let mut app = App::new(window, proxy, ipc_tx, args, store, profile_id, trace)
        .expect("не удалось инициализировать браузер");
    app.start_trace.mark("run: app initialized");
    app.apply_window_mode();

    // Аргументы запуска: --profile <id> — не URL. Раньше значение флага
    // («default»/«test») попадало в список вкладок и открывалось как адрес.
    let raw_args: Vec<String> = std::env::args().collect();
    let mut urls: Vec<String> = Vec::new();
    let mut ai = 1;
    while ai < raw_args.len() {
        let a = &raw_args[ai];
        if a == "--profile" && ai + 1 < raw_args.len() {
            ai += 2;
            continue;
        }
        if let Some(u) = security::web_url_arg(a) {
            urls.push(u);
        }
        ai += 1;
    }
    if !urls.is_empty() {
        if app.private_tor {
            // Приватное окно сначала показывает новую вкладку, а ссылку
            // открывает только после успешного bootstrap Tor.
            app.vpn_pending_url = urls.last().cloned();
            app.new_tab(None, true);
        } else {
            for u in urls {
                app.new_tab(Some(u), false);
            }
            let last = app.tabs.len().saturating_sub(1);
            app.select(last);
        }
        if !crash_session.is_empty() {
            app.recovery_session = crash_session;
            app.recovery_active = crash_active;
            let recovered = app.recovery_session.len();
            app.report_crash(recovered);
        }
    } else if !crash_session.is_empty() {
        // Аварийное завершение: не восстанавливаем молча. Открываем пустую
        // вкладку и спрашиваем; кнопка «Восстановить» загрузит снимок.
        app.recovery_session = crash_session;
        app.recovery_active = crash_active;
        app.new_tab(None, true);
        let recovered = app.recovery_session.len();
        app.report_crash(recovered);
    } else if !app.restore_session() {
        app.new_tab(None, true);
    }
    app.start_trace.mark("run: first tab selected");

    app.auto_clean_if_due();
    app.vpn_resume();
    app.auto_warp_if_due();
    app.startup_ms = started.elapsed().as_millis() as u64;
    app.start_trace
        .mark(&format!("run: startup_ms={} (before event loop)", app.startup_ms));

    fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    // Watchdog только пишет в журнал: сам цикл не перезапускаем и окна не
    // трогаем. Проверка раз в 5 с, поэтому в покое почти не расходует ЦП.
    let heartbeat = Arc::new(AtomicU64::new(now_ms()));
    let watchdog_stop = Arc::new(AtomicBool::new(false));
    {
        let hb = heartbeat.clone();
        let stop = watchdog_stop.clone();
        let _ = std::thread::Builder::new()
            .name("orvyn-watchdog".to_string())
            .spawn(move || {
                let mut last_alert = 0u64;
                while !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_secs(5));
                    let now = now_ms();
                    let last = hb.load(Ordering::Relaxed);
                    let silent = now.saturating_sub(last);
                    if silent > 15_000 && now.saturating_sub(last_alert) > 30_000 {
                        last_alert = now;
                        crate::logging::warn(&format!(
                            "watchdog: цикл событий не отвечал {} с",
                            silent / 1000
                        ));
                    }
                }
            });
    }

    // Паника внутри цикла событий раньше уходила через tao/wry в Windows
    // и завершала процесс fail fast (0xc0000409). Теперь ловим её, пишем в лог
    // и продолжаем работу; после третьей подряд — сохраняем сессию и выходим штатно.
    let mut panic_count = 0u32;
    let mut exit_at: Option<Instant> = None;
    event_loop.run(move |event, _target, control_flow| {
        heartbeat.store(now_ms(), Ordering::Relaxed);
        *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(1000));
        if let Some(at) = exit_at {
            if Instant::now() >= at {
                storage::end_run();
                crate::logging::info("штатный выход по закрытию окна");
                *control_flow = ControlFlow::Exit;
                return;
            }
            *control_flow = ControlFlow::WaitUntil(at);
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            match event {
                Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                    if app.should_warn_close() {
                        app.show_close_warning();
                    } else if exit_at.is_none() {
                        app.begin_shutdown();
                        exit_at = Some(Instant::now() + Duration::from_millis(700));
                    }
                }
                Event::WindowEvent { event: WindowEvent::Resized(_), .. } => {
                    let sz = app.window.inner_size();
                    let iconic = unsafe {
                        IsIconic(windows::Win32::Foundation::HWND(app.window.hwnd() as *mut std::ffi::c_void)).as_bool()
                    };
                    let min = iconic || sz.width == 0 || sz.height == 0;
                    if min {
                        app.set_minimized(true);
                    } else {
                        app.set_minimized(false);
                        if app.ctx_menu_tab.is_some() {
                            app.close_ctx_menu();
                        }
                        app.layout();
                        app.sync_maximized();
                    }
                }
                Event::WindowEvent { event: WindowEvent::Focused(false), .. } => {
                    // Панель не должна «залипать», если окно потеряло фокус.
                    // Плашку восстановления после сбоя не трогаем: пользователь
                    // мог просто переключиться в другое окно, а вопрос всё ещё
                    // ждёт ответа. Иначе кнопка «Восстановить» исчезает навсегда.
                    if app.panel.is_some() && app.panel.as_deref() != Some("recovered") {
                        app.panel = None;
                        app.layout();
                        app.refresh();
                    }
                    // F11-строка не должна залипать поверх страницы, если окно
                    // потеряло фокус (пользователь ушёл в другое приложение).
                    if app.fullbar {
                        app.fullbar = false;
                        app.last_overlay = u8::MAX;
                        app.layout();
                    }
                }
                Event::WindowEvent { event: WindowEvent::ScaleFactorChanged { .. }, .. } => app.layout(),
                Event::NewEvents(StartCause::ResumeTimeReached { .. }) => app.tick(),
                Event::UserEvent(UserEvent::Quit) => {
                    // Кнопка выхода в UI приходит сюда, а не через CloseRequested.
                    // Без снятия фокуса и задержки ctfmon.exe получает мёртвый
                    // TSF-контекст и падает с Fail Fast (0xC0000409).
                    if exit_at.is_none() {
                        app.begin_shutdown();
                        exit_at = Some(Instant::now() + Duration::from_millis(700));
                        crate::logging::info("штатный выход по команде");
                    }
                }
                Event::UserEvent(ev) => {
                    // После Loaded/SearchDone мог измениться loading — сразу применяем
                    // готовность к показу вкладки, не дожидаясь tick() (до 1 с).
                    let relayout = matches!(&ev, UserEvent::Loaded { .. } | UserEvent::SearchDone { .. });
                    app.on_user_event(ev);
                    if relayout {
                        app.layout();
                    }
                }
                Event::LoopDestroyed => {
                    watchdog_stop.store(true, Ordering::Relaxed);
                    storage::end_run();
                }
                _ => {}
            }
        }));
        if result.is_err() {
            panic_count += 1;
            crate::logging::error(&format!(
                "событие обработано с паникой ({panic_count}/3), fail fast предотвращён"
            ));
            if panic_count >= 3 {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    app.begin_shutdown();
                }));
                crate::logging::error("три паники подряд: штатный выход");
                if exit_at.is_none() {
                    exit_at = Some(Instant::now() + Duration::from_millis(700));
                }
            }
        } else {
            panic_count = 0;
        }
        // Пока в очереди есть вкладки на скрытие, просыпаемся чаще: иначе
        // старая вкладка до секунды остаётся видимой и продолжает анимации.
        if !matches!(*control_flow, ControlFlow::Exit) {
            let wait_ms = if app.hide_after.is_empty() { 1000 } else { 100 };
            *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(wait_ms));
        }
    });
}

#[cfg(test)]
mod browser_args_tests {
    use super::*;

    #[test]
    fn feature_switches_are_merged_and_hard_limits_are_gone() {
        let mut s = storage::Settings::default();
        s.bg_limit = true;
        s.hw_accel = true;
        let a = browser_args(&s);
        assert_eq!(a.matches("--disable-features=").count(), 1, "{a}");
        assert_eq!(a.matches("--enable-features=").count(), 1, "{a}");
        assert!(a.contains("DnsOverHttps"), "{a}");
        assert!(a.contains("msEdgeSidebarV2"), "{a}");
        assert!(!a.contains("renderer-process-limit"), "{a}");
        assert!(!a.contains("process-per-site"), "{a}");
        assert!(!a.contains("NetworkServiceInProcess"), "{a}");
        assert!(!a.contains("enable-low-end-device-mode"), "{a}");
    }

    #[test]
    fn split_widths_keep_both_panes_at_least_minimum() {
        let (a, b) = App::split_widths(999.0, 0.5);
        assert_eq!((a, b), (500.0, 499.0));

        // Ручку нельзя утащить в край: обе панели сохраняют SPLIT_MIN.
        let (a, b) = App::split_widths(999.0, 0.0);
        assert_eq!((a, b), (SPLIT_MIN, 999.0 - SPLIT_MIN));
        let (a, b) = App::split_widths(999.0, 1.0);
        assert_eq!((a, b), (999.0 - SPLIT_MIN, SPLIT_MIN));

        // В узком окне минимум уменьшается до половины, паники нет.
        let (a, b) = App::split_widths(300.0, 0.0);
        assert_eq!((a, b), (150.0, 150.0));
        let (a, b) = App::split_widths(2.0, 0.5);
        assert_eq!((a, b), (1.0, 1.0));
    }
}
