//! Свой список загрузок: WebView2 сообщает о ходе каждой, окно списка рисует интерфейс.

use std::{cell::Cell, cell::RefCell, path::Path, process::Command, rc::Rc, os::windows::process::CommandExt};

use serde::{Deserialize, Serialize};
use tao::event_loop::EventLoopProxy;
use webview2_com::{BytesReceivedChangedEventHandler, Microsoft::Web::WebView2::Win32::*, StateChangedEventHandler, take_pwstr};
use windows::Win32::{
    Foundation::HWND,
    Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn},
    UI::{Shell::ShellExecuteW, WindowsAndMessaging::*},
};
use windows_core::{HSTRING, PWSTR, Result, w};
use wry::{WebView, WebViewExtWindows};

use crate::Event;

pub const LIMIT: usize = 50;

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Item {
    pub id: u32,
    pub name: String,
    pub path: String,
    pub url: String,
    /// -1, если сервер не назвал размер.
    pub total: i64,
    pub received: i64,
    /// "go" | "paused" | "done" | "failed" | "cancelled"
    pub state: String,
    pub time: u64,
}

impl Item {
    pub fn active(&self) -> bool {
        self.state == "go" || self.state == "paused"
    }
}

/// Только что начатая загрузка, ждущая главного цикла.
pub struct Started {
    pub id: u32,
    pub tab: u32,
    /// Вкладка открылась только ради этого файла и своей страницы не имеет.
    pub empty_tab: bool,
    pub args: ICoreWebView2DownloadStartingEventArgs,
    pub operation: ICoreWebView2DownloadOperation,
    /// Есть, когда пользователя надо спросить, куда сохранять.
    pub deferral: Option<ICoreWebView2Deferral>,
}

pub struct Queue {
    pub ask: Cell<bool>,
    pub next: Cell<u32>,
    pub started: RefCell<Vec<Started>>,
}

pub fn text(f: impl FnOnce(*mut PWSTR) -> Result<()>) -> String {
    let mut p = PWSTR::null();
    match f(&mut p) {
        Ok(()) => take_pwstr(p),
        Err(_) => String::new(),
    }
}

pub fn progress(operation: &ICoreWebView2DownloadOperation) -> (i64, i64) {
    let (mut received, mut total) = (0i64, -1i64);
    unsafe {
        let _ = operation.BytesReceived(&mut received);
        let _ = operation.TotalBytesToReceive(&mut total);
    }
    (received, total)
}

pub fn state(operation: &ICoreWebView2DownloadOperation) -> &'static str {
    let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
    let mut reason = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON::default();
    unsafe {
        if operation.State(&mut state).is_err() {
            return "failed";
        }
        let _ = operation.InterruptReason(&mut reason);
    }
    if state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
        "done"
    } else if state == COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS {
        "go"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED {
        "paused"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED {
        "cancelled"
    } else {
        "failed"
    }
}

/// Принимает загрузку от движка: его окно прячется, ход приходит событиями.
pub fn starting(
    queue: &Rc<Queue>,
    tab: u32,
    empty_tab: bool,
    args: ICoreWebView2DownloadStartingEventArgs,
    proxy: &EventLoopProxy<Event>,
) -> Result<()> {
    unsafe {
        args.SetHandled(true)?;
        let operation = args.DownloadOperation()?;
        let id = queue.next.get();
        queue.next.set(id + 1);
        let deferral = if queue.ask.get() { Some(args.GetDeferral()?) } else { None };
        let mut token = 0i64;
        let p = proxy.clone();
        operation.add_BytesReceivedChanged(
            &BytesReceivedChangedEventHandler::create(Box::new(move |_, _| {
                let _ = p.send_event(Event::DownloadChanged(id));
                Ok(())
            })),
            &mut token,
        )?;
        let p = proxy.clone();
        operation.add_StateChanged(
            &StateChangedEventHandler::create(Box::new(move |_, _| {
                let _ = p.send_event(Event::DownloadChanged(id));
                Ok(())
            })),
            &mut token,
        )?;
        queue.started.borrow_mut().push(Started { id, tab, empty_tab, args, operation, deferral });
        let _ = proxy.send_event(Event::DownloadStarted);
    }
    Ok(())
}

/// Открывает файл той программой, что назначена в Windows.
pub fn open(path: &str) -> bool {
    let done = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(path), None, None, SW_SHOWNORMAL) };
    done.0 as isize > 32
}

pub fn reveal(path: &str) {
    let arg = if Path::new(path).is_file() {
        format!("/select,\"{path}\"")
    } else {
        format!("\"{}\"", Path::new(path).parent().map(|p| p.display().to_string()).unwrap_or_default())
    };
    let _ = Command::new("explorer.exe").raw_arg(arg).spawn();
}

fn window_of(view: &WebView) -> Option<HWND> {
    let mut hwnd = HWND::default();
    unsafe { view.controller().ParentWindow(&mut hwnd).ok()? };
    Some(hwnd)
}

/// Поднимает окошко над страницами и скругляет его углы.
pub fn raise(view: &WebView, width: i32, height: i32, radius: i32) {
    let Some(hwnd) = window_of(view) else { return };
    unsafe {
        let shape = CreateRoundRectRgn(0, 0, width + 1, height + 1, radius * 2, radius * 2);
        SetWindowRgn(hwnd, Some(shape), true);
        let _ = SetWindowPos(hwnd, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}
