//! Проверка, что за компьютером владелец: Windows Hello, а где его нет — пароль учётной записи Windows.

use windows::{
    Security::Credentials::UI::{UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability},
    Win32::{
        Foundation::{CloseHandle, ERROR_ACCOUNT_RESTRICTION, GetLastError, HANDLE, HWND},
        Security::{Credentials::*, LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, LogonUserW},
        System::{Com::CoTaskMemFree, WinRT::{IUserConsentVerifierInterop, RoInitialize, RO_INIT_MULTITHREADED}},
    },
};
use windows_core::{HSTRING, PCWSTR, PWSTR, factory};

/// Вызывать из отдельного потока: окно Windows ждёт ответа пользователя.
pub fn verify(window: isize, reason: &str) -> bool {
    let window = HWND(window as _);
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let ready = UserConsentVerifier::CheckAvailabilityAsync()
        .and_then(|a| a.join())
        .is_ok_and(|a| a == UserConsentVerifierAvailability::Available);
    if ready {
        let asked: windows_core::Result<UserConsentVerificationResult> = factory::<UserConsentVerifier, IUserConsentVerifierInterop>()
            .and_then(|f| unsafe {
                f.RequestVerificationForWindowAsync::<windows_future::IAsyncOperation<UserConsentVerificationResult>>(window, &HSTRING::from(reason))
            })
            .and_then(|a| a.join());
        return asked.is_ok_and(|r| r == UserConsentVerificationResult::Verified);
    }
    ask_password(window, reason)
}

/// Обычное окно Windows «введите пароль». Пароль нигде не сохраняется и сразу затирается.
fn ask_password(window: HWND, reason: &str) -> bool {
    let caption = HSTRING::from("Qvirq");
    let message = HSTRING::from(reason);
    let info = CREDUI_INFOW {
        cbSize: size_of::<CREDUI_INFOW>() as u32,
        hwndParent: window,
        pszMessageText: PCWSTR(message.as_ptr()),
        pszCaptionText: PCWSTR(caption.as_ptr()),
        ..Default::default()
    };
    let mut package = 0u32;
    let mut blob = std::ptr::null_mut();
    let mut size = 0u32;
    unsafe {
        let shown = CredUIPromptForWindowsCredentialsW(Some(&info), 0, &mut package, None, 0, &mut blob, &mut size, None, CREDUIWIN_ENUMERATE_CURRENT_USER);
        if shown != 0 || blob.is_null() {
            return false;
        }
        let (mut user, mut domain, mut password) = ([0u16; 515], [0u16; 515], [0u16; 515]);
        let (mut u, mut d, mut p) = (515u32, 515u32, 515u32);
        let unpacked = CredUnPackAuthenticationBufferW(
            CRED_PACK_PROTECTED_CREDENTIALS,
            blob,
            size,
            Some(PWSTR(user.as_mut_ptr())),
            &mut u,
            Some(PWSTR(domain.as_mut_ptr())),
            Some(&mut d),
            Some(PWSTR(password.as_mut_ptr())),
            &mut p,
        )
        .is_ok();
        CoTaskMemFree(Some(blob));
        let mut ok = false;
        if unpacked {
            let mut token = HANDLE::default();
            let logged = LogonUserW(
                PCWSTR(user.as_ptr()),
                if domain[0] == 0 { PCWSTR::null() } else { PCWSTR(domain.as_ptr()) },
                PCWSTR(password.as_ptr()),
                LOGON32_LOGON_INTERACTIVE,
                LOGON32_PROVIDER_DEFAULT,
                &mut token,
            );
            // Учётная запись без пароля: вход «с ограничением» означает, что пустой пароль верен.
            ok = logged.is_ok() || GetLastError() == ERROR_ACCOUNT_RESTRICTION;
            if logged.is_ok() {
                let _ = CloseHandle(token);
            }
        }
        for c in &mut password {
            std::ptr::write_volatile(c, 0);
        }
        ok
    }
}
