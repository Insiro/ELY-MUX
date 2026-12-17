//! The main window's kept size, place and maximized state, read as it opens and kept as it settles.

use super::*;

/// Maximized over the kept bounds when it was left maximized.
pub(super) fn opening(bounds: Bounds<Pixels>, maximized: bool) -> WindowBounds {
    if maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    }
}

/// The kept size and place on its display, else centered on the primary.
pub(super) fn opening_bounds(cx: &App) -> (Bounds<Pixels>, Option<DisplayId>) {
    let settings = SettingsStore::get(cx);
    let kept = size(px(settings.window_width), px(settings.window_height));
    if let Some(place) = &settings.window_place {
        let displays = cx.displays();
        let ids: Vec<_> = displays
            .iter()
            .map(|display| display.uuid().ok().map(|id| id.to_string()))
            .collect();
        if let Some(at) = named(&ids, &place.display) {
            let display = &displays[at];
            let area = display.visible_bounds();
            let origin = display.bounds().origin + point(px(place.x), px(place.y));
            match placed(Bounds::new(origin, kept), display.bounds(), area) {
                Some(bounds) => {
                    log::info!("app: the window opens where it was left, on {area:?}");
                    return (bounds, Some(display.id()));
                }
                None => log::info!("app: the kept place lies off its display; centered"),
            }
        }
    }
    let room = cx
        .primary_display()
        .map(|display| display.visible_bounds().size);
    let fitted = fit(kept, room);
    // macOS grows a window by a point on a side whose edge falls on a half point.
    let centered = Bounds::centered(None, fitted, cx);
    (
        Bounds::new(centered.origin.map(|at| at.round()), fitted),
        None,
    )
}

/// The one display of `ids` named `kept`; none when gone or shared.
fn named(ids: &[Option<String>], kept: &str) -> Option<usize> {
    let mut found = (0..ids.len()).filter(|&at| ids[at].as_deref() == Some(kept));
    match (found.next(), found.next()) {
        (Some(at), None) => Some(at),
        (None, _) => {
            log::info!("app: display {kept} is gone; centered");
            None
        }
        (Some(_), Some(_)) => {
            log::info!("app: display {kept} names more than one display; centered");
            None
        }
    }
}

/// `kept` fitted and moved inside `area`; none when its middle left `display`.
fn placed(
    kept: Bounds<Pixels>,
    display: Bounds<Pixels>,
    area: Bounds<Pixels>,
) -> Option<Bounds<Pixels>> {
    let fitted = Bounds::new(kept.origin, fit(kept.size, Some(area.size)));
    display
        .contains(&kept.center())
        .then(|| inside(fitted, area))
}

/// `bounds` moved inside `area`, which holds its size.
fn inside(bounds: Bounds<Pixels>, area: Bounds<Pixels>) -> Bounds<Pixels> {
    let clamp =
        |at: Pixels, low: Pixels, side: Pixels, room: Pixels| at.min(low + room - side).max(low);
    let origin = point(
        clamp(
            bounds.origin.x,
            area.origin.x,
            bounds.size.width,
            area.size.width,
        ),
        clamp(
            bounds.origin.y,
            area.origin.y,
            bounds.size.height,
            area.size.height,
        ),
    );
    Bounds::new(origin, bounds.size)
}

/// `kept`, each side no wider than `room` where that is known.
fn fit(kept: Size<Pixels>, room: Option<Size<Pixels>>) -> Size<Pixels> {
    let side = |want: Pixels, side: Option<Pixels>| match side {
        Some(side) if side > px(0.) && want > side => {
            log::info!(
                "app: a kept side of {} px passes the screen's {}; the window takes it",
                f32::from(want),
                f32::from(side)
            );
            side
        }
        _ => want,
    };
    size(
        side(kept.width, room.map(|area| area.width)),
        side(kept.height, room.map(|area| area.height)),
    )
}

/// What a settled window keeps.
#[derive(Debug, PartialEq)]
enum Settled {
    /// Hidden or full screen: nothing.
    Nothing,
    /// That it is maximized; its kept size and place stay.
    Maximized,
    /// Its place and size, unmaximized.
    Bounds,
}

