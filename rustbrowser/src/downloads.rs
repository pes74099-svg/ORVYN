//! Менеджер загрузок поверх WebView2: прогресс, скорость, пауза/продолжение.
//!
//! Корневые причины багов «загрузка не стартует / зависает / пропадает из списка»,
//! найденные по коду и исправленные здесь:
//!   1. Гонка подписки: `BytesReceivedChanged`/`StateChanged` подписывались ПОСЛЕ
//!      отправки `Started`. Маленький/быстрый файл успевал завершиться до подписки —
//!      терминальное `StateChanged` терялось, загрузка вестно висела на 0%/100%.
//!      Теперь подписка идёт ДО `Started`, а после подписки читается текущее
//!      состояние операции и, если оно уже терминальное, событие отправляется сразу.
//!   2. Состояния читаются константами WebView2 (IN_PROGRESS=0, INTERRUPTED=1,
//!      COMPLETED=2) вместо магических чисел.
//!   3. Список загрузок сохраняется на диск атомарно (downloads.json) и
//!      восстанавливается при старте — «пропадают из списка» после перезапуска.
//!   4. `prepare_download_path` гарантирует папку, санитизацию имени, конфликты
//!      «имя (1).ext» и длинные пути для отображаемого/ожидаемого пути.
//!
//! COM-интерфейсы WebView2 не реализуют `Send`, поэтому карта операций живёт в
//! `thread_local`. Все обращения (attach, control, forget) происходят на STA-потоке
//! UI, где создаётся WebView, — гонки между вкладкой и обработчиком нет.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::security;

use wry::WebViewExtWindows;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2DownloadOperation, ICoreWebView2_4,
    COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED,
    COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED,
    COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED,
    COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS,
    COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED,
};
use webview2_com::{
    BytesReceivedChangedEventHandler, DownloadStartingEventHandler, StateChangedEventHandler,
};
use windows::core::{Interface, PWSTR};

static NEXT: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static OPS: RefCell<HashMap<u64, ICoreWebView2DownloadOperation>> = RefCell::new(HashMap::new());
    /// URL, которые пользователь разрешил скачать один раз после предупреждения.
    static ALLOW_ONCE: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// Сериализуемая запись загрузки для сохранения на диск и восстановления.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct DlEntry {
    pub id: u64,
    pub url: String,
    pub name: String,
    pub path: String,
    pub bytes: u64,
    pub total: i64,
    pub speed: u64,
    pub state: String,
    pub reason: String,
    /// Вкладка-источник (0 — неизвестно).
    #[serde(default)]
    pub tab: usize,
    /// Когда загрузка началась (unix-время, секунды). 0 — старая запись.
    #[serde(default)]
    pub created: u64,
    /// Когда загрузка завершилась/остановилась (unix-время, секунды).
    /// 0 — ещё идёт или старая запись.
    #[serde(default)]
    pub finished: u64,
}

pub type Sink = Arc<dyn Fn(Msg) + Send + Sync + 'static>;

#[derive(Debug, Clone)]
pub enum Msg {
    Started { id: u64, url: String, path: String, tab: usize },
    /// Загрузка придержана до подтверждения пользователя.
    Danger { id: u64, url: String, path: String, reason: String, tab: usize },
    Progress { id: u64, bytes: u64, total: i64, speed: u64, state: String },
}

fn text(p: PWSTR) -> String {
    if p.is_null() {
        String::new()
    } else {
        unsafe { p.to_string().unwrap_or_default() }
    }
}

/// Путь к файлу состояния загрузок (атомарная запись).
pub fn dl_state_path() -> PathBuf {
    crate::storage::data_dir().join("downloads.json")
}

/// Атомарная запись состояния загрузок: пишем во временный файл, затем переименовываем.
pub fn save_downloads(entries: &[DlEntry]) {
    let path = dl_state_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let json = match serde_json::to_string_pretty(entries) {
        Ok(j) => j,
        Err(e) => {
            crate::logging::warn(&format!("downloads save json failed: {e}"));
            return;
        }
    };
    let tmp = path.with_extension("json.tmp");
    match std::fs::write(&tmp, json) {
        Ok(_) => {
            if let Err(e) = std::fs::rename(&tmp, &path) {
                crate::logging::warn(&format!("downloads save rename failed: {e}"));
                let _ = std::fs::remove_file(&tmp);
            }
        }
        Err(e) => crate::logging::warn(&format!("downloads save write failed: {e}")),
    }
}

