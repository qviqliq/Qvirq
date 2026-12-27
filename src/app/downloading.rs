//! Загрузки: ход, окошко и действия.

use super::*;

impl App {
    pub(super) fn download_started(&mut self) {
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

    pub(super) fn download_changed(&mut self, id: u32) {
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

    pub(super) fn open_downloads(&mut self, by_user: bool) {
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

    pub(super) fn create_popup(&mut self) -> anyhow::Result<WebView> {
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

    pub(super) fn push_downloads(&self) {
        if self.view == "downloads" {
            self.call("data", json!({ "downloads": self.download_items() }));
        }
        let Some(view) = self.popup.as_ref().filter(|_| self.popup_open) else { return };
        let _ = view.evaluate_script(&format!(
            "window.Downloads&&(Downloads.look({}),Downloads.show({},{}))",
            self.look,
            json!(self.download_items()),
            self.popup_by_user
        ));
    }

    pub(super) fn download_action(&mut self, id: u32, action: &str) {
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
}
