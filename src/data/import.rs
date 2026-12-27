//! Перенос из Opera GX. Читает профиль того же пользователя Windows, ничего в нём не меняет
//! и никуда не отправляет.

use std::{collections::HashMap, fs, path::{Path, PathBuf}};

use aes_gcm::{Aes256Gcm, Key, KeyInit, Nonce, aead::Aead};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::store::{Bookmark, Login, SavedTab, Visit, unprotect};

#[derive(Deserialize, Clone, Copy, Default, Debug)]
#[serde(default)]
pub struct Wanted {
    pub passwords: bool,
    pub tabs: bool,
    pub bookmarks: bool,
    pub history: bool,
    pub cookies: bool,
}

#[derive(Default)]
pub struct Cookie {
    pub domain: String,
    pub name: String,
    pub value: String,
    pub path: String,
    /// Unix-время; None — сеансовая кука.
    pub expires: Option<f64>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: i64,
}

#[derive(Default)]
pub struct Imported {
    pub logins: Vec<Login>,
    pub tabs: Vec<SavedTab>,
    pub bookmarks: Vec<Bookmark>,
    pub history: Vec<Visit>,
    pub cookies: Vec<Cookie>,
    /// Значки сайтов из Opera: домен -> data:-адрес.
    pub icons: HashMap<String, String>,
    /// Что не получилось и почему.
    pub problems: Vec<String>,
}

pub fn default_profile() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("APPDATA")?).join(r"Opera Software\Opera GX Stable");
    dir.is_dir().then_some(dir)
}

/// В новых версиях данные лежат в `Default`, в старых — прямо в корне профиля.
fn data_dir(root: &Path) -> PathBuf {
    let d = root.join("Default");
    if d.is_dir() { d } else { root.to_path_buf() }
}

pub fn run(root: &Path, wanted: Wanted) -> Imported {
    let mut out = Imported::default();
    let data = data_dir(root);
    let key = if wanted.passwords || wanted.cookies {
        match master_key(root) {
            Ok(k) => Some(k),
            Err(e) => {
                out.problems.push(format!("Ключ шифрования Opera не прочитан: {e}"));
                None
            }
        }
    } else {
        None
    };
    if let (true, Some(key)) = (wanted.passwords, key.as_ref()) {
        match logins(&data.join("Login Data"), key) {
            Ok((list, skipped)) => {
                out.logins = list;
                if skipped > 0 {
                    out.problems.push(format!("Паролей не удалось расшифровать: {skipped}"));
                }
            }
            Err(e) => out.problems.push(format!("Пароли: {}", explain(&e))),
        }
    }
    if let (true, Some(key)) = (wanted.cookies, key.as_ref()) {
        let mut path = data.join(r"Network\Cookies");
        if !path.exists() {
            path = data.join("Cookies");
        }
        match cookies(&path, key) {
            Ok((list, skipped)) => {
                out.cookies = list;
                if skipped > 0 {
                    out.problems.push(format!("Куки не расшифрованы: {skipped}, на этих сайтах войдите заново"));
                }
            }
            Err(e) => out.problems.push(format!("Куки (входы на сайтах): {}", explain(&e))),
        }
    }
    if wanted.bookmarks {
        match bookmarks(&data.join("Bookmarks")) {
            Ok(list) => {
                out.icons = icons(&data.join("Favicons"), &list);
                out.bookmarks = list;
            }
            Err(e) => out.problems.push(format!("Закладки: {}", explain(&e))),
        }
    }
    if wanted.history {
        match history(&data.join("History")) {
            Ok(list) => out.history = list,
            Err(e) => out.problems.push(format!("История: {}", explain(&e))),
        }
    }
    if wanted.tabs {
        match tabs(&data.join("Sessions")) {
            Ok(list) => out.tabs = list,
            Err(e) => out.problems.push(format!("Вкладки: {}", explain(&e))),
        }
    }
    out
}

fn explain(e: &anyhow::Error) -> String {
    let text = format!("{e:#}");
    let locked = e.chain().any(|c| {
        c.downcast_ref::<std::io::Error>().is_some_and(|io| matches!(io.raw_os_error(), Some(32 | 33)))
    }) || text.contains("unable to open database")
        || text.contains("locked");
    if locked { "файл занят. Полностью закройте Opera GX и повторите".into() } else { text }
}