/// Приводит имя/путь загрузки ORVYN к текущей версии.
/// Старые записи в списке загрузок не должны показывать исчезнувшие версии.
fn scrub_old_version(s: &str, current: &str) -> String {
    let mut out = s.to_string();
    for prefix in ["ORVYN-Setup-", "OrvynSetup-", "ORVYN-"] {
        let mut from = 0usize;
        while let Some(rel) = out[from..].find(prefix) {
            let start = from + rel + prefix.len();
            let end = [".exe", ".zip", ".msi", ".json"]
                .iter()
                .filter_map(|suf| out[start..].find(suf).map(|x| start + x))
                .min()
                .unwrap_or(out.len());
            let found = out[start..end].to_string();
            if found != current && found.chars().any(|c| c.is_ascii_digit()) {
                out.replace_range(start..end, current);
                // Не перебираем более короткий префикс повторно: он «съел» бы
                // уже приведённое имя (ORVYN-Setup- -> ORVYN-).
                return out;
            } else {
                from = end;
            }
        }
    }
    out
}

/// Восстановление списка загрузок при старте.
pub fn load_downloads() -> Vec<DlEntry> {
    let path = dl_state_path();
    let data = match std::fs::read_to_string(&path) {
        Ok(d) => d,
        Err(_) => return Vec::new(),
    };
    let mut list: Vec<DlEntry> = match serde_json::from_str(&data) {
        Ok(v) => v,
        Err(e) => {
            crate::logging::warn(&format!("downloads load failed: {e}"));
            return Vec::new();
        }
    };
    // COM-операции не живут между запусками: любые «качается/пауза/придержано»
    // из прошлой сессии — мёртвые записи. Они только мешают и создают ощущение,
    // что загрузки не работают.
    let before_len = list.len();
    list.retain(|e| !matches!(e.state.as_str(), "progress" | "paused" | "blocked"));
    let mut changed = before_len != list.len();
    let current = env!("CARGO_PKG_VERSION");
    for e in &mut list {
        for field in [&mut e.name, &mut e.path, &mut e.url] {
            let fixed = scrub_old_version(field, current);
            if fixed != *field {
                *field = fixed;
                changed = true;
            }
        }
        // Старые завершённые записи не знали времени окончания. Для них
        // достаточно времени старта — иначе в библиотеке нечего показать.
        if e.finished == 0
            && e.created > 0
            && matches!(e.state.as_str(), "completed" | "canceled" | "interrupted")
        {
            e.finished = e.created;
            changed = true;
        }
    }
    if ensure_unique_ids(&mut list) {
        changed = true;
    }
    if changed {
        save_downloads(&list);
    }
    // Идентификаторы восстановленных записей не должны пересекаться с новыми:
    // иначе действие у старой строки могло бы управлять чужой живой загрузкой.
    if let Some(max) = list.iter().map(|e| e.id).max() {
        NEXT.fetch_max(max.saturating_add(1), Ordering::SeqCst);
    }
    list
}

/// Чинит дубли id в сохранённом списке: старые версии могли сохранить
/// записи разных сессий с одинаковым id. Возвращает true, если что-то изменено.
fn ensure_unique_ids(list: &mut [DlEntry]) -> bool {
    let mut seen = HashSet::new();
    let mut next_id = list.iter().map(|e| e.id).max().unwrap_or(0).saturating_add(1);
    let mut changed = false;
    for e in list.iter_mut() {
        if e.id == 0 || !seen.insert(e.id) {
            e.id = next_id;
            next_id = next_id.saturating_add(1);
            changed = true;
        }
    }
    changed
}

/// Заменяет недопустимые в имени файла Windows символы.
pub fn sanitize_name(name: &str) -> String {
    let bad = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
    let s: String = name
        .chars()
        .map(|c| if bad.contains(&c) || (c as u32) < 0x20 { '_' } else { c })
        .collect();
    let s = s.trim().trim_end_matches('.').trim();
    if s.is_empty() { "скачивание".to_string() } else { s.to_string() }
}

/// Уникальный путь: если файл существует, добавляет « (1)», « (2)»… перед расширением.
fn unique_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("файл");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
    let mut n = 1u32;
    loop {
        let cand = path.with_file_name(format!("{} ({}).{}", stem, n, ext));
        if !cand.exists() {
            return cand;
        }
        n += 1;
        if n > 999 {
            return path.to_path_buf();
        }
    }
}

/// Длинный путь Windows: префикс \\?\ для обхода MAX_PATH.
fn long_path(path: &Path) -> PathBuf {
    let s = match path.to_str() {
        Some(s) => s,
        None => return path.to_path_buf(),
    };
    if s.len() >= 240 && !s.starts_with(r"\\?\") {
        let abs = if s.starts_with(r"\\") {
            format!(r"\\?\UNC\{}", &s[2..])
        } else {
            format!(r"\\?\{}", s)
        };
        return PathBuf::from(abs);
    }
    path.to_path_buf()
}

