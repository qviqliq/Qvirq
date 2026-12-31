//! Что движок и фоновые потоки сообщают приложению.

use crate::{blocker, extensions, import, news, update};

pub enum Event {
    ExtensionBlur,
    ExtensionClose,
    ExtensionMeasure,
    ExtensionSize(f64, f64),
    Update(Result<Option<update::Release>, String>),
    News(Result<Vec<news::Item>, String>),
    Downloaded(Result<std::path::PathBuf, String>),
    Shot(ShotKind, Option<String>),
    Verified(Protected, bool),
    Ui(String),
    Tab(u32, TabEvent),
    Popup(String),
    Extensions(Vec<extensions::Info>),
    ExtensionsChanged,
    ExtensionAdded(Result<extensions::Info, String>, std::path::PathBuf),
    ExtensionFile(Result<Vec<u8>, String>),
    Shortcut(&'static str),
    Lists(String),
    DownloadStarted,
    DownloadChanged(u32),
    Imported(Box<import::Imported>),
    VpnChecked(Result<String, String>),
    WarpStarted(Result<(), String>),
}

pub enum TabEvent {
    Audio(bool),
    /// Пользователь щёлкнул по странице вкладки.
    Focused,
    /// Процесс страницы завершился аварийно.
    Crashed(i32),
    /// Нашлось ли видео, чтобы вынести поверх окон.
    Pip(bool),
    Asleep(bool),
    Started,
    Source(String),
    Completed(bool),
    Title(String),
    Favicon(String),
    Arrows(bool, bool),
    Blocked(String, blocker::Kind),
    Message(String, String),
    Fullscreen(bool),
}

#[derive(Clone, Copy, Debug)]
pub enum ShotKind {
    Visible,
    Area,
    Full,
}

/// Действие, которое выполняется только после проверки владельца.
pub enum Protected {
    Reveal { index: usize, copy: bool },
    Export { password: String },
}
