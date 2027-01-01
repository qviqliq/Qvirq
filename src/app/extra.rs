//! То, что добавлено поверх основного окна: защита паролей, копия, обновления, вкладки.

use super::*;


impl App {
    /// Проверка действует минуту, чтобы не спрашивать на каждый пароль.
    pub fn protected(&mut self, action: Protected) {
        #[cfg(debug_assertions)]
        if std::env::var_os("STRIZH_SKIP_AUTH").is_some() {
            return self.verified(action, true);
        }
        if self.verified_at.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
            return self.verified(action, true);
        }
        if std::mem::replace(&mut self.verifying, true) {
            return;
        }
        let (window, events) = (self.window.hwnd() as isize, self.events.clone());
        std::thread::spawn(move || {
            let ok = auth::verify(window, "Подтвердите, что это вы: сейчас будут показаны сохранённые пароли.");
            let _ = events.send_event(Event::Verified(action, ok));
        });
    }

    pub fn verified(&mut self, action: Protected, ok: bool) {
        self.verifying = false;
        if !ok {
            return self.toast("Личность не подтверждена");
        }
        self.verified_at = Some(Instant::now());
        match action {
            Protected::Reveal { index, copy } => {
                if let Some(l) = self.logins.get(index) {
                    self.call("data", json!({ "secret": { "index": index, "password": l.password, "copy": copy } }));
                }
            }
            Protected::Export { password } => self.export(&password),
        }
    }

    fn export(&mut self, password: &str) {
        let data = backup::Backup {
            logins: self.logins.clone(),
            bookmarks: self.bookmarks.clone(),
            shortcuts: self.settings.shortcuts.clone(),
        };
        let Some(file) = rfd::FileDialog::new()
            .set_parent(&self.window)
            .set_file_name("Qvirq-копия.qvbackup")
            .add_filter("Копия Qvirq", &["qvbackup"])
            .save_file()
        else {
            return;
        };
        let written = backup::pack(&data, password).and_then(|b| Ok(std::fs::write(&file, b)?));
        match written {
            Ok(()) => self.toast(&format!("Копия сохранена: паролей {}, закладок {}", data.logins.len(), data.bookmarks.len())),
            Err(e) => self.toast(&format!("Копия не сохранилась: {e}")),
        }
    }

    /// Добавляет из копии то, чего ещё нет. Имеющееся не меняется.
    pub fn restore(&mut self, password: &str) {
        let Some(file) = rfd::FileDialog::new().set_parent(&self.window).add_filter("Копия Qvirq", &["qvbackup"]).pick_file() else { return };
        let data = match std::fs::read(file).map_err(anyhow::Error::from).and_then(|b| backup::unpack(&b, password)) {
            Ok(d) => d,
            Err(e) => return self.toast(&e.to_string()),
        };
        let (mut logins, mut bookmarks) = (0, 0);
        for l in data.logins {
            if !self.logins.iter().any(|x| x.origin == l.origin && x.username == l.username) {
                self.logins.push(l);
                logins += 1;
            }
        }
        for b in data.bookmarks {
            if !self.bookmarks.iter().any(|x| x.url == b.url) {
                self.bookmarks.push(b);
                bookmarks += 1;
            }
        }
        for s in data.shortcuts {
            if !self.settings.shortcuts.iter().any(|x| x.url == s.url) {
                self.settings.shortcuts.push(s);
            }
        }
        if logins > 0 {
            self.save_logins();
        }
        self.store.save("bookmarks.json", &self.bookmarks);
        self.save_settings();
        self.push_view_data();
        self.toast(&format!("Восстановлено: паролей {logins}, закладок {bookmarks}"));
    }

    /// Запрашивает ленту, когда её видно и прежняя старше получаса. `asked` — по кнопке.
    pub fn refresh_news(&mut self, asked: bool) {
        let shown = self.view == "page" && self.tabs.iter().any(|t| t.id == self.active && t.url.is_empty());
        let fresh = self.news_at.is_some_and(|t| t.elapsed() < Duration::from_secs(30 * 60));
        if !self.settings.news || self.news_loading || !asked && (!shown || fresh) {
            return;
        }
        self.news_loading = true;
        let (agent, events) = (blocker::agent(self.proxy.port), self.events.clone());
        std::thread::spawn(move || {
            let found = agent.map_err(|e| e.to_string()).and_then(|a| news::fetch(&a));
            let _ = events.send_event(Event::News(found));
        });
    }

    pub fn news_loaded(&mut self, found: Result<Vec<news::Item>, String>) {
        self.news_loading = false;
        self.news_at = Some(Instant::now());
        match found {
            Ok(items) => (self.news, self.news_error) = (items, String::new()),
            Err(e) => self.news_error = e,
        }
        self.dirty = true;
    }

    pub fn check_update(&mut self, asked: bool) {
        if !asked && !self.settings.check_updates {
            return;
        }
        self.update_at = Instant::now();
        let (agent, events) = (blocker::agent(self.proxy.port), self.events.clone());
        self.update_status = "Проверяю".into();
        self.dirty = true;
        std::thread::spawn(move || {
            let found = agent.map_err(|e| e.to_string()).and_then(|a| update::check(&a, update::OFFICIAL, env!("CARGO_PKG_VERSION")));
            let _ = events.send_event(Event::Update(found));
        });
    }

    /// Повторная проверка, пока браузер долго открыт.
    pub fn check_update_due(&mut self) {
        #[allow(unused_mut)]
        let mut every = UPDATE_EVERY;
        #[cfg(debug_assertions)]
        if let Some(s) = std::env::var("STRIZH_UPDATE_SECONDS").ok().and_then(|s| s.parse().ok()) {
            every = Duration::from_secs(s);
        }
        if self.update_at.elapsed() >= every && !self.updating {
            self.check_update(false);
        }
    }

    pub fn update_checked(&mut self, found: Result<Option<update::Release>, String>) {
        self.update_status = match found {
            Ok(Some(release)) => {
                let text = format!("Вышла версия {}", release.version);
                // Об одной и той же версии напоминать один раз.
                if self.release.as_ref().map_or(true, |r| r.version != release.version) {
                    self.toast(&format!("{text}. Установить можно в настройках, раздел «О браузере»"));
                }
                self.release = Some(release);
                text
            }
            Ok(None) => {
                self.release = None;
                "У вас последняя версия".into()
            }
            // Без сети найденная раньше версия остаётся доступной.
            Err(e) => e,
        };
        self.dirty = true;
    }

    /// Кнопка «Скачать и установить».
    pub fn install_update(&mut self) {
        let Some((url, sum)) = self.release.as_ref().and_then(|r| r.installer.clone()) else { return };
        if std::mem::replace(&mut self.updating, true) {
            return;
        }
        let (agent, events) = (blocker::agent(self.proxy.port), self.events.clone());
        self.update_status = "Скачиваю установщик".into();
        self.dirty = true;
        std::thread::spawn(move || {
            let file = agent.map_err(|e| e.to_string()).and_then(|a| update::download(&a, &url, &sum));
            let _ = events.send_event(Event::Downloaded(file));
        });
    }

    pub fn update_downloaded(&mut self, file: Result<std::path::PathBuf, String>) {
        self.updating = false;
        self.dirty = true;
        let file = match file {
            Ok(f) => f,
            Err(e) => {
                self.update_status = e.clone();
                return self.toast(&e);
            }
        };
        self.update_status = "Установщик скачан и проверен".into();
        let answer = rfd::MessageDialog::new()
            .set_parent(&self.window)
            .set_title("Обновление Qvirq")
            .set_description("Qvirq закроется, и запустится установщик новой версии. Вкладки сохранятся. Продолжить?")
            .set_buttons(rfd::MessageButtons::YesNo)
            .show();
        if answer == rfd::MessageDialogResult::Yes {
            self.run_after_quit = Some(file);
            self.quit = true;
        }
    }

    /// false — пользователь передумал закрывать браузер, пока что-то качается.
    pub fn may_quit(&self) -> bool {
        let busy = self.downloads.iter().filter(|d| d.active()).count();
        busy == 0
            || rfd::MessageDialog::new()
                .set_parent(&self.window)
                .set_title("Закрыть Qvirq?")
                .set_description(format!("Ещё не скачано файлов: {busy}. Если закрыть браузер, они не докачаются."))
                .set_buttons(rfd::MessageButtons::YesNo)
                .set_level(rfd::MessageLevel::Warning)
                .show()
                == rfd::MessageDialogResult::Yes
    }
}

