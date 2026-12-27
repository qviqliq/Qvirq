//! Регистрация в Windows как браузера. Само назначение «по умолчанию» делает пользователь в параметрах.

use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use windows_core::HSTRING;

fn set(key: &str, name: &str, value: &str) -> anyhow::Result<()> {
    let data: Vec<u16> = value.encode_utf16().chain([0]).collect();
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            REG_SZ.0,
            Some(data.as_ptr().cast()),
            (data.len() * 2) as u32,
        )
        .ok()?;
    }
    Ok(())
}

pub fn register_and_open_settings() -> anyhow::Result<()> {
    let exe = std::env::current_exe()?.display().to_string();
    let command = format!("\"{exe}\" \"%1\"");
    let icon = format!("{exe},0");
    set(r"Software\Classes\QvirqHTML", "", "Страница Qvirq")?;
    set(r"Software\Classes\QvirqHTML\DefaultIcon", "", &icon)?;
    set(r"Software\Classes\QvirqHTML\shell\open\command", "", &command)?;
    let app = r"Software\Clients\StartMenuInternet\Qvirq";
    set(app, "", "Qvirq")?;
    set(&format!(r"{app}\DefaultIcon"), "", &icon)?;
    set(&format!(r"{app}\shell\open\command"), "", &format!("\"{exe}\""))?;
    set(&format!(r"{app}\Capabilities"), "ApplicationName", "Qvirq")?;
    set(&format!(r"{app}\Capabilities"), "ApplicationDescription", "Qvirq")?;
    for scheme in ["http", "https"] {
        set(&format!(r"{app}\Capabilities\URLAssociations"), scheme, "QvirqHTML")?;
    }
    for ext in [".htm", ".html"] {
        set(&format!(r"{app}\Capabilities\FileAssociations"), ext, "QvirqHTML")?;
    }
    set(r"Software\RegisteredApplications", "Qvirq", &format!(r"{app}\Capabilities"))?;
    std::process::Command::new("explorer.exe").arg("ms-settings:defaultapps").spawn()?;
    Ok(())
}
