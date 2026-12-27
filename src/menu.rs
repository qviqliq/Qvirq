//! Системное контекстное меню и буфер обмена. Меню нужно системное: нарисованное
//! интерфейсом оказалось бы под окном страницы.
use windows::Win32::Foundation::{HANDLE, HWND, POINT};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, MF_SEPARATOR, MF_STRING, SetForegroundWindow,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx,
};
use windows_core::{HSTRING, PCWSTR};

/// Показывает меню у курсора и ждёт выбора. Пустая строка даёт разделитель.
/// Возвращает номер пункта в `items`.
pub fn popup(hwnd: isize, items: &[&str]) -> Option<usize> {
    let hwnd = HWND(hwnd as _);
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (i, label) in items.iter().enumerate() {
            let _ = if label.is_empty() {
                AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null())
            } else {
                AppendMenuW(menu, MF_STRING, i + 1, &HSTRING::from(*label))
            };
        }
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Без этого меню не закрывается щелчком мимо него.
        let _ = SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, at.x, at.y, hwnd, None);
        let _ = DestroyMenu(menu);
        (chosen.0 as usize).checked_sub(1)
    }
}

pub fn copy(hwnd: isize, text: &str) -> bool {
    const UNICODE_TEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(Some(HWND(hwnd as _))).is_err() {
            return false;
        }
        let done = (|| {
            EmptyClipboard().ok()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2).ok()?;
            let target = GlobalLock(memory) as *mut u16;
            if target.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), target, wide.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(UNICODE_TEXT, Some(HANDLE(memory.0))).ok()
        })();
        let _ = CloseClipboard();
        done.is_some()
    }
}
