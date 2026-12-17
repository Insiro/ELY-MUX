//! A page on Windows: WebView2 in a popup the main window owns, on its own thread, since gpui draws over child windows and WebView2's start pumps messages.

use std::{
    cell::RefCell,
    num::NonZeroIsize,
    path::PathBuf,
    ptr::null,
    sync::{
        OnceLock,
        mpsc::{Receiver, Sender, channel},
    },
};

use futures::channel::oneshot;
use gpui::{
    AnyElement, App, Bounds, Context, DispatchPhase, ElementId, IntoElement, MouseDownEvent,
    ParentElement, Pixels, Styled, Task, Window, canvas, div,
};
use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::Gdi::ClientToScreen,
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
        GetMessageW, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SW_HIDE, SW_SHOWNA,
        SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow, SetWindowPos, ShowWindow,
        TranslateMessage, WM_APP, WM_CLOSE, WM_DESTROY, WNDCLASSW, WS_CLIPCHILDREN,
        WS_EX_TOOLWINDOW, WS_POPUP,
    },
};
use wry::{WebContext, WebViewBuilder};

/// Wakes the host thread to read its orders.
const WAKE: u32 = WM_APP + 1;

/// What gpui's thread asks of the host thread.
enum Order {
    /// The popup's place on the screen, in device pixels, and whether it shows.
    Place([i32; 4], bool),
    Load(String),
    Quit,
}

/// The host thread's page, kept where its window procedure finds it.
struct Served {
    view: wry::WebView,
    _context: WebContext,
    orders: Receiver<Order>,
}

thread_local! {
    static SERVED: RefCell<Option<Served>> = const { RefCell::new(None) };
}

/// The popup's HWND as wry asks for a window.
struct Popup(HWND);

impl HasWindowHandle for Popup {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let hwnd = NonZeroIsize::new(self.0 as isize).ok_or(HandleError::Unavailable)?;
        let raw = RawWindowHandle::Win32(Win32WindowHandle::new(hwnd));
        // SAFETY: the popup lives until the thread that holds this handle ends.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

/// gpui's side of one page.
pub struct Host {
    main: isize,
    popup: Option<isize>,
    failed: bool,
    orders: Sender<Order>,
    url: String,
    placed: Option<([i32; 4], bool)>,
    _ready: Task<()>,
}

impl Host {
    fn start(main: isize, url: String, data: PathBuf, cx: &mut Context<Self>) -> Self {
        let (orders, received) = channel();
        let (built, ready) = oneshot::channel();
        let first = url.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("web view".into())
            .spawn(move || serve(main, first, data, received, built))
        {
            log::error!("docs: web view thread did not start, so the source shows: {error}");
        }
        let ready = cx.spawn(async move |host, cx| {
            let popup = ready.await.ok().and_then(Result::ok);
            host.update(cx, |host, cx| {
                match popup {
                    Some(popup) => {
                        host.popup = Some(popup);
                        host.wake();
                    }
                    None => host.failed = true,
                }
                cx.notify();
            })
            .ok();
        });
        Self {
            main,
            popup: None,
            failed: false,
            orders,
            url,
            placed: None,
            _ready: ready,
        }
    }

    fn send(&self, order: Order) {
        if self.orders.send(order).is_ok() {
            self.wake();
        }
    }

    fn wake(&self) {
        if let Some(popup) = self.popup
            && unsafe { PostMessageW(popup as HWND, WAKE, 0, 0) } == 0
        {
            log::error!("docs: web view: wake not posted: {}", unsafe {
                GetLastError()
            });
        }
    }

    fn load(&mut self, url: String) {
        if self.url != url {
            log::info!("docs: web view loads anew");
            self.url = url.clone();
            self.send(Order::Load(url));
        }
    }

    /// Lays the popup over `bounds`, in the main window's logical pixels, or hides it.
    fn place(&mut self, bounds: Bounds<Pixels>, scale: f32, shown: bool) {
        let round = |value: Pixels| (f32::from(value) * scale).round() as i32;
        let mut origin = POINT {
            x: round(bounds.origin.x),
            y: round(bounds.origin.y),
        };
        if unsafe { ClientToScreen(self.main as HWND, &mut origin) } == 0 {
            log::error!("docs: web view: the main window has no screen place");
            return;
        }
        let width = round(bounds.right()) - round(bounds.origin.x);
        let height = round(bounds.bottom()) - round(bounds.origin.y);
        let placed = ([origin.x, origin.y, width, height], shown);
        if self.placed != Some(placed) {
            self.placed = Some(placed);
            self.send(Order::Place(placed.0, shown));
        }
    }

