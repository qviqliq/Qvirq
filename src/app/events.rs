//! События окна и движка.

use super::*;

impl App {
    /// Вызывается, когда очередь событий опустела: одна отрисовка на пачку изменений.
    /// Как часто проверять, не пора ли вкладкам спать. Таймер переставляется на каждом событии,
    /// поэтому срабатывает в затишье — тогда, когда вкладками и не пользуются.
    pub(super) fn tick(&self) -> Duration {
        #[cfg(debug_assertions)]
        if std::env::var_os("STRIZH_SLEEP_SECONDS").is_some() {
            return Duration::from_secs(2);
        }
        // Запуск игры стоит заметить быстро.
        Duration::from_secs(if self.settings.game_mode { 5 } else { 30 })
    }

    pub(super) fn flush(&mut self) {
        if self.history_dirty && self.history_saved.elapsed() > Duration::from_secs(5) {
            self.save_history();
        }
        self.check_update_due();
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
        self.refresh_news(false);
        self.push_state();
        self.save_session();
    }

    /// Всё, что происходит с окном и вкладками, проходит здесь.
    pub(crate) fn handle(&mut self, event: TaoEvent<Event>, flow: &mut ControlFlow) {
        if let TaoEvent::NewEvents(tao::event::StartCause::ResumeTimeReached { .. }) = event {
            self.watch_game();
            self.sleep_idle();
        }
        *flow = ControlFlow::WaitUntil(Instant::now() + self.tick());
        match event {
            TaoEvent::WindowEvent { event: WindowEvent::CloseRequested, .. } => self.quit = true,
            TaoEvent::WindowEvent { event: WindowEvent::Focused(true), .. } => {
                // Ссылка, открытая из другой программы, пока браузер уже запущен.
                if let Some(url) = single::take_url(&self.store.dir) {
                    self.open(url);
                }
            }
            TaoEvent::WindowEvent { event: WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }, .. } => {
                self.layout();
                self.clear_surface();
                if std::mem::replace(&mut self.maximized, self.window.is_maximized()) != self.window.is_maximized() {
                    self.dirty = true;
                }
            }
            TaoEvent::UserEvent(e) => match e {
                Event::ExtensionBlur => self.extension_blur(),
                Event::ExtensionClose => self.close_extension(),
                Event::ExtensionMeasure => self.measure_extension(),
                Event::ExtensionSize(w, h) => self.size_extension(w, h),
                Event::Update(found) => self.update_checked(found),
                Event::Downloaded(file) => self.update_downloaded(file),
                Event::Shot(kind, data) => self.shot_ready(kind, data),
                Event::Verified(action, ok) => self.verified(action, ok),
                Event::Ui(body) => match serde_json::from_str(&body) {
                    Ok(c) => self.command(c),
                    Err(e) => eprintln!("неизвестная команда интерфейса: {e}"),
                },
                Event::Tab(id, e) => self.tab_event(id, e),
                Event::Extensions(found) => {
                    self.extensions = found;
                    self.close_extension();
                    self.refresh_buttons();
                }
                Event::ExtensionsChanged => self.refresh_extensions(),
                Event::ExtensionFile(bytes) => self.extension_bytes(bytes),
                Event::ExtensionAdded(result, dir) => match result {
                    Ok(info) => {
                        self.toast(&format!("Расширение установлено: {}", info.name));
                        self.extension_dirs.insert(info.id, dir);
                        self.store.save("extensions.json", &self.extension_dirs);
                        self.refresh_extensions();
                    }
                    Err(e) => self.toast(&e),
                },
                Event::Popup(url) => {
                    // Средняя кнопка и Ctrl+клик открывают вкладку, не уводя с текущей страницы.
                    if self.background_click.take().is_some_and(|t| t.elapsed().as_millis() < 1500) {
                        self.open_background(url);
                    } else {
                        self.open(url);
                    }
                }
                Event::Shortcut(name) => self.shortcut(name),
                Event::News(found) => self.news_loaded(found),
                Event::Lists(status) => {
                    self.lists_status = status;
                    self.dirty = true;
                }
                Event::Imported(got) => self.apply_import(*got),
                Event::DownloadStarted => self.download_started(),
                Event::DownloadChanged(id) => self.download_changed(id),
                Event::WarpStarted(result) => {
                    self.warp_starting = false;
                    match result {
                        Ok(()) => self.set_vpn(true),
                        Err(e) => {
                            self.toast(&e);
                            self.show("settings");
                        }
                    }
                }
                Event::VpnChecked(result) => {
                    if self.settings.vpn != "off" || result.is_err() {
                        self.vpn_status = result.unwrap_or_else(|e| e);
                        self.toast(&self.vpn_status);
                    } else {
                        self.vpn_status = result.unwrap_or_default();
                    }
                    self.dirty = true;
                }
            },
            TaoEvent::MainEventsCleared => self.flush(),
            _ => {}
        }
        // После согласия на выход цикл ещё получает события, поэтому спрашиваем один раз.
        if self.quit && !self.leaving {
            if self.may_quit() {
                self.leaving = true;
                self.save_session();
                self.save_history();
            } else {
                self.quit = false;
            }
        }
        if self.leaving {
            // Установщик запускается только после согласия на выход.
            if let Some(file) = self.run_after_quit.take() {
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
    }
}
