#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![recursion_limit = "512"]

mod adblock;
mod ai;
mod app;
mod backup;
mod capture;
mod cleaner;
mod db;
mod downloads;
mod import;
mod instance;
mod logging;
mod monitor;
mod music;
mod search;
mod security;
mod storage;
mod sync;
mod update;
mod vault;
mod webview_loader;

use std::ffi::CString;
use windows::Win32::Foundation::PCSTR;
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxA, MB_OK, MB_ICONERROR};

fn main() {
    let primary = instance::acquire();
    logging::init(primary);
    if !primary {
        if !instance::focus_existing() {
            instance::notify_running();
        }
        logging::warn("второй экземпляр: показан уже запущенный ORVYN, выход");
        return;
    }
    logging::info(&format!("WebView2Loader: {}", webview_loader::report()));
    if !webview_loader::runtime_present() {
        logging::warn("WebView2 Runtime не найден: ORVYN не сможет открыть окно без него");
    }
    // Если загрузчика нет ни рядом с exe, ни в установленном WebView2 Runtime —
    // окно браузера не создастся. Сообщаем пользователю понятно и выходим,
    // вместо того чтобы падать позже при первом создании WebView.
    if webview_loader::bundled().is_none() && !webview_loader::runtime_present() {
        let title = CString::new(format!("ORVYN {}", env!("CARGO_PKG_VERSION"))).unwrap();
        let msg = CString::new(format!(
            "Не найден файл {}. \n\n\
             ORVYN не сможет открыть окно браузера без этого файла.\n\n\
             Положите {} рядом с ORVYN.exe или установите Microsoft Edge WebView2 Runtime.",
            webview_loader::LOADER,
            webview_loader::LOADER
        ))
        .unwrap();
        unsafe {
            MessageBoxA(
                None,
                PCSTR(msg.as_ptr() as *const u8),
                PCSTR(title.as_ptr() as *const u8),
                MB_OK | MB_ICONERROR,
            );
        }
        return;
    }
    // Принудительный Per-Monitor V2 DPI Aware — исключает интерполяцию и размытие UI при масштабировании экрана.
    // SetThreadDpiAwarenessContext из shcore.dll, PROCESS_PER_MONITOR_V2_DPI_AWARE = -4.
    extern "system" {
        fn SetThreadDpiAwarenessContext(dpi_context: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    }
    let _ = unsafe { SetThreadDpiAwarenessContext(-4i32 as *mut _) };
    app::run();
}
