//! A page on Windows: WebView2 in a popup the main window owns, on its own thread, since gpui draws over child windows and WebView2's start pumps messages.

use std::{
    cell::RefCell,
    num::NonZeroIsize,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
};

use futures::channel::oneshot;
use gpui::{
    AnyElement, App, Bounds, Context, DispatchPhase, ElementId, EntityId, IntoElement,
    MouseDownEvent, ParentElement, Pixels, Styled, Task, Window, canvas, div,
};
use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::Gdi::{BLACK_BRUSH, ClientToScreen, GetStockObject},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Shell::ShellExecuteW,
        WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
            GetMessageW, IDC_ARROW, LoadCursorW, MSG, PostMessageW, PostQuitMessage,
            RegisterClassW, SW_HIDE, SW_SHOWNA, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER,
            SetForegroundWindow, SetWindowPos, ShowWindow, TranslateMessage, WM_APP, WM_CLOSE,
            WM_DESTROY, WNDCLASSW, WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_POPUP,
        },
    },
};
use wry::{NewWindowResponse, WebContext, WebViewBuilder};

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
    _ended: oneshot::Sender<()>,
    alive: Arc<AtomicBool>,
    shown: bool,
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
    doc: EntityId,
    popup: Option<isize>,
    alive: Arc<AtomicBool>,
    failed: bool,
    orders: Sender<Order>,
    url: String,
    placed: Option<([i32; 4], bool)>,
    lost: bool,
    _ready: Task<()>,
}

impl Host {
    fn start(
        main: isize,
        doc: EntityId,
        url: String,
        data: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        let (orders, received) = channel();
        let (built, ready) = oneshot::channel();
        let (ended, gone) = oneshot::channel();
        let alive = Arc::new(AtomicBool::new(false));
        let (first, living) = (url.clone(), alive.clone());
        if let Err(error) = std::thread::Builder::new()
            .name("web view".into())
            .spawn(move || serve(main, first, data, received, built, ended, living))
        {
            log::error!("docs: web view thread did not start, so the source shows: {error}");
        }
        let ready = cx.spawn(async move |host, cx| {
            if let Ok(Ok(popup)) = ready.await {
                let woken = host.update(cx, |host, _| {
                    host.popup = Some(popup);
                    host.wake();
                });
                if woken.is_err() {
                    return;
                }
                gone.await.ok();
                log::warn!("docs: web view went before its tab, so the source shows");
            }
            host.update(cx, |host, cx| host.fail(cx)).ok();
        });
        Self {
            main,
            doc,
            popup: None,
            alive,
            failed: false,
            orders,
            url,
            placed: None,
            lost: false,
            _ready: ready,
        }
    }

    /// Gives the box back to the source, drawing the document again, since it is a cached view.
    fn fail(&mut self, cx: &mut Context<Self>) {
        self.failed = true;
        self.popup = None;
        cx.notify();
        App::notify(cx, self.doc);
    }

    /// The popup while it still lives.
    fn living(&self) -> Option<HWND> {
        self.popup
            .filter(|_| self.alive.load(Ordering::Acquire))
            .map(|popup| popup as HWND)
    }

    fn send(&self, order: Order) {
        if self.orders.send(order).is_ok() {
            self.wake();
        }
    }

