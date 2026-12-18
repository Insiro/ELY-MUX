//! The settings window opened, or the open one brought forward, and what waits for it.

use ely_gpui_component::{i18n::text, theme::ActiveTheme};
use gpui::{
    App, AppContext, Bounds, Global, TitlebarOptions, WindowBounds, WindowDecorations,
    WindowHandle, WindowOptions, px, size,
};

use super::SettingsWindow;
use crate::app::APP_ID;

/// What runs on the settings window once it is open.
type Then = Box<dyn FnOnce(WindowHandle<SettingsWindow>, &mut App)>;

/// A settings window asked of gpui and not yet open, which gpui does not list, with what waits for it.
#[derive(Default)]
struct Opening(Option<Vec<Then>>);

impl Global for Opening {}

/// Opens the settings window, or brings the open one forward, then runs `then` on it.
pub(super) fn open_window(
    cx: &mut App,
    then: impl FnOnce(WindowHandle<SettingsWindow>, &mut App) + 'static,
) {
    let open = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<SettingsWindow>());
    if let Some(window) = open {
        log::info!("settings: the window comes forward");
        let forward = window.update(cx, |_, window, _| window.activate_window());
        if let Err(error) = forward {
            log::error!("settings: the window did not come forward: {error:#}");
        }
        return then(window, cx);
    }
    if let Some(waiting) = cx.default_global::<Opening>().0.as_mut() {
        waiting.push(Box::new(then));
        return log::info!("settings: the window is already opening");
    }
    let bounds = Bounds::centered(None, size(px(900.0), px(640.0)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(text(cx, "et.settings.title", &[])),
            appears_transparent: true,
            traffic_light_position: Some(cx.theme().traffic_light_origin()),
        }),
        // Ely's column draws the controls; only Linux reads this.
        window_decorations: Some(WindowDecorations::Client),
        ..Default::default()
    };
    cx.set_global(Opening(Some(vec![Box::new(then)])));
    let opening = cx.open_window(options, |window, cx| {
        window.set_app_id(APP_ID);
        cx.new(|cx| SettingsWindow::new(window, cx))
    });
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| {
            let waiting = cx.global_mut::<Opening>().0.take().unwrap_or_default();
            match opened {
                Ok(window) => {
                    log::info!("settings: the window opens");
                    for then in waiting {
                        then(window, cx);
                    }
                }
                Err(error) => log::error!("settings: the window did not open: {error:#}"),
            }
        })
    })
    .detach();
}
