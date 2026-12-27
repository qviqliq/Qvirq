//! Подписки на события WebView2 одной вкладки: блокировка запросов, навигация, клавиши.

use std::{cell::RefCell, rc::Rc};

use tao::event_loop::EventLoopProxy;
use webview2_com::{FocusChangedEventHandler, ProcessFailedEventHandler, 
    AcceleratorKeyPressedEventHandler, AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    ContainsFullScreenElementChangedEventHandler, DownloadStartingEventHandler, PermissionRequestedEventHandler,
    DocumentTitleChangedEventHandler, FaviconChangedEventHandler, HistoryChangedEventHandler,
    Microsoft::Web::WebView2::Win32::*, NavigationCompletedEventHandler, NavigationStartingEventHandler,
    SourceChangedEventHandler, WebMessageReceivedEventHandler, WebResourceRequestedEventHandler, take_pwstr,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};
use windows_core::{BOOL, HSTRING, Interface, PWSTR, Result};
use wry::{WebView, WebViewExtWindows};

use crate::{import::host_of, Event, TabEvent, blocker, downloads};

/// То, что нужно блокировщику прямо внутри обработчика запроса.
pub struct Rules {
    pub engines: blocker::Shared,
    pub ads: bool,
    pub trackers: bool,
    pub allowed: Vec<String>,
    pub do_not_track: bool,
    /// Разрешения сайтов: камера, микрофон, геолокация, уведомления.
    pub permissions: [String; 4],
}

impl Rules {
    pub fn allows(&self, url: &str) -> bool {
        let Some(host) = host_of(url) else { return false };
        self.allowed.iter().any(|s| host == *s || host.ends_with(&format!(".{s}")))
    }
}

/// Читает строку из выходного параметра COM.
fn text(f: impl FnOnce(*mut PWSTR) -> Result<()>) -> String {
    let mut p = PWSTR::null();
    match f(&mut p) {
        Ok(()) => take_pwstr(p),
        Err(_) => String::new(),
    }
}

pub fn shortcut(key: u32, ctrl: bool, shift: bool) -> Option<&'static str> {
    if key == 0x7A {
        return Some("fullscreen");
    }
    if !ctrl {
        return None;
    }
    Some(match (key as u8, shift) {
        (b'T', false) => "new",
        (b'T', true) => "reopen",
        (b'W', false) => "close",
        (b'L', false) => "address",
        (b'D', false) => "bookmark",
        (b'H', false) => "history",
        (b'J', false) => "downloads",
        (b'A', true) => "search-tabs",
        (b'S', true) => "screenshot",
        (b'B', true) => "bar",
        (9, false) => "next",
        (9, true) => "prev",
        (k @ b'1'..=b'9', false) => ["t1", "t2", "t3", "t4", "t5", "t6", "t7", "t8", "t9"][(k - b'1') as usize],
        _ => return None,
    })
}

