//! Само приложение: окно, вкладки и связь с интерфейсом.

mod commands;
mod downloading;
mod events;
mod extra;
mod settings;
mod setup;
mod shot;
mod tabs;
mod toolbar;
mod view;

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

use serde::Deserialize;
use serde_json::{Value, json};
use tao::{
    dpi::{LogicalPosition, LogicalSize, PhysicalSize},
    event::{Event as TaoEvent, WindowEvent},
    event_loop::{ControlFlow, EventLoopProxy},

    window::{Fullscreen, Icon, ResizeDirection, Window},
};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows_core::{HSTRING, Interface};
use tao::platform::windows::WindowExtWindows;
use tao::platform::windows::IconExtWindows;
use wry::{NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

use store::{Bookmark, HISTORY_LIMIT, Login, SavedTab, Session, Settings, Shortcut, Store, Visit};
use crate::{auth, backup, blocker, downloads, engine, errlog, extensions, game, hooks, import, menu, news, proxy, single, sounds, store, system, update, warp};
use crate::event::{Event, Protected, TabEvent};

const TABS: f64 = 40.0;
const TOOLBAR: f64 = 44.0;
const BAR: f64 = 34.0;
const PROMPT: f64 = 46.0;
const PANEL: f64 = 340.0;
const POPUP: f64 = 360.0;
const SIDE: f64 = 48.0;
/// Поле по краям окна без рамки, за которое его тянут мышью.
const EDGE: f64 = 4.0;
/// Как часто долго открытый браузер спрашивает GitHub о новой версии.
const UPDATE_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

/// Адрес вкладки с разделом браузера: настройки, загрузки и так далее.
const INTERNAL: &str = "qvirq://";

/// Название раздела, если вкладка показывает не сайт, а раздел браузера.
fn section(url: &str) -> Option<&str> {
    url.strip_prefix(INTERNAL)
}

fn section_title(name: &str) -> &'static str {
    match name {
        "downloads" => "Загрузки",
        "history" => "История",
        "bookmarks" => "Закладки",
        "passwords" => "Пароли",
        "import" => "Перенос из Opera GX",
        _ => "Настройки",
    }
}

struct Tab {
    id: u32,
    url: String,
    title: String,
    favicon: String,
    /// None, пока вкладку не открывали: перенесённые сотни вкладок не грузятся разом.
    view: Option<WebView>,
    script: Rc<RefCell<Option<String>>>,
    loading: bool,
    back: bool,
    forward: bool,
    blocked: HashMap<String, (u32, blocker::Kind)>,
    pinned: bool,
    muted: bool,
    audio: bool,
    /// На странице уже играл звук или видео: есть что вынести поверх окон.
    media: bool,
    asleep: bool,
    used: Instant,
}

impl Tab {
    fn new(id: u32, url: String, title: String) -> Self {
        Self {
            id, url, title, favicon: String::new(), view: None, script: Rc::default(),
            loading: false, back: false, forward: false, blocked: HashMap::new(),
            pinned: false, muted: false, audio: false, media: false, asleep: false, used: Instant::now(),
        }
    }
}

pub(crate) struct App {
    window: Window,
    ui: WebView,
    context: WebContext,
    events: EventLoopProxy<Event>,
    store: Store,
    extensions: Vec<extensions::Info>,
    /// Где лежит каждое расширение: номер от движка и папка.
    extension_dirs: std::collections::HashMap<String, std::path::PathBuf>,
    pictures: std::sync::Arc<std::sync::Mutex<Vec<std::path::PathBuf>>>,
    background_click: Option<std::time::Instant>,
    settings: Settings,
    rules: Rc<RefCell<hooks::Rules>>,
    proxy: proxy::Proxy,
    browser_args: String,
    tabs: Vec<Tab>,
    active: u32,
    /// Две вкладки, которые показываются рядом: левая и правая.
    split: Option<(u32, u32)>,
    /// Приоритеты, сниженные на время игры.
    gaming: Option<game::Lowered>,
    next_id: u32,
    closed: Vec<SavedTab>,
    bookmarks: Vec<Bookmark>,
    history: Vec<Visit>,
    logins: Vec<Login>,
    vault_ok: bool,
    pending: Option<Login>,
    view: String,
    overlay: bool,
    /// "" | "shield" | "menu" | "customize"
    panel: String,
    fullscreen: bool,
    maximized: bool,
    queue: Rc<downloads::Queue>,
    downloads: Vec<downloads::Item>,
    operations: HashMap<u32, (u32, ICoreWebView2DownloadOperation)>,
    /// Закрытые вкладки, чьи файлы ещё качаются: без страницы движок оборвал бы загрузку.
    held: Vec<(u32, WebView)>,
    popup: Option<WebView>,
    popup_open: bool,
    popup_by_user: bool,
    popup_height: f64,
    popup_closed: Instant,
    downloads_dirty: bool,
    downloads_fresh: bool,
    downloads_started: u32,
    look: Value,
    verified_at: Option<Instant>,
    verifying: bool,
    buttons: Vec<toolbar::Button>,
    /// Открытое окошко расширения: номер, окно и (ширина, высота, правый край).
    ext_popup: Option<(String, WebView, (f64, f64, f64))>,
    ext_closed: (String, Instant),
    ext_opened: Instant,
    update_status: String,
    /// Лента начальной страницы: что получено, чем закончилась загрузка и когда она была.
    news: Vec<news::Item>,
    news_error: String,
    news_at: Option<Instant>,
    news_loading: bool,
    release: Option<update::Release>,
    update_at: Instant,
    updating: bool,
    run_after_quit: Option<std::path::PathBuf>,
    /// Показана ли сейчас панель закладок: пустая не занимает место.
    bar_was: bool,
    /// Значки сайтов по домену, для закладок и ярлыков.
    icons: HashMap<String, String>,
    lists_status: String,
    vpn_status: String,
    warp_starting: bool,
    quit: bool,
    blocked_total: u64,
    dirty: bool,
    history_dirty: bool,
    history_saved: Instant,
    /// Выход уже разрешён, цикл дорабатывает последние события.
    leaving: bool,
}

