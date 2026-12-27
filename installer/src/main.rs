//! Установщик Qvirq для текущего пользователя, без прав администратора.
//! Этот же файл, скопированный в папку программы как uninstall.exe, её удаляет.
//! Ключи: /silent без вопросов, /uninstall удалить.
#![windows_subsystem = "windows"]

use std::{env, fs, io::Read, os::windows::process::CommandExt, path::Path, path::PathBuf, process::Command};

use anyhow::Context;
use windows::Win32::{
    System::{Com::*, Registry::*},
    UI::{Shell::*, WindowsAndMessaging::*},
};
use windows_core::{GUID, HSTRING, Interface, PCWSTR};

const PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/app.gz"));
const VERSION: &str = env!("CARGO_PKG_VERSION");
const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Qvirq";
const WEBVIEW: &str = r"Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";

fn main() {
    let args: Vec<String> = env::args().skip(1).map(|a| a.to_lowercase()).collect();
    let silent = args.iter().any(|a| a == "/silent");
    let removing = args.iter().any(|a| a == "/uninstall");
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let result = if removing { uninstall(silent) } else { install(silent) };
    if let Err(error) = result {
        if !silent {
            ask(&format!("Не получилось: {error:#}"), MB_OK | MB_ICONERROR);
        }
        std::process::exit(1);
    }
}

/// Распаковывает программу. Контрольная сумма gzip не даст записать повреждённый файл.
fn unpack() -> std::io::Result<Vec<u8>> {
    let mut app = Vec::new();
    flate2::read::GzDecoder::new(PACKED).read_to_end(&mut app)?;
    Ok(app)
}

fn ask(text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Установка Qvirq"), style | MB_SETFOREGROUND) }
}

fn known(id: &GUID) -> anyhow::Result<PathBuf> {
    unsafe {
        let raw = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?;
        let path = raw.to_string();
        CoTaskMemFree(Some(raw.0.cast()));
        Ok(PathBuf::from(path?))
    }
}

fn folder() -> anyhow::Result<PathBuf> {
    Ok(known(&FOLDERID_LocalAppData)?.join(r"Programs\Qvirq"))
}

fn shortcuts() -> anyhow::Result<[PathBuf; 2]> {
    Ok([known(&FOLDERID_Programs)?.join("Qvirq.lnk"), known(&FOLDERID_Desktop)?.join("Qvirq.lnk")])
}

