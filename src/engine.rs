//! Настройки, которые применяются к самому движку.

use webview2_com::{ClearBrowsingDataCompletedHandler, Microsoft::Web::WebView2::Win32::*};
use windows_core::{HSTRING, Interface, Result};
use wry::{WebView, WebViewExtWindows};

use crate::store::Settings;

fn profile(view: &WebView) -> Result<ICoreWebView2Profile> {
    unsafe { view.webview().cast::<ICoreWebView2_13>()?.Profile() }
}

/// Всё, чего нет в старой версии движка, молча пропускается.
pub fn apply(view: &WebView, s: &Settings) {
    let core = view.webview();
    let _ = view.zoom(f64::from(s.zoom) / 100.0);
    unsafe {
        if let Ok(settings) = core.Settings() {
            let _ = settings.SetIsScriptEnabled(s.javascript);
            if let Ok(x) = settings.cast::<ICoreWebView2Settings4>() {
                let _ = x.SetIsGeneralAutofillEnabled(s.form_autofill);
                let _ = x.SetIsPasswordAutosaveEnabled(false);
            }
            if let Ok(x) = settings.cast::<ICoreWebView2Settings8>() {
                let _ = x.SetIsReputationCheckingRequired(s.smartscreen);
            }
        }
        let Ok(profile) = profile(view) else { return };
        let _ = profile.SetPreferredColorScheme(match s.mode.as_str() {
            "light" => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
            "dark" => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK,
            _ => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO,
        });
        if !s.download_dir.is_empty() && std::path::Path::new(&s.download_dir).is_dir() {
            let _ = profile.SetDefaultDownloadFolderPath(&HSTRING::from(&s.download_dir));
        }
        if let Ok(p) = profile.cast::<ICoreWebView2Profile3>() {
            let _ = p.SetPreferredTrackingPreventionLevel(match s.tracking.as_str() {
                "off" => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_NONE,
                "basic" => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BASIC,
                "strict" => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT,
                _ => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED,
            });
        }
    }
}

pub fn clear(view: &WebView, cookies: bool, cache: bool) {
    let mut kinds = 0;
    if cookies {
        kinds |= COREWEBVIEW2_BROWSING_DATA_KINDS_COOKIES.0 | COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_DOM_STORAGE.0;
    }
    if cache {
        kinds |= COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE.0 | COREWEBVIEW2_BROWSING_DATA_KINDS_CACHE_STORAGE.0;
    }
    if kinds == 0 {
        return;
    }
    if let Ok(p) = profile(view).and_then(|p| p.cast::<ICoreWebView2Profile2>()) {
        let done = ClearBrowsingDataCompletedHandler::create(Box::new(|_| Ok(())));
        unsafe {
            let _ = p.ClearBrowsingData(COREWEBVIEW2_BROWSING_DATA_KINDS(kinds), &done);
        }
    }
}

pub fn print(view: &WebView) {
    if let Ok(c) = view.webview().cast::<ICoreWebView2_16>() {
        unsafe {
            let _ = c.ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_BROWSER);
        }
    }
}

pub fn version(view: &WebView) -> String {
    let mut p = windows_core::PWSTR::null();
    match unsafe { view.environment().BrowserVersionString(&mut p) } {
        Ok(()) => webview2_com::take_pwstr(p),
        Err(_) => String::new(),
    }
}

/// Скруглённые или прямые углы самого окна (Windows 11).
pub fn corners(hwnd: isize, round: bool) {
    use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND, DwmSetWindowAttribute};
    let preference = if round { DWMWCP_ROUND } else { DWMWCP_DONOTROUND };
    unsafe {
        let _ = DwmSetWindowAttribute(
            windows::Win32::Foundation::HWND(hwnd as _),
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const preference).cast(),
            size_of_val(&preference) as u32,
        );
    }
}

/// Усыпляет невидимую вкладку: страница остаётся как была, но почти не тратит память и процессор.
pub fn sleep(view: &WebView, done: impl FnOnce(bool) + 'static) {
    let core = view.webview();
    if let Ok(c) = core.cast::<ICoreWebView2_19>() {
        unsafe {
            let _ = c.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
        }
    }
    if let Ok(c) = core.cast::<ICoreWebView2_3>() {
        let handler = webview2_com::TrySuspendCompletedHandler::create(Box::new(move |_, ok| {
            done(ok);
            Ok(())
        }));
        unsafe {
            let _ = c.TrySuspend(&handler);
        }
    }
}

pub fn wake(view: &WebView) {
    let core = view.webview();
    if let Ok(c) = core.cast::<ICoreWebView2_3>() {
        unsafe {
            let _ = c.Resume();
        }
    }
    if let Ok(c) = core.cast::<ICoreWebView2_19>() {
        unsafe {
            let _ = c.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL);
        }
    }
}

pub fn mute(view: &WebView, on: bool) {
    if let Ok(c) = view.webview().cast::<ICoreWebView2_8>() {
        unsafe {
            let _ = c.SetIsMuted(on);
        }
    }
}

/// Стекло, сквозь которое виден рабочий стол: размытие даёт Windows, интерфейс становится прозрачным.
pub fn glass(ui: &WebView, window: isize, on: bool, dark: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmExtendFrameIntoClientArea,
        DwmSetWindowAttribute,
    };
    use windows::Win32::UI::Controls::MARGINS;

    let window = HWND(window as *mut _);
    let edge = if on { -1 } else { 0 };
    let margins = MARGINS { cxLeftWidth: edge, cxRightWidth: edge, cyTopHeight: edge, cyBottomHeight: edge };
    let kind = if on { DWMSBT_TRANSIENTWINDOW } else { DWMSBT_NONE };
    let dark = i32::from(dark);
    unsafe {
        let _ = DwmExtendFrameIntoClientArea(window, &margins);
        let _ = DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const dark).cast(), 4);
        let _ = DwmSetWindowAttribute(window, DWMWA_SYSTEMBACKDROP_TYPE, (&raw const kind).cast(), 4);
        if let Ok(controller) = ui.controller().cast::<ICoreWebView2Controller2>() {
            let alpha = if on { 0 } else { 255 };
            let _ = controller.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: alpha, R: 0, G: 0, B: 0 });
        }
    }
}