/// Половина области страницы: 0 слева, 1 справа, между ними полоска.
fn half(area: Rect, side: u32) -> Rect {
    const GAP: f64 = 6.0;
    let (at, size) = (area.position.to_logical::<f64>(1.0), area.size.to_logical::<f64>(1.0));
    let width = ((size.width - GAP) / 2.0).max(0.0);
    bounds(at.x + f64::from(side) * (width + GAP), at.y, width, size.height)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn bounds(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { position: LogicalPosition::new(x, y).into(), size: LogicalSize::new(w.max(1.0), h.max(1.0)).into() }
}

fn address(input: &str, search: &str) -> String {
    let input = input.trim();
    if input.starts_with("http://") || input.starts_with("https://") || input.starts_with("file://") {
        return input.to_string();
    }
    let host = input.split(['/', '?', '#']).next().unwrap_or("");
    let local = host == "localhost" || host.starts_with("localhost:") || host.starts_with("127.");
    if !input.contains(char::is_whitespace) && (local || (host.contains('.') && !host.ends_with('.'))) {
        return format!("{}://{input}", if local { "http" } else { "https" });
    }
    let base = match search {
        "yandex" => "https://yandex.ru/search/?text=",
        "duckduckgo" => "https://duckduckgo.com/?q=",
        "bing" => "https://www.bing.com/search?q=",
        _ => "https://www.google.com/search?q=",
    };
    format!("{base}{}", url::form_urlencoded::byte_serialize(input.as_bytes()).collect::<String>())
}

/// Окно входа должно остаться связанным с открывшей его страницей, иначе вход через
/// Google, VK и подобные не завершается. Такое окно открывает сам движок.
fn needs_opener(url: &str, sized: bool) -> bool {
    if sized || url.is_empty() || url.starts_with("about:") {
        return true;
    }
    let Ok(u) = url::Url::parse(url) else { return false };
    let host = u.host_str().unwrap_or("");
    let path = u.path().to_ascii_lowercase();
    ["accounts.", "login.", "auth.", "id.", "oauth.", "sso.", "passport.", "appleid."].iter().any(|p| host.starts_with(p))
        || ["oauth", "openid", "/authorize", "/auth", "signin", "sign-in", "login"].iter().any(|p| path.contains(p))
}

fn list_pictures(dir: &str) -> Vec<std::path::PathBuf> {
    if dir.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            ["jpg", "jpeg", "png", "webp", "bmp", "gif", "avif", "mp4", "webm"].contains(&ext.as_str())
        })
        .collect();
    found.sort();
    found.truncate(48);
    found
}

/// Значок из ресурсов самого .exe (его вшивает build.rs).
pub(crate) fn icon(size: u32) -> Option<Icon> {
    Icon::from_resource(1, Some(PhysicalSize::new(size, size))).ok()
}

fn asset(path: &str) -> (&'static str, &'static [u8]) {
    match path {
        "/app.js" => ("text/javascript", include_bytes!("../ui/app.js")),
        "/downloads.html" => ("text/html", include_bytes!("../ui/downloads.html")),
        "/downloads.js" => ("text/javascript", include_bytes!("../ui/downloads.js")),
        "/sound.js" => ("text/javascript", include_bytes!("../ui/sound.js")),
        "/glass.js" => ("text/javascript", include_bytes!("../ui/glass.js")),
        "/style.css" => ("text/css", include_bytes!("../ui/style.css")),
        "/logo.svg" => ("image/svg+xml", include_bytes!("../../assets/qvirq.svg")),
        _ => ("text/html", include_bytes!("../ui/index.html")),
    }
}

fn permissions(s: &Settings) -> [String; 4] {
    [s.camera.clone(), s.microphone.clone(), s.location.clone(), s.notifications.clone()]
}

/// Одна настройка из интерфейса. Неверный тип или незнакомое имя ничего не меняют.
fn change(settings: &mut Settings, key: &str, value: Value) -> bool {
    let Ok(Value::Object(mut map)) = serde_json::to_value(&*settings) else { return false };
    const OWN: &[&str] = &["vpn", "vpn_preferred", "vpn_custom", "allowed_sites", "shortcuts"];
    if OWN.contains(&key) || !map.contains_key(key) {
        return false;
    }
    map.insert(key.into(), value);
    match serde_json::from_value(Value::Object(map)) {
        Ok(new) => {
            *settings = new;
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::address;

    #[test]
    fn address_or_search() {
        assert_eq!(address("example.com/a", "google"), "https://example.com/a");
        assert_eq!(address("localhost:3000", "google"), "http://localhost:3000");
        assert_eq!(address("что такое rust", "yandex"), format!("https://yandex.ru/search/?text={}", "%D1%87%D1%82%D0%BE+%D1%82%D0%B0%D0%BA%D0%BE%D0%B5+rust"));
        assert!(address("rust", "duckduckgo").starts_with("https://duckduckgo.com/?q=rust"));
    }
}