fn master_key(root: &Path) -> anyhow::Result<[u8; 32]> {
    let state: serde_json::Value = serde_json::from_slice(&fs::read(root.join("Local State"))?)?;
    let b64 = state["os_crypt"]["encrypted_key"].as_str().ok_or_else(|| anyhow::anyhow!("ключа нет в Local State"))?;
    let raw = BASE64_STANDARD.decode(b64)?;
    let sealed = raw.strip_prefix(b"DPAPI").ok_or_else(|| anyhow::anyhow!("неизвестный формат ключа"))?;
    Ok(unprotect(sealed)?.try_into().map_err(|_| anyhow::anyhow!("неверная длина ключа"))?)
}

/// Значения Chromium: "v10" + nonce(12) + шифртекст AES-256-GCM; совсем старые — чистый DPAPI.
fn decrypt(key: &[u8; 32], blob: &[u8]) -> Option<Vec<u8>> {
    match blob.get(..3) {
        Some(b"v10" | b"v11") => {
            let nonce = Nonce::try_from(blob.get(3..15)?).ok()?;
            Aes256Gcm::new(&Key::<Aes256Gcm>::from(*key)).decrypt(&nonce, &blob[15..]).ok()
        }
        // v20 привязан к самому приложению Opera, его чужая программа открыть не может.
        Some(b"v20") => None,
        _ => unprotect(blob).ok(),
    }
}

/// Только чтение и без блокировок: работает, даже когда Opera запущена.
fn open(path: &Path) -> anyhow::Result<Connection> {
    // Отсутствие доступа лучше показать настоящей ошибкой Windows, а не ошибкой SQLite.
    fs::File::open(path)?;
    let url = url::Url::from_file_path(path).map_err(|_| anyhow::anyhow!("плохой путь"))?;
    Ok(Connection::open_with_flags(
        format!("{url}?immutable=1"),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?)
}

fn logins(path: &Path, key: &[u8; 32]) -> anyhow::Result<(Vec<Login>, usize)> {
    let db = open(path)?;
    let mut q = db.prepare("SELECT origin_url, username_value, password_value FROM logins WHERE blacklisted_by_user = 0")?;
    let rows = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Vec<u8>>(2)?)))?;
    let (mut out, mut skipped) = (Vec::new(), 0);
    for row in rows {
        let (url, username, blob) = row?;
        if blob.is_empty() {
            continue;
        }
        match (origin(&url), decrypt(key, &blob).and_then(|b| String::from_utf8(b).ok())) {
            (Some(origin), Some(password)) => out.push(Login { origin, username, password }),
            (None, Some(_)) => {} // android:// и подобное — в браузере не пригодится
            (_, None) => skipped += 1,
        }
    }
    Ok((out, skipped))
}

pub fn host_of(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    Some(u.host_str()?.trim_start_matches("www.").to_string())
}

pub fn origin(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    matches!(u.scheme(), "http" | "https").then(|| u.origin().ascii_serialization())
}

fn cookies(path: &Path, key: &[u8; 32]) -> anyhow::Result<(Vec<Cookie>, usize)> {
    let db = open(path)?;
    let mut q = db.prepare(
        "SELECT host_key, name, value, encrypted_value, path, expires_utc, is_secure, is_httponly, samesite, top_frame_site_key FROM cookies",
    )?;
    let mut rows = q.query([])?;
    let (mut out, mut skipped) = (Vec::new(), 0);
    while let Some(r) = rows.next()? {
        // Секционированные куки без своего раздела стали бы обычными — пропускаем.
        if !r.get::<_, String>(9)?.is_empty() {
            continue;
        }
        let domain: String = r.get(0)?;
        let mut value: String = r.get(2)?;
        let blob: Vec<u8> = r.get(3)?;
        if !blob.is_empty() {
            let Some(mut plain) = decrypt(key, &blob) else {
                skipped += 1;
                continue;
            };
            // С версии базы 24 перед значением лежит SHA-256 домена.
            if plain.starts_with(&Sha256::digest(domain.as_bytes())) {
                plain.drain(..32);
            }
            let Ok(text) = String::from_utf8(plain) else {
                skipped += 1;
                continue;
            };
            value = text;
        }
        let expires: i64 = r.get(5)?;
        out.push(Cookie {
            domain,
            name: r.get(1)?,
            value,
            path: r.get(4)?,
            expires: (expires > 0).then(|| unix_time(expires)),
            secure: r.get(6)?,
            http_only: r.get(7)?,
            same_site: r.get(8)?,
        });
    }
    Ok((out, skipped))
}