/// Приводит путь загрузки к безопасному: создаёт папку, санитизирует имя,
/// разрешает конфликты, применяет длинный путь.
pub fn prepare_download_path(path: &str) -> PathBuf {
    let p = Path::new(path);
    let parent = p.parent().unwrap_or(Path::new("."));
    let _ = std::fs::create_dir_all(parent);
    let name = sanitize_name(p.file_name().and_then(|s| s.to_str()).unwrap_or("скачивание"));
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(&name).to_string();
    let base = parent.join(if ext.is_empty() {
        name.clone()
    } else {
        format!("{stem}.{ext}")
    });
    long_path(&unique_path(&base))
}

/// Читает состояние операции и возвращает имя для UI.
fn state_name(op: &ICoreWebView2DownloadOperation) -> &'static str {
    let mut state = COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS;
    let _ = unsafe { op.State(&mut state) };
    let code = state.0;
    let mut reason =
        webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON(0);
    let _ = unsafe { op.InterruptReason(&mut reason) };
    if code == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED.0 {
        "completed"
    } else if code == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED.0 {
        if reason.0 == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED.0 {
            "paused"
        } else if reason.0 == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED.0 {
            "canceled"
        } else {
            "interrupted"
        }
    } else {
        "progress"
    }
}

/// Разрешает следующую загрузку этого URL, несмотря на проверку.
pub fn allow_once(url: &str) {
    ALLOW_ONCE.with(|m| {
        m.borrow_mut().insert(url.to_string());
    });
}

fn take_allow(url: &str) -> bool {
    ALLOW_ONCE.with(|m| m.borrow_mut().remove(url))
}

/// Подписывается на все загрузки этой вкладки.
/// `guard` — включена ли проверка опасных файлов.
pub fn attach(wv: &wry::WebView, sink: Sink, guard: Arc<AtomicBool>, tab: usize) {
    let Ok(core) = wv.webview().cast::<ICoreWebView2_4>() else {
        return;
    };

    let s = sink.clone();
    let started = DownloadStartingEventHandler::create(Box::new(move |_wv, args| {
        let Some(args) = args else { return Ok(()) };
        unsafe {
            // Своя панель загрузок вместо диалога Edge.
            let _ = args.SetHandled(true);
            let op = args.DownloadOperation()?;
            let mut uri = PWSTR::null();
            let _ = op.Uri(&mut uri);
            let url = text(uri);
            let mut fp = PWSTR::null();
            let _ = op.ResultFilePath(&mut fp);
            let mut path = text(fp);

            let id = NEXT.fetch_add(1, Ordering::SeqCst);
            crate::logging::info(&format!(
                "download start id={id} guard={} path={} url={}",
                guard.load(Ordering::Relaxed),
                path,
                url
            ));

            // Опасные типы отменяем сразу; «Продолжить» даёт URL одноразовое разрешение
            // и загрузка запускается заново уже без блокировки.
            if guard.load(Ordering::Relaxed) {
                if let Some(reason) = security::dangerous_download(&path, &url) {
                    if take_allow(&url) {
                        crate::logging::info(&format!("download allow-once id={id} url={url}"));
                    } else {
                        crate::logging::warn(&format!(
                            "download blocked id={id} reason={} path={} url={}",
                            reason, path, url
                        ));
                        let _ = op.Cancel();
                        let _ = s(Msg::Danger {
                            id,
                            url: url.clone(),
                            path: path.clone(),
                            reason,
                            tab,
                        });
                        return Ok(());
                    }
                }
            }

            // Как только WebView2 дал путь — приводим его к безопасному.
            path = prepare_download_path(&path).to_string_lossy().to_string();

            OPS.with(|m| {
                m.borrow_mut().insert(id, op.clone());
            });

            // ВАЖНО: подписка раньше Started, иначе быстрая загрузка успевает
            // завершиться до подписки и терминальное событие теряется.
            let s1 = sink.clone();
            let op1 = op.clone();
            let last_bytes = std::cell::Cell::new(0u64);
            let last_at = std::cell::Cell::new(Instant::now());
            let last_emit = std::cell::Cell::new(Instant::now());
            let bytes = BytesReceivedChangedEventHandler::create(Box::new(move |_o, _a| {
                // Сначала отсекаем частые чанки: COM-вызовы op.BytesReceived/TotalBytes
                // на каждый чанк и были главной причиной просадки скорости.
                let now = Instant::now();
                if now.duration_since(last_emit.get()) < Duration::from_millis(100) {
                    return Ok(());
                }
                last_emit.set(now);
                let mut b = 0i64;
                let mut t = -1i64;
                let _ = op1.BytesReceived(&mut b);
                let _ = op1.TotalBytesToReceive(&mut t);
                let b = b.max(0) as u64;
                let dt = now.duration_since(last_at.get()).as_secs_f64();
                let speed = if dt > 0.05 {
                    let d = b.saturating_sub(last_bytes.get()) as f64 / dt;
                    last_bytes.set(b);
                    last_at.set(now);
                    d.max(0.0) as u64
                } else {
                    0
                };
                // Завершение определяем по bytes == total: StateChanged иногда
                // приходит поздно или теряется, и загрузка «залипает» на 0%.
                let terminal = t > 0 && b >= t as u64;
                let _ = s1(Msg::Progress {
                    id,
                    bytes: b,
                    total: t,
                    speed,
                    state: if terminal { "completed" } else { "progress" }.to_string(),
                });
                Ok(())
            }));
            let mut token = 0i64;
            let _ = op.add_BytesReceivedChanged(&bytes, &mut token);

            let s2 = sink.clone();
            let op2 = op.clone();
            let st = StateChangedEventHandler::create(Box::new(move |_o, _a| {
                let name = state_name(&op2);
                let mut b = 0i64;
                let mut t = -1i64;
                let _ = op2.BytesReceived(&mut b);
                let _ = op2.TotalBytesToReceive(&mut t);
                let _ = s2(Msg::Progress {
                    id,
                    bytes: b.max(0) as u64,
                    total: t,
                    speed: 0,
                    state: name.to_string(),
                });
                Ok(())
            }));
            let mut token2 = 0i64;
            let _ = op.add_StateChanged(&st, &mut token2);

            let _ = s(Msg::Started {
                id,
                url: url.clone(),
                path: path.clone(),
                tab,
            });

            // Если загрузка уже завершилась/прервалась до подписки — отдаём состояние
            // сразу, не дожидаясь (возможно, уже прошедшего) события.
            let now_name = state_name(&op);
            if now_name != "progress" {
                let mut b = 0i64;
                let mut t = -1i64;
                let _ = op.BytesReceived(&mut b);
                let _ = op.TotalBytesToReceive(&mut t);
                let _ = s(Msg::Progress {
                    id,
                    bytes: b.max(0) as u64,
                    total: t,
                    speed: 0,
                    state: now_name.to_string(),
                });
            }
        }
        Ok(())
    }));

    let mut token = 0i64;
    unsafe {
        let _ = core.add_DownloadStarting(&started, &mut token);
    }
}

