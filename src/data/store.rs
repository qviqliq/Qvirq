//! Всё, что браузер хранит на диске. Пароли шифруются DPAPI под учётной записью Windows.

use std::{fs, path::{Path, PathBuf}};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use windows::Win32::{
    Foundation::{HLOCAL, LocalFree},
    Security::Cryptography::{CRYPT_INTEGER_BLOB, CryptProtectData, CryptUnprotectData},
};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub block_ads: bool,
    pub block_trackers: bool,
    /// "off" | "warp" | "custom"
    pub vpn: String,
    /// Последний включённый режим, чтобы кнопка VPN знала, что включать.
    pub vpn_preferred: String,
    pub vpn_custom: String,
    /// Сайты, на которых блокировка выключена.
    pub allowed_sites: Vec<String>,
    /// "google" | "yandex" | "duckduckgo" | "bing"
    pub search: String,

    // Внешний вид
    /// Название цветовой темы или "custom" (тогда берётся `hue`).
    pub theme: String,
    pub hue: u16,
    /// "system" | "light" | "dark"
    pub mode: String,
    pub wallpaper: String,
    /// Растёт при каждой новой своей картинке, чтобы интерфейс не показывал старую из кэша.
    pub wallpaper_version: u32,
    /// Имя файла живых обоев в папке live.
    pub live_file: String,
    pub bookmarks_bar: bool,
    pub sidebar: bool,
    pub side_bookmarks: bool,
    pub bar_all: bool,
    pub style: String,
    pub key_sounds: bool,
    pub key_volume: u32,
    /// Звуки открытия и закрытия вкладки.
    pub tab_sounds: bool,
    pub tab_volume: u32,
    /// Уступать процессор игре на весь экран.
    pub game_mode: bool,
    pub wallpaper_dir: String,
    pub check_updates: bool,
    /// Часто посещаемые сайты на начальной странице.
    pub show_top: bool,
    /// Тема «жидкое стекло» и её ползунки, 0–100.
    pub glass: bool,
    pub glass_desktop: bool,
    pub glass_frost: u8,
    pub glass_tint: u8,
    pub glass_refraction: u8,
    pub glass_saturation: u8,
    pub glass_surface: u8,
    pub home_button: bool,
    pub home_page: String,
    pub show_shortcuts: bool,
    /// Названия на ярлыках и увеличенные ярлыки.
    pub tile_titles: bool,
    pub big_tiles: bool,
    /// Лента новостей на начальной странице. Выключена, пока не попросят: это запросы наружу.
    pub news: bool,
    pub shortcuts: Vec<Shortcut>,

    /// "restore" | "newtab" | "home"
    pub startup: String,
    pub zoom: u16,
    /// Через сколько минут без внимания вкладка засыпает. 0 — никогда.
    pub sleep_minutes: u32,
    pub download_dir: String,
    pub ask_download: bool,
    pub offer_passwords: bool,
    pub autofill_passwords: bool,
    pub form_autofill: bool,
    pub do_not_track: bool,
    pub smartscreen: bool,
    /// "off" | "basic" | "balanced" | "strict"
    pub tracking: String,
    pub javascript: bool,
    pub clear_on_start: bool,
    pub hardware_acceleration: bool,
    /// "ask" | "allow" | "block"
    pub camera: String,
    pub microphone: String,
    pub location: String,
    pub notifications: String,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Shortcut {
    pub title: String,
    pub url: String,
    /// "" — цвет подбирается по адресу; "white", "black" или оттенок 0..359.
    #[serde(default)]
    pub color: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            block_ads: true,
            block_trackers: true,
            vpn: "off".into(),
            vpn_preferred: "warp".into(),
            vpn_custom: String::new(),
            allowed_sites: Vec::new(),
            search: "google".into(),
            theme: "grape".into(),
            hue: 315,
            mode: "dark".into(),
            wallpaper: "none".into(),
            wallpaper_version: 0,
            live_file: String::new(),
            bookmarks_bar: true,
            sidebar: true,
            side_bookmarks: false,
            bar_all: false,
            style: "gx".into(),
            key_sounds: true,
            key_volume: 40,
            tab_sounds: true,
            tab_volume: 40,
            game_mode: true,
            wallpaper_dir: String::new(),
            check_updates: true,
            show_top: true,
            glass: false,
            glass_desktop: false,
            glass_frost: 57,
            glass_tint: 59,
            glass_refraction: 67,
            glass_saturation: 67,
            glass_surface: 100,
            home_button: false,
            home_page: String::new(),
            show_shortcuts: true,
            tile_titles: true,
            big_tiles: false,
            news: false,
            shortcuts: Vec::new(),
            startup: "restore".into(),
            zoom: 100,
            sleep_minutes: 30,
            download_dir: String::new(),
            ask_download: false,
            offer_passwords: true,
            autofill_passwords: true,
            form_autofill: true,
            do_not_track: false,
            smartscreen: true,
            tracking: "balanced".into(),
            javascript: true,
            clear_on_start: false,
            hardware_acceleration: true,
            camera: "ask".into(),
            microphone: "ask".into(),
            location: "ask".into(),
            notifications: "ask".into(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub folder: String,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Visit {
    pub title: String,
    pub url: String,
    /// Unix-время, секунды.
    pub at: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct SavedTab {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Session {
    pub tabs: Vec<SavedTab>,
    pub active: usize,
    pub blocked_total: u64,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Login {
    pub origin: String,
    pub username: String,
    pub password: String,
}

pub const HISTORY_LIMIT: usize = 20_000;

pub struct Store {
    pub dir: PathBuf,
}

impl Store {
    pub fn open() -> anyhow::Result<Self> {
        let dir = match std::env::var_os("STRIZH_DATA") {
            Some(d) => PathBuf::from(d),
            None => PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or_else(|| anyhow::anyhow!("нет LOCALAPPDATA"))?)
                // Прежнее название: папку не переименовываем, чтобы не потерять сохранённое.
                .join("Strizh"),
        };
        fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }

    pub fn load<T: DeserializeOwned + Default>(&self, name: &str) -> T {
        let path = self.dir.join(name);
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                // Не затираем повреждённый файл молча.
                let _ = fs::rename(&path, path.with_extension("broken"));
                T::default()
            }),
            Err(_) => T::default(),
        }
    }

    pub fn save<T: Serialize>(&self, name: &str, value: &T) {
        if let Ok(bytes) = serde_json::to_vec(value) {
            if let Err(e) = write_atomic(&self.dir.join(name), &bytes) {
                eprintln!("не удалось записать {name}: {e}");
            }
        }
    }

    /// Ошибка чтения сейфа не должна превращаться в пустой сейф, который потом перезапишет настоящий.
    pub fn load_logins(&self) -> anyhow::Result<Vec<Login>> {
        let path = self.dir.join("vault.bin");
        if !path.exists() {
            return Ok(Vec::new());
        }
        Ok(serde_json::from_slice(&unprotect(&fs::read(path)?)?)?)
    }

    pub fn save_logins(&self, logins: &[Login]) -> anyhow::Result<()> {
        write_atomic(&self.dir.join("vault.bin"), &protect(&serde_json::to_vec(logins)?)?)?;
        Ok(())
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(tmp, path)
}

fn dpapi(data: &[u8], encrypt: bool) -> anyhow::Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if encrypt {
            CryptProtectData(&input, None, None, None, None, 0, &mut out)?;
        } else {
            CryptUnprotectData(&input, None, None, None, None, 0, &mut out)?;
        }
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(out.pbData.cast())));
        Ok(result)
    }
}

pub fn protect(data: &[u8]) -> anyhow::Result<Vec<u8>> {
    dpapi(data, true)
}

pub fn unprotect(data: &[u8]) -> anyhow::Result<Vec<u8>> {
    dpapi(data, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_roundtrip_is_encrypted() {
        let dir = std::env::temp_dir().join(format!("strizh-vault-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let store = Store { dir: dir.clone() };
        let logins = vec![Login { origin: "https://a.test".into(), username: "user".into(), password: "sekret-123".into() }];
        store.save_logins(&logins).unwrap();
        let raw = fs::read(dir.join("vault.bin")).unwrap();
        assert!(!raw.windows(10).any(|w| w == b"sekret-123"));
        assert_eq!(store.load_logins().unwrap(), logins);
        fs::write(dir.join("vault.bin"), b"garbage").unwrap();
        assert!(store.load_logins().is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