    fn wake(&self) {
        if let Some(popup) = self.living()
            && unsafe { PostMessageW(popup, WAKE, 0, 0) } == 0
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

    /// Lays the popup over `bounds`, the part of the box the window shows in its logical pixels, or hides it while none shows.
    fn place(&mut self, bounds: Bounds<Pixels>, scale: f32) {
        let round = |value: Pixels| (f32::from(value) * scale).round() as i32;
        let mut origin = POINT {
            x: round(bounds.origin.x),
            y: round(bounds.origin.y),
        };
        let width = round(bounds.right()) - origin.x;
        let height = round(bounds.bottom()) - origin.y;
        let mut shown = width > 0 && height > 0;
        if unsafe { ClientToScreen(self.main as HWND, &mut origin) } == 0 {
            if !self.lost {
                log::error!("docs: web view: the main window has no screen place, so it hides");
            }
            self.lost = true;
            shown = false;
        } else {
            self.lost = false;
        }
        let placed = ([origin.x, origin.y, width, height], shown);
        if self.placed != Some(placed) {
            self.placed = Some(placed);
            self.send(Order::Place(placed.0, shown));
        }
    }

    /// Hands the keys back to the main window while the page holds them.
    fn give_back(&self) {
        if let Some(popup) = self.living()
            && unsafe { GetForegroundWindow() } == popup
        {
            log::debug!("docs: web view: keys go back to gpui");
            unsafe { SetForegroundWindow(self.main as HWND) };
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.give_back();
        self.send(Order::Quit);
        log::info!("docs: web view closes");
    }
}

/// The page for `url` over this box of the document `doc`, or none while it cannot show, so the source shows.
pub fn page(
    id: ElementId,
    doc: EntityId,
    url: String,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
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
                doc,
                popup: None,
                alive: Arc::default(),
                failed: true,
                orders,
                url: first,
                placed: None,
                lost: false,
                _ready: Task::ready(()),
            };
        };
        Host::start(main, doc, first, data.join("WebView2"), cx)
    });
    if host.read(cx).failed {
        return None;
    }
    host.update(cx, |host, _| host.load(url));
    let pressed = host.clone();
    let page = canvas(
        move |bounds, window, cx| {
            let shown = bounds.intersect(&window.content_mask().bounds);
            let scale = window.scale_factor();
            host.update(cx, |host, _| host.place(shown, scale));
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
    ended: oneshot::Sender<()>,
    alive: Arc<AtomicBool>,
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
        .with_new_window_req_handler(|url, _| {
            outside(&url);
            NewWindowResponse::Deny
        })
        .build(&Popup(popup));
    let view = match view {
        Ok(view) => view,
        Err(error) => {
            log::error!("docs: web view: WebView2 built no page, so the source shows: {error}");
            destroy(popup);
            built.send(Err(())).ok();
            return;
        }
    };
    log::info!("docs: web view built");
    alive.store(true, Ordering::Release);
    SERVED.with(|served| {
        *served.borrow_mut() = Some(Served {
            view,
            _context: context,
            orders,
            _ended: ended,
            alive,
            shown: false,
        })
    });
    built.send(Ok(popup as isize)).ok();
    obey(popup);
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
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
            hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
            hbrBackground: unsafe { GetStockObject(BLACK_BRUSH) },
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
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    };
    if popup.is_null() {
        return Err(format!("popup not made: {}", unsafe { GetLastError() }));
    }
    Ok(popup)
}

/// Opens a page's new window in the system's browser, a web or mail address alone.
fn outside(url: &str) {
    if !["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| url.starts_with(scheme))
    {
        log::warn!("docs: web view: a new window refused, not a web address");
        return;
    }
    log::info!("docs: web view: a new window opens in the browser");
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (open, file) = (wide("open"), wide(url));
    let done = unsafe {
        ShellExecuteW(
            null_mut(),
            open.as_ptr(),
            file.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    if done as usize <= 32 {
        log::error!(
            "docs: web view: the browser did not open: {}",
            done as usize
        );
    }
}

fn destroy(popup: HWND) {
    if unsafe { DestroyWindow(popup) } == 0 {
        log::error!("docs: web view: popup not destroyed: {}", unsafe {
            GetLastError()
        });
    }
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
        WM_CLOSE => {
            log::debug!("docs: web view: close refused, only its tab closes it");
            0
        }
        WM_DESTROY => {
            SERVED.with(|served| match served.try_borrow_mut() {
                Ok(mut served) => {
                    if let Some(served) = served.take() {
                        served.alive.store(false, Ordering::Release);
                    }
                }
                Err(_) => log::error!("docs: web view: page busy as its popup goes"),
            });
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

/// Carries out the orders waiting, the last place and address alone.
fn obey(popup: HWND) {
    let (mut place, mut load, mut quit) = (None, None, false);
    SERVED.with(|served| match served.try_borrow() {
        Ok(served) => {
            for order in served.iter().flat_map(|served| served.orders.try_iter()) {
                match order {
                    Order::Place(rect, shown) => place = Some((rect, shown)),
                    Order::Load(url) => load = Some(url),
                    Order::Quit => quit = true,
                }
            }
        }
        Err(_) => log::error!("docs: web view: orders wait, the page is busy"),
    });
    if quit {
        destroy(popup);
        return;
    }
    if let Some(([x, y, width, height], shown)) = place {
        let flags = SWP_NOACTIVATE | SWP_NOZORDER;
        if unsafe { SetWindowPos(popup, null_mut(), x, y, width, height, flags) } == 0 {
            log::error!("docs: web view: popup not placed: {}", unsafe {
                GetLastError()
            });
        }
        unsafe { ShowWindow(popup, if shown { SW_SHOWNA } else { SW_HIDE }) };
        SERVED.with(|served| {
            if let Ok(mut served) = served.try_borrow_mut()
                && let Some(served) = served.as_mut()
                && served.shown != shown
            {
                served.shown = shown;
                log::debug!("docs: web view {}", if shown { "shows" } else { "hides" });
            }
        });
    }
    if let Some(url) = load {
        SERVED.with(|served| {
            if let Ok(served) = served.try_borrow()
                && let Some(served) = served.as_ref()
                && let Err(error) = served.view.load_url(&url)
            {
                log::error!("docs: web view: load failed: {error}");
            }
        });
    }
}
