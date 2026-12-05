//! Защита от второго экземпляра ORVYN.
//!
//! Два процесса на одном профиле WebView2 и одном `store.json` — это гонка
//! и риск потерять данные. Именованный mutex живёт до конца процесса и
//! освобождается сам, даже если браузер упал.

use std::sync::atomic::{AtomicUsize, Ordering};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, LPARAM,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::{
    CreateMutexW, OpenMutexW, SYNCHRONIZATION_ACCESS_RIGHTS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, MessageBoxW, SendMessageW, SetForegroundWindow, ShowWindow,
    MB_ICONINFORMATION, MB_OK, SW_RESTORE, WM_COPYDATA,
};

pub const BRAND: &str = "ORVYN";
pub const MUTEX_NAME_BASE: &str = "Local\\ORVYN.SingleInstance.v1";
pub const WINDOW_TITLE: &str = "ORVYN 1.3.1";
/// Метка WM_COPYDATA: второй экземпляр передаёт ссылку уже открытому окну.
pub const URL_COPYDATA_MAGIC: usize = 0x4F52_5552; // "ORUR"

static MUTEX: AtomicUsize = AtomicUsize::new(0);

/// Именованный мьютекс профиля: разные профили могут работать одновременно,
/// один профиль — только в одном процессе.
fn mutex_name(profile_id: &str) -> String {
    format!("{MUTEX_NAME_BASE}.{profile_id}")
}

/// `true` — это первый экземпляр профиля и можно запускаться.
/// При ошибке Win32 разрешаем запуск: лучше два окна, чем браузер, который не стартует.
pub fn acquire_with_profile(profile_id: &str) -> bool {
    let name = wide(&mutex_name(profile_id));
    match unsafe { CreateMutexW(None, true, PCWSTR(name.as_ptr())) } {
        Ok(handle) => {
            MUTEX.store(handle.0 as usize, Ordering::Relaxed);
            let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
            !already
        }
        Err(_) => true,
    }
}

/// Открыт ли профиль в другом процессе. Проверяем существование его мьютекса:
/// `CreateMutexW` не нужен, `OpenMutexW` ничего не создаёт.
pub fn is_profile_running(profile_id: &str) -> bool {
    let name = wide(&mutex_name(profile_id));
    // SYNCHRONIZE (0x00100000) достаточно для проверки существования объекта.
    match unsafe {
        OpenMutexW(
            SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000),
            false,
            PCWSTR(name.as_ptr()),
        )
    } {
        Ok(handle) => {
            let _ = unsafe { CloseHandle(handle) };
            true
        }
        Err(_) => false,
    }
}

/// Пытается поднять и активировать уже открытое окно ORVYN профиля.
pub fn focus_existing_with_profile(profile_id: &str) -> bool {
    let title = wide(&format!("{WINDOW_TITLE} [{profile_id}]"));
    let Ok(hwnd) = (unsafe { FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr())) }) else {
        return false;
    };
    if hwnd.is_invalid() {
        return false;
    }
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
    true
}

/// Передать внешнюю ссылку уже открытому окну профиля через WM_COPYDATA.
/// Возвращает `true`, если окно приняло сообщение: второй экземпляр после
/// этого выходит, а вкладка появляется в работающем браузере.
pub fn send_url_to_profile(profile_id: &str, url: &str) -> bool {
    let title = wide(&format!("{WINDOW_TITLE} [{profile_id}]"));
    let Ok(hwnd) = (unsafe { FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr())) }) else {
        return false;
    };
    if hwnd.is_invalid() {
        return false;
    }
    let mut data: Vec<u16> = url.encode_utf16().collect();
    data.push(0);
    let cds = COPYDATASTRUCT {
        dwData: URL_COPYDATA_MAGIC,
        cbData: (data.len() * std::mem::size_of::<u16>()) as u32,
        lpData: data.as_ptr() as *mut std::ffi::c_void,
    };
    let res = unsafe {
        SendMessageW(
            hwnd,
            WM_COPYDATA,
            None,
            Some(LPARAM(&cds as *const COPYDATASTRUCT as isize)),
        )
    };
    res.0 != 0
}

/// Свой AppUserModelID на профиль: Windows группирует окна по нему, поэтому
/// у каждого дополнительного профиля отдельная кнопка на панели задач.
/// Профиль по умолчанию не трогаем, чтобы не разорвать связь с закреплённым
/// ярлыком, у которого своего AUMID нет.
pub fn set_app_user_model_id(profile_id: &str) {
    if profile_id == crate::storage::DEFAULT_PROFILE_ID {
        return;
    }
    let id = wide(&format!("ORVYN.Profile.{profile_id}"));
    let _ = unsafe {
        windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(PCWSTR(id.as_ptr()))
    };
}

/// Если окно найти не удалось, честно сообщаем, что браузер уже запущен.
pub fn notify_running_with_profile(profile_id: &str) {
    let name = crate::storage::profile_display_name(profile_id);
    let text = wide(&format!("{BRAND} профиль «{name}» уже запущен. Переключись на открытое окно."));
    let caption = wide(BRAND);
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            PCWSTR(caption.as_ptr()),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_profile_is_detected_by_mutex() {
        let id = format!("test_profile_{}", std::process::id());
        assert!(!is_profile_running(&id));
        assert!(acquire_with_profile(&id));
        assert!(is_profile_running(&id));
    }
}
