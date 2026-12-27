//! Игровой режим: замечает программу на весь экран и отдаёт ей процессор.

use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2_2, ICoreWebView2Environment8};
use windows::Win32::{
    Foundation::CloseHandle,
    System::Threading::{
        BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcessId, GetPriorityClass, OpenProcess, PROCESS_CREATION_FLAGS,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, SetPriorityClass,
    },
    UI::{
        Shell::{QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState},
        WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    },
};
use windows_core::Interface;
use wry::{WebView, WebViewExtWindows};

/// Идёт ли на переднем плане чужая программа на весь экран.
pub fn running() -> bool {
    // В отладочной сборке игру изображает файл.
    #[cfg(debug_assertions)]
    if let Some(flag) = std::env::var_os("STRIZH_FAKE_GAME") {
        return std::path::Path::new(&flag).exists();
    }
    unsafe {
        let mut owner = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut owner));
        // Свой полный экран игрой не считается.
        owner != GetCurrentProcessId()
            && SHQueryUserNotificationState().is_ok_and(|s| s == QUNS_BUSY || s == QUNS_RUNNING_D3D_FULL_SCREEN)
    }
}

/// Прежние приоритеты процессов браузера, чтобы вернуть их после игры.
pub struct Lowered(Vec<(u32, u32)>);

fn processes(ui: &WebView) -> windows_core::Result<Vec<u32>> {
    let mut found = vec![unsafe { GetCurrentProcessId() }];
    unsafe {
        let environment = ui.webview().cast::<ICoreWebView2_2>()?.Environment()?;
        let list = environment.cast::<ICoreWebView2Environment8>()?.GetProcessInfos()?;
        let mut count = 0;
        list.Count(&mut count)?;
        for i in 0..count {
            let mut id = 0;
            list.GetValueAtIndex(i)?.ProcessId(&mut id)?;
            found.push(id as u32);
        }
    }
    Ok(found)
}

fn priority(process: u32, class: PROCESS_CREATION_FLAGS) -> Option<u32> {
    unsafe {
        let handle = OpenProcess(PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let before = GetPriorityClass(handle);
        let changed = SetPriorityClass(handle, class).is_ok();
        let _ = CloseHandle(handle);
        (changed && before != 0).then_some(before)
    }
}

pub fn lower(ui: &WebView) -> Lowered {
    let ids = processes(ui).unwrap_or_default();
    Lowered(ids.into_iter().filter_map(|id| Some((id, priority(id, BELOW_NORMAL_PRIORITY_CLASS)?))).collect())
}

pub fn restore(lowered: Lowered) {
    for (id, class) in lowered.0 {
        priority(id, PROCESS_CREATION_FLAGS(class));
    }
}
