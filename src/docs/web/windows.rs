//! A page on Windows: WebView2 in a popup the main window owns, on its own thread, since gpui draws over child windows and WebView2's start pumps messages.

mod thread;

use std::sync::{
    Arc,
    atomic::{AtomicIsize, Ordering},
    mpsc::{Receiver, Sender, channel},
};

use ely_gpui_component::theme::ActiveTheme;
use futures::channel::oneshot;
use gpui::{
    AnyElement, App, Bounds, Context, DispatchPhase, ElementId, EntityId, IntoElement,
    MouseDownEvent, ParentElement, Pixels, Rgba, Styled, Task, Window, canvas, div,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, POINT},
    Graphics::Gdi::ClientToScreen,
    UI::WindowsAndMessaging::{GetForegroundWindow, PostMessageW, SetForegroundWindow, WM_APP},
};

/// Wakes the host thread to read its orders.
const WAKE: u32 = WM_APP + 1;

/// What gpui's thread asks of the host thread.
enum Order {
    /// The popup's place on the screen, in device pixels, and whether it shows.
    Place([i32; 4], bool),
    Load(String),
    Quit,
}

/// What the host thread starts from.
struct Start {
    main: isize,
    url: String,
    data: std::path::PathBuf,
    /// The theme's ground, red, green and blue, which the popup shows before the page draws.
    ground: [u8; 3],
    orders: Receiver<Order>,
    /// Sent once the page is built, dropped unsent when it fails.
    built: oneshot::Sender<()>,
    /// Dropped as the popup goes.
    ended: oneshot::Sender<()>,
    /// The popup's HWND from its making to its end, else 0.
    popup: Arc<AtomicIsize>,
}

/// gpui's side of one page.
pub struct Host {
    main: isize,
    doc: EntityId,
    popup: Arc<AtomicIsize>,
    failed: bool,
    orders: Sender<Order>,
    url: String,
    placed: Option<([i32; 4], bool)>,
    lost: bool,
    _ready: Task<()>,
}

impl Host {
    fn start(
        doc: EntityId,
        start: impl FnOnce(Receiver<Order>, oneshot::Sender<()>, oneshot::Sender<()>) -> Start,
        cx: &mut Context<Self>,
    ) -> Self {
        let (orders, received) = channel();
        let (built, ready) = oneshot::channel();
        let (ended, gone) = oneshot::channel();
        let start = start(received, built, ended);
        let (main, url, popup) = (start.main, start.url.clone(), start.popup.clone());
        if let Err(error) = std::thread::Builder::new()
            .name("web view".into())
            .spawn(move || thread::serve(start))
        {
            log::error!("docs: web view thread did not start, so the source shows: {error}");
        }
        let ready = cx.spawn(async move |host, cx| {
            if ready.await.is_ok() {
                if host.update(cx, |host, _| host.wake()).is_err() {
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
            popup,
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
        cx.notify();
        App::notify(cx, self.doc);
    }

    /// The popup while it still lives.
    fn living(&self) -> Option<HWND> {
        Some(self.popup.load(Ordering::SeqCst))
            .filter(|popup| *popup != 0)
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
            if unsafe { SetForegroundWindow(self.main as HWND) } == 0 {
                log::debug!("docs: web view: the main window was not brought forward");
            }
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
                popup: Arc::default(),
                failed: true,
                orders,
                url: first,
                placed: None,
                lost: false,
                _ready: Task::ready(()),
            };
        };
        let ground = Rgba::from(cx.theme().colors.bg);
        let byte = |part: f32| (part.clamp(0., 1.) * 255.).round() as u8;
        let start = |orders, built, ended| Start {
            main,
            url: first,
            data: data.join("WebView2"),
            ground: [byte(ground.r), byte(ground.g), byte(ground.b)],
            orders,
            built,
            ended,
            popup: Arc::default(),
        };
        Host::start(doc, start, cx)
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