/// What a settled window writes to the settings.
#[derive(Debug, PartialEq)]
enum Kept {
    /// That it is maximized; its kept size and place stay.
    Maximized,
    /// Its size, and its place where its display is known, unmaximized.
    Bounds {
        width: f32,
        height: f32,
        place: Option<Place>,
    },
}

impl Kept {
    fn apply(&self, settings: &mut settings::Settings) {
        match self {
            Kept::Maximized => settings.window_maximized = true,
            Kept::Bounds {
                width,
                height,
                place,
            } => {
                settings.window_maximized = false;
                settings.window_width = *width;
                settings.window_height = *height;
                if place.is_some() {
                    settings.window_place = place.clone();
                }
            }
        }
    }
}

fn settled(visible: bool, maximized: bool, full_screen: bool) -> Settled {
    match (visible && !full_screen, maximized) {
        (false, _) => Settled::Nothing,
        (true, true) => Settled::Maximized,
        (true, false) => Settled::Bounds,
    }
}

/// Keeps the window's place and size once settled, or that it is maximized; nothing full screen or hidden.
pub(super) fn keep_bounds(window: &mut Window, cx: &mut Context<Workspace>) {
    let settling: Rc<RefCell<Option<Task<()>>>> = Rc::default();
    let settle = move |window: &mut Window, cx: &mut Context<Workspace>| {
        let task = cx.spawn_in(window, async move |_, cx| {
            cx.background_executor().timer(SETTLE).await;
            // Read once settled: X11 marks a window maximized late, and unmaximized while hidden.
            let kept = cx.update(|window, cx| {
                match settled(
                    window.is_visible(),
                    window.is_maximized(),
                    window.is_fullscreen(),
                ) {
                    Settled::Nothing => {
                        log::debug!("app: the window is hidden or full screen; nothing is kept");
                        return Ok(());
                    }
                    Settled::Maximized => {
                        if !SettingsStore::get(cx).window_maximized {
                            log::info!("app: the window is maximized; kept so, its size stays");
                        }
                        return SettingsStore::update(cx, |settings| {
                            Kept::Maximized.apply(settings)
                        })
                        .context("app: the window's maximized state is not kept");
                    }
                    Settled::Bounds => {}
                }
                let bounds = window.window_bounds().get_bounds();
                let place = window.display(cx).and_then(|display| {
                    let at = bounds.origin - display.bounds().origin;
                    match display.uuid() {
                        Ok(id) => Some(Place {
                            display: id.to_string(),
                            x: f32::from(at.x).round(),
                            y: f32::from(at.y).round(),
                        }),
                        Err(error) => {
                            log::warn!("app: the window's display has no uuid: {error:#}");
                            None
                        }
                    }
                });
                let [width, height] =
                    [bounds.size.width, bounds.size.height].map(|side| f32::from(side).round());
                if SettingsStore::get(cx).window_maximized {
                    log::info!("app: the window is no longer maximized; kept so");
                }
                let kept = Kept::Bounds {
                    width,
                    height,
                    place: place.clone(),
                };
                SettingsStore::update(cx, |settings| kept.apply(settings)).with_context(|| {
                    format!("app: the window, {width} by {height} at {place:?}, is not kept")
                })
            });
            match kept {
                Ok(Ok(())) => {}
                Ok(Err(error)) => log::error!("{error:#}"),
                Err(_) => log::debug!("app: the window closed before its bounds settled"),
            }
        });
        settling.replace(Some(task));
    };
    let shown = settle.clone();
    cx.observe_window_bounds(window, move |_, window, cx| settle(window, cx))
        .detach();
    // Bounds skipped while hidden are read once it shows.
    cx.observe_window_visibility(window, move |_, visibility, window, cx| {
        if visibility.is_visible() {
            shown(window, cx);
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use gpui::{Bounds, WindowBounds, point, px, size};

    use super::{Kept, Settled, inside, named, opening, placed, settled};
    use crate::settings::{Place, Settings};

    fn area(x: f32, y: f32, width: f32, height: f32) -> Bounds<gpui::Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[test]
    fn a_place_whose_monitor_went_opens_nowhere() {
        let screen = area(0., 0., 1920., 1080.);
        let window = |x, y| area(x, y, 900., 600.);
        assert_eq!(placed(window(2500., 100.), screen, screen), None);
        assert_eq!(
            placed(window(400., -200.), screen, screen),
            Some(window(400., 0.))
        );
        assert_eq!(
            placed(window(400., 100.), screen, screen),
            Some(window(400., 100.))
        );
        let (display, visible) = (area(0., 0., 3008., 1269.), area(0., 30., 3008., 1148.));
        let tall = area(300., -600., 1200., 1269.);
        let fitted = area(300., 30., 1200., 1148.);
        assert_eq!(placed(tall, display, visible), Some(fitted));
    }

    #[test]
    fn a_window_opens_on_the_one_display_its_uuid_names() {
        let ids = |all: &[&str]| {
            all.iter()
                .map(|id| Some(id.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(named(&ids(&["a", "b"]), "b"), Some(1));
        assert_eq!(named(&ids(&["a"]), "z"), None);
        assert_eq!(
            named(&ids(&["0", "0"]), "0"),
            None,
            "X screens share a nil uuid"
        );
        assert_eq!(named(&[None, Some("b".into())], "b"), Some(1));
    }

    #[test]
    fn a_window_opens_inside_its_display() {
        let area = area(-2560., 25., 2560., 1415.);
        let kept = |x, y| {
            inside(
                super::Bounds::new(point(px(x), px(y)), size(px(900.), px(600.))),
                area,
            )
            .origin
        };
        assert_eq!(kept(-2000., 300.), point(px(-2000.), px(300.)));
        assert_eq!(kept(-2000., -300.), point(px(-2000.), px(25.)));
        assert_eq!(kept(-100., 1200.), point(px(-900.), px(840.)));
        assert_eq!(kept(-9000., 300.), point(px(-2560.), px(300.)));
    }

    #[test]
    fn a_settled_window_keeps_maximized_and_its_size_only_unmaximized() {
        assert_eq!(settled(true, true, false), Settled::Maximized);
        assert_eq!(settled(true, false, false), Settled::Bounds);
        assert_eq!(settled(true, true, true), Settled::Nothing);
        assert_eq!(settled(true, false, true), Settled::Nothing);
        assert_eq!(settled(false, true, false), Settled::Nothing);
        assert_eq!(settled(false, false, false), Settled::Nothing);
    }

    #[test]
    fn maximized_keeps_the_size_and_place_and_bounds_end_it() {
        let place = |x| {
            Some(Place {
                display: "d".into(),
                x,
                y: 40.,
            })
        };
        let mut settings = Settings {
            window_width: 1200.,
            window_height: 760.,
            window_place: place(100.),
            ..Settings::default()
        };
        let kept = |settings: &Settings| {
            (
                settings.window_maximized,
                settings.window_width,
                settings.window_height,
                settings.window_place.clone(),
            )
        };
        Kept::Maximized.apply(&mut settings);
        assert_eq!(kept(&settings), (true, 1200., 760., place(100.)));
        let bounds = |width, height, place| Kept::Bounds {
            width,
            height,
            place,
        };
        bounds(900., 600., place(300.)).apply(&mut settings);
        assert_eq!(kept(&settings), (false, 900., 600., place(300.)));
        Kept::Maximized.apply(&mut settings);
        bounds(800., 500., None).apply(&mut settings);
        assert_eq!(
            kept(&settings),
            (false, 800., 500., place(300.)),
            "a display with no uuid leaves the place"
        );
    }

    #[test]
    fn a_window_left_maximized_opens_maximized_over_its_kept_bounds() {
        let kept = area(100., 50., 1200., 760.);
        assert_eq!(opening(kept, true), WindowBounds::Maximized(kept));
        assert_eq!(opening(kept, false), WindowBounds::Windowed(kept));
    }
}
