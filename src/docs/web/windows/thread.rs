//! The page's own thread: its popup, its WebView2 and the orders gpui sends them.

use std::{
    cell::{Cell, RefCell},
    num::NonZeroIsize,
    ptr::{null, null_mut},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicIsize, Ordering},
        mpsc::Receiver,
    },
    time::{Duration, Instant},
};

use futures::channel::oneshot;
use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect, HBRUSH, HDC},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Shell::ShellExecuteW,
        WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
            GetMessageW, IDC_ARROW, LoadCursorW, MSG, PostQuitMessage, RegisterClassW, SW_HIDE,
            SW_SHOWNA, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, ShowWindow,
            TranslateMessage, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WNDCLASSW, WS_CLIPCHILDREN,
            WS_EX_TOOLWINDOW, WS_POPUP,
        },
    },
};
use wry::{NewWindowResponse, WebContext, WebViewBuilder};

use super::{Order, Start, WAKE};

/// The least time between two pages' new windows opened in the browser.
const OPENS: Duration = Duration::from_secs(2);

/// The page, kept where the popup's procedure finds it.
struct Served {
    view: wry::WebView,
    _context: WebContext,
    orders: Receiver<Order>,
    _ended: oneshot::Sender<()>,
    shown: bool,
}

thread_local! {
    static SERVED: RefCell<Option<Served>> = const { RefCell::new(None) };
    static POPUP: RefCell<Option<Arc<AtomicIsize>>> = const { RefCell::new(None) };
    static GROUND: Cell<HBRUSH> = const { Cell::new(null_mut()) };
    static OPENED: Cell<Option<Instant>> = const { Cell::new(None) };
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

/// Makes the popup and its page, then serves orders until the popup goes.
pub(super) fn serve(start: Start) {
    let [red, green, blue] = start.ground;
    let colour = u32::from(red) | u32::from(green) << 8 | u32::from(blue) << 16;
    GROUND.with(|ground| ground.set(unsafe { CreateSolidBrush(colour) }));
    POPUP.with(|popup| *popup.borrow_mut() = Some(start.popup.clone()));
    run(start);
    SERVED.with(|served| served.borrow_mut().take());
    POPUP.with(|popup| {
        if let Some(popup) = popup.borrow_mut().take() {
            popup.store(0, Ordering::SeqCst);
        }
    });
    GROUND.with(|ground| {
        if !ground.get().is_null() && unsafe { DeleteObject(ground.get()) } == 0 {
            log::error!("docs: web view: ground brush not freed");
        }
    });
    log::debug!("docs: web view thread ends");
}

fn run(start: Start) {
    let popup = match popup(start.main) {
        Ok(popup) => popup,
        Err(error) => return log::error!("docs: web view: {error}, so the source shows"),
    };
    start.popup.store(popup as isize, Ordering::SeqCst);
    let mut context = WebContext::new(Some(start.data));
    let [red, green, blue] = start.ground;
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_url(start.url)
        .with_focused(false)
        .with_background_color((red, green, blue, 255))
        .with_new_window_req_handler(|url, _| {
            outside(&url);
            NewWindowResponse::Deny
        })
        .build(&Popup(popup));
    let view = match view {
        Ok(view) => view,
        Err(error) => {
            log::error!("docs: web view: WebView2 built no page, so the source shows: {error}");
            return destroy(popup);
        }
    };
    log::info!("docs: web view built");
    SERVED.with(|served| {
        *served.borrow_mut() = Some(Served {
            view,
            _context: context,
            orders: start.orders,
            _ended: start.ended,
            shown: false,
        })
    });
    if start.built.send(()).is_err() {
        log::debug!("docs: web view built after its tab went");
        return destroy(popup);
    }
    obey(popup);
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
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

/// Opens a page's new window in the system's browser, a web or mail address alone, one each 2 s at most.
fn outside(url: &str) {
    if !["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| url.starts_with(scheme))
    {
        return log::warn!("docs: web view: a new window refused, not a web address");
    }
    let now = Instant::now();
    if OPENED.with(|opened| opened.get().is_some_and(|then| now - then < OPENS)) {
        return log::warn!("docs: web view: a new window dropped, one opened under 2 s ago");
    }
    OPENED.with(|opened| opened.set(Some(now)));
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
        WM_ERASEBKGND => {
            let mut rect = RECT::default();
            let brush = GROUND.with(Cell::get);
            if brush.is_null() || unsafe { GetClientRect(hwnd, &mut rect) } == 0 {
                return 0;
            }
            unsafe { FillRect(wparam as HDC, &rect, brush) };
            1
        }
        WM_CLOSE => {
            log::debug!("docs: web view: close refused, only its tab closes it");
            0
        }
        WM_DESTROY => {
            POPUP.with(|popup| {
                if let Ok(popup) = popup.try_borrow()
                    && let Some(popup) = popup.as_ref()
                {
                    popup.store(0, Ordering::SeqCst);
                }
            });
            // A busy page is taken as the thread ends.
            SERVED.with(|served| served.try_borrow_mut().map(|mut served| served.take()).ok());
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
        return destroy(popup);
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
