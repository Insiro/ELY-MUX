use std::{borrow::Cow, cell::RefCell, path::Path, rc::Rc, sync::Arc, time::Duration};

use anyhow::Context as _;
use ely_gpui_component::theme::ActiveTheme;
use gpui::{
    App, AppContext, Bounds, Context, DisplayId, ImageAssetLoader, Pixels, Resource, Size, Task,
    TitlebarOptions, Window, WindowBounds, WindowDecorations, WindowHandle, WindowOptions, point,
    px, size,
};

#[cfg(target_os = "macos")]
use crate::term::mac;
use crate::{
    blur, i18n, menus,
    settings::{self, Place, SettingsStore},
    term::{ICONS, MONO, input, shell::ShellIntegration},
    themes, updates,
    workspace::{self, Boot, Workspace},
};

pub mod args;
mod bounds;
mod refused;
#[cfg(unix)]
mod signals;

use bounds::{keep_bounds, opening, opening_bounds};
pub use refused::refused;

/// How long the window's size holds before it is kept, so a drag saves once.
const SETTLE: Duration = Duration::from_millis(500);

pub use crate::identity::APP_ID;

/// Fonts, settings, language and scripts, checked before any window.
pub fn start(cx: &mut App) -> anyhow::Result<()> {
    let variant = crate::identity::init()?;
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-Italic.ttf")),
            Cow::Borrowed(include_bytes!(
                "../assets/fonts/JetBrainsMono-BoldItalic.ttf"
            )),
            Cow::Borrowed(include_bytes!(
                "../assets/fonts/JetBrainsMonoNerdFontMono-Regular.ttf"
            )),
        ])
        .context("app: the bundled fonts failed to register")?;
    let names = cx.text_system().all_font_names();
    for family in [MONO, ICONS] {
        anyhow::ensure!(
            names.iter().any(|name| name == family),
            "app: {family} is not among the registered fonts"
        );
    }
    log::info!(
        "app: runs as {variant:?}, its settings in {}",
        crate::identity::config_dir()?.display()
    );
    crate::identity::former::run()?;
    crate::identity::migrate::run();
    crate::identity::dev::run(variant)?;
    SettingsStore::init(cx)?;
    i18n::init(cx);
    crate::interface::init(cx);
    updates::start(cx);
    crate::usage::init(cx)?;
    ShellIntegration::init(cx)?;
    crate::agents::Hooks::init(cx)?;
    crate::ide::init(cx);
    crate::ext::init(cx);
    input::bind_keys(cx);
    workspace::bind_keys(cx);
    crate::docs::edit::bind_keys(cx);
    settings::window::bind_keys(cx);
    menus::init(cx);
    #[cfg(unix)]
    signals::listen(cx)?;
    cx.set_app_identity(APP_ID, crate::identity::NAME);
    // A press on a notification goes to the window whose session posted it, or to a newer release's page.
    cx.on_system_notification_response(|response, cx| {
        let tag = response.tag;
        if updates::pressed(&tag, cx) {
            return;
        }
        let pressed = cx
            .windows()
            .into_iter()
            .filter_map(|window| window.downcast::<Workspace>())
            .any(|workspace| {
                workspace
                    .update(cx, |this, window, cx| this.pressed(&tag, window, cx))
                    .unwrap_or(false)
            });
        if !pressed {
            log::info!("app: notification {tag} pressed, but no session holds it");
        }
    });
    // Settings alone hold no terminal, so they go with the last one.
    cx.on_window_closed(|cx, _| {
        let windows = cx.windows();
        if !windows
            .iter()
            .any(|window| window.downcast::<Workspace>().is_some())
        {
            log::info!("app: no terminal window left; quitting");
            cx.quit();
        }
    })
    .detach();
    #[cfg(target_os = "macos")]
    {
        mac::repeat_held_keys();
        mac::deliver_command_key_ups()?;
    }
    #[cfg(target_os = "linux")]
    themes::omarchy::start(cx)?;
    themes::apply(cx);
    let chosen = |settings: &settings::Settings| {
        let theme = (settings.theme.clone(), settings.dark_theme.clone());
        (
            theme,
            settings.custom_themes.clone(),
            settings.background_opacity,
            !settings.background_image.is_empty(),
        )
    };
    let mut image = SettingsStore::get(cx).background_image.clone();
    cx.observe_global::<SettingsStore>(move |cx| {
        let now = SettingsStore::get(cx).background_image.clone();
        // A picture named anew reads its file, not gpui's cache.
        if now != image && !now.is_empty() {
            let path: Arc<Path> = Path::new(&now).into();
            cx.remove_asset::<ImageAssetLoader>(&Resource::Path(path));
            log::info!("app: the background image reads {now} afresh");
        }
        image = now;
    })
    .detach();
    let mut worn = chosen(SettingsStore::get(cx));
    cx.observe_global::<SettingsStore>(move |cx| {
        let now = chosen(SettingsStore::get(cx));
        if now != worn {
            worn = now;
            themes::apply(cx);
        }
    })
    .detach();
    Ok(())
}

/// Opens the main window with what `boot` restores, done once the task is.
pub fn open(
    boot: Boot,
    cx: &mut App,
) -> anyhow::Result<Task<anyhow::Result<WindowHandle<Workspace>>>> {
    let (bounds, display_id) = opening_bounds(cx);
    let maximized = SettingsStore::get(cx).window_maximized;
    if maximized {
        log::info!("app: the window was left maximized; it opens so, {bounds:?} restoring it");
    }
    let background = blur::appearance(SettingsStore::get(cx));
    let least = px(*settings::WINDOW.start());
    let options = WindowOptions {
        window_bounds: Some(opening(bounds, maximized)),
        display_id,
        // No smaller than the settings keep.
        window_min_size: Some(size(least, least)),
        titlebar: Some(TitlebarOptions {
            title: Some(crate::identity::name().into()),
            appears_transparent: true,
            traffic_light_position: Some(cx.theme().traffic_light_origin()),
        }),
        // Ely's columns draw the controls; only Linux reads this, and must not draw its own.
        window_decorations: Some(WindowDecorations::Client),
        window_background: background,
        ..Default::default()
    };
    let folder = dirs::home_dir().context("app: the platform names no home folder")?;
    // Windows' wheel settings, read where gpui reads its own.
    #[cfg(windows)]
    crate::term::keep_wheel()?;
    let opening = cx.open_window(options, |window, cx| {
        window.set_app_id(APP_ID);
        window
            .observe_window_appearance(|_, cx| themes::apply(cx))
            .detach();
        cx.new(|cx| {
            keep_bounds(window, cx);
            Workspace::new(folder, window, cx)
        })
    });
    Ok(cx.spawn(async move |cx| {
        let window = opening
            .await
            .context("app: the main window does not open")?;
        cx.update(|cx| {
            window.update(cx, |workspace, window, cx| {
                workspace.restore(boot, window, cx)
            })??;
            crate::pet::follow(window, cx);
            log::info!(
                "app: main window open at {:?}, blur: {background:?} on {}",
                bounds,
                std::env::consts::OS
            );
            Ok(window)
        })
    }))
}
