//! Журнал ошибок: если браузер или вкладка упали, причина остаётся в файле.
//! Адреса и названия страниц сюда не пишутся.

use std::{fs, io::Write, path::{Path, PathBuf}, sync::OnceLock};

use windows::Win32::System::SystemInformation::GetLocalTime;

static FILE: OnceLock<PathBuf> = OnceLock::new();
const LIMIT: u64 = 256 * 1024;

/// Запоминает, куда писать, и перехватывает падения.
pub fn install(dir: &Path) {
    let _ = FILE.set(dir.join("errors.log"));
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        write(&format!("падение: {info}"));
        previous(info);
    }));
}

pub fn write(text: &str) {
    let Some(file) = FILE.get() else { return };
    // Старые записи не копятся без конца.
    if fs::metadata(file).is_ok_and(|m| m.len() > LIMIT) {
        let _ = fs::remove_file(file);
    }
    let t = unsafe { GetLocalTime() };
    if let Ok(mut out) = fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = writeln!(
            out,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02} Qvirq {}: {text}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, env!("CARGO_PKG_VERSION"),
        );
    }
}

/// Файл журнала, если в нём уже что-то есть.
pub fn file() -> Option<&'static Path> {
    FILE.get().filter(|f| f.is_file()).map(PathBuf::as_path)
}
