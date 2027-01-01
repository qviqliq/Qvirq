//! Команды интерфейса.

use super::*;

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "camelCase")]
pub(super) enum Command {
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
    /// Видео текущей страницы поверх всех окон.
    Pip,
    OpenLog,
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
    RefreshNews,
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

impl App {
    pub fn tab_menu(&mut self, id: u32) {
        let Some(i) = self.index(id) else { return };
        let tab = &self.tabs[i];
        let items = [
            if tab.pinned { "Открепить" } else { "Закрепить" },
            if tab.muted { "Включить звук" } else { "Выключить звук" },
            "Дублировать",
            if self.partner(id).is_some() { "Убрать разделение экрана" } else { "Открыть рядом" },
            "Видео поверх окон",
            "",
            "Закрыть",
            "Закрыть остальные, кроме закреплённых",
            "Открыть закрытую вкладку",
            "",
            "Переместить влево",
            "Переместить вправо",
        ];
        match menu::popup(self.window.hwnd() as isize, &items) {
            Some(0) => self.pin(id),
            Some(1) => self.toggle_mute(id),
            Some(2) => {
                let url = self.tabs[i].url.clone();
                self.open(url);
            }
            Some(3) => {
                if self.partner(id).is_some() {
                    self.unsplit();
                } else if id != self.active {
                    self.split_with(id);
                } else {
                    // На текущей вкладке: рядом встаёт та, которую смотрели последней.
                    let other = self.tabs.iter().filter(|t| t.id != id && !t.url.is_empty() && section(&t.url).is_none());
                    match other.max_by_key(|t| t.used).map(|t| t.id) {
                        Some(other) => self.split_with(other),
                        None => self.toast("Откройте вторую вкладку с сайтом"),
                    }
                }
            }
            Some(4) => {
                self.select(id);
                self.picture_in_picture();
            }
            Some(6) => self.close(id),
            Some(7) => {
                let others: Vec<u32> = self.tabs.iter().filter(|t| t.id != id && !t.pinned).map(|t| t.id).collect();
                self.select(id);
                for other in others {
                    self.close(other);
                }
            }
            Some(8) => self.shortcut("reopen"),
            Some(10) => self.command(Command::Move { id, to: i.saturating_sub(1) }),
            Some(11) => self.command(Command::Move { id, to: i + 1 }),
            _ => {}
        }
    }

    pub(super) fn shortcut(&mut self, name: &str) {
        match name {
            "new" => self.open(String::new()),
            "close" => self.close(self.active),
            "reopen" => {
                if let Some(t) = self.closed.pop() {
                    self.tab_sound(sounds::Tab::Open);
                    let id = self.push_tab(t.url, t.title);
                    self.select(id);
                }
            }
            "address" => self.focus_address(),
            "bookmark" => self.command(Command::Bookmark),
            "history" => self.show("history"),
            "downloads" => self.show("downloads"),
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

    pub(super) fn command(&mut self, command: Command) {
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
                self.layout();
                self.dirty = true;
            }
            Command::Bookmark => {
                let Some((url, title)) = self.current().map(|t| (t.url.clone(), t.title.clone())) else { return };
                if url.is_empty() || section(&url).is_some() {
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
                let Some(host) = import::host_of(&url) else { return };
                if self.rules.borrow().allows(&url) {
                    self.settings.allowed_sites.retain(|s| host != *s && !host.ends_with(&format!(".{s}")));
                } else {
                    self.settings.allowed_sites.push(host);
                }
                self.save_settings();
                self.reload_current();
            }
            Command::Set { key, value } => {
                let preview = key == "tab_volume" || (key == "tab_sounds" && value == json!(true));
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
                // Включили автопроверку — проверить сразу, а не через несколько часов.
                if key == "check_updates" {
                    self.check_update(false);
                }
                // Новую громкость сразу слышно.
                if preview {
                    self.tab_sound(sounds::Tab::Open);
                }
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
            Command::Reveal { index, copy } => self.protected(Protected::Reveal { index, copy }),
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
            Command::BackupExport { password } => self.protected(Protected::Export { password }),
            Command::BackupImport { password } => self.restore(&password),
            Command::CheckUpdate => self.check_update(true),
            Command::RefreshNews => {
                self.news_error.clear();
                self.refresh_news(true);
                self.dirty = true;
            }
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
                    import::host_of(&url).unwrap_or_else(|| url.clone())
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
            Command::Pip => self.picture_in_picture(),
            Command::OpenLog => match errlog::file() {
                Some(file) => {
                    downloads::open(&file.to_string_lossy());
                }
                None => self.toast("Ошибок пока не было"),
            },
            Command::Download { what } => {
                if what == "warp" {
                    self.open("https://one.one.one.one/".into());
                }
            }
        }
    }

    pub(super) fn bookmark_menu(&mut self, url: String) {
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
}
