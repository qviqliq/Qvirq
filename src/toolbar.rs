//! Значки расширений в панели, их всплывающие окошки и живые обои.

use webview2_com::{FocusChangedEventHandler, WindowCloseRequestedEventHandler};

use super::*;

/// Расширение, у которого есть что открыть по щелчку на значке.
pub struct Button {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub page: String,
}

/// Значок из манифеста в виде data:, чтобы интерфейс не читал файлы расширений сам.
fn icon_of(dir: &std::path::Path, manifest: &Value) -> String {
    use base64::Engine as _;
    let pick = |v: &Value| match v {
        Value::String(s) => Some(s.clone()),
        Value::Object(map) => {
            let mut sizes: Vec<(u32, &str)> = map.iter().filter_map(|(k, v)| Some((k.parse().ok()?, v.as_str()?))).collect();
            sizes.sort();
            // Самый маленький из тех, что не мельче 32 точек.
            sizes.iter().find(|s| s.0 >= 32).or(sizes.last()).map(|s| s.1.to_string())
        }
        _ => None,
    };
    let found = [&manifest["action"]["default_icon"], &manifest["browser_action"]["default_icon"], &manifest["icons"]].into_iter().find_map(pick);
    let Some(name) = found else { return String::new() };
    let relative = std::path::Path::new(name.trim_start_matches('/'));
    if !relative.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
        return String::new();
    }
    let mime = if name.ends_with(".svg") { "image/svg+xml" } else { "image/png" };
    match std::fs::read(dir.join(relative)) {
        Ok(bytes) if bytes.len() < 200_000 => format!("data:{mime};base64,{}", base64::prelude::BASE64_STANDARD.encode(bytes)),
        _ => String::new(),
    }
}

pub fn is_live(file: &std::path::Path) -> bool {
    file.extension().is_some_and(|e| ["mp4", "webm", "gif"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Отдаёт папку живых обоев интерфейсу как обычный адрес: видео читается по частям.
pub fn map_wallpapers(ui: &WebView, dir: &std::path::Path) {
    let folder = dir.join("live");
    let _ = std::fs::create_dir_all(&folder);
    if let Ok(core) = ui.webview().cast::<ICoreWebView2_3>() {
        unsafe {
            let _ = core.SetVirtualHostNameToFolderMapping(
                &HSTRING::from("wall.qvirq"),
                &HSTRING::from(folder.as_os_str()),
                COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW,
            );
        }
    }
}

impl App {
    pub fn refresh_buttons(&mut self) {
        self.buttons = self
            .extensions
            .iter()
            .filter(|e| e.enabled)
            .filter_map(|e| {
                let dir = self.extension_dirs.get(&e.id)?;
                let manifest = extensions::manifest(dir)?;
                // В окошке всплывающее окно важнее настроек: ради него значок и нажимают.
                let page = [&manifest["action"]["default_popup"], &manifest["browser_action"]["default_popup"]]
                    .iter()
                    .find_map(|v| v.as_str())
                    .map(|p| p.trim_start_matches('/').to_string())
                    .or_else(|| extensions::page(&manifest))?;
                Some(Button { id: e.id.clone(), name: e.name.clone(), icon: icon_of(dir, &manifest), page })
            })
            .collect();
        self.dirty = true;
    }

    /// Пока расширение загружается, движок сам на миг уводит фокус — это не щелчок мимо.
    pub fn extension_blur(&mut self) {
        if self.ext_opened.elapsed() > Duration::from_millis(1500) {
            self.close_extension();
        }
    }

    pub fn close_extension(&mut self) {
        if let Some((id, view, _)) = self.ext_popup.take() {
            let _ = view.set_visible(false);
            let _ = view.focus_parent();
            self.ext_closed = (id, Instant::now());
            self.dirty = true;
        }
    }

    /// Щелчок по значку: открыть окошко под ним или закрыть открытое.
    pub fn extension_popup(&mut self, id: String, right: f64) {
        let open = self.ext_popup.as_ref().map(|p| p.0.clone());
        self.close_extension();
        // Щелчок по значку сначала уводит фокус из окошка и закрывает его сам.
        if open.as_deref() == Some(&id) || (self.ext_closed.0 == id && self.ext_closed.1.elapsed().as_millis() < 300) {
            return;
        }
        let Some(page) = self.buttons.iter().find(|b| b.id == id).map(|b| b.page.clone()) else { return };
        self.close_downloads();
        let built = WebViewBuilder::new_with_web_context(&mut self.context)
            .with_browser_extensions_enabled(true)
            .with_bounds(bounds(0.0, TABS + TOOLBAR, 360.0, 480.0))
            .with_url(format!("chrome-extension://{id}/{page}"))
            .with_additional_browser_args(self.browser_args.clone())
            .with_new_window_req_handler({
                let events = self.events.clone();
                move |url, _| {
                    let _ = events.send_event(Event::Popup(url));
                    NewWindowResponse::Deny
                }
            })
            .build_as_child(&self.window);
        let view = match built {
            Ok(v) => v,
            Err(e) => return self.toast(&format!("Окно расширения не открылось: {e}")),
        };
        let mut token = 0i64;
        unsafe {
            let events = self.events.clone();
            let _ = view.controller().add_LostFocus(
                &FocusChangedEventHandler::create(Box::new(move |_, _| {
                    let _ = events.send_event(Event::ExtensionBlur);
                    Ok(())
                })),
                &mut token,
            );
            let events = self.events.clone();
            let _ = view.webview().add_WindowCloseRequested(
                &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                    let _ = events.send_event(Event::ExtensionClose);
                    Ok(())
                })),
                &mut token,
            );
        }
        let _ = view.focus();
        self.ext_opened = Instant::now();
        self.ext_popup = Some((id, view, (360.0, 480.0, right)));
        self.place_extension();
        self.dirty = true;
        // Размер окошка задаёт его содержимое, а оно дорисовывается не сразу.
        let events = self.events.clone();
        std::thread::spawn(move || {
            for pause in [350, 900] {
                std::thread::sleep(Duration::from_millis(pause));
                let _ = events.send_event(Event::ExtensionMeasure);
            }
        });
    }

    pub fn measure_extension(&self) {
        let Some((_, view, _)) = &self.ext_popup else { return };
        if self.ext_opened.elapsed() < Duration::from_millis(1500) {
            let _ = view.focus();
        }
        let events = self.events.clone();
        let _ = view.evaluate_script_with_callback("[document.body.scrollWidth, document.body.scrollHeight]", move |json| {
            if let Ok([w, h]) = serde_json::from_str::<[f64; 2]>(&json) {
                let _ = events.send_event(Event::ExtensionSize(w, h));
            }
        });
    }

    pub fn size_extension(&mut self, width: f64, height: f64) {
        if let Some((_, _, size)) = &mut self.ext_popup {
            size.0 = width.clamp(240.0, 640.0);
            size.1 = height.clamp(120.0, 600.0);
            self.place_extension();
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
}