/// Chromium считает микросекунды с 1601 года.
fn unix_time(chrome: i64) -> f64 {
    chrome as f64 / 1e6 - 11_644_473_600.0
}

fn bookmarks(path: &Path) -> anyhow::Result<Vec<Bookmark>> {
    fn walk(node: &serde_json::Value, folder: &str, out: &mut Vec<Bookmark>) {
        if let Some(url) = node["url"].as_str() {
            if url.starts_with("http") {
                let title = node["name"].as_str().filter(|s| !s.is_empty()).unwrap_or(url);
                out.push(Bookmark { title: title.into(), url: url.into(), folder: folder.into() });
            }
        } else if let Some(children) = node["children"].as_array() {
            let name = node["name"].as_str().unwrap_or(folder);
            children.iter().for_each(|c| walk(c, name, out));
        } else if let Some(map) = node.as_object() {
            map.values().filter(|v| v.is_object()).for_each(|v| walk(v, folder, out));
        }
    }
    let json: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
    let mut out = Vec::new();
    walk(&json["roots"], "", &mut out);
    Ok(out)
}

/// Значки только для сайтов из закладок. Не получилось — не беда, будет буква вместо значка.
fn icons(path: &Path, bookmarks: &[Bookmark]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(db) = open(path) else { return out };
    let Ok(mut q) = db.prepare(
        "SELECT b.image_data FROM icon_mapping m JOIN favicon_bitmaps b ON b.icon_id = m.icon_id
         WHERE m.page_url >= ?1 AND m.page_url < ?2 AND length(b.image_data) < 20000 ORDER BY b.width DESC LIMIT 1",
    ) else {
        return out;
    };
    for b in bookmarks {
        let (Some(host), Some(origin)) = (host_of(&b.url), origin(&b.url)) else { continue };
        if let Ok(png) = q.query_row([format!("{origin}/"), format!("{origin}0")], |r| r.get::<_, Vec<u8>>(0)) {
            out.insert(host, format!("data:image/png;base64,{}", BASE64_STANDARD.encode(png)));
        }
    }
    out
}

fn history(path: &Path) -> anyhow::Result<Vec<Visit>> {
    let db = open(path)?;
    let mut q = db.prepare(
        "SELECT title, url, last_visit_time FROM urls WHERE hidden = 0 ORDER BY last_visit_time DESC LIMIT ?1",
    )?;
    let rows = q.query_map([crate::store::HISTORY_LIMIT as i64], |r| {
        Ok(Visit { title: r.get(0)?, url: r.get(1)?, at: unix_time(r.get(2)?).max(0.0) as u64 })
    })?;
    Ok(rows.filter_map(Result::ok).filter(|v| v.url.starts_with("http")).collect())
}

