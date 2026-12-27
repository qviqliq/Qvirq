//! Расширения Chromium: загрузка из Chrome Web Store или с диска, распаковка и подключение.

use std::{
    io::{Cursor, Read},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use webview2_com::{
    BrowserExtensionEnableCompletedHandler, BrowserExtensionRemoveCompletedHandler,
    Microsoft::Web::WebView2::Win32::*, ProfileAddBrowserExtensionCompletedHandler,
    ProfileGetBrowserExtensionsCompletedHandler, take_pwstr,
};
use windows_core::{BOOL, HSTRING, Interface, PWSTR};
use wry::{WebView, WebViewExtWindows};

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Info {
    pub id: String,
    pub name: String,
    pub enabled: bool,
}

/// Номер расширения из ссылки Chrome Web Store или введённый сам по себе.
pub fn store_id(input: &str) -> Option<&str> {
    input
        .split(['/', '?', '#', '&', '='])
        .map(str::trim)
        .find(|s| s.len() == 32 && s.bytes().all(|b| (b'a'..=b'p').contains(&b)))
}

pub fn download(agent: &ureq::Agent, id: &str) -> Result<Vec<u8>, String> {
    let url = format!(
        "https://clients2.google.com/service/update2/crx?response=redirect&prodversion=140.0.0.0&acceptformat=crx2,crx3&x=id%3D{id}%26uc"
    );
    let mut response = agent.get(&url).call().map_err(|e| format!("Расширение не скачалось: {e}"))?;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(200 << 20)
        .read_to_vec()
        .map_err(|e| format!("Расширение не скачалось: {e}"))?;
    if bytes.is_empty() {
        return Err("Магазин не отдал файл этого расширения".into());
    }
    Ok(bytes)
}

/// ZIP внутри CRX начинается после заголовка с подписью. Обычный ZIP возвращается как есть.
fn zip_part(bytes: &[u8]) -> Option<&[u8]> {
    if !bytes.starts_with(b"Cr24") {
        return Some(bytes);
    }
    let number = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize);
    let start = match number(4)? {
        2 => 16 + number(8)? + number(12)?,
        3 => 12 + number(8)?,
        _ => return None,
    };
    bytes.get(start..)
}

pub fn unpack(bytes: &[u8], to: &Path) -> Result<(), String> {
    let damaged = |_| "Это не файл расширения (.crx или .zip)".to_string();
    let body = zip_part(bytes).ok_or("Файл расширения повреждён")?;
    let mut archive = zip::ZipArchive::new(Cursor::new(body)).map_err(damaged)?;
    let _ = std::fs::remove_dir_all(to);
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(damaged)?;
        // enclosed_name не даёт файлу из архива выйти за пределы папки.
        let Some(name) = file.enclosed_name() else { continue };
        // Служебную папку магазина движок не принимает.
        if name.starts_with("_metadata") {
            continue;
        }
        let path = to.join(name);
        if file.is_dir() {
            std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut data = Vec::new();
        file.read_to_end(&mut data).map_err(|e| e.to_string())?;
        std::fs::write(path, data).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn manifest(dir: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(dir.join("manifest.json")).ok()?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

/// Название, в том числе вида __MSG_имя__ из файлов перевода.
pub fn title(dir: &Path, manifest: &Value) -> String {
    let raw = manifest["name"].as_str().unwrap_or("Расширение");
    let Some(key) = raw.strip_prefix("__MSG_").and_then(|r| r.strip_suffix("__")) else { return raw.into() };
    let default = manifest["default_locale"].as_str().unwrap_or("en");
    for locale in ["ru", default, "en"] {
        let Ok(text) = std::fs::read_to_string(dir.join("_locales").join(locale).join("messages.json")) else { continue };
        let Ok(Value::Object(map)) = serde_json::from_str(text.trim_start_matches('\u{feff}')) else { continue };
        if let Some(found) = map.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).and_then(|(_, v)| v["message"].as_str()) {
            return found.into();
        }
    }
    raw.into()
}

pub fn permissions(manifest: &Value) -> Vec<String> {
    let mut all: Vec<String> = ["permissions", "host_permissions"]
        .iter()
        .flat_map(|k| manifest[*k].as_array().into_iter().flatten())
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    for script in manifest["content_scripts"].as_array().into_iter().flatten() {
        all.extend(script["matches"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)));
    }
    all.sort();
    all.dedup();
    all
}

/// Страница расширения, которую можно открыть вкладкой. Настройки важнее всплывающего
/// окна: во вкладке оно не знает, про какой сайт его спрашивают.
pub fn page(manifest: &Value) -> Option<String> {
    [
        &manifest["options_ui"]["page"],
        &manifest["options_page"],
        &manifest["action"]["default_popup"],
        &manifest["browser_action"]["default_popup"],
    ]
    .iter()
    .find_map(|v| v.as_str())
    .map(|p| p.trim_start_matches('/').to_string())
}

fn profile(view: &WebView) -> windows_core::Result<ICoreWebView2Profile7> {
    unsafe { view.webview().cast::<ICoreWebView2_13>()?.Profile()?.cast() }
}

fn read(e: &ICoreWebView2BrowserExtension) -> Info {
    unsafe {
        let mut id = PWSTR::null();
        let mut name = PWSTR::null();
        let mut enabled = BOOL::default();
        let _ = e.Id(&mut id);
        let _ = e.Name(&mut name);
        let _ = e.IsEnabled(&mut enabled);
        Info { id: take_pwstr(id), name: take_pwstr(name), enabled: enabled.as_bool() }
    }
}

fn each(view: &WebView, f: impl FnOnce(Vec<ICoreWebView2BrowserExtension>) + 'static) {
    let Ok(profile) = profile(view) else { return };
    let done = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |_, list| {
        let mut found = Vec::new();
        if let Some(list) = list {
            let mut count = 0;
            unsafe {
                list.Count(&mut count)?;
                for i in 0..count {
                    found.push(list.GetValueAtIndex(i)?);
                }
            }
        }
        f(found);
        Ok(())
    }));
    unsafe {
        let _ = profile.GetBrowserExtensions(&done);
    }
}