pub fn attach(view: &WebView, id: u32, rules: Rc<RefCell<Rules>>, queue: Rc<downloads::Queue>, proxy: EventLoopProxy<Event>) -> Result<()> {
    let core = view.webview();
    let env = view.environment();
    let controller = view.controller();
    let mut token = 0i64;
    // Адрес главного документа: для него считаются «сторонние» запросы.
    let document: Rc<RefCell<String>> = Rc::default();
    let send = {
        let proxy = proxy.clone();
        move |e: TabEvent| {
            let _ = proxy.send_event(Event::Tab(id, e));
        }
    };

    unsafe {
        let all = HSTRING::from("*");
        // Без этого запросы из service worker и фреймов прошли бы мимо фильтра.
        match core.cast::<ICoreWebView2_22>() {
            Ok(c) => c.AddWebResourceRequestedFilterWithRequestSourceKinds(
                &all,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?,
            Err(_) => core.AddWebResourceRequestedFilter(&all, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?,
        }

        let permissions_rules = rules.clone();
        let (doc, s) = (document.clone(), send.clone());
        core.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let request = args.Request()?;
                let url = text(|p| request.Uri(p));
                let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
                args.ResourceContext(&mut context)?;
                let source = doc.borrow().clone();
                if rules.borrow().do_not_track {
                    let headers = request.Headers()?;
                    headers.SetHeader(&HSTRING::from("DNT"), &HSTRING::from("1"))?;
                    headers.SetHeader(&HSTRING::from("Sec-GPC"), &HSTRING::from("1"))?;
                }
                let kind = match context {
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => {
                        if url.split('#').next() == source.split('#').next() {
                            return Ok(());
                        }
                        "sub_frame"
                    }
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => "media",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
                    | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH => "xmlhttprequest",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => "ping",
                    _ => "other",
                };
                let rules = rules.borrow();
                if rules.allows(&source) {
                    return Ok(());
                }
                let Ok(guard) = rules.engines.read() else { return Ok(()) };
                let Some(found) = guard.as_ref().and_then(|e| e.check(&url, &source, kind, rules.ads, rules.trackers))
                else {
                    return Ok(());
                };
                // Обычный ответ «403» страница принимает за успешный запрос. Перенаправление на
                // запрещённый Chromium порт обрывает его ошибкой сети, ничего никуда не отправляя.
                if request.SetUri(&HSTRING::from("http://127.0.0.1:1/")).is_err() {
                    let response = env.CreateWebResourceResponse(None, 403, &HSTRING::from("Blocked"), &HSTRING::new())?;
                    args.SetResponse(&response)?;
                }
                s(TabEvent::Blocked(url, found));
                Ok(())
            })),
            &mut token,
        )?;

        let (doc, s) = (document.clone(), send.clone());
        core.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let url = text(|p| args.Uri(p));
                *doc.borrow_mut() = url.clone();
                s(TabEvent::Started);
                Ok(())
            })),
            &mut token,
        )?;

        let (doc, s) = (document.clone(), send.clone());
        core.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |core, _| {
                if let Some(core) = core {
                    let url = text(|p| core.Source(p));
                    *doc.borrow_mut() = url.clone();
                    s(TabEvent::Source(url));
                }
                Ok(())
            })),
            &mut token,
        )?;

        let s = send.clone();
        core.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                let mut ok = BOOL::default();
                if let Some(args) = args {
                    args.IsSuccess(&mut ok)?;
                }
                s(TabEvent::Completed(ok.as_bool()));
                Ok(())
            })),
            &mut token,
        )?;

        let s = send.clone();
        core.add_DocumentTitleChanged(
            &DocumentTitleChangedEventHandler::create(Box::new(move |core, _| {
                if let Some(core) = core {
                    s(TabEvent::Title(text(|p| core.DocumentTitle(p))));
                }
                Ok(())
            })),
            &mut token,
        )?;

        let s = send.clone();
        core.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |core, _| {
                if let Some(core) = core {
                    let (mut back, mut forward) = (BOOL::default(), BOOL::default());
                    core.CanGoBack(&mut back)?;
                    core.CanGoForward(&mut forward)?;
                    s(TabEvent::Arrows(back.as_bool(), forward.as_bool()));
                }
                Ok(())
            })),
            &mut token,
        )?;

        if let Ok(c) = core.cast::<ICoreWebView2_15>() {
            let s = send.clone();
            c.add_FaviconChanged(
                &FaviconChangedEventHandler::create(Box::new(move |core, _| {
                    if let Some(c) = core.and_then(|c| c.cast::<ICoreWebView2_15>().ok()) {
                        s(TabEvent::Favicon(text(|p| c.FaviconUri(p))));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }

        let s = send.clone();
        core.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    // Источник сообщает движок, а не страница, поэтому ему можно верить.
                    let source = text(|p| args.Source(p));
                    let body = text(|p| args.TryGetWebMessageAsString(p));
                    if body.len() < 256 * 1024 {
                        s(TabEvent::Message(source, body));
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;

        let r = permissions_rules;
        core.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                args.PermissionKind(&mut kind)?;
                let index = match kind {
                    COREWEBVIEW2_PERMISSION_KIND_CAMERA => 0,
                    COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => 1,
                    COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => 2,
                    COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => 3,
                    _ => return Ok(()),
                };
                // Решение берётся из настроек каждый раз, а не запоминается движком.
                if let Ok(a) = args.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
                    a.SetSavesInProfile(false)?;
                }
                match r.borrow().permissions[index].as_str() {
                    "allow" => args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW)?,
                    "block" => args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?,
                    _ => {}
                }
                Ok(())
            })),
            &mut token,
        )?;

        let s = send.clone();
        core.add_ContainsFullScreenElementChanged(
            &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |core, _| {
                if let Some(core) = core {
                    let mut full = BOOL::default();
                    core.ContainsFullScreenElement(&mut full)?;
                    s(TabEvent::Fullscreen(full.as_bool()));
                }
                Ok(())
            })),
            &mut token,
        )?;

        if let Ok(c) = core.cast::<ICoreWebView2_8>() {
            let s = send.clone();
            c.add_IsDocumentPlayingAudioChanged(
                &webview2_com::IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |core, _| {
                    if let Some(c) = core.and_then(|c| c.cast::<ICoreWebView2_8>().ok()) {
                        let mut playing = BOOL::default();
                        c.IsDocumentPlayingAudio(&mut playing)?;
                        s(TabEvent::Audio(playing.as_bool()));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }

        if let Ok(c) = core.cast::<ICoreWebView2_4>() {
            let p = proxy.clone();
            c.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(move |core, args| {
                    let Some(args) = args else { return Ok(()) };
                    // Пустой адрес документа: вкладка открылась только ради файла.
                    let page = core.map(|c| text(|u| c.Source(u))).unwrap_or_default();
                    downloads::starting(&queue, id, page.is_empty() || page == "about:blank", args, &p)
                })),
                &mut token,
            )?;
        }

        let s = send.clone();
        controller.add_GotFocus(
            &FocusChangedEventHandler::create(Box::new(move |_, _| {
                s(TabEvent::Focused);
                Ok(())
            })),
            &mut token,
        )?;

        let s = send.clone();
        core.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                    args.ProcessFailedKind(&mut kind)?;
                    s(TabEvent::Crashed(kind.0));
                }
                Ok(())
            })),
            &mut token,
        )?;

        controller.add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                args.KeyEventKind(&mut kind)?;
                if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN {
                    return Ok(());
                }
                let mut key = 0u32;
                args.VirtualKey(&mut key)?;
                let down = |k: u16| GetKeyState(k as i32) < 0;
                if key < 256 {
                    if let Some(name) = shortcut(key, down(VK_CONTROL.0), down(VK_SHIFT.0)) {
                        args.SetHandled(true)?;
                        let _ = proxy.send_event(Event::Shortcut(name));
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}

/// Ставит (или заменяет) скрипт страницы, выполняемый до её собственных скриптов.
pub fn set_page_script(view: &WebView, previous: &Rc<RefCell<Option<String>>>, script: &str) {
    let core = view.webview();
    if let Some(id) = previous.borrow_mut().take() {
        unsafe {
            let _ = core.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(id));
        }
    }
    let slot = previous.clone();
    let handler = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, id| {
        *slot.borrow_mut() = Some(id);
        Ok(())
    }));
    unsafe {
        let _ = core.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(script), &handler);
    }
}
