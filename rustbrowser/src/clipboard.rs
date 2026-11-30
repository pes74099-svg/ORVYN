//! Буфер обмена Windows для контекстного меню.
//!
//! WebView2 не даёт странице писать в клипборд без жеста пользователя в самой
//! странице, а пункты меню рисуются в chrome-WebView. Поэтому «Копировать
//! ссылку»/«Копировать адрес изображения» и вставка текста в поле работают
//! через Win32-клипборд напрямую.

use windows::Win32::Foundation::{HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;

const CF_TEXT_UNICODE: u32 = CF_UNICODETEXT.0 as u32;

/// Кладёт текст в клипборд. Возвращает false, если клипборд занят другим
/// приложением (тогда меню просто не меняет его).
pub fn set_text(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let mut ok = false;
        if EmptyClipboard().is_ok() {
            let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = wide.len() * std::mem::size_of::<u16>();
            if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, bytes) {
                let dst = GlobalLock(mem);
                if !dst.is_null() {
                    std::ptr::copy_nonoverlapping(wide.as_ptr(), dst as *mut u16, wide.len());
                    let _ = GlobalUnlock(mem);
                    // Владение памятью переходит клипборду: GlobalFree не вызываем.
                    if SetClipboardData(CF_TEXT_UNICODE, Some(HANDLE(mem.0))).is_ok() {
                        ok = true;
                    }
                }
            }
        }
        let _ = CloseClipboard();
        ok
    }
}

/// Читает Unicode-текст из клипборда. None — клипборд пуст/занят/без текста.
pub fn get_text() -> Option<String> {
    unsafe {
        if OpenClipboard(None).is_err() {
            return None;
        }
        let mut out = None;
        if let Ok(mem) = GetClipboardData(CF_TEXT_UNICODE) {
            let h = HGLOBAL(mem.0);
            let src = GlobalLock(h);
            if !src.is_null() {
                let ptr = src as *const u16;
                // Строка клипборда NUL-terminated; ограничение — защита от
                // повреждённых/OLE-подменённых данных.
                let mut len = 0usize;
                while len < 1_048_576 && *ptr.add(len) != 0 {
                    len += 1;
                }
                if len > 0 {
                    out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len)));
                }
                let _ = GlobalUnlock(h);
            }
        }
        let _ = CloseClipboard();
        out
    }
}
