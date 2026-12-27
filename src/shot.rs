//! Снимок страницы: видимая часть, выбранная область или страница целиком.

use webview2_com::CallDevToolsProtocolMethodCompletedHandler;

use super::*;

/// Выше этого снимок не делается: картинка не поместится в память интерфейса.
const MAX_HEIGHT: f64 = 16000.0;

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Visible,
    Area,
    Full,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Visible => "visible",
            Kind::Area => "area",
            Kind::Full => "full",
        }
    }
}

fn call(core: &ICoreWebView2, method: &str, params: &str, done: impl FnOnce(Option<Value>) + 'static) {
    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, json| {
        done(result.ok().and_then(|_| serde_json::from_str(&json).ok()));
        Ok(())
    }));
    unsafe {
        let _ = core.CallDevToolsProtocolMethod(&HSTRING::from(method), &HSTRING::from(params), &handler);
    }
}

impl App {
    pub fn shot_menu(&mut self) {
        if self.view != "page" || self.current().is_none_or(|t| t.url.is_empty()) {
            return self.toast("Сначала откройте страницу");
        }
        let items = ["Видимая часть", "Выбрать область", "Вся страница"];
        match menu::popup(self.window.hwnd() as isize, &items) {
            Some(0) => self.shoot(Kind::Visible),
            Some(1) => self.shoot(Kind::Area),
            Some(2) => self.shoot(Kind::Full),
            _ => {}
        }
    }

    pub fn shoot(&mut self, kind: Kind) {
        let Some(view) = self.current().and_then(|t| t.view.as_ref()) else { return };
        let core = view.webview();
        let events = self.events.clone();
        let finish = move |answer: Option<Value>| {
            let data = answer.and_then(|v| v["data"].as_str().map(str::to_string));
            let _ = events.send_event(Event::Shot(kind, data));
        };
        if !matches!(kind, Kind::Full) {
            return call(&core, "Page.captureScreenshot", r#"{"format":"png"}"#, finish);
        }
        let again = core.clone();
        call(&core, "Page.getLayoutMetrics", "{}", move |metrics| {
            let size = metrics.map(|m| m["cssContentSize"].clone()).unwrap_or_default();
            let (Some(width), Some(height)) = (size["width"].as_f64(), size["height"].as_f64()) else { return finish(None) };
            let params = json!({
                "format": "png", "captureBeyondViewport": true,
                "clip": { "x": 0, "y": 0, "width": width, "height": height.min(MAX_HEIGHT), "scale": 1 },
            });
            call(&again, "Page.captureScreenshot", &params.to_string(), finish);
        });
    }

    pub fn shot_ready(&mut self, kind: Kind, data: Option<String>) {
        let Some(data) = data else { return self.toast("Снимок не получился") };
        let _ = self.ui.focus();
        self.call("shot", json!({ "data": data, "mode": kind.name() }));
    }

    pub fn shot_save(&mut self, data: &str) {
        use base64::Engine as _;
        let Ok(bytes) = base64::prelude::BASE64_STANDARD.decode(data) else { return };
        let mut dialog = rfd::FileDialog::new().set_parent(&self.window).set_file_name("Снимок.png").add_filter("PNG", &["png"]);
        if !self.settings.download_dir.is_empty() {
            dialog = dialog.set_directory(&self.settings.download_dir);
        }
        let Some(file) = dialog.save_file() else { return };
        match std::fs::write(file, bytes) {
            Ok(()) => self.toast("Снимок сохранён"),
            Err(e) => self.toast(&format!("Снимок не сохранился: {e}")),
        }
    }
}
