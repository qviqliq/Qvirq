//! Снимок страницы: видимая часть, выбранная область или страница целиком.


use super::*;
use crate::event::ShotKind;

/// Выше этого снимок не делается: картинка не поместится в память интерфейса.
const MAX_HEIGHT: f64 = 16000.0;

impl ShotKind {
    fn name(self) -> &'static str {
        match self {
            ShotKind::Visible => "visible",
            ShotKind::Area => "area",
            ShotKind::Full => "full",
        }
    }
}

impl App {
    pub fn shot_menu(&mut self) {
        if self.view != "page" || self.current().is_none_or(|t| t.url.is_empty()) {
            return self.toast("Сначала откройте страницу");
        }
        let items = ["Видимая часть", "Выбрать область", "Вся страница"];
        match menu::popup(self.window.hwnd() as isize, &items) {
            Some(0) => self.shoot(ShotKind::Visible),
            Some(1) => self.shoot(ShotKind::Area),
            Some(2) => self.shoot(ShotKind::Full),
            _ => {}
        }
    }

    pub fn shoot(&mut self, kind: ShotKind) {
        let Some(view) = self.current().and_then(|t| t.view.as_ref()) else { return };
        let core = view.webview();
        let events = self.events.clone();
        let finish = move |answer: Option<Value>| {
            let data = answer.and_then(|v| v["data"].as_str().map(str::to_string));
            let _ = events.send_event(Event::Shot(kind, data));
        };
        if !matches!(kind, ShotKind::Full) {
            return engine::devtools(&core, "Page.captureScreenshot", r#"{"format":"png"}"#, finish);
        }
        let again = core.clone();
        engine::devtools(&core, "Page.getLayoutMetrics", "{}", move |metrics| {
            let size = metrics.map(|m| m["cssContentSize"].clone()).unwrap_or_default();
            let (Some(width), Some(height)) = (size["width"].as_f64(), size["height"].as_f64()) else { return finish(None) };
            let params = json!({
                "format": "png", "captureBeyondViewport": true,
                "clip": { "x": 0, "y": 0, "width": width, "height": height.min(MAX_HEIGHT), "scale": 1 },
            });
            engine::devtools(&again, "Page.captureScreenshot", &params.to_string(), finish);
        });
    }

    pub fn shot_ready(&mut self, kind: ShotKind, data: Option<String>) {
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
