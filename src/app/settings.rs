//! Настройки, VPN, расширения и перенос данных.

use super::*;

impl App {
    pub(super) fn save_session(&self) {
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

    pub(super) fn save_history(&mut self) {
        self.store.save("history.json", &self.history);
        self.history_dirty = false;
        self.history_saved = Instant::now();
    }

    pub(super) fn use_wallpaper(&mut self, file: &std::path::Path) {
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

    pub(super) fn refresh_extensions(&self) {
        let done = self.events.clone();
        extensions::list(&self.ui, move |found| {
            let _ = done.send_event(Event::Extensions(found));
        });
    }

    /// Распаковывает скачанный или выбранный файл и подключает расширение.
    pub(super) fn extension_bytes(&mut self, bytes: Result<Vec<u8>, String>) {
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
    pub(super) fn extension_add(&mut self, dir: std::path::PathBuf) {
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

    pub(super) fn save_settings(&mut self) {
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

    pub(super) fn save_logins(&mut self) {
        if !self.vault_ok {
            self.toast("Сейф паролей повреждён или создан другим пользователем. Изменения не сохраняются");
        } else if let Err(e) = self.store.save_logins(&self.logins) {
            self.toast(&format!("Пароли не сохранились: {e}"));
        }
    }

    pub(super) fn set_vpn(&mut self, on: bool) {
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
    pub(super) fn start_warp(&mut self) {
        if std::mem::replace(&mut self.warp_starting, true) {
            return;
        }
        self.toast("Подключаю WARP");
        let events = self.events.clone();
        std::thread::spawn(move || {
            let _ = events.send_event(Event::WarpStarted(warp::start()));
        });
    }

    pub(super) fn check_vpn(&mut self) {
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

    pub(super) fn set_cookies(&self, cookies: &[import::Cookie]) -> usize {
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

    pub(super) fn apply_import(&mut self, mut got: import::Imported) {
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
}