pub fn control(id: u64, action: &str) -> bool {
    OPS.with(|m| {
        let map = m.borrow();
        let Some(op) = map.get(&id) else { return false };
        unsafe {
            match action {
                "pause" => op.Pause().is_ok(),
                "resume" => op.Resume().is_ok(),
                "cancel" => op.Cancel().is_ok(),
                _ => false,
            }
        }
    })
}

/// Убирает завершённую операцию из карты, чтобы не держать COM-объект.
pub fn forget(id: u64) {
    OPS.with(|m| {
        m.borrow_mut().remove(&id);
    });
}

#[cfg(test)]
mod tests {
    use super::{ensure_unique_ids, scrub_old_version, DlEntry};

    fn entry(id: u64) -> DlEntry {
        DlEntry {
            id,
            url: String::new(),
            name: String::new(),
            path: String::new(),
            bytes: 0,
            total: -1,
            speed: 0,
            state: "completed".to_string(),
            reason: String::new(),
            tab: 0,
            created: 0,
            finished: 0,
        }
    }

    #[test]
    fn duplicate_download_ids_are_repaired() {
        let mut list = vec![entry(1), entry(2), entry(1), entry(0)];
        assert!(ensure_unique_ids(&mut list));
        let ids: Vec<u64> = list.iter().map(|e| e.id).collect();
        assert_eq!(ids, vec![1, 2, 3, 4]);
        assert!(!ensure_unique_ids(&mut list));
    }

    #[test]
    fn old_versions_are_not_shown() {
        let cur = env!("CARGO_PKG_VERSION");
        assert_eq!(
            scrub_old_version("ORVYN-Setup-1.2.3.zip", cur),
            format!("ORVYN-Setup-{cur}.zip")
        );
        assert_eq!(
            scrub_old_version("C:\\Downloads\\OrvynSetup-0.9.exe", cur),
            format!("C:\\Downloads\\OrvynSetup-{cur}.exe")
        );
        assert_eq!(scrub_old_version("report-1.2.3.pdf", cur), "report-1.2.3.pdf");
    }
}
