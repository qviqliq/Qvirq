//! «Qvirq» — браузер на Rust поверх WebView2.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod app;
mod data;
mod downloads;
mod event;
mod extensions;
mod hooks;
mod net;
mod win;

use app::{App, icon};
use event::{Event, TabEvent};
use data::{auth, backup, import, store};
use net::{blocker, news, proxy, update, warp};
use store::Store;
use tao::{dpi::LogicalSize, event_loop::EventLoopBuilder, window::WindowBuilder};
use tao::platform::windows::WindowBuilderExtWindows;
use win::{engine, errlog, game, menu, single, sounds, system};

fn main() {
    if let Err(e) = run() {
        errlog::write(&format!("не запустился: {e:#}"));
        single::error(&format!("Qvirq не запустился: {e:#}\n\nПроверьте, что установлен Microsoft Edge WebView2."));
    }
}

fn run() -> anyhow::Result<()> {
    let store = Store::open()?;
    errlog::install(&store.dir);
    // Два экземпляра делили бы один профиль движка, поэтому второй только показывает первый.
    let Some(_instance) = single::acquire(&store.dir) else { return Ok(()) };
    let event_loop = EventLoopBuilder::<Event>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title("Qvirq")
        .with_inner_size(LogicalSize::new(1280.0, 820.0))
        .with_min_inner_size(LogicalSize::new(880.0, 560.0))
        .with_decorations(false)
        .with_undecorated_shadow(true)
        .with_window_icon(icon(32))
        .with_taskbar_icon(icon(256))
        .build(&event_loop)?;
    single::remember(&store.dir, &window);
    let mut app = App::new(window, event_loop.create_proxy())?;


    event_loop.run(move |event, _, flow| app.handle(event, flow));
}
