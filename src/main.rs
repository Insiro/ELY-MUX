// A release build on Windows opens no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use ely_gpui_component::Assets;
use elyterminal::{app, workspace::Boot};
use gpui::{App, Task};

/// A Linux app with no display server fails at start instead of running headless.
#[cfg(target_os = "linux")]
fn application() -> gpui::Application {
    gpui_platform::linux(gpui::WindowingModes::WAYLAND | gpui::WindowingModes::X11)
}

#[cfg(not(target_os = "linux"))]
fn application() -> gpui::Application {
    gpui_platform::application()
}

/// Starts the app, done once the task its main window opens in is.
fn run(cx: &mut App) -> anyhow::Result<Task<anyhow::Result<()>>> {
    let named = app::args::folder(std::env::args_os().skip(1))?;
    app::start(cx)?;
    let boot = Boot::load(named)?;
    let opening = app::open(boot, cx)?;
    Ok(cx.spawn(async move |cx| {
        opening.await?;
        cx.update(|cx| cx.activate(true));
        Ok(())
    }))
}

/// Shows why the start failed; a dialog that does not open ends the app.
fn refuse(error: anyhow::Error, cx: &mut App) {
    let shown = app::refused(&error, cx);
    cx.spawn(async move |_| {
        if let Err(shown) = shown.await {
            log::error!("app: the refusal shows no dialog: {shown:#}");
            std::process::exit(1);
        }
    })
    .detach();
}

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if elyterminal::agents::hook::run(&args) {
        std::process::exit(0);
    }
    if let Some(code) = elyterminal::notes::cli::run(&args) {
        std::process::exit(code);
    }
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("elyterminal=info,ely_gpui_component=info"),
    )
    .init();
    #[cfg(unix)]
    elyterminal::fds::raise();
    if let Err(error) = elyterminal::identity::init() {
        log::error!("{error:#}");
        std::process::exit(1);
    }
    // SAFETY: no other thread runs yet; tabs, ConPTY's inherited block among them, never see the variable.
    unsafe { std::env::remove_var(elyterminal::identity::OVERRIDE) };
    application().with_assets(Assets).run(|cx: &mut App| {
        ely_gpui_component::init(cx).expect("Ely failed to start");
        let started = match run(cx) {
            Ok(started) => started,
            Err(error) => return refuse(error, cx),
        };
        cx.spawn(async move |cx| {
            if let Err(error) = started.await {
                cx.update(|cx| refuse(error, cx));
            }
        })
        .detach();
    });
}