impl App {
    /// Закреплённые вкладки всегда стоят первыми.
    pub(super) fn pin(&mut self, id: u32) {
        let Some(i) = self.index(id) else { return };
        let mut tab = self.tabs.remove(i);
        tab.pinned = !tab.pinned;
        let edge = self.tabs.iter().take_while(|t| t.pinned).count();
        self.tabs.insert(edge, tab);
        self.dirty = true;
    }

    pub fn toggle_mute(&mut self, id: u32) {
        let Some(i) = self.index(id) else { return };
        let tab = &mut self.tabs[i];
        tab.muted = !tab.muted;
        if let Some(view) = &tab.view {
            engine::mute(view, tab.muted);
        }
        self.dirty = true;
    }

    /// Замечает запуск и конец игры.
    pub fn watch_game(&mut self) {
        let playing = self.settings.game_mode && game::running();
        match (playing, self.gaming.is_some()) {
            (true, false) => {
                self.gaming = Some(game::lower(&self.ui));
                self.sleep_idle();
            }
            (false, true) => {
                if let Some(lowered) = self.gaming.take() {
                    game::restore(lowered);
                }
            }
            _ => {}
        }
    }

    /// Засыпают вкладки, к которым давно не возвращались и которые не заняты делом.
    pub fn sleep_idle(&mut self) {
        // Во время игры фоновые вкладки засыпают сразу.
        let playing = self.gaming.is_some();
        let after = u64::from(self.settings.sleep_minutes) * 60;
        #[cfg(debug_assertions)]
        let after = std::env::var("STRIZH_SLEEP_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(after);
        if after == 0 && !playing {
            return;
        }
        let active = self.active;
        for tab in &mut self.tabs {
            let Some(view) = &tab.view else { continue };
            let beside = self.split.is_some_and(|(a, b)| tab.id == a || tab.id == b);
            let busy = tab.id == active || beside || tab.asleep || tab.audio || tab.loading || self.operations.values().any(|o| o.0 == tab.id);
            if busy || (!playing && tab.used.elapsed().as_secs() < after) {
                continue;
            }
            tab.asleep = true;
            let (events, id) = (self.events.clone(), tab.id);
            engine::sleep(view, move |ok| {
                let _ = events.send_event(Event::Tab(id, TabEvent::Asleep(ok)));
            });
        }
    }
}
