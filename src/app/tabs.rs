//! Вкладки и то, что происходит на страницах.

use super::*;

impl App {
    /// Разделы открываются в своих вкладках: уже открытый выбирается, пустая вкладка занимается им.
    pub(super) fn show(&mut self, view: &str) {
        if view == "page" {
            if self.view != "page" {
                self.close(self.active);
            }
            return;
        }
        if self.panel == "customize" {
            self.panel.clear();
        }
        self.close_downloads();
        let url = format!("{INTERNAL}{view}");
        if let Some(id) = self.tabs.iter().find(|t| t.url == url).map(|t| t.id) {
            return self.select(id);
        }
        match self.index(self.active) {
            Some(i) if self.tabs[i].url.is_empty() && self.tabs[i].view.is_none() => {
                self.tabs[i].url = url;
                self.tabs[i].title = section_title(view).into();
                self.select(self.active);
            }
            _ => {
                self.tab_sound(sounds::Tab::Open);
                let id = self.push_tab(url, section_title(view).into());
                self.select(id);
            }
        }
    }

    pub(super) fn push_tab(&mut self, url: String, title: String) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab::new(id, url, title));
        self.dirty = true;
        id
    }

    pub(super) fn index(&self, id: u32) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    pub(super) fn current(&mut self) -> Option<&mut Tab> {
        let id = self.active;
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub(super) fn page_script(&self) -> String {
        let cfg = json!({
            "ads": self.settings.block_ads, "allowed": self.settings.allowed_sites,
            "sounds": self.settings.key_sounds, "volume": self.settings.key_volume,
        });
        include_str!("../ui/page.js")
            .replace("__SOUND__", include_str!("../ui/sound.js"))
            .replace("__CFG__", &cfg.to_string())
    }

    pub(super) fn create_view(&mut self, i: usize) -> anyhow::Result<()> {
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

    pub(super) fn select(&mut self, id: u32) {
        let Some(i) = self.index(id) else { return };
        if let Some(old) = self.index(self.active) {
            self.tabs[old].used = Instant::now();
        }
        self.active = id;
        self.close_extension();
        self.wake_partner(id);
        self.tabs[i].used = Instant::now();
        if std::mem::take(&mut self.tabs[i].asleep) {
            if let Some(v) = &self.tabs[i].view {
                engine::wake(v);
            }
        }
        self.view = section(&self.tabs[i].url).unwrap_or("page").into();
        self.overlay = false;
        self.pending = None;
        if self.view == "page" && self.tabs[i].view.is_none() && !self.tabs[i].url.is_empty() {
            if let Err(e) = self.create_view(i) {
                self.toast(&format!("Вкладка не открылась: {e}"));
            }
        }
        self.layout();
        match &self.tabs[i].view {
            Some(v) => {
                let _ = v.focus();
            }
            None if self.view == "page" => self.focus_address(),
            None => {
                let _ = self.ui.focus();
            }
        }
        self.push_view_data();
        self.dirty = true;
    }

    /// Соседняя половина разделённого экрана должна быть загружена и не спать.
    fn wake_partner(&mut self, id: u32) {
        let Some(i) = self.partner(id).and_then(|other| self.index(other)) else { return };
        if std::mem::take(&mut self.tabs[i].asleep) {
            if let Some(v) = &self.tabs[i].view {
                engine::wake(v);
            }
        }
        if self.tabs[i].view.is_none() {
            if let Err(e) = self.create_view(i) {
                self.toast(&format!("Вкладка не открылась: {e}"));
                self.split = None;
            }
        }
    }

    /// Показывает вкладку справа от текущей.
    pub(super) fn split_with(&mut self, other: u32) {
        let site = |app: &Self, id| app.index(id).is_some_and(|i| !app.tabs[i].url.is_empty() && section(&app.tabs[i].url).is_none());
        let active = self.active;
        if other == active || !site(self, other) || !site(self, active) {
            return self.toast("Рядом можно поставить две вкладки с сайтами");
        }
        self.split = Some((active, other));
        self.select(active);
    }

    /// Щелчок по другой половине разделённого экрана делает её текущей.
    fn focus_pane(&mut self, i: usize) {
        let id = self.tabs[i].id;
        if id != self.active && self.partner(id) == Some(self.active) {
            self.active = id;
            self.view = "page".into();
            self.tabs[i].used = Instant::now();
            self.dirty = true;
        }
    }

    pub(super) fn unsplit(&mut self) {
        self.split = None;
        self.layout();
        self.dirty = true;
    }

    pub(super) fn picture_in_picture(&self) {
        let Some(i) = self.index(self.active) else { return };
        let Some(view) = &self.tabs[i].view else { return };
        let (events, id) = (self.events.clone(), self.active);
        engine::picture_in_picture(view, move |found| {
            let _ = events.send_event(Event::Tab(id, TabEvent::Pip(found)));
        });
    }

    pub(super) fn tab_sound(&self, sound: sounds::Tab) {
        if self.settings.tab_sounds {
            sounds::play(sound, self.settings.tab_volume);
        }
    }

    pub(super) fn open(&mut self, url: String) {
        self.tab_sound(sounds::Tab::Open);
        let id = self.push_tab(url, String::new());
        self.select(id);
    }

    /// Открывает и сразу загружает вкладку, оставляя на экране текущую.
    pub(super) fn open_background(&mut self, url: String) {
        self.tab_sound(sounds::Tab::Open);
        let id = self.push_tab(url, String::new());
        if let Some(i) = self.index(id) {
            if let Err(e) = self.create_view(i) {
                self.toast(&format!("Вкладка не открылась: {e}"));
            }
        }
        self.layout();
    }

    pub(super) fn close(&mut self, id: u32) {
        let Some(i) = self.index(id) else { return };
        let tab = self.tabs.remove(i);
        let beside = self.partner(id);
        if beside.is_some() {
            self.split = None;
        }
        self.tab_sound(sounds::Tab::Close);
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
            self.select(beside.unwrap_or(self.tabs[i.min(self.tabs.len() - 1)].id));
        } else {
            self.layout();
        }
        self.dirty = true;
    }

    pub(super) fn navigate(&mut self, url: String) {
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

    pub(super) fn reload_current(&mut self) {
        if let Some(v) = self.current().and_then(|t| t.view.as_ref()) {
            // Скрипт страницы меняется асинхронно, перезагрузка идёт после него.
            unsafe {
                let _ = v.webview().Reload();
            }
        }
    }

    pub(super) fn tab_event(&mut self, id: u32, event: TabEvent) {
        let Some(i) = self.index(id) else { return };
        let active = id == self.active;
        match event {
            TabEvent::Started => {
                self.tabs[i].loading = true;
                self.tabs[i].media = false;
                self.tabs[i].blocked.clear();
                self.tabs[i].favicon.clear();
            }
            TabEvent::Focused => self.focus_pane(i),
            TabEvent::Crashed(kind) => {
                errlog::write(&format!("процесс вкладки завершился аварийно, вид {kind}"));
                self.toast("Страница перестала отвечать. Обновите вкладку");
            }
            TabEvent::Pip(found) => {
                if !found {
                    self.toast("Видео не нашлось. Если оно есть, сайт встроил его с другого адреса");
                }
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
                let host = import::host_of(&url).unwrap_or_else(|| "прочее".into());
                self.tabs[i].blocked.entry(host).or_insert((0, kind)).0 += 1;
                self.blocked_total += 1;
                if !active {
                    return;
                }
            }
            TabEvent::Audio(playing) => {
                self.tabs[i].audio = playing;
                self.tabs[i].media |= playing;
            }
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

    pub(super) fn remember_icon(&mut self, i: usize) {
        let tab = &self.tabs[i];
        if !tab.favicon.starts_with("http") {
            return;
        }
        if let Some(host) = import::host_of(&tab.url) {
            if self.icons.get(&host) != Some(&tab.favicon) {
                self.icons.insert(host, tab.favicon.clone());
                self.store.save("icons.json", &self.icons);
            }
        }
    }

    pub(super) fn autofill(&self, i: usize) {
        if !self.settings.autofill_passwords {
            return;
        }
        let tab = &self.tabs[i];
        let (Some(view), Some(origin)) = (&tab.view, import::origin(&tab.url)) else { return };
        if let Some(l) = self.logins.iter().find(|l| l.origin == origin) {
            let args = json!([l.origin, l.username, l.password]);
            let _ = view.evaluate_script(&format!("({})(...{args})", include_str!("../ui/fill.js")));
        }
    }

    pub(super) fn page_message(&mut self, i: usize, source: &str, body: &str) {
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
            Some("focus") => self.focus_pane(i),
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
}