/// Повторяет запись, пока пользователь не закроет запущенный браузер. false — отменил.
fn retry(silent: bool, mut action: impl FnMut() -> std::io::Result<()>) -> anyhow::Result<bool> {
    loop {
        match action() {
            Ok(()) => return Ok(true),
            // 5 — отказано в доступе, 32 — файл занят: так выглядит работающая программа.
            Err(e) if !silent && matches!(e.raw_os_error(), Some(5 | 32)) => {
                if ask("Qvirq сейчас открыт. Закройте его и нажмите «Повторить».", MB_RETRYCANCEL | MB_ICONWARNING) != IDRETRY {
                    return Ok(false);
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
}

fn install(silent: bool) -> anyhow::Result<()> {
    let dir = folder()?;
    if !silent {
        let text = format!("Установить Qvirq {VERSION}?\n\nПапка: {}\nБудут созданы ярлыки на рабочем столе и в меню «Пуск».", dir.display());
        if ask(&text, MB_YESNO | MB_ICONQUESTION) != IDYES {
            return Ok(());
        }
    }
    fs::create_dir_all(&dir).with_context(|| format!("не создать папку {}", dir.display()))?;
    let exe = dir.join("qvirq.exe");
    let app = unpack().context("установщик повреждён")?;
    if !retry(silent, || fs::write(&exe, &app))? {
        return Ok(());
    }
    let remover = dir.join("uninstall.exe");
    fs::copy(env::current_exe()?, &remover)?;
    for link in shortcuts()? {
        shortcut(&link, &exe).with_context(|| format!("не создать ярлык {}", link.display()))?;
    }

    let remove = format!("\"{}\" /uninstall", remover.display());
    text_value(UNINSTALL, "DisplayName", "Qvirq")?;
    text_value(UNINSTALL, "DisplayVersion", VERSION)?;
    text_value(UNINSTALL, "Publisher", "Qvirq")?;
    text_value(UNINSTALL, "DisplayIcon", &format!("{},0", exe.display()))?;
    text_value(UNINSTALL, "InstallLocation", &dir.display().to_string())?;
    text_value(UNINSTALL, "UninstallString", &remove)?;
    text_value(UNINSTALL, "QuietUninstallString", &format!("{remove} /silent"))?;
    number_value(UNINSTALL, "NoModify", 1)?;
    number_value(UNINSTALL, "NoRepair", 1)?;
    number_value(UNINSTALL, "EstimatedSize", (app.len() / 1024) as u32)?;

    if silent {
        return Ok(());
    }
    if !has_webview() {
        ask("Qvirq установлен, но в Windows нет компонента Microsoft Edge WebView2, без него он не запустится. Его можно скачать с сайта Microsoft.", MB_OK | MB_ICONWARNING);
    } else if ask("Qvirq установлен. Запустить?", MB_YESNO | MB_ICONINFORMATION) == IDYES {
        Command::new(&exe).current_dir(&dir).spawn()?;
    }
    Ok(())
}

fn uninstall(silent: bool) -> anyhow::Result<()> {
    let dir = folder()?;
    if !silent && ask("Удалить Qvirq?\n\nПароли, вкладки и настройки останутся на компьютере.", MB_YESNO | MB_ICONQUESTION) != IDYES {
        return Ok(());
    }
    let exe = dir.join("qvirq.exe");
    if exe.exists() && !retry(silent, || fs::remove_file(&exe))? {
        return Ok(());
    }
    for link in shortcuts()? {
        let _ = fs::remove_file(link);
    }
    delete_tree(UNINSTALL);
    forget_browser(&dir);
    if !silent {
        ask("Qvirq удалён.", MB_OK | MB_ICONINFORMATION);
    }
    // Свой файл программа удалить не может: это делает cmd через пару секунд после выхода.
    let remover = dir.join("uninstall.exe");
    Command::new("cmd")
        .raw_arg(format!("/c ping -n 3 127.0.0.1 >nul & del /q \"{}\" & rmdir \"{}\"", remover.display(), dir.display()))
        .current_dir(env::temp_dir())
        .creation_flags(0x0800_0000) // без окна консоли
        .spawn()?;
    Ok(())
}

/// Убирает регистрацию браузером по умолчанию, только если она вела в удаляемую папку.
fn forget_browser(dir: &Path) {
    let client = r"Software\Clients\StartMenuInternet\Qvirq";
    let command = read_text(HKEY_CURRENT_USER, &format!(r"{client}\shell\open\command"), "");
    if command.is_some_and(|c| c.to_lowercase().contains(&dir.display().to_string().to_lowercase())) {
        delete_tree(client);
        delete_tree(r"Software\Classes\QvirqHTML");
        unsafe {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(r"Software\RegisteredApplications"), &HSTRING::from("Qvirq"));
        }
    }
}

fn shortcut(link: &Path, target: &Path) -> anyhow::Result<()> {
    unsafe {
        let item: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        item.SetPath(&HSTRING::from(target.as_os_str()))?;
        if let Some(dir) = target.parent() {
            item.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        item.cast::<IPersistFile>()?.Save(&HSTRING::from(link.as_os_str()), true)?;
    }
    Ok(())
}

fn value(key: &str, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> anyhow::Result<()> {
    unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), kind.0, Some(data.as_ptr().cast()), data.len() as u32).ok()?;
    }
    Ok(())
}

fn text_value(key: &str, name: &str, text: &str) -> anyhow::Result<()> {
    let data: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    value(key, name, REG_SZ, &data)
}

fn number_value(key: &str, name: &str, number: u32) -> anyhow::Result<()> {
    value(key, name, REG_DWORD, &number.to_le_bytes())
}

fn read_text(root: HKEY, key: &str, name: &str) -> Option<String> {
    let mut data = [0u16; 1024];
    let mut size = size_of_val(&data) as u32;
    unsafe {
        RegGetValueW(root, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(data.as_mut_ptr().cast()), Some(&mut size))
            .ok()
            .ok()?;
        PCWSTR(data.as_ptr()).to_string().ok()
    }
}

fn delete_tree(key: &str) {
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key));
    }
}

fn has_webview() -> bool {
    [
        (HKEY_LOCAL_MACHINE, format!(r"SOFTWARE\WOW6432Node\{WEBVIEW}")),
        (HKEY_LOCAL_MACHINE, format!(r"SOFTWARE\{WEBVIEW}")),
        (HKEY_CURRENT_USER, format!(r"Software\{WEBVIEW}")),
    ]
    .iter()
    .any(|(root, key)| read_text(*root, key, "pv").is_some_and(|v| !v.is_empty() && v != "0.0.0.0"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn packed_program_is_intact() {
        assert_eq!(super::unpack().unwrap(), std::fs::read(env!("QVIRQ_EXE")).unwrap());
    }
}
