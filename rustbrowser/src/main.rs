#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![recursion_limit = "1024"]

mod adblock;
mod ai;
mod app;
mod backup;
mod capture;
mod cleaner;
mod clipboard;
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
mod userscripts;
mod userscripts_catalog;
mod userscripts_install;
mod vault;
mod webview_loader;

use std::ffi::CString;
use windows::core::PCSTR;
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxA, MB_OK, MB_ICONERROR};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // Одноразовый helper гостевого режима: дочищает временную папку после
    // выхода основного процесса. Ни окна, ни WebView2, ни профиля не трогает.
    if let Some(pos) = args.iter().position(|a| a == "--cleanup-guest") {
        if let Some(dir) = args.get(pos + 1) {
            storage::cleanup_guest_dir_when_free(dir);
        }
        return;
    }
    let mut profile_id = storage::DEFAULT_PROFILE_ID.to_string();
    let mut guest = false;
    let mut invalid_profile = false;
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--profile" && i + 1 < args.len() {
            profile_id = args[i + 1].clone();
            i += 2;
        } else if args[i] == "--guest" {
            guest = true;
            i += 1;
        } else {
            i += 1;
        }
    }
    // ID guest зарезервирован: --profile guest тоже включает гостевой режим,
    // иначе данные легли бы во временную папку, а логи/сейф — в основной профиль.
    if guest || profile_id == storage::GUEST_PROFILE_ID {
        guest = true;
        profile_id = storage::GUEST_PROFILE_ID.to_string();
    }
    // ID профиля становится именем папки. Разрешаем только slug, иначе
    // `--profile ..\..\путь` увёл бы store/сессию/БД за пределы профилей.
    if !guest && !storage::valid_profile_slug(&profile_id) {
        invalid_profile = true;
        profile_id = storage::DEFAULT_PROFILE_ID.to_string();
    }
    let primary = instance::acquire_with_profile(&profile_id);
    if primary && guest {
        // Временная папка гостя должна существовать до logging::init и App::new:
        // туда уходят БД, сейф, загрузки, userscripts и лог.
        let dir = storage::create_guest_dir();
        storage::set_guest_dir(dir);
        storage::cleanup_stale_guest_dirs();
    }
    logging::init(primary);
    if invalid_profile {
        logging::warn(
            "--profile: недопустимый id (разрешены буквы, цифры, _ и -), открыт профиль по умолчанию",
        );
    }
    if !primary {
        if !instance::focus_existing_with_profile(&profile_id) {
            instance::notify_running_with_profile(&profile_id);
        }
        logging::warn(&format!("второй экземпляр профиля {profile_id}: показан уже открытое окно, выход"));
        return;
    }
    logging::info(&format!("профиль: {profile_id}"));
    logging::info(&format!("WebView2Loader: {}", webview_loader::report()));
    if !webview_loader::runtime_present() {
        logging::warn("WebView2 Runtime не найден: ORVYN не сможет открыть окно без него");
    }
    // Если загрузчика нет ни рядом с exe, ни в установленном WebView2 Runtime —
    // окно браузера не создастся. Сообщаем пользователю понятно и выходим,
    // вместо того чтобы падать позже при первом создании WebView.
    if webview_loader::bundled().is_none() && !webview_loader::runtime_present() {
        let title = CString::new("ORVYN 1.3.1").unwrap();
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
        storage::cleanup_guest();
        return;
    }
    // Принудительный Per-Monitor V2 DPI Aware — исключает интерполяцию и размытие UI при масштабировании экрана.
    // SetThreadDpiAwarenessContext из shcore.dll, PROCESS_PER_MONITOR_V2_DPI_AWARE = -4.
    extern "system" {
        fn SetThreadDpiAwarenessContext(dpi_context: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    }
    let _ = unsafe { SetThreadDpiAwarenessContext(-4i32 as *mut _) };
    app::run(&profile_id);
}
