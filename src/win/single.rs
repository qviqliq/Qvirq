//! Один запущенный экземпляр на папку данных.

use std::{fs, path::Path};

use sha2::{Digest, Sha256};
use tao::{platform::windows::WindowExtWindows, window::Window};
use windows::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND},
    System::Threading::CreateMutexW,
    UI::WindowsAndMessaging::{IsIconic, MB_ICONERROR, MessageBoxW, SW_RESTORE, SetForegroundWindow, ShowWindow},
};
use windows_core::HSTRING;

const HANDLE_FILE: &str = "window.id";
const URL_FILE: &str = "open.url";

/// None — браузер уже запущен, и его окно выведено вперёд.
pub fn acquire(dir: &Path) -> Option<HANDLE> {
    let hash = Sha256::digest(dir.to_string_lossy().to_lowercase().as_bytes());
    let name: String = hash[..8].iter().map(|b| format!("{b:02x}")).collect();
    unsafe {
        let mutex = CreateMutexW(None, false, &HSTRING::from(format!("Strizh-{name}"))).ok()?;
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return Some(mutex);
        }
        if let Some(url) = std::env::args().nth(1).filter(|a| a.starts_with("http") || a.starts_with("file:")) {
            let _ = fs::write(dir.join(URL_FILE), url);
        }
        if let Some(id) = fs::read_to_string(dir.join(HANDLE_FILE)).ok().and_then(|s| s.parse::<isize>().ok()) {
            let window = HWND(id as *mut _);
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            }
            let _ = SetForegroundWindow(window);
        }
    }
    None
}

/// Адрес, который оставил второй запуск.
pub fn take_url(dir: &Path) -> Option<String> {
    let url = fs::read_to_string(dir.join(URL_FILE)).ok()?;
    let _ = fs::remove_file(dir.join(URL_FILE));
    Some(url)
}

pub fn remember(dir: &Path, window: &Window) {
    let _ = fs::write(dir.join(HANDLE_FILE), window.hwnd().to_string());
}

pub fn error(text: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Qvirq"), MB_ICONERROR);
    }
}
