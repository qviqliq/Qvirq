//! Запуск: окно, профиль и прошлые вкладки.

use super::*;

impl App {
    pub(crate) fn new(window: Window, events: EventLoopProxy<Event>) -> anyhow::Result<Self> {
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
            news: Vec::new(), news_error: String::new(), news_at: None, news_loading: false,
            release: None,
            update_at: Instant::now(),
            updating: false,
            run_after_quit: None,
            bar_was: false,
            look: json!({ "h": 315, "k": 1, "mode": "dark", "style": "gx" }),
            icons,
            lists_status: "Списки фильтров загружаются".into(), vpn_status: String::new(),
            warp_starting: false,
            quit: false,
            blocked_total: session.blocked_total,
            leaving: false, split: None, gaming: None, dirty: true, history_dirty: false, history_saved: Instant::now(),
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
            // Без звука: пользователь эту вкладку не открывал.
            let id = app.push_tab(start, String::new());
            app.select(id);
        }
        app.check_update(false);
        Ok(app)
    }
}