    /// Hands the keys back to the main window while the page holds them.
    fn give_back(&self) {
        if let Some(popup) = self.popup
            && unsafe { GetForegroundWindow() } == popup as HWND
        {
            log::debug!("docs: web view: keys go back to gpui");
            unsafe { SetForegroundWindow(self.main as HWND) };
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.give_back();
        self.orders.send(Order::Quit).ok();
        if let Some(popup) = self.popup {
            unsafe { PostMessageW(popup as HWND, WM_CLOSE, 0, 0) };
        }
        log::info!("docs: web view closes");
    }
}

/// The page for `url` over this box, or none while it cannot show, so the source shows.
pub fn page(id: ElementId, url: String, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let first = url.clone();
    let host = window.use_keyed_state((id, "host"), cx, |window, cx| {
        let main = HasWindowHandle::window_handle(window)
            .ok()
            .and_then(|handle| match handle.as_raw() {
                RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
                _ => None,
            });
        let data = crate::identity::data_dir()
            .inspect_err(|error| log::error!("docs: web view has no data folder: {error:#}"));
        let (Some(main), Ok(data)) = (main, data) else {
            log::error!("docs: web view: no main window or data folder, so the source shows");
            let (orders, _) = channel();
            return Host {
                main: 0,
                popup: None,
                failed: true,
                orders,
                url: first,
                placed: None,
                _ready: Task::ready(()),
            };
        };
        Host::start(main, first, data.join("WebView2"), cx)
    });
    if host.read(cx).failed {
        return None;
    }
    host.update(cx, |host, _| host.load(url));
    let pressed = host.clone();
    let page = canvas(
        move |bounds, window, cx| {
            let shown = bounds.intersects(&window.content_mask().bounds);
            let scale = window.scale_factor();
            host.update(cx, |host, _| host.place(bounds, scale, shown));
        },
        move |_, _, window, _| {
            window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    pressed.read(cx).give_back();
                }
            });
        },
    )
    .size_full();
    Some(div().flex_1().min_h_0().child(page).into_any_element())
}

/// The host thread: makes the popup and its page, then serves orders until the popup goes.
fn serve(
    main: isize,
    url: String,
    data: PathBuf,
    orders: Receiver<Order>,
    built: oneshot::Sender<Result<isize, ()>>,
) {
    let popup = match popup(main) {
        Ok(popup) => popup,
        Err(error) => {
            log::error!("docs: web view: {error}, so the source shows");
            built.send(Err(())).ok();
            return;
        }
    };
    let mut context = WebContext::new(Some(data));
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_url(url)
        .with_focused(false)
        .build(&Popup(popup));
    let view = match view {
        Ok(view) => view,
        Err(error) => {
            log::error!("docs: web view: WebView2 built no page, so the source shows: {error}");
            unsafe { DestroyWindow(popup) };
            built.send(Err(())).ok();
            return;
        }
    };
    log::info!("docs: web view built");
    SERVED.with(|served| {
        *served.borrow_mut() = Some(Served {
            view,
            _context: context,
            orders,
        })
    });
    built.send(Ok(popup as isize)).ok();
    obey(popup);
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    log::debug!("docs: web view thread ends");
}

/// A hidden popup the main window owns, so it stays above it, hides with it and stays off the taskbar.
fn popup(main: isize) -> Result<HWND, String> {
    static CLASS: OnceLock<Result<Vec<u16>, u32>> = OnceLock::new();
    let class = CLASS.get_or_init(|| {
        let name: Vec<u16> = "ELYMuxWebHost\0".encode_utf16().collect();
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: unsafe { GetModuleHandleW(null()) },
            lpszClassName: name.as_ptr(),
            ..Default::default()
        };
        match unsafe { RegisterClassW(&class) } {
            0 => Err(unsafe { GetLastError() }),
            _ => Ok(name),
        }
    });
    let class = class
        .as_ref()
        .map_err(|code| format!("popup class not registered: {code}"))?;
    let popup = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            null(),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            0,
            0,
            main as HWND,
            std::ptr::null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    };
    if popup.is_null() {
        return Err(format!("popup not made: {}", unsafe { GetLastError() }));
    }
    Ok(popup)
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WAKE => {
            obey(hwnd);
            0
        }
        WM_DESTROY => {
            SERVED.with(|served| served.borrow_mut().take());
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

/// Carries out the orders waiting, the last place and address alone.
fn obey(popup: HWND) {
    let (mut place, mut load, mut quit) = (None, None, false);
    SERVED.with(|served| {
        if let Some(served) = served.borrow().as_ref() {
            for order in served.orders.try_iter() {
                match order {
                    Order::Place(rect, shown) => place = Some((rect, shown)),
                    Order::Load(url) => load = Some(url),
                    Order::Quit => quit = true,
                }
            }
        }
    });
    if quit {
        unsafe { DestroyWindow(popup) };
        return;
    }
    if let Some(([x, y, width, height], shown)) = place {
        unsafe {
            SetWindowPos(
                popup,
                std::ptr::null_mut(),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            ShowWindow(popup, if shown { SW_SHOWNA } else { SW_HIDE });
        }
    }
    if let Some(url) = load {
        SERVED.with(|served| {
            if let Some(served) = served.borrow().as_ref()
                && let Err(error) = served.view.load_url(&url)
            {
                log::error!("docs: web view: load failed: {error}");
            }
        });
    }
}
