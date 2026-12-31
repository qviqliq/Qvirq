//! Раскладка окна и то, что видит интерфейс.

use super::*;

impl App {
    pub fn close_extension(&mut self) {
        if let Some((id, view, _)) = self.ext_popup.take() {
            let _ = view.set_visible(false);
            let _ = view.focus_parent();
            self.ext_closed = (id, Instant::now());
            self.dirty = true;
        }
    }

    pub fn place_extension(&self) {
        let Some((_, view, (width, height, right))) = &self.ext_popup else { return };
        let scale = self.window.scale_factor();
        let size = self.window.inner_size().to_logical::<f64>(scale);
        let top = TABS + TOOLBAR - 2.0;
        let height = height.min(size.height - top - 8.0);
        let x = (right - width).clamp(8.0, (size.width - width - 8.0).max(8.0));
        let _ = view.set_bounds(bounds(x, top, *width, height));
        downloads::raise(view, (width * scale) as i32, (height * scale) as i32, (8.0 * scale) as i32);
    }

    pub(super) fn close_downloads(&mut self) {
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

    pub(super) fn download_items(&self) -> Vec<Value> {
        self.downloads
            .iter()
            .map(|d| {
                let mut v = serde_json::to_value(d).unwrap_or_default();
                v["missing"] = json!(d.state == "done" && !std::path::Path::new(&d.path).is_file());
                v
            })
            .collect()
    }

    /// Окошко под кнопкой загрузок, поверх страницы.
    pub(super) fn place_popup(&self) {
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

    /// Показывает только активную страницу и подгоняет её под окно.
    pub(super) fn bar_shown(&self) -> bool {
        self.settings.bookmarks_bar && !self.bookmarks.is_empty()
    }

    /// Восемь сайтов, которые открывали чаще всего и которых ещё нет в ярлыках.
    pub(super) fn top_sites(&self) -> Vec<Value> {
        let pinned: Vec<String> = self.settings.shortcuts.iter().filter_map(|s| import::host_of(&s.url)).collect();
        let mut visits: HashMap<String, (usize, String)> = HashMap::new();
        for v in &self.history {
            let Ok(url) = url::Url::parse(&v.url) else { continue };
            let Some(host) = import::host_of(&v.url) else { continue };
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

    pub(super) fn layout(&mut self) {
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
        // Разделённый экран: обе вкладки пары рядом, в полноэкранном видео только текущая.
        let pair = self.split.filter(|(a, b)| !self.fullscreen && (*a == active || *b == active));
        for tab in &self.tabs {
            let Some(view) = &tab.view else { continue };
            let side = pair.and_then(|(a, b)| if tab.id == a { Some(0) } else if tab.id == b { Some(1) } else { None });
            if (tab.id == active || side.is_some()) && visible && !tab.url.is_empty() {
                let _ = view.set_bounds(side.map_or(area, |side| half(area, side)));
                let _ = view.set_visible(true);
            } else {
                let _ = view.set_visible(false);
            }
        }
        self.place_popup();
        self.place_extension();
    }

    /// Вкладка, стоящая рядом с этой на разделённом экране.
    pub(super) fn partner(&self, id: u32) -> Option<u32> {
        let (a, b) = self.split?;
        if id == a { Some(b) } else if id == b { Some(a) } else { None }
    }

    pub(super) fn set_fullscreen(&mut self, on: bool) {
        self.fullscreen = on;
        self.window.set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
        self.layout();
        self.dirty = true;
    }

    pub(super) fn call(&self, function: &str, value: Value) {
        let _ = self.ui.evaluate_script(&format!("window.App&&App.{function}({value})"));
    }

    pub(super) fn toast(&self, text: &str) {
        self.call("toast", json!(text));
    }

    pub(super) fn focus_address(&self) {
        let _ = self.ui.focus();
        self.call("focusAddress", Value::Null);
    }

    pub(super) fn download_summary(&self) -> Value {
        let active: Vec<&downloads::Item> = self.downloads.iter().filter(|d| d.active()).collect();
        let known = active.iter().all(|d| d.total > 0);
        let total: i64 = active.iter().map(|d| d.total.max(0)).sum();
        let received: i64 = active.iter().map(|d| d.received).sum();
        let progress = if known && total > 0 { received as f64 / total as f64 } else { -1.0 };
        json!({ "active": active.len(), "progress": progress, "fresh": self.downloads_fresh, "started": self.downloads_started, "open": self.popup_open })
    }

    pub(super) fn push_state(&mut self) {
        let tabs: Vec<Value> = self
            .tabs
            .iter()
            .map(|t| json!({ "id": t.id, "title": t.title, "url": t.url, "favicon": t.favicon, "loading": t.loading,
                "section": section(&t.url), "pinned": t.pinned, "muted": t.muted, "audio": t.audio, "media": t.media, "asleep": t.asleep,
                "split": self.partner(t.id).is_some() }))
            .collect();
        let tab = self.tabs.iter().find(|t| t.id == self.active);
        // У раздела браузера адресная строка пустая.
        let url = tab.map(|t| t.url.as_str()).filter(|u| section(u).is_none()).unwrap_or("");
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
            "site": import::host_of(url),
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
            "news": if self.settings.news { json!({ "items": self.news, "error": self.news_error, "loading": self.news_loading }) } else { Value::Null },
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

    pub(super) fn icon_for(&self, url: &str) -> Option<&String> {
        self.icons.get(&import::host_of(url)?)
    }

    /// Данные открытого раздела. Пароли в список не попадают, только сайт и логин.
    pub(super) fn push_view_data(&self) {
        match self.view.as_str() {
            "bookmarks" => self.call("data", json!({ "bookmarks": self.bookmarks })),
            "history" => self.call("data", json!({ "history": &self.history[..self.history.len().min(1000)] })),
            "passwords" => self.call(
                "data",
                json!({ "passwords": self.logins.iter().enumerate()
                    .map(|(i, l)| json!({ "index": i, "origin": l.origin, "username": l.username }))
                    .collect::<Vec<_>>() }),
            ),
            "downloads" => self.call("data", json!({ "downloads": self.download_items() })),
            _ => {}
        }
    }

    pub(super) fn apply_glass(&self) {
        let dark = match self.settings.mode.as_str() {
            "light" => false,
            "dark" => true,
            _ => self.window.theme() == tao::window::Theme::Dark,
        };
        engine::glass(&self.ui, self.window.hwnd() as isize, self.see_through(), dark);
        self.clear_surface();
    }

    pub(super) fn see_through(&self) -> bool {
        self.settings.glass && self.settings.glass_desktop
    }

    pub(super) fn clear_surface(&self) {
        if self.see_through() {
            engine::clear_surface(self.window.hwnd() as isize);
        }
    }
}