pub fn list(view: &WebView, done: impl FnOnce(Vec<Info>) + 'static) {
    each(view, move |found| done(found.iter().map(read).collect()));
}

pub fn add(view: &WebView, dir: &Path, done: impl FnOnce(Result<Info, String>) + 'static) {
    let Ok(profile) = profile(view) else { return done(Err("Этой версии движка расширения не поддерживаются".into())) };
    let handler = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |result, extension| {
        done(match (result, extension) {
            (Ok(()), Some(e)) => Ok(read(&e)),
            (Err(e), _) => Err(format!("Движок не принял расширение: {e}")),
            _ => Err("Движок не принял расширение".into()),
        });
        Ok(())
    }));
    unsafe {
        let _ = profile.AddBrowserExtension(&HSTRING::from(dir.as_os_str()), &handler);
    }
}

pub fn enable(view: &WebView, id: String, on: bool, done: impl FnOnce() + 'static) {
    each(view, move |found| {
        if let Some(e) = found.iter().find(|e| read(e).id == id) {
            let handler = BrowserExtensionEnableCompletedHandler::create(Box::new(move |_| {
                done();
                Ok(())
            }));
            unsafe {
                let _ = e.Enable(on, &handler);
            }
        }
    });
}

pub fn remove(view: &WebView, id: String, done: impl FnOnce() + 'static) {
    each(view, move |found| {
        if let Some(e) = found.iter().find(|e| read(e).id == id) {
            let handler = BrowserExtensionRemoveCompletedHandler::create(Box::new(move |_| {
                done();
                Ok(())
            }));
            unsafe {
                let _ = e.Remove(&handler);
            }
        }
    });
}

/// Папка, куда кладётся распакованное расширение.
pub fn folder(data: &Path, name: &str) -> PathBuf {
    let safe: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).take(40).collect();
    data.join("extensions").join(if safe.is_empty() { "extension".into() } else { safe })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_from_store_link_and_crx_header() {
        let id = "cjpalhdlnbpafiamejdnhcphjbkeiagm";
        assert_eq!(store_id(&format!("https://chromewebstore.google.com/detail/ublock/{id}?hl=ru")), Some(id));
        assert_eq!(store_id(id), Some(id));
        assert_eq!(store_id("https://example.com/"), None);
        let crx = [b"Cr24".as_slice(), &3u32.to_le_bytes(), &2u32.to_le_bytes(), &[0, 0], b"PK"].concat();
        assert_eq!(zip_part(&crx), Some(b"PK".as_slice()));
    }
}