fn tabs(dir: &Path) -> anyhow::Result<Vec<SavedTab>> {
    let mut files: Vec<(u64, PathBuf)> = fs::read_dir(dir)?
        .flatten()
        .filter_map(|e| {
            let stamp = e.file_name().to_str()?.strip_prefix("Session_")?.parse().ok()?;
            Some((stamp, e.path()))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in &files {
        // Самый свежий файл нельзя прочитать, пока Opera открыта. Старый сеанс молча не подставляем.
        let bytes = fs::read(path)?;
        let tabs = parse_session(&bytes);
        if !tabs.is_empty() {
            return Ok(tabs);
        }
    }
    Ok(Vec::new())
}

#[derive(Default)]
struct Tab {
    window: i32,
    position: i32,
    selected: i32,
    pages: HashMap<i32, (String, String)>,
}

/// Формат SNSS: заголовок 8 байт, дальше команды «u16 длина, u8 тип, данные».
pub fn parse_session(bytes: &[u8]) -> Vec<SavedTab> {
    if !bytes.starts_with(b"SNSS") {
        return Vec::new();
    }
    let int = |d: &[u8], at: usize| d.get(at..at + 4).map(|b| i32::from_le_bytes(b.try_into().unwrap()));
    let mut tabs: HashMap<i32, Tab> = HashMap::new();
    let mut closed_windows = Vec::new();
    let mut pos = 8;
    while pos + 3 <= bytes.len() {
        let size = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        if size == 0 || pos + 2 + size > bytes.len() {
            break;
        }
        let id = bytes[pos + 2];
        let d = &bytes[pos + 3..pos + 2 + size];
        pos += 2 + size;
        let pair = || Some((int(d, 0)?, int(d, 4)?));
        match id {
            0 => {
                if let Some((window, tab)) = pair() {
                    tabs.entry(tab).or_default().window = window;
                }
            }
            2 => {
                if let Some((tab, index)) = pair() {
                    tabs.entry(tab).or_default().position = index;
                }
            }
            6 => {
                if let Some((tab, index, url, title)) = navigation(d) {
                    tabs.entry(tab).or_default().pages.insert(index, (url, title));
                }
            }
            7 => {
                if let Some((tab, index)) = pair() {
                    tabs.entry(tab).or_default().selected = index;
                }
            }
            16 => {
                if let Some(tab) = int(d, 0) {
                    tabs.remove(&tab);
                }
            }
            17 => closed_windows.extend(int(d, 0)),
            _ => {}
        }
    }
    let mut list: Vec<(i32, Tab)> = tabs.into_iter().filter(|(_, t)| !closed_windows.contains(&t.window)).collect();
    list.sort_by_key(|(id, t)| (t.window, t.position, *id));
    list.into_iter()
        .filter_map(|(_, mut t)| {
            let index = if t.pages.contains_key(&t.selected) { t.selected } else { *t.pages.keys().max()? };
            let (url, title) = t.pages.remove(&index)?;
            url.starts_with("http").then_some(SavedTab { url, title, pinned: false })
        })
        .collect()
}

/// Pickle: u32 длина, затем поля с выравниванием по 4 байта.
fn navigation(d: &[u8]) -> Option<(i32, i32, String, String)> {
    let mut at = 4usize;
    let mut take = |len: usize| {
        let field = d.get(at..at.checked_add(len)?)?;
        at += len.checked_add(3)? & !3;
        Some(field)
    };
    let int = |b: &[u8]| i32::from_le_bytes(b.try_into().unwrap());
    let tab = int(take(4)?);
    let index = int(take(4)?);
    let url_len = usize::try_from(int(take(4)?)).ok()?;
    let url = String::from_utf8_lossy(take(url_len)?).into_owned();
    let title_len = usize::try_from(int(take(4)?)).ok()?;
    let title: Vec<u16> = take(title_len.checked_mul(2)?)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    Some((tab, index, url, String::from_utf16_lossy(&title)))
}

/// Поддельный профиль с известными значениями — для тестов и ручной проверки без настоящих паролей.
#[cfg(test)]
pub mod fake {
    use super::*;
    use crate::store::protect;

    pub fn session(tabs: &[(&str, &str)]) -> Vec<u8> {
        let mut out = b"SNSS\x03\0\0\0".to_vec();
        let mut cmd = |id: u8, data: &[u8]| {
            out.extend_from_slice(&((data.len() + 1) as u16).to_le_bytes());
            out.push(id);
            out.extend_from_slice(data);
        };
        let pair = |a: i32, b: i32| [a.to_le_bytes(), b.to_le_bytes()].concat();
        for (i, (url, title)) in tabs.iter().enumerate() {
            let id = 100 + i as i32;
            cmd(0, &pair(1, id));
            cmd(2, &pair(id, i as i32));
            let mut p = pair(id, 0);
            p.extend_from_slice(&(url.len() as i32).to_le_bytes());
            p.extend_from_slice(url.as_bytes());
            p.resize(p.len().next_multiple_of(4), 0);
            let wide: Vec<u16> = title.encode_utf16().collect();
            p.extend_from_slice(&(wide.len() as i32).to_le_bytes());
            wide.iter().for_each(|c| p.extend_from_slice(&c.to_le_bytes()));
            p.resize(p.len().next_multiple_of(4), 0);
            cmd(6, &[(p.len() as u32).to_le_bytes().to_vec(), p].concat());
            cmd(7, &pair(id, 0));
        }
        out
    }

    pub fn profile(root: &Path, base: &str) {
        let key = [7u8; 32];
        let seal = |plain: &[u8]| {
            let nonce = [3u8; 12];
            let cipher = Aes256Gcm::new(&Key::<Aes256Gcm>::from(key));
            let mut v = b"v10".to_vec();
            v.extend_from_slice(&nonce);
            v.extend(cipher.encrypt(&Nonce::from(nonce), plain).unwrap());
            v
        };
        let data = root.join("Default");
        fs::create_dir_all(data.join("Network")).unwrap();
        fs::create_dir_all(data.join("Sessions")).unwrap();
        let sealed_key = BASE64_STANDARD.encode([b"DPAPI".to_vec(), protect(&key).unwrap()].concat());
        fs::write(root.join("Local State"), format!(r#"{{"os_crypt":{{"encrypted_key":"{sealed_key}"}}}}"#)).unwrap();

        let db = Connection::open(data.join("Login Data")).unwrap();
        db.execute_batch("CREATE TABLE logins(origin_url TEXT, username_value TEXT, password_value BLOB, blacklisted_by_user INT)").unwrap();
        db.execute("INSERT INTO logins VALUES(?1,'tester',?2,0)", rusqlite::params![format!("{base}/login"), seal(b"test-password-1")]).unwrap();

        let db = Connection::open(data.join(r"Network\Cookies")).unwrap();
        db.execute_batch("CREATE TABLE cookies(host_key TEXT, name TEXT, value TEXT, encrypted_value BLOB, path TEXT, expires_utc INT, is_secure INT, is_httponly INT, samesite INT, top_frame_site_key TEXT)").unwrap();
        let mut plain = Sha256::digest(b"127.0.0.1").to_vec();
        plain.extend_from_slice(b"cookie-from-opera");
        db.execute("INSERT INTO cookies VALUES('127.0.0.1','imported','',?1,'/',20000000000000000,0,0,-1,'')", [seal(&plain)]).unwrap();

        let db = Connection::open(data.join("History")).unwrap();
        db.execute_batch("CREATE TABLE urls(title TEXT, url TEXT, last_visit_time INT, hidden INT)").unwrap();
        db.execute("INSERT INTO urls VALUES('Из истории Opera',?1,13400000000000000,0)", [format!("{base}/seen")]).unwrap();

        fs::write(data.join("Bookmarks"), format!(r#"{{"roots":{{"bookmark_bar":{{"name":"Панель","type":"folder","children":[{{"name":"Закладка из Opera","url":"{base}/marked"}}]}}}}}}"#)).unwrap();
        fs::write(data.join(r"Sessions\Session_2"), session(&[(&format!("{base}/one"), "Первая вкладка"), (&format!("{base}/two"), "Вторая")])).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_everything_from_a_profile() {
        let root = std::env::temp_dir().join(format!("strizh-import-{}", std::process::id()));
        fake::profile(&root, "http://127.0.0.1:8765");
        let got = run(&root, Wanted { passwords: true, tabs: true, bookmarks: true, history: true, cookies: true });
        assert!(got.problems.is_empty(), "{:?}", got.problems);
        assert_eq!(got.logins, [Login { origin: "http://127.0.0.1:8765".into(), username: "tester".into(), password: "test-password-1".into() }]);
        assert_eq!(got.cookies.len(), 1);
        assert_eq!(got.cookies[0].value, "cookie-from-opera");
        assert_eq!(got.bookmarks[0].title, "Закладка из Opera");
        assert_eq!(got.history.len(), 1);
        assert_eq!(got.tabs.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["Первая вкладка", "Вторая"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn closed_tabs_and_garbage_are_ignored() {
        let mut bytes = fake::session(&[("https://a.test/", "A"), ("https://b.test/", "B")]);
        bytes.extend_from_slice(&[13, 0, 16]);
        bytes.extend_from_slice(&100i32.to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&[0xff, 0xff, 6]); // обрезанная команда
        let tabs = parse_session(&bytes);
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].title, "B");
        assert!(parse_session(b"not a session").is_empty());
    }

    /// Только счётчики: настоящие значения нигде не печатаются.
    #[test]
    #[ignore]
    fn real_profile_session_format() {
        let dir = data_dir(&default_profile().unwrap()).join("Sessions");
        for e in fs::read_dir(dir).unwrap().flatten() {
            match fs::read(e.path()) {
                Ok(b) => println!("{:?}: вкладок {}", e.file_name(), parse_session(&b).len()),
                Err(err) => println!("{:?}: {err}", e.file_name()),
            }
        }
    }
}

#[cfg(test)]
mod manual {
    /// Для ручной проверки: `STRIZH_FAKE=папка cargo test write_fake_profile -- --ignored`.
    #[test]
    #[ignore]
    fn write_fake_profile() {
        let root = std::path::PathBuf::from(std::env::var_os("STRIZH_FAKE").expect("STRIZH_FAKE"));
        super::fake::profile(&root, "http://127.0.0.1:8765");
    }
}
