//! «Qvirq» — браузер на Rust поверх WebView2.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod auth;
mod backup;
mod blocker;
mod downloads;
mod engine;
mod extra;
mod extensions;
mod hooks;
mod import;
mod menu;
mod proxy;
mod shot;
mod single;
mod store;
mod toolbar;
mod system;
mod update;
mod warp;

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

use serde::Deserialize;
use serde_json::{Value, json};
use tao::{
    dpi::{LogicalPosition, LogicalSize, PhysicalSize},
    event::{Event as TaoEvent, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    platform::windows::{IconExtWindows, WindowBuilderExtWindows},
    window::{Fullscreen, Icon, ResizeDirection, Window, WindowBuilder},
};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows_core::{HSTRING, Interface};
use tao::platform::windows::WindowExtWindows;
use wry::{NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

use store::{Bookmark, HISTORY_LIMIT, Login, SavedTab, Session, Settings, Shortcut, Store, Visit};

pub enum Event {
    ExtensionBlur,
    ExtensionClose,
    ExtensionMeasure,
    ExtensionSize(f64, f64),
    Update(Result<Option<update::Release>, String>),
    Downloaded(Result<std::path::PathBuf, String>),
    Shot(shot::Kind, Option<String>),
    Verified(extra::Protected, bool),
    Ui(String),
    Tab(u32, TabEvent),
    Popup(String),
    Extensions(Vec<extensions::Info>),
    ExtensionsChanged,
    ExtensionAdded(Result<extensions::Info, String>, std::path::PathBuf),
    ExtensionFile(Result<Vec<u8>, String>),
    Shortcut(&'static str),
    Lists(String),
    DownloadStarted,
    DownloadChanged(u32),
    Imported(Box<import::Imported>),
    VpnChecked(Result<String, String>),
    WarpStarted(Result<(), String>),
}

pub enum TabEvent {
    Audio(bool),
    Asleep(bool),
    Started,
    Source(String),
    Completed(bool),
    Title(String),
    Favicon(String),
    Arrows(bool, bool),
    Blocked(String, blocker::Kind),
    Message(String, String),
    Fullscreen(bool),
}

const TABS: f64 = 40.0;
const TOOLBAR: f64 = 44.0;
const BAR: f64 = 34.0;
const PROMPT: f64 = 46.0;
const PANEL: f64 = 340.0;
const POPUP: f64 = 360.0;
const SIDE: f64 = 48.0;
/// Поле по краям окна без рамки, за которое его тянут мышью.
const EDGE: f64 = 4.0;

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
    asleep: bool,
    used: Instant,
}

impl Tab {
    fn new(id: u32, url: String, title: String) -> Self {
        Self {
            id, url, title, favicon: String::new(), view: None, script: Rc::default(),
            loading: false, back: false, forward: false, blocked: HashMap::new(),
            pinned: false, muted: false, audio: false, asleep: false, used: Instant::now(),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "camelCase")]
enum Command {
    Ready,
    NewTab { url: Option<String>, #[serde(default)] background: bool },
    Close { id: u32 },
    Select { id: u32 },
    Go { input: String },
    Back,
    Forward,
    Reload,
    View { name: String },
    Overlay { on: bool },
    Panel { name: String },
    Bookmark,
    RemoveBookmark { url: String },
    BookmarkMenu { url: String },
    PickWallpaper,
    PickWallpaperFolder,
    FolderWallpaper { index: usize },
    ExtensionInstall { source: String },
    ExtensionFile,
    ExtensionFolder,
    ExtensionToggle { id: String, on: bool },
    ExtensionRemove { id: String },
    ExtensionOpen { id: String },
    ClearHistory,
    Suggest { q: String },
    ToggleSite,
    Set { key: String, value: Value },
    Vpn { on: bool },
    VpnCheck,
    UpdateLists,
    Reveal { index: usize, copy: bool },
    DeleteLogin { index: usize },
    SavePassword { save: bool },
    Import { wanted: import::Wanted },
    Key { name: String },
    Download { what: String },
    Window { action: String },
    Drag,
    Resize { edge: String },
    Move { id: u32, to: usize },
    Home,
    Downloads,
    DownloadsPopup { open: bool },
    PopupReady,
    PopupHeight { height: f64 },
    DownloadAction { id: u32, action: String },
    BackupExport { password: String },
    BackupImport { password: String },
    CheckUpdate,
    OpenUpdate,
    InstallUpdate,
    ShotMenu,
    ShotSave { data: String },
    TabMenu { id: u32 },
    Mute { id: u32 },
    ExtensionPopup { id: String, right: f64 },
    ExtensionPopupClose,
    Look { h: f64, k: f64, mode: String, style: String },
    Print,
    Zoom { delta: i32 },
    AddShortcut { title: String, url: String, index: Option<usize>, #[serde(default)] color: String },
    RemoveShortcut { index: usize },
    MoveShortcut { from: usize, to: usize },
    Wallpaper { data: String },
    PickDownloadDir,
    ClearData { history: bool, cookies: bool, cache: bool },
    DefaultBrowser,
    ResetSettings,
}

struct App {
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
    release: Option<update::Release>,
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
fn icon(size: u32) -> Option<Icon> {
    Icon::from_resource(1, Some(PhysicalSize::new(size, size))).ok()
}

fn asset(path: &str) -> (&'static str, &'static [u8]) {
    match path {
        "/app.js" => ("text/javascript", include_bytes!("ui/app.js")),
        "/downloads.html" => ("text/html", include_bytes!("ui/downloads.html")),
        "/downloads.js" => ("text/javascript", include_bytes!("ui/downloads.js")),
        "/sound.js" => ("text/javascript", include_bytes!("ui/sound.js")),
        "/glass.js" => ("text/javascript", include_bytes!("ui/glass.js")),
        "/style.css" => ("text/css", include_bytes!("ui/style.css")),
        "/logo.svg" => ("image/svg+xml", include_bytes!("../assets/qvirq.svg")),
        _ => ("text/html", include_bytes!("ui/index.html")),
    }
}

impl App {
    fn new(window: Window, events: EventLoopProxy<Event>) -> anyhow::Result<Self> {
        let store = Store::open()?;
        let settings: Settings = store.load("settings.json");
        let session: Session = store.load("session.json");
        let (logins, vault_ok) = match store.load_logins() {
            Ok(l) => (l, true),
            Err(e) => {
                eprintln!("сейф паролей не открылся: {e}");
                (Vec::new(), false)
            }
        };
        let upstream = proxy::Upstream::parse(&settings.vpn, &settings.vpn_custom)
            // Неверный адрес VPN не должен приводить к прямому соединению.
            .unwrap_or(proxy::Upstream::Socks5 { host: "127.0.0.1".into(), port: 9, auth: None });
        let proxy = proxy::Proxy::start(upstream)?;
        let settings_ask = settings.ask_download;
        let icons: HashMap<String, String> = store.load("icons.json");

        #[allow(unused_mut)]
        let mut browser_args = format!(
            "--disable-features=msWebOOUI,msPdfOOUI --proxy-server=http://127.0.0.1:{} --force-webrtc-ip-handling-policy=disable_non_proxied_udp",
            proxy.port
        );
        if !settings.hardware_acceleration {
            browser_args += " --disable-gpu";
        }
        // Отладочный порт даёт полный доступ к профилю, поэтому есть только в отладочной сборке.
        #[cfg(debug_assertions)]
        if let Ok(port) = std::env::var("STRIZH_DEBUG_PORT") {
            browser_args += &format!(" --remote-debugging-port={port} --remote-allow-origins=*");
        }

        let mut context = WebContext::new(Some(store.dir.join("webview")));
        let size = window.inner_size().to_logical::<f64>(window.scale_factor());
        let ipc = events.clone();
        let wallpaper = store.dir.join("wallpaper.jpg");
        let pictures: std::sync::Arc<std::sync::Mutex<Vec<std::path::PathBuf>>> =
            std::sync::Arc::new(std::sync::Mutex::new(list_pictures(&settings.wallpaper_dir)));
        let shown = pictures.clone();
        let ui = WebViewBuilder::new_with_web_context(&mut context)
            .with_browser_extensions_enabled(true)
            .with_bounds(bounds(0.0, 0.0, size.width, size.height))
            .with_custom_protocol("strizh".into(), move |_, request| {
                let (mime, body): (&str, std::borrow::Cow<'static, [u8]>) = if request.uri().path() == "/wallpaper" {
                    ("image/jpeg", std::fs::read(&wallpaper).unwrap_or_default().into())
                } else if request.uri().path() == "/picture" {
                    // Только файлы из списка выбранной папки: путь со стороны страницы не принимается.
                    let index = request.uri().query().and_then(|q| q.split('&').next()?.parse::<usize>().ok());
                    let file = index.and_then(|i| shown.lock().ok()?.get(i).cloned());
                    ("image/jpeg", file.and_then(|f| std::fs::read(f).ok()).unwrap_or_default().into())
                } else {
                    let (mime, body) = asset(request.uri().path());
                    (mime, body.into())
                };
                wry::http::Response::builder()
                    .header("Content-Type", format!("{mime}; charset=utf-8"))
                    .header(
                        "Content-Security-Policy",
                        "default-src 'self'; img-src 'self' https: http: data: blob:; media-src https://wall.qvirq; style-src 'self' 'unsafe-inline'",
                    )
                    .body(body)
                    .unwrap()
            })
            .with_url("strizh://localhost/")
            .with_navigation_handler(|url| url.starts_with("http://strizh.localhost/"))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_browser_accelerator_keys(false)
            .with_additional_browser_args(browser_args.clone())
            .with_ipc_handler(move |request| {
                if request.uri().host() == Some("strizh.localhost") {
                    let _ = ipc.send_event(Event::Ui(request.into_body()));
                }
            })
            .build_as_child(&window)?;

        let engines = blocker::Shared::default();
        let rules = Rc::new(RefCell::new(hooks::Rules {
            engines: engines.clone(),
            ads: settings.block_ads,
            trackers: settings.block_trackers,
            allowed: settings.allowed_sites.clone(),
            do_not_track: settings.do_not_track,
            permissions: permissions(&settings),
        }));
        blocker::preload(&store.dir, &engines);
        let done = events.clone();
        blocker::load(store.dir.clone(), engines, proxy.port, false, move |s| {
            let _ = done.send_event(Event::Lists(s));
        });

        let mut list: Vec<downloads::Item> = store.load("downloads.json");
        for d in &mut list {
            if d.active() {
                d.state = "failed".into();
            }
        }
        let next = list.iter().map(|d| d.id).max().unwrap_or(0) + 1;
        let mut app = Self {
            background_click: None,
            extensions: Vec::new(),
            extension_dirs: store.load("extensions.json"),
            pictures: pictures.clone(),
            bookmarks: store.load("bookmarks.json"),
            history: store.load("history.json"),
            window, ui, context, events, store, settings, rules, proxy, browser_args,
            tabs: Vec::new(), active: 0, next_id: 1, closed: Vec::new(),
            logins, vault_ok, pending: None,
            view: "page".into(), overlay: false, panel: String::new(), fullscreen: false, maximized: false,
            queue: Rc::new(downloads::Queue { ask: settings_ask.into(), next: next.into(), started: Default::default() }),
            downloads: list,
            operations: HashMap::new(),
            held: Vec::new(),
            popup: None,
            popup_open: false,
            popup_by_user: false,
            popup_height: 120.0,
            popup_closed: Instant::now(),
            downloads_dirty: false,
            downloads_fresh: false,
            downloads_started: 0,
            verified_at: None,
            verifying: false,
            buttons: Vec::new(),
            ext_popup: None,
            ext_closed: (String::new(), Instant::now()),
            ext_opened: Instant::now(),
            update_status: String::new(),
            release: None,
            updating: false,
            run_after_quit: None,
            bar_was: false,
            look: json!({ "h": 315, "k": 1, "mode": "dark", "style": "gx" }),
            icons,
            lists_status: "Списки фильтров загружаются".into(), vpn_status: String::new(),
            warp_starting: false,
            quit: false,
            blocked_total: session.blocked_total,
            dirty: true, history_dirty: false, history_saved: Instant::now(),
        };
        if app.settings.vpn == "warp" && !warp::ready() {
            app.start_warp();
        }
        if app.settings.clear_on_start {
            app.history.clear();
            app.store.save("history.json", &app.history);
            engine::clear(&app.ui, true, false);
        }
        engine::apply(&app.ui, &app.settings);
        toolbar::map_wallpapers(&app.ui, &app.store.dir);
        app.apply_glass();
        let restored = session.tabs.len();
        for t in session.tabs {
            let id = app.push_tab(t.url, t.title);
            if let Some(i) = app.index(id) {
                app.tabs[i].pinned = t.pinned;
            }
        }
        let asked = std::env::args().nth(1).filter(|a| a.starts_with("http") || a.starts_with("file:"));
        let home = app.settings.home_page.clone();
        let restore = app.settings.startup == "restore";
        if let Some(url) = asked {
            app.open(url);
        } else if restored > 0 && restore {
            app.select(app.tabs[session.active.min(restored - 1)].id);
        } else {
            let start = if app.settings.startup == "home" && !home.is_empty() {
                address(&home, &app.settings.search)
            } else {
                String::new()
            };
            app.open(start);
        }
        app.check_update(false);
        Ok(app)
    }

    fn push_tab(&mut self, url: String, title: String) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab::new(id, url, title));
        self.dirty = true;
        id
    }

    fn index(&self, id: u32) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    fn current(&mut self) -> Option<&mut Tab> {
        let id = self.active;
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    fn page_script(&self) -> String {
        let cfg = json!({
            "ads": self.settings.block_ads, "allowed": self.settings.allowed_sites,
            "sounds": self.settings.key_sounds, "volume": self.settings.key_volume,
        });
        include_str!("ui/page.js")
            .replace("__SOUND__", include_str!("ui/sound.js"))
            .replace("__CFG__", &cfg.to_string())
    }

    fn create_view(&mut self, i: usize) -> anyhow::Result<()> {
        let script = self.page_script();
        let events = self.events.clone();
        let rules = self.rules.clone();
        let view = WebViewBuilder::new_with_web_context(&mut self.context)
            .with_browser_extensions_enabled(true)
            .with_bounds(bounds(0.0, TABS + TOOLBAR, 800.0, 600.0))
            .with_visible(false)
            .with_clipboard(true)
            .with_devtools(true)
            .with_additional_browser_args(self.browser_args.clone())
            .with_new_window_req_handler(move |url, features| {
                let ad = {
                    let rules = rules.borrow();
                    let guard = rules.engines.read();
                    guard.ok().is_some_and(|g| {
                        g.as_ref().is_some_and(|e| e.check(&url, "", "other", rules.ads, false).is_some())
                    })
                };
                if ad {
                    NewWindowResponse::Deny
                } else if needs_opener(&url, features.size.is_some()) {
                    // Окошки входа через Google и т.п. должны остаться всплывающими окнами.
                    NewWindowResponse::Allow
                } else {
                    let _ = events.send_event(Event::Popup(url));
                    NewWindowResponse::Deny
                }
            })
            .build_as_child(&self.window)?;
        let tab = &mut self.tabs[i];
        hooks::attach(&view, tab.id, self.rules.clone(), self.queue.clone(), self.events.clone())?;
        engine::apply(&view, &self.settings);
        hooks::set_page_script(&view, &tab.script, &script);
        engine::mute(&view, tab.muted);
        tab.used = Instant::now();
        tab.asleep = false;
        view.load_url(&tab.url)?;
        tab.loading = true;
        tab.view = Some(view);
        Ok(())
    }

    /// Показывает только активную страницу и подгоняет её под окно.
    fn bar_shown(&self) -> bool {
        self.settings.bookmarks_bar && !self.bookmarks.is_empty()
    }

    /// Восемь сайтов, которые открывали чаще всего и которых ещё нет в ярлыках.
    fn top_sites(&self) -> Vec<Value> {
        let pinned: Vec<String> = self.settings.shortcuts.iter().filter_map(|s| hooks::host_of(&s.url)).collect();
        let mut visits: HashMap<String, (usize, String)> = HashMap::new();
        for v in &self.history {
            let Ok(url) = url::Url::parse(&v.url) else { continue };
            let Some(host) = hooks::host_of(&v.url) else { continue };
            if pinned.contains(&host) {
                continue;
            }
            visits.entry(host).or_insert_with(|| (0, format!("{}/", url.origin().ascii_serialization()))).0 += 1;
        }
        let mut top: Vec<_> = visits.into_iter().collect();
        top.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.0.cmp(&b.0)));
        top.into_iter()
            .take(8)
            .map(|(host, (_, url))| json!({ "title": host.trim_start_matches("www."), "url": url, "icon": self.icon_for(&url) }))
            .collect()
    }

    fn layout(&mut self) {
        let size = self.window.inner_size().to_logical::<f64>(self.window.scale_factor());
        if size.width < 1.0 {
            return;
        }
        let _ = self.ui.set_bounds(bounds(0.0, 0.0, size.width, size.height));
        let bar = if self.bar_shown() { BAR } else { 0.0 };
        let top = TABS + TOOLBAR + bar + if self.pending.is_some() { PROMPT } else { 0.0 };
        let edge = if self.window.is_maximized() { 0.0 } else { EDGE };
        let right = if self.panel.is_empty() { edge } else { PANEL };
        let area = if self.fullscreen {
            bounds(0.0, 0.0, size.width, size.height)
        } else {
            let left = if self.settings.sidebar { SIDE } else { edge };
            bounds(left, top, size.width - left - right, size.height - top - edge)
        };
        let visible = self.fullscreen || (self.view == "page" && !self.overlay);
        let active = self.active;
        for tab in &self.tabs {
            let Some(view) = &tab.view else { continue };
            if tab.id == active && visible && !tab.url.is_empty() {
                let _ = view.set_bounds(area);
                let _ = view.set_visible(true);
            } else {
                let _ = view.set_visible(false);
            }
        }
        self.place_popup();
        self.place_extension();
    }

    fn set_fullscreen(&mut self, on: bool) {
        self.fullscreen = on;
        self.window.set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
        self.layout();
        self.dirty = true;
    }

    fn select(&mut self, id: u32) {
        let Some(i) = self.index(id) else { return };
        if let Some(old) = self.index(self.active) {
            self.tabs[old].used = Instant::now();
        }
        self.active = id;
        self.close_extension();
        self.tabs[i].used = Instant::now();
        if std::mem::take(&mut self.tabs[i].asleep) {
            if let Some(v) = &self.tabs[i].view {
                engine::wake(v);
            }
        }
        self.view = "page".into();
        self.overlay = false;
        self.pending = None;
        if self.tabs[i].view.is_none() && !self.tabs[i].url.is_empty() {
            if let Err(e) = self.create_view(i) {
                self.toast(&format!("Вкладка не открылась: {e}"));
            }
        }
        self.layout();
        match &self.tabs[i].view {
            Some(v) => {
                let _ = v.focus();
            }
            None => self.focus_address(),
        }
        self.dirty = true;
    }

    fn open(&mut self, url: String) {
        let id = self.push_tab(url, String::new());
        self.select(id);
    }

    /// Открывает и сразу загружает вкладку, оставляя на экране текущую.
    fn open_background(&mut self, url: String) {
        let id = self.push_tab(url, String::new());
        if let Some(i) = self.index(id) {
            if let Err(e) = self.create_view(i) {
                self.toast(&format!("Вкладка не открылась: {e}"));
            }
        }
        self.layout();
    }

    fn use_wallpaper(&mut self, file: &std::path::Path) {
        // Видео и GIF идут в отдельную папку, откуда интерфейс читает их по частям.
        // Вид картинки движок определяет по содержимому, поэтому имя остаётся одно.
        let live = toolbar::is_live(file);
        let ext = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let to = if live {
            let folder = self.store.dir.join("live");
            let _ = std::fs::remove_dir_all(&folder);
            let _ = std::fs::create_dir_all(&folder);
            self.settings.live_file = format!("wall.{ext}");
            folder.join(&self.settings.live_file)
        } else {
            self.store.dir.join("wallpaper.jpg")
        };
        if std::fs::copy(file, to).is_ok() {
            self.settings.wallpaper = if live { "live" } else { "custom" }.into();
            self.settings.wallpaper_version += 1;
            self.save_settings();
        } else {
            self.toast("Не удалось открыть картинку");
        }
    }

    fn refresh_extensions(&self) {
        let done = self.events.clone();
        extensions::list(&self.ui, move |found| {
            let _ = done.send_event(Event::Extensions(found));
        });
    }

    /// Распаковывает скачанный или выбранный файл и подключает расширение.
    fn extension_bytes(&mut self, bytes: Result<Vec<u8>, String>) {
        let temp = self.store.dir.join("extensions").join("_new");
        let ready = bytes.and_then(|b| extensions::unpack(&b, &temp)).and_then(|()| {
            let manifest = extensions::manifest(&temp).ok_or("В архиве нет manifest.json")?;
            let dir = extensions::folder(&self.store.dir, &extensions::title(&temp, &manifest));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::rename(&temp, &dir).map_err(|e| e.to_string())?;
            Ok(dir)
        });
        match ready {
            Ok(dir) => self.extension_add(dir),
            Err(e) => self.toast(&e),
        }
    }

    /// Показывает, что расширению будет доступно, и подключает только с согласия.
    fn extension_add(&mut self, dir: std::path::PathBuf) {
        let Some(manifest) = extensions::manifest(&dir) else { return self.toast("В папке нет manifest.json") };
        let name = extensions::title(&dir, &manifest);
        let wants = extensions::permissions(&manifest);
        let list = if wants.is_empty() { "особых разрешений не просит".to_string() } else { wants.join("\n") };
        let answer = rfd::MessageDialog::new()
            .set_parent(&self.window)
            .set_title("Установить расширение?")
            .set_description(format!("{name}\n\nЕму будет доступно:\n{list}"))
            .set_buttons(rfd::MessageButtons::YesNo)
            .show();
        if answer != rfd::MessageDialogResult::Yes {
            return;
        }
        let done = self.events.clone();
        let from = dir.clone();
        extensions::add(&self.ui, &dir, move |result| {
            let _ = done.send_event(Event::ExtensionAdded(result, from));
        });
    }

    fn bookmark_menu(&mut self, url: String) {
        let hwnd = self.window.hwnd() as isize;
        let items = [
            "Открыть",
            "Открыть в новой вкладке",
            "Открыть в фоновой вкладке",
            "",
            "Копировать адрес",
            "Удалить из закладок",
            "",
            "Скрыть панель закладок",
        ];
        match menu::popup(hwnd, &items) {
            Some(0) => self.navigate(url),
            Some(1) => self.open(url),
            Some(2) => self.open_background(url),
            Some(4) => {
                if menu::copy(hwnd, &url) {
                    self.toast("Адрес скопирован");
                }
            }
            Some(5) => self.command(Command::RemoveBookmark { url }),
            Some(7) => self.shortcut("bar"),
            _ => {}
        }
    }

    fn close(&mut self, id: u32) {
        let Some(i) = self.index(id) else { return };
        let tab = self.tabs.remove(i);
        if !tab.url.is_empty() {
            self.closed.push(SavedTab { url: tab.url, title: tab.title, pinned: tab.pinned });
        }
        if let Some(view) = tab.view {
            if self.operations.values().any(|o| o.0 == id) {
                let _ = view.set_visible(false);
                let _ = view.load_url("about:blank");
                self.held.push((id, view));
            }
        }
        if self.tabs.is_empty() {
            let id = self.push_tab(String::new(), String::new());
            self.select(id);
        } else if self.active == id {
            self.select(self.tabs[i.min(self.tabs.len() - 1)].id);
        }
        self.dirty = true;
    }

    fn navigate(&mut self, url: String) {
        let Some(i) = self.index(self.active) else { return };
        self.view = "page".into();
        self.overlay = false;
        self.tabs[i].url = url.clone();
        match &self.tabs[i].view {
            Some(v) => {
                if let Err(e) = v.load_url(&url) {
                    self.toast(&format!("Адрес не открылся: {e}"));
                }
            }
            None => {
                if let Err(e) = self.create_view(i) {
                    self.toast(&format!("Вкладка не открылась: {e}"));
                }
            }
        }
        self.layout();
        if let Some(v) = &self.tabs[i].view {
            let _ = v.focus();
        }
        self.dirty = true;
    }

    fn call(&self, function: &str, value: Value) {
        let _ = self.ui.evaluate_script(&format!("window.App&&App.{function}({value})"));
    }

    fn toast(&self, text: &str) {
        self.call("toast", json!(text));
    }

    fn focus_address(&self) {
        let _ = self.ui.focus();
        self.call("focusAddress", Value::Null);
    }

    fn download_summary(&self) -> Value {
        let active: Vec<&downloads::Item> = self.downloads.iter().filter(|d| d.active()).collect();
        let known = active.iter().all(|d| d.total > 0);
        let total: i64 = active.iter().map(|d| d.total.max(0)).sum();
        let received: i64 = active.iter().map(|d| d.received).sum();
        let progress = if known && total > 0 { received as f64 / total as f64 } else { -1.0 };
        json!({ "active": active.len(), "progress": progress, "fresh": self.downloads_fresh, "started": self.downloads_started, "open": self.popup_open })
    }

    fn push_state(&mut self) {
        let tabs: Vec<Value> = self
            .tabs
            .iter()
            .map(|t| json!({ "id": t.id, "title": t.title, "url": t.url, "favicon": t.favicon, "loading": t.loading,
                "pinned": t.pinned, "muted": t.muted, "audio": t.audio, "asleep": t.asleep }))
            .collect();
        let tab = self.tabs.iter().find(|t| t.id == self.active);
        let url = tab.map(|t| t.url.as_str()).unwrap_or("");
        let mut blocked: Vec<(&String, &(u32, blocker::Kind))> = tab.map(|t| t.blocked.iter().collect()).unwrap_or_default();
        blocked.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.0.cmp(b.0)));
        let state = json!({
            "tabs": tabs,
            "active": self.active,
            "url": url,
            "back": tab.is_some_and(|t| t.back),
            "forward": tab.is_some_and(|t| t.forward),
            "loading": tab.is_some_and(|t| t.loading),
            "bookmarked": self.bookmarks.iter().any(|b| b.url == url),
            "siteAllowed": self.rules.borrow().allows(url),
            "site": hooks::host_of(url),
            "view": self.view,
            "panel": self.panel,
            "fullscreen": self.fullscreen,
            "maximized": self.window.is_maximized(),
            "bar": self.bookmarks.iter().take(40).map(|b| json!({
                "title": b.title, "url": b.url, "icon": self.icon_for(&b.url)
            })).collect::<Vec<_>>(),
            "shortcuts": self.settings.shortcuts.iter().map(|b| json!({
                "title": b.title, "url": b.url, "color": b.color, "icon": self.icon_for(&b.url)
            })).collect::<Vec<_>>(),
            "version": env!("CARGO_PKG_VERSION"),
            "extButtons": self.buttons.iter().map(|b| json!({ "id": b.id, "name": b.name, "icon": b.icon })).collect::<Vec<_>>(),
            "extOpen": self.ext_popup.as_ref().map(|p| p.0.as_str()),
            "update": json!({ "status": self.update_status, "available": self.release.is_some(), "busy": self.updating,
                "installable": self.release.as_ref().is_some_and(|r| r.installer.is_some()) }),
            "barShown": self.bar_shown(),
            "top": if self.view == "page" && url.is_empty() && self.settings.show_top { self.top_sites() } else { Vec::new() },
            "downloads": self.download_summary(),
            "blockedCount": blocked.iter().map(|b| b.1.0).sum::<u32>(),
            "blocked": blocked.iter().take(60).map(|(host, (n, kind))| json!({
                "host": host, "count": n, "tracker": *kind == blocker::Kind::Tracker
            })).collect::<Vec<_>>(),
            "blockedTotal": self.blocked_total,
            "settings": self.settings,
            "lists": self.lists_status,
            "vpnStatus": self.vpn_status,
            "prompt": self.pending.as_ref().map(|p| json!({ "origin": p.origin, "username": p.username })),
            "counts": { "passwords": self.logins.len(), "bookmarks": self.bookmarks.len(), "history": self.history.len() },
            "operaFound": import::default_profile().is_some(),
            "pictures": self.pictures.lock().map(|p| p.iter()
                .map(|f| f.file_name().unwrap_or_default().to_string_lossy().into_owned())
                .collect::<Vec<_>>()).unwrap_or_default(),
            // Служебные расширения движка (просмотр PDF и буфер обмена) не показываются.
            "extensions": self.extensions.iter().filter(|e| self.extension_dirs.contains_key(&e.id) || !e.name.starts_with("Microsoft ")).map(|e| json!({
                "id": e.id, "name": e.name, "enabled": e.enabled,
                "page": self.extension_dirs.get(&e.id).and_then(|d| extensions::manifest(d)).and_then(|m| extensions::page(&m)),
            })).collect::<Vec<_>>(),
        });
        self.call("state", state);
        let title = tab.map(|t| t.title.as_str()).filter(|t| !t.is_empty()).map_or("Qvirq".into(), |t| format!("{t} — Qvirq"));
        self.window.set_title(&title);
    }

    fn icon_for(&self, url: &str) -> Option<&String> {
        self.icons.get(&hooks::host_of(url)?)
    }

    /// Данные открытого раздела. Пароли в список не попадают, только сайт и логин.
    fn push_view_data(&self) {
        match self.view.as_str() {
            "bookmarks" => self.call("data", json!({ "bookmarks": self.bookmarks })),
            "history" => self.call("data", json!({ "history": &self.history[..self.history.len().min(1000)] })),
            "passwords" => self.call(
                "data",
                json!({ "passwords": self.logins.iter().enumerate()
                    .map(|(i, l)| json!({ "index": i, "origin": l.origin, "username": l.username }))
                    .collect::<Vec<_>>() }),
            ),
            "settings" => self.call("data", json!({ "engine": engine::version(&self.ui) })),
            _ => {}
        }
    }

    fn show(&mut self, view: &str) {
        self.view = view.into();
        if view != "page" && self.panel == "customize" {
            self.panel.clear();
        }
        self.overlay = false;
        let _ = self.ui.focus();
        self.layout();
        self.push_view_data();
        self.dirty = true;
    }

    pub fn apply_glass(&self) {
        let dark = match self.settings.mode.as_str() {
            "light" => false,
            "dark" => true,
            _ => self.window.theme() == tao::window::Theme::Dark,
        };
        engine::glass(&self.ui, self.window.hwnd() as isize, self.settings.glass && self.settings.glass_desktop, dark);
    }

    fn save_settings(&mut self) {
        self.store.save("settings.json", &self.settings);
        {
            let mut r = self.rules.borrow_mut();
            r.ads = self.settings.block_ads;
            r.trackers = self.settings.block_trackers;
            r.allowed = self.settings.allowed_sites.clone();
            r.do_not_track = self.settings.do_not_track;
            r.permissions = permissions(&self.settings);
        }
        self.queue.ask.set(self.settings.ask_download);
        engine::apply(&self.ui, &self.settings);
        self.apply_glass();
        let script = self.page_script();
        for t in &self.tabs {
            if let Some(v) = &t.view {
                engine::apply(v, &self.settings);
                hooks::set_page_script(v, &t.script, &script);
            }
        }
        self.dirty = true;
    }

    fn save_logins(&mut self) {
        if !self.vault_ok {
            self.toast("Сейф паролей повреждён или создан другим пользователем. Изменения не сохраняются");
        } else if let Err(e) = self.store.save_logins(&self.logins) {
            self.toast(&format!("Пароли не сохранились: {e}"));
        }
    }

    fn set_vpn(&mut self, on: bool) {
        let mode = if on { self.settings.vpn_preferred.clone() } else { "off".into() };
        let upstream = match proxy::Upstream::parse(&mode, &self.settings.vpn_custom) {
            Ok(u) => u,
            Err(e) => {
                self.toast(&format!("VPN не включён. {e}"));
                self.show("settings");
                return;
            }
        };
        if mode == "warp" && !warp::ready() {
            self.start_warp();
            return;
        }
        self.proxy.set(upstream);
        self.settings.vpn = mode;
        self.vpn_status.clear();
        self.save_settings();
        if on {
            self.check_vpn();
        }
    }

    /// Подключение занимает несколько секунд, поэтому идёт в отдельном потоке.
    fn start_warp(&mut self) {
        if std::mem::replace(&mut self.warp_starting, true) {
            return;
        }
        self.toast("Подключаю WARP");
        let events = self.events.clone();
        std::thread::spawn(move || {
            let _ = events.send_event(Event::WarpStarted(warp::start()));
        });
    }

    fn check_vpn(&mut self) {
        self.vpn_status = "Проверяю соединение".into();
        self.dirty = true;
        let (port, events) = (self.proxy.port, self.events.clone());
        std::thread::spawn(move || {
            let result = blocker::agent(port)
                .and_then(|a| Ok(a.get("https://www.cloudflare.com/cdn-cgi/trace").call()?.body_mut().read_to_string()?))
                .map(|text| {
                    let field = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)).unwrap_or("?").to_string();
                    format!("Сайты видят адрес {} ({}). WARP: {}", field("ip="), field("loc="), if field("warp=") == "off" { "нет" } else { "да" })
                })
                .map_err(|e| format!("Нет соединения: {e}"));
            let _ = events.send_event(Event::VpnChecked(result));
        });
    }

    fn set_cookies(&self, cookies: &[import::Cookie]) -> usize {
        let Ok(manager) = self.ui.webview().cast::<ICoreWebView2_2>().and_then(|c| unsafe { c.CookieManager() }) else {
            return 0;
        };
        cookies
            .iter()
            .filter(|c| unsafe {
                (|| -> windows_core::Result<()> {
                    let cookie = manager.CreateCookie(
                        &HSTRING::from(&c.name),
                        &HSTRING::from(&c.value),
                        &HSTRING::from(&c.domain),
                        &HSTRING::from(&c.path),
                    )?;
                    if let Some(at) = c.expires {
                        cookie.SetExpires(at)?;
                    }
                    cookie.SetIsSecure(c.secure)?;
                    cookie.SetIsHttpOnly(c.http_only)?;
                    cookie.SetSameSite(match c.same_site {
                        0 => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_NONE,
                        2 => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_STRICT,
                        _ => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_LAX,
                    })?;
                    manager.AddOrUpdateCookie(&cookie)
                })()
                .is_ok()
            })
            .count()
    }

    fn apply_import(&mut self, mut got: import::Imported) {
        let cookies = self.set_cookies(&got.cookies);

        let mut passwords = 0;
        if self.vault_ok {
            let mut known: std::collections::HashSet<(String, String)> =
                self.logins.iter().map(|l| (l.origin.clone(), l.username.clone())).collect();
            for l in got.logins {
                if known.insert((l.origin.clone(), l.username.clone())) {
                    self.logins.push(l);
                    passwords += 1;
                }
            }
            if passwords > 0 {
                self.save_logins();
            }
        } else if !got.logins.is_empty() {
            got.problems.push("Пароли не сохранены: сейф паролей повреждён".into());
        }

        let mut urls: std::collections::HashSet<String> = self.bookmarks.iter().map(|b| b.url.clone()).collect();
        let before = self.bookmarks.len();
        self.bookmarks.extend(got.bookmarks.into_iter().filter(|b| urls.insert(b.url.clone())));
        let bookmarks = self.bookmarks.len() - before;
        self.store.save("bookmarks.json", &self.bookmarks);
        self.icons.extend(got.icons);
        self.store.save("icons.json", &self.icons);
        if self.settings.shortcuts.is_empty() {
            self.settings.shortcuts = self
                .bookmarks
                .iter()
                .take(8)
                .map(|b| Shortcut { title: b.title.clone(), url: b.url.clone(), color: String::new() })
                .collect();
            self.store.save("settings.json", &self.settings);
        }

        let mut seen: std::collections::HashSet<(String, u64)> = self.history.iter().map(|v| (v.url.clone(), v.at)).collect();
        let before = self.history.len();
        self.history.extend(got.history.into_iter().filter(|v| seen.insert((v.url.clone(), v.at))));
        let history = self.history.len() - before;
        self.history.sort_by(|a, b| b.at.cmp(&a.at));
        self.history.truncate(HISTORY_LIMIT);
        self.store.save("history.json", &self.history);

        let mut open: std::collections::HashSet<String> = self.tabs.iter().map(|t| t.url.clone()).collect();
        let mut tabs = 0;
        for t in got.tabs {
            if open.insert(t.url.clone()) {
                self.push_tab(t.url, t.title);
                tabs += 1;
            }
        }

        self.call(
            "data",
            json!({ "report": {
                "passwords": passwords, "tabs": tabs, "bookmarks": bookmarks,
                "history": history, "cookies": cookies, "problems": got.problems,
            }}),
        );
        self.dirty = true;
    }

    fn download_started(&mut self) {
        loop {
            // Заём очереди не должен пережить окно выбора файла: оно крутит свои сообщения.
            let next = {
                let mut started = self.queue.started.borrow_mut();
                if started.is_empty() { None } else { Some(started.remove(0)) }
            };
            let Some(new) = next else { break };
            let suggested = std::path::PathBuf::from(downloads::text(|p| unsafe { new.args.ResultFilePath(p) }));
            let mut path = suggested.clone();
            if let Some(deferral) = &new.deferral {
                let mut dialog = rfd::FileDialog::new().set_parent(&self.window);
                if let Some(name) = suggested.file_name() {
                    dialog = dialog.set_file_name(name.to_string_lossy());
                }
                if let Some(dir) = suggested.parent() {
                    dialog = dialog.set_directory(dir);
                }
                let chosen = dialog.save_file();
                unsafe {
                    let _ = match &chosen {
                        Some(file) => new.args.SetResultFilePath(&HSTRING::from(file.display().to_string())),
                        None => new.args.SetCancel(true),
                    };
                    let _ = deferral.Complete();
                }
                match chosen {
                    Some(file) => path = file,
                    None => continue,
                }
            }
            let (received, total) = downloads::progress(&new.operation);
            let item = downloads::Item {
                id: new.id,
                name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "файл".into()),
                path: path.display().to_string(),
                url: downloads::text(|p| unsafe { new.operation.Uri(p) }),
                total,
                received,
                state: "go".into(),
                time: now(),
            };
            self.downloads.insert(0, item);
            self.downloads.truncate(downloads::LIMIT);
            // Сразу на диск: если закрыть браузер посреди скачивания, запись не пропадёт.
            self.store.save("downloads.json", &self.downloads);
            self.operations.insert(new.id, (new.tab, new.operation));
            self.downloads_started += 1;
            if new.empty_tab && self.tabs.len() > 1 {
                self.close(new.tab);
            }
            if !self.fullscreen {
                self.open_downloads(self.popup_open && self.popup_by_user);
            }
            self.download_changed(new.id);
        }
    }

    fn download_changed(&mut self, id: u32) {
        let Some((_, operation)) = self.operations.get(&id) else { return };
        let (received, total) = downloads::progress(operation);
        let mut state = downloads::state(operation);
        let path = downloads::text(|p| unsafe { operation.ResultFilePath(p) });
        let Some(item) = self.downloads.iter_mut().find(|d| d.id == id) else { return };
        // Пауза у движка не всегда отличается от хода, поэтому помним её сами.
        if state == "go" && item.state == "paused" {
            state = "paused";
        }
        item.received = received;
        item.total = total;
        item.state = state.into();
        if !path.is_empty() {
            item.path = path;
        }
        self.downloads_dirty = true;
        self.dirty = true;
        if !item.active() {
            if state == "done" {
                self.downloads_fresh = !self.popup_open;
            }
            self.operations.remove(&id);
            let busy: Vec<u32> = self.operations.values().map(|o| o.0).collect();
            self.held.retain(|(tab, _)| busy.contains(tab));
            self.store.save("downloads.json", &self.downloads);
        }
    }

    fn open_downloads(&mut self, by_user: bool) {
        self.popup_by_user = by_user;
        self.downloads_fresh = false;
        let was_open = std::mem::replace(&mut self.popup_open, true);
        if self.popup.is_none() {
            match self.create_popup() {
                Ok(view) => self.popup = Some(view),
                Err(e) => {
                    self.popup_open = false;
                    return self.toast(&format!("Список загрузок не открылся: {e}"));
                }
            }
        }
        self.place_popup();
        if let Some(view) = &self.popup {
            let _ = view.set_visible(true);
            if !was_open || by_user {
                let _ = view.evaluate_script(&format!("window.Downloads&&Downloads.opened({by_user})"));
            }
            if by_user {
                let _ = view.focus();
            }
        }
        self.downloads_dirty = true;
        self.dirty = true;
    }

    fn close_downloads(&mut self) {
        if !std::mem::replace(&mut self.popup_open, false) {
            return;
        }
        self.popup_closed = Instant::now();
        self.dirty = true;
        if let Some(view) = &self.popup {
            let _ = view.set_visible(false);
            let _ = view.focus_parent();
        }
    }

    fn create_popup(&mut self) -> anyhow::Result<WebView> {
        let ipc = self.events.clone();
        let view = WebViewBuilder::new_with_web_context(&mut self.context)
            .with_browser_extensions_enabled(true)
            .with_bounds(bounds(0.0, TABS + TOOLBAR, POPUP, 120.0))
            .with_visible(false)
            .with_focused(false)
            .with_custom_protocol("strizh".into(), |_, request| {
                let (mime, body) = asset(request.uri().path());
                wry::http::Response::builder()
                    .header("Content-Type", format!("{mime}; charset=utf-8"))
                    .header("Content-Security-Policy", "default-src 'self'; style-src 'self' 'unsafe-inline'")
                    .body(std::borrow::Cow::Borrowed(body))
                    .unwrap()
            })
            .with_url("strizh://localhost/downloads.html")
            .with_navigation_handler(|url| url.starts_with("http://strizh.localhost/"))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_browser_accelerator_keys(false)
            .with_additional_browser_args(self.browser_args.clone())
            .with_ipc_handler(move |request| {
                if request.uri().host() == Some("strizh.localhost") {
                    let _ = ipc.send_event(Event::Ui(request.into_body()));
                }
            })
            .build_as_child(&self.window)?;
        Ok(view)
    }

    /// Окошко под кнопкой загрузок, поверх страницы.
    fn place_popup(&self) {
        let Some(view) = self.popup.as_ref().filter(|_| self.popup_open) else { return };
        let scale = self.window.scale_factor();
        let size = self.window.inner_size().to_logical::<f64>(scale);
        let top = TABS + TOOLBAR - 2.0;
        let width = POPUP.min(size.width - 16.0);
        let height = self.popup_height.min(size.height - top - 8.0).max(60.0);
        let _ = view.set_bounds(bounds(size.width - width - 8.0, top, width, height));
        let radius = if matches!(self.settings.style.as_str(), "gx" | "sharp") { 4.0 } else { 12.0 };
        downloads::raise(view, (width * scale) as i32, (height * scale) as i32, (radius * scale) as i32);
    }

    fn push_downloads(&self) {
        let Some(view) = self.popup.as_ref().filter(|_| self.popup_open) else { return };
        let items: Vec<Value> = self
            .downloads
            .iter()
            .map(|d| {
                let mut v = serde_json::to_value(d).unwrap_or_default();
                v["missing"] = json!(d.state == "done" && !std::path::Path::new(&d.path).is_file());
                v
            })
            .collect();
        let _ = view.evaluate_script(&format!(
            "window.Downloads&&(Downloads.look({}),Downloads.show({},{}))",
            self.look,
            json!(items),
            self.popup_by_user
        ));
    }

    fn download_action(&mut self, id: u32, action: &str) {
        let item = self.downloads.iter().find(|d| d.id == id).cloned();
        let operation = self.operations.get(&id).map(|o| o.1.clone());
        match (action, item, operation) {
            ("directory", ..) => {
                let file = self.downloads.first().map(|d| d.path.clone());
                match file {
                    Some(path) => downloads::reveal(&path),
                    None => self.toast("Пока ничего не скачано"),
                }
            }
            ("clear", ..) => {
                self.downloads.retain(|d| d.active());
                self.store.save("downloads.json", &self.downloads);
            }
            ("open", Some(d), _) if d.state == "done" => {
                if !downloads::open(&d.path) {
                    self.toast("Файл не открылся");
                }
                self.close_downloads();
            }
            ("folder", Some(d), _) => downloads::reveal(&d.path),
            ("remove", Some(d), _) if !d.active() => {
                self.downloads.retain(|x| x.id != id);
                self.store.save("downloads.json", &self.downloads);
            }
            ("retry", Some(d), _) if !d.url.is_empty() => {
                self.downloads.retain(|x| x.id != id);
                self.open_background(d.url);
            }
            ("pause", _, Some(o)) => {
                if unsafe { o.Pause() }.is_ok() {
                    if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                        d.state = "paused".into();
                    }
                }
            }
            ("resume", _, Some(o)) => {
                if unsafe { o.Resume() }.is_ok() {
                    if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                        d.state = "go".into();
                    }
                    self.download_changed(id);
                }
            }
            ("cancel", _, Some(o)) => {
                if unsafe { o.Cancel() }.is_ok() {
                    if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                        d.state = "cancelled".into();
                    }
                    self.download_changed(id);
                }
            }
            _ => {}
        }
        self.downloads_dirty = true;
        self.dirty = true;
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Ready => {
                self.refresh_extensions();
                engine::corners(self.window.hwnd() as isize, self.settings.style != "sharp");
                self.push_state();
                self.push_view_data();
                if self.tabs.iter().any(|t| t.id == self.active && t.url.is_empty()) {
                    self.focus_address();
                }
            }
            Command::NewTab { url, background } => match url {
                Some(url) if background => self.open_background(url),
                url => self.open(url.unwrap_or_default()),
            },
            Command::Close { id } => self.close(id),
            Command::Select { id } => self.select(id),
            Command::Go { input } => {
                if !input.trim().is_empty() {
                    let url = address(&input, &self.settings.search);
                    self.navigate(url);
                }
            }
            Command::Back => {
                if let Some(v) = self.current().and_then(|t| t.view.as_ref()) {
                    unsafe {
                        let _ = v.webview().GoBack();
                    }
                }
            }
            Command::Forward => {
                if let Some(v) = self.current().and_then(|t| t.view.as_ref()) {
                    unsafe {
                        let _ = v.webview().GoForward();
                    }
                }
            }
            Command::Reload => {
                if let Some(tab) = self.current() {
                    if let Some(v) = &tab.view {
                        unsafe {
                            let _ = if tab.loading { v.webview().Stop() } else { v.webview().Reload() };
                        }
                        tab.loading = false;
                    }
                }
                self.dirty = true;
            }
            Command::View { name } => self.show(&name),
            Command::Overlay { on } => {
                self.overlay = on;
                self.layout();
            }
            Command::Panel { name } => {
                self.panel = if self.panel == name { String::new() } else { name };
                // Панель стоит рядом со страницей; из раздела настроек возвращаемся к ней.
                if self.panel == "customize" {
                    self.view = "page".into();
                }
                self.layout();
                self.dirty = true;
            }
            Command::Bookmark => {
                let Some((url, title)) = self.current().map(|t| (t.url.clone(), t.title.clone())) else { return };
                if url.is_empty() {
                    return;
                }
                match self.bookmarks.iter().position(|b| b.url == url) {
                    Some(i) => {
                        self.bookmarks.remove(i);
                    }
                    None => {
                        let title = if title.is_empty() { url.clone() } else { title };
                        self.bookmarks.push(Bookmark { title, url, folder: String::new() });
                    }
                }
                self.store.save("bookmarks.json", &self.bookmarks);
                self.push_view_data();
                self.dirty = true;
            }
            Command::BookmarkMenu { url } => self.bookmark_menu(url),
            Command::MoveShortcut { from, to } => {
                let list = &mut self.settings.shortcuts;
                if from < list.len() && to < list.len() && from != to {
                    let item = list.remove(from);
                    list.insert(to, item);
                    self.save_settings();
                }
            }
            Command::PickWallpaper => {
                let picked = rfd::FileDialog::new()
                    .set_parent(&self.window)
                    .add_filter("Картинки и видео", &["jpg", "jpeg", "png", "webp", "bmp", "gif", "avif", "mp4", "webm"])
                    .pick_file();
                if let Some(file) = picked {
                    self.use_wallpaper(&file);
                }
            }
            Command::PickWallpaperFolder => {
                if let Some(dir) = rfd::FileDialog::new().set_parent(&self.window).pick_folder() {
                    self.settings.wallpaper_dir = dir.display().to_string();
                    let found = list_pictures(&self.settings.wallpaper_dir);
                    if found.is_empty() {
                        self.toast("В этой папке нет картинок");
                    }
                    if let Ok(mut pictures) = self.pictures.lock() {
                        *pictures = found;
                    }
                    self.save_settings();
                }
            }
            Command::FolderWallpaper { index } => {
                let file = self.pictures.lock().ok().and_then(|p| p.get(index).cloned());
                if let Some(file) = file {
                    self.use_wallpaper(&file);
                }
            }
            Command::ExtensionInstall { source } => match extensions::store_id(&source).map(str::to_string) {
                Some(id) => {
                    self.toast("Скачиваю расширение");
                    let (agent, done) = (blocker::agent(self.proxy.port), self.events.clone());
                    std::thread::spawn(move || {
                        let bytes = agent.map_err(|e| e.to_string()).and_then(|a| extensions::download(&a, &id));
                        let _ = done.send_event(Event::ExtensionFile(bytes));
                    });
                }
                None => self.toast("Вставьте ссылку на расширение из Chrome Web Store"),
            },
            Command::ExtensionFile => {
                let picked = rfd::FileDialog::new().set_parent(&self.window).add_filter("Расширение", &["crx", "zip"]).pick_file();
                if let Some(file) = picked {
                    self.extension_bytes(std::fs::read(file).map_err(|e| e.to_string()));
                }
            }
            Command::ExtensionFolder => {
                if let Some(dir) = rfd::FileDialog::new().set_parent(&self.window).pick_folder() {
                    self.extension_add(dir);
                }
            }
            Command::ExtensionToggle { id, on } => {
                let done = self.events.clone();
                extensions::enable(&self.ui, id, on, move || {
                    let _ = done.send_event(Event::ExtensionsChanged);
                });
            }
            Command::ExtensionRemove { id } => {
                if let Some(dir) = self.extension_dirs.remove(&id) {
                    // Удаляются только файлы, которые браузер распаковал сам.
                    if dir.starts_with(self.store.dir.join("extensions")) {
                        let _ = std::fs::remove_dir_all(dir);
                    }
                    self.store.save("extensions.json", &self.extension_dirs);
                }
                let done = self.events.clone();
                extensions::remove(&self.ui, id, move || {
                    let _ = done.send_event(Event::ExtensionsChanged);
                });
            }
            Command::ExtensionOpen { id } => {
                let page = self.extension_dirs.get(&id).and_then(|d| extensions::manifest(d)).and_then(|m| extensions::page(&m));
                if let Some(page) = page {
                    self.open(format!("chrome-extension://{id}/{page}"));
                }
            }
            Command::RemoveBookmark { url } => {
                self.bookmarks.retain(|b| b.url != url);
                self.store.save("bookmarks.json", &self.bookmarks);
                self.push_view_data();
                self.dirty = true;
            }
            Command::ClearHistory => {
                self.history.clear();
                self.store.save("history.json", &self.history);
                self.push_view_data();
                self.dirty = true;
            }
            Command::Suggest { q } => {
                let q = q.to_lowercase();
                let hit = |t: &str, u: &str| u.to_lowercase().contains(&q) || t.to_lowercase().contains(&q);
                let mut seen = std::collections::HashSet::new();
                let list: Vec<Value> = self
                    .bookmarks
                    .iter()
                    .filter(|b| hit(&b.title, &b.url))
                    .map(|b| (&b.title, &b.url, "закладка"))
                    .take(4)
                    .chain(self.history.iter().filter(|v| hit(&v.title, &v.url)).map(|v| (&v.title, &v.url, "история")))
                    .filter(|x| seen.insert(x.1.clone()))
                    .take(8)
                    .map(|(title, url, from)| json!({ "title": title, "url": url, "from": from }))
                    .collect();
                self.call("data", json!({ "suggestions": list, "q": q }));
            }
            Command::ToggleSite => {
                let Some(url) = self.current().map(|t| t.url.clone()) else { return };
                let Some(host) = hooks::host_of(&url) else { return };
                if self.rules.borrow().allows(&url) {
                    self.settings.allowed_sites.retain(|s| host != *s && !host.ends_with(&format!(".{s}")));
                } else {
                    self.settings.allowed_sites.push(host);
                }
                self.save_settings();
                self.reload_current();
            }
            Command::Set { key, value } => {
                if key == "vpn_preferred" || key == "vpn_custom" {
                    let Some(v) = value.as_str() else { return };
                    if key == "vpn_custom" {
                        self.settings.vpn_custom = v.into();
                        if self.settings.vpn == "custom" {
                            self.set_vpn(true);
                        }
                    } else {
                        self.settings.vpn_preferred = v.into();
                        if self.settings.vpn != "off" {
                            self.set_vpn(false);
                        }
                    }
                } else if key == "remove_allowed" {
                    self.settings.allowed_sites.retain(|s| Some(s.as_str()) != value.as_str());
                } else if !change(&mut self.settings, &key, value) {
                    return;
                }
                self.save_settings();
                engine::corners(self.window.hwnd() as isize, self.settings.style != "sharp");
                self.layout();
            }
            Command::Vpn { on } => self.set_vpn(on),
            Command::VpnCheck => self.check_vpn(),
            Command::UpdateLists => {
                self.lists_status = "Списки фильтров обновляются".into();
                let done = self.events.clone();
                let engines = self.rules.borrow().engines.clone();
                blocker::load(self.store.dir.clone(), engines, self.proxy.port, true, move |s| {
                    let _ = done.send_event(Event::Lists(s));
                });
                self.dirty = true;
            }
            Command::Reveal { index, copy } => self.protected(extra::Protected::Reveal { index, copy }),
            Command::DeleteLogin { index } => {
                if index < self.logins.len() {
                    self.logins.remove(index);
                    self.save_logins();
                    self.push_view_data();
                    self.dirty = true;
                }
            }
            Command::SavePassword { save } => {
                if let Some(p) = self.pending.take() {
                    if save {
                        match self.logins.iter_mut().find(|l| l.origin == p.origin && l.username == p.username) {
                            Some(l) => l.password = p.password,
                            None => self.logins.push(p),
                        }
                        self.save_logins();
                    }
                }
                self.layout();
                self.dirty = true;
            }
            Command::Import { wanted } => {
                let events = self.events.clone();
                match import::default_profile() {
                    Some(root) => {
                        std::thread::spawn(move || {
                            let _ = events.send_event(Event::Imported(Box::new(import::run(&root, wanted))));
                        });
                    }
                    None => self.toast("Профиль Opera GX не найден"),
                }
            }
            Command::Key { name } => self.shortcut(&name),
            Command::Window { action } => match action.as_str() {
                "minimize" => self.window.set_minimized(true),
                "maximize" => self.window.set_maximized(!self.window.is_maximized()),
                "fullscreen" => self.set_fullscreen(!self.fullscreen),
                _ => self.quit = true,
            },
            Command::Drag => {
                let _ = self.window.drag_window();
            }
            Command::Resize { edge } => {
                let direction = match edge.as_str() {
                    "n" => ResizeDirection::North,
                    "s" => ResizeDirection::South,
                    "e" => ResizeDirection::East,
                    "w" => ResizeDirection::West,
                    "ne" => ResizeDirection::NorthEast,
                    "nw" => ResizeDirection::NorthWest,
                    "se" => ResizeDirection::SouthEast,
                    _ => ResizeDirection::SouthWest,
                };
                let _ = self.window.drag_resize_window(direction);
            }
            Command::Move { id, to } => {
                if let Some(from) = self.index(id) {
                    let tab = self.tabs.remove(from);
                    // Перетаскивание не смешивает закреплённые с обычными.
                    let edge = self.tabs.iter().take_while(|t| t.pinned).count();
                    let to = if tab.pinned { to.min(edge) } else { to.clamp(edge, self.tabs.len()) };
                    self.tabs.insert(to, tab);
                    self.dirty = true;
                }
            }
            Command::Home => {
                if self.settings.home_page.trim().is_empty() {
                    self.open(String::new());
                } else {
                    let url = address(&self.settings.home_page, &self.settings.search);
                    self.navigate(url);
                }
            }
            Command::Downloads => {
                // Щелчок по кнопке сначала уводит фокус из окошка и закрывает его.
                if self.popup_open {
                    self.close_downloads();
                } else if self.popup_closed.elapsed().as_millis() > 300 {
                    self.open_downloads(true);
                }
            }
            Command::DownloadsPopup { open } => {
                if open {
                    self.open_downloads(true);
                } else {
                    self.close_downloads();
                }
            }
            Command::PopupReady => {
                self.downloads_dirty = true;
                if let Some(view) = &self.popup {
                    let _ = view.evaluate_script(&format!("Downloads.opened({})", self.popup_by_user));
                }
            }
            Command::PopupHeight { height } => {
                if (height - self.popup_height).abs() > 0.5 {
                    self.popup_height = height;
                    self.place_popup();
                }
            }
            Command::DownloadAction { id, action } => self.download_action(id, &action),
            Command::Look { h, k, mode, style } => {
                self.look = json!({ "h": h, "k": k, "mode": mode, "style": style });
                self.downloads_dirty = true;
                self.place_popup();
            }
            Command::BackupExport { password } => self.protected(extra::Protected::Export { password }),
            Command::BackupImport { password } => self.restore(&password),
            Command::CheckUpdate => self.check_update(true),
            Command::OpenUpdate => {
                if let Some(page) = self.release.as_ref().map(|r| r.page.clone()) {
                    self.open(page);
                }
            }
            Command::InstallUpdate => self.install_update(),
            Command::ShotMenu => self.shot_menu(),
            Command::ShotSave { data } => self.shot_save(&data),
            Command::TabMenu { id } => self.tab_menu(id),
            Command::Mute { id } => self.toggle_mute(id),
            Command::ExtensionPopup { id, right } => self.extension_popup(id, right),
            Command::ExtensionPopupClose => self.close_extension(),
            Command::Print => {
                if let Some(v) = self.current().and_then(|t| t.view.as_ref()) {
                    engine::print(v);
                }
            }
            Command::Zoom { delta } => {
                let zoom = if delta == 0 { 100 } else { (i32::from(self.settings.zoom) + delta).clamp(50, 250) };
                self.settings.zoom = zoom as u16;
                self.save_settings();
            }
            Command::AddShortcut { title, url, index, color } => {
                if url.trim().is_empty() {
                    return;
                }
                let url = address(&url, &self.settings.search);
                let title = if title.trim().is_empty() {
                    hooks::host_of(&url).unwrap_or_else(|| url.clone())
                } else {
                    title.trim().to_string()
                };
                let item = Shortcut { title, url, color };
                match index.and_then(|i| self.settings.shortcuts.get_mut(i)) {
                    Some(old) => *old = item,
                    None => self.settings.shortcuts.push(item),
                }
                self.save_settings();
            }
            Command::RemoveShortcut { index } => {
                if index < self.settings.shortcuts.len() {
                    self.settings.shortcuts.remove(index);
                    self.save_settings();
                }
            }
            Command::Wallpaper { data } => {
                use base64::Engine as _;
                let bytes = data
                    .strip_prefix("data:image/jpeg;base64,")
                    .and_then(|b| base64::prelude::BASE64_STANDARD.decode(b).ok());
                match bytes.map(|b| std::fs::write(self.store.dir.join("wallpaper.jpg"), b)) {
                    Some(Ok(())) => {
                        self.settings.wallpaper = "custom".into();
                        self.settings.wallpaper_version += 1;
                        self.save_settings();
                    }
                    _ => self.toast("Не удалось сохранить картинку"),
                }
            }
            Command::PickDownloadDir => {
                if let Some(dir) = rfd::FileDialog::new().set_parent(&self.window).pick_folder() {
                    self.settings.download_dir = dir.display().to_string();
                    self.save_settings();
                }
            }
            Command::ClearData { history, cookies, cache } => {
                if history {
                    self.history.clear();
                    self.closed.clear();
                    self.save_history();
                }
                engine::clear(&self.ui, cookies, cache);
                self.toast("Данные очищены");
                self.push_view_data();
                self.dirty = true;
            }
            Command::DefaultBrowser => {
                if let Err(e) = system::register_and_open_settings() {
                    self.toast(&format!("Не удалось зарегистрировать браузер: {e}"));
                } else {
                    self.toast("Выберите Qvirq в открывшихся параметрах Windows");
                }
            }
            Command::ResetSettings => {
                // Ярлыки, исключения и адрес своего сервера — это данные, а не настройки.
                let old = std::mem::take(&mut self.settings);
                self.settings.shortcuts = old.shortcuts;
                self.settings.allowed_sites = old.allowed_sites;
                self.settings.vpn_custom = old.vpn_custom;
                self.settings.vpn = old.vpn;
                self.settings.vpn_preferred = old.vpn_preferred;
                self.save_settings();
                self.layout();
            }
            Command::Download { what } => {
                if what == "warp" {
                    self.open("https://one.one.one.one/".into());
                }
            }
        }
    }

    fn reload_current(&mut self) {
        if let Some(v) = self.current().and_then(|t| t.view.as_ref()) {
            // Скрипт страницы меняется асинхронно, перезагрузка идёт после него.
            unsafe {
                let _ = v.webview().Reload();
            }
        }
    }

    fn shortcut(&mut self, name: &str) {
        match name {
            "new" => self.open(String::new()),
            "close" => self.close(self.active),
            "reopen" => {
                if let Some(t) = self.closed.pop() {
                    let id = self.push_tab(t.url, t.title);
                    self.select(id);
                }
            }
            "address" => self.focus_address(),
            "bookmark" => self.command(Command::Bookmark),
            "history" => self.show("history"),
            "downloads" => self.command(Command::Downloads),
            "screenshot" => self.shot_menu(),
            "search-tabs" => {
                let _ = self.ui.focus();
                self.call("searchTabs", Value::Null);
            }
            "fullscreen" => self.set_fullscreen(!self.fullscreen),
            "bar" => {
                self.settings.bookmarks_bar = !self.settings.bookmarks_bar;
                self.save_settings();
                self.layout();
            }
            "next" | "prev" => {
                if let Some(i) = self.index(self.active) {
                    let n = self.tabs.len();
                    let j = if name == "next" { (i + 1) % n } else { (i + n - 1) % n };
                    self.select(self.tabs[j].id);
                }
            }
            t => {
                if let Some(n) = t.strip_prefix('t').and_then(|n| n.parse::<usize>().ok()) {
                    let i = if n == 9 { self.tabs.len() } else { n };
                    if let Some(tab) = self.tabs.get(i.wrapping_sub(1)) {
                        self.select(tab.id);
                    }
                }
            }
        }
    }

    fn tab_event(&mut self, id: u32, event: TabEvent) {
        let Some(i) = self.index(id) else { return };
        let active = id == self.active;
        match event {
            TabEvent::Started => {
                self.tabs[i].loading = true;
                self.tabs[i].blocked.clear();
                self.tabs[i].favicon.clear();
            }
            TabEvent::Source(url) => {
                if url.starts_with("http") || url.starts_with("file") {
                    self.tabs[i].url = url;
                }
            }
            TabEvent::Completed(ok) => {
                self.tabs[i].loading = false;
                // Событие о значке приходит не всегда, поэтому читаем его и после загрузки.
                if let Some(c) = self.tabs[i].view.as_ref().and_then(|v| v.webview().cast::<ICoreWebView2_15>().ok()) {
                    let mut p = windows_core::PWSTR::null();
                    if unsafe { c.FaviconUri(&mut p) }.is_ok() {
                        let uri = webview2_com::take_pwstr(p);
                        if !uri.is_empty() {
                            self.tabs[i].favicon = uri;
                        }
                    }
                }
                self.remember_icon(i);
                if ok {
                    let (url, title) = (self.tabs[i].url.clone(), self.tabs[i].title.clone());
                    if url.starts_with("http") && self.history.first().is_none_or(|v| v.url != url) {
                        self.history.insert(0, Visit { title, url: url.clone(), at: now() });
                        self.history.truncate(HISTORY_LIMIT);
                        self.history_dirty = true;
                    }
                    self.autofill(i);
                }
            }
            TabEvent::Title(title) => {
                if let Some(v) = self.history.first_mut().filter(|v| v.url == self.tabs[i].url) {
                    v.title = title.clone();
                    self.history_dirty = true;
                }
                self.tabs[i].title = title;
            }
            TabEvent::Favicon(url) => {
                self.tabs[i].favicon = url;
                self.remember_icon(i);
            }
            TabEvent::Fullscreen(on) => {
                if active {
                    self.set_fullscreen(on);
                }
                return;
            }
            TabEvent::Arrows(back, forward) => {
                self.tabs[i].back = back;
                self.tabs[i].forward = forward;
            }
            TabEvent::Blocked(url, kind) => {
                let host = hooks::host_of(&url).unwrap_or_else(|| "прочее".into());
                self.tabs[i].blocked.entry(host).or_insert((0, kind)).0 += 1;
                self.blocked_total += 1;
                if !active {
                    return;
                }
            }
            TabEvent::Audio(playing) => self.tabs[i].audio = playing,
            TabEvent::Asleep(ok) => {
                // Не получилось — попробуем ещё раз позже, а не на каждом шаге.
                self.tabs[i].asleep = ok && !active;
                self.tabs[i].used = Instant::now();
            }
            TabEvent::Message(source, body) => {
                self.page_message(i, &source, &body);
                return;
            }
        }
        self.dirty = true;
    }

    fn remember_icon(&mut self, i: usize) {
        let tab = &self.tabs[i];
        if !tab.favicon.starts_with("http") {
            return;
        }
        if let Some(host) = hooks::host_of(&tab.url) {
            if self.icons.get(&host) != Some(&tab.favicon) {
                self.icons.insert(host, tab.favicon.clone());
                self.store.save("icons.json", &self.icons);
            }
        }
    }

    fn autofill(&self, i: usize) {
        if !self.settings.autofill_passwords {
            return;
        }
        let tab = &self.tabs[i];
        let (Some(view), Some(origin)) = (&tab.view, import::origin(&tab.url)) else { return };
        if let Some(l) = self.logins.iter().find(|l| l.origin == origin) {
            let args = json!([l.origin, l.username, l.password]);
            let _ = view.evaluate_script(&format!("({})(...{args})", include_str!("ui/fill.js")));
        }
    }

    fn page_message(&mut self, i: usize, source: &str, body: &str) {
        let Ok(msg) = serde_json::from_str::<Value>(body) else { return };
        let url = self.tabs[i].url.clone();
        match msg["t"].as_str() {
            Some(t @ ("hello" | "dom")) => {
                let rules = self.rules.borrow();
                if !rules.ads || rules.allows(&url) {
                    return;
                }
                let Ok(guard) = rules.engines.read() else { return };
                let Some(engines) = guard.as_ref() else { return };
                let list = |key: &str| -> Vec<String> {
                    msg[key].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect()
                };
                let css = if t == "hello" {
                    engines.page_css(source)
                } else {
                    engines.generic_css(source, &list("classes"), &list("ids"))
                };
                if let (false, Some(view)) = (css.is_empty(), &self.tabs[i].view) {
                    // Таблица стилей через CSSOM не блокируется политикой CSP сайта.
                    let _ = view.evaluate_script(&format!(
                        "(()=>{{const s=new CSSStyleSheet();s.replaceSync({});document.adoptedStyleSheets=[...document.adoptedStyleSheets,s]}})()",
                        json!(css)
                    ));
                }
            }
            Some("bg") => self.background_click = Some(std::time::Instant::now()),
            Some("login") if self.tabs[i].id == self.active && self.settings.offer_passwords => {
                let (Some(origin), Some(password)) = (import::origin(source), msg["p"].as_str()) else { return };
                let username = msg["u"].as_str().unwrap_or("").to_string();
                if password.is_empty()
                    || self.logins.iter().any(|l| l.origin == origin && l.username == username && l.password == password)
                {
                    return;
                }
                self.pending = Some(Login { origin, username, password: password.to_string() });
                self.layout();
                self.dirty = true;
            }
            _ => {}
        }
    }

    /// Вызывается, когда очередь событий опустела: одна отрисовка на пачку изменений.
    /// Как часто проверять, не пора ли вкладкам спать. Таймер переставляется на каждом событии,
    /// поэтому срабатывает в затишье — тогда, когда вкладками и не пользуются.
    fn tick(&self) -> Duration {
        #[cfg(debug_assertions)]
        if std::env::var_os("STRIZH_SLEEP_SECONDS").is_some() {
            return Duration::from_secs(2);
        }
        Duration::from_secs(30)
    }

    fn flush(&mut self) {
        if self.history_dirty && self.history_saved.elapsed() > Duration::from_secs(5) {
            self.save_history();
        }
        if std::mem::take(&mut self.downloads_dirty) {
            self.push_downloads();
        }
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        if self.bar_was != self.bar_shown() {
            self.bar_was = !self.bar_was;
            self.layout();
        }
        self.push_state();
        self.save_session();
    }

    fn save_history(&mut self) {
        self.store.save("history.json", &self.history);
        self.history_dirty = false;
        self.history_saved = Instant::now();
    }

    fn save_session(&self) {
        let tabs: Vec<&Tab> = self.tabs.iter().filter(|t| !t.url.is_empty()).collect();
        self.store.save(
            "session.json",
            &Session {
                active: tabs.iter().position(|t| t.id == self.active).unwrap_or(0),
                tabs: tabs.iter().map(|t| SavedTab { url: t.url.clone(), title: t.title.clone(), pinned: t.pinned }).collect(),
                blocked_total: self.blocked_total,
            },
        );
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

fn main() {
    if let Err(e) = run() {
        single::error(&format!("Qvirq не запустился: {e:#}\n\nПроверьте, что установлен Microsoft Edge WebView2."));
    }
}

fn run() -> anyhow::Result<()> {
    let store = Store::open()?;
    // Два экземпляра делили бы один профиль движка, поэтому второй только показывает первый.
    let Some(_instance) = single::acquire(&store.dir) else { return Ok(()) };
    let event_loop = EventLoopBuilder::<Event>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title("Qvirq")
        .with_inner_size(LogicalSize::new(1280.0, 820.0))
        .with_min_inner_size(LogicalSize::new(880.0, 560.0))
        .with_decorations(false)
        .with_undecorated_shadow(true)
        .with_window_icon(icon(32))
        .with_taskbar_icon(icon(256))
        .build(&event_loop)?;
    single::remember(&store.dir, &window);
    let mut app = App::new(window, event_loop.create_proxy())?;

    let mut leaving = false;
    event_loop.run(move |event, _, flow| {
        if let TaoEvent::NewEvents(tao::event::StartCause::ResumeTimeReached { .. }) = event {
            app.sleep_idle();
        }
        *flow = ControlFlow::WaitUntil(Instant::now() + app.tick());
        match event {
            TaoEvent::WindowEvent { event: WindowEvent::CloseRequested, .. } => app.quit = true,
            TaoEvent::WindowEvent { event: WindowEvent::Focused(true), .. } => {
                // Ссылка, открытая из другой программы, пока браузер уже запущен.
                if let Some(url) = single::take_url(&app.store.dir) {
                    app.open(url);
                }
            }
            TaoEvent::WindowEvent { event: WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }, .. } => {
                app.layout();
                if std::mem::replace(&mut app.maximized, app.window.is_maximized()) != app.window.is_maximized() {
                    app.dirty = true;
                }
            }
            TaoEvent::UserEvent(e) => match e {
                Event::ExtensionBlur => app.extension_blur(),
                Event::ExtensionClose => app.close_extension(),
                Event::ExtensionMeasure => app.measure_extension(),
                Event::ExtensionSize(w, h) => app.size_extension(w, h),
                Event::Update(found) => app.update_checked(found),
                Event::Downloaded(file) => app.update_downloaded(file),
                Event::Shot(kind, data) => app.shot_ready(kind, data),
                Event::Verified(action, ok) => app.verified(action, ok),
                Event::Ui(body) => match serde_json::from_str(&body) {
                    Ok(c) => app.command(c),
                    Err(e) => eprintln!("неизвестная команда интерфейса: {e}"),
                },
                Event::Tab(id, e) => app.tab_event(id, e),
                Event::Extensions(found) => {
                    app.extensions = found;
                    app.close_extension();
                    app.refresh_buttons();
                }
                Event::ExtensionsChanged => app.refresh_extensions(),
                Event::ExtensionFile(bytes) => app.extension_bytes(bytes),
                Event::ExtensionAdded(result, dir) => match result {
                    Ok(info) => {
                        app.toast(&format!("Расширение установлено: {}", info.name));
                        app.extension_dirs.insert(info.id, dir);
                        app.store.save("extensions.json", &app.extension_dirs);
                        app.refresh_extensions();
                    }
                    Err(e) => app.toast(&e),
                },
                Event::Popup(url) => {
                    // Средняя кнопка и Ctrl+клик открывают вкладку, не уводя с текущей страницы.
                    if app.background_click.take().is_some_and(|t| t.elapsed().as_millis() < 1500) {
                        app.open_background(url);
                    } else {
                        app.open(url);
                    }
                }
                Event::Shortcut(name) => app.shortcut(name),
                Event::Lists(status) => {
                    app.lists_status = status;
                    app.dirty = true;
                }
                Event::Imported(got) => app.apply_import(*got),
                Event::DownloadStarted => app.download_started(),
                Event::DownloadChanged(id) => app.download_changed(id),
                Event::WarpStarted(result) => {
                    app.warp_starting = false;
                    match result {
                        Ok(()) => app.set_vpn(true),
                        Err(e) => {
                            app.toast(&e);
                            app.show("settings");
                        }
                    }
                }
                Event::VpnChecked(result) => {
                    if app.settings.vpn != "off" || result.is_err() {
                        app.vpn_status = result.unwrap_or_else(|e| e);
                        app.toast(&app.vpn_status);
                    } else {
                        app.vpn_status = result.unwrap_or_default();
                    }
                    app.dirty = true;
                }
            },
            TaoEvent::MainEventsCleared => app.flush(),
            _ => {}
        }
        // После согласия на выход цикл ещё получает события, поэтому спрашиваем один раз.
        if app.quit && !leaving {
            if app.may_quit() {
                leaving = true;
                app.save_session();
                app.save_history();
            } else {
                app.quit = false;
            }
        }
        if leaving {
            // Установщик запускается только после согласия на выход.
            if let Some(file) = app.run_after_quit.take() {
                #[cfg(debug_assertions)]
                if std::env::var_os("STRIZH_UPDATE_NO_RUN").is_some() {
                    eprintln!("update ready: {}", file.display());
                    *flow = ControlFlow::Exit;
                    return;
                }
                let _ = std::process::Command::new(file).spawn();
            }
            *flow = ControlFlow::Exit;
        }
    });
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
