//! Перетаскивание готовых файлов загрузок в Проводник и на рабочий стол.
//!
//! JS присылает только id загрузки; путь и проверку существования файла
//! делает Rust. OLE drag-and-drop запускается на UI-потоке: DoDragDrop сам
//! обрабатывает сообщения, поэтому панель загрузок не закрывается.
//!
//! Один drag за раз: повторный вызов из очереди сообщений отклоняется.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::{implement, PCWSTR, BOOL};
use windows::Win32::Foundation::{
    DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, S_OK,
};
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, OleInitialize, DROPEFFECT, DROPEFFECT_COPY,
    DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, BHID_DataObject};

static DRAGGING: AtomicBool = AtomicBool::new(false);

#[implement(IDropSource)]
struct FileDropSource;

impl IDropSource_Impl for FileDropSource_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> windows::core::HRESULT {
        // Esc отменяет drag, отпущенная ЛКМ завершает его, пока кнопка
        // зажата — OLE продолжает перетаскивание.
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if (keys & MK_LBUTTON).0 == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, _effect: DROPEFFECT) -> windows::core::HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Запускает OLE-перетаскивание одного существующего файла.
pub fn drag_file(path: &str) -> Result<(), String> {
    if !Path::new(path).is_file() {
        return Err("Файл не найден. Возможно, он был перемещён или удалён.".to_string());
    }
    if DRAGGING.swap(true, Ordering::SeqCst) {
        return Err("Уже перетаскивается другой файл.".to_string());
    }
    let result = drag_inner(path);
    DRAGGING.store(false, Ordering::SeqCst);
    result
}

fn drag_inner(path: &str) -> Result<(), String> {
    let wide: Vec<u16> = Path::new(path)
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    unsafe {
        // WebView2 инициализирует COM как STA, но OLE drag-and-drop требует
        // ещё и OleInitialize. Повторный вызов на том же потоке безопасен.
        let _ = OleInitialize(None);
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None)
            .map_err(|e| format!("Не удалось подготовить файл к перетаскиванию: {e}"))?;
        let data: IDataObject = item
            .BindToHandler(None, &BHID_DataObject)
            .map_err(|e| format!("Не удалось подготовить данные файла: {e}"))?;
        let source: IDropSource = FileDropSource.into();
        let mut effect = DROPEFFECT_NONE;
        let hr = DoDragDrop(&data, &source, DROPEFFECT_COPY, &mut effect);
        if hr.is_err() && hr != DRAGDROP_S_CANCEL && hr != DRAGDROP_S_DROP {
            return Err(format!("Перетаскивание не удалось: {hr:?}"));
        }
    }
    Ok(())
}
