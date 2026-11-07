//! SIGTERM, SIGINT and SIGHUP quit through gpui, the tabs that ended just before kept, as a killed process tree's shells end first.

use std::{
    io::Read,
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::Context as _;
use futures::{StreamExt, channel::mpsc::unbounded};
use gpui::App;
use signal_hook::{
    flag,
    low_level::{pipe, unregister},
};

use crate::workspace::Workspace;

const SIGNALS: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];

/// Hears the signals that would kill the app through a self-pipe, and quits at the first; a second kills it.
pub fn listen(cx: &mut App) -> anyhow::Result<()> {
    let (sender, mut heard) = UnixStream::pair().context("app: the signal pipe did not open")?;
    // Once armed, a signal does what it would without the app's hook.
    let armed = Arc::new(AtomicBool::new(false));
    let mut hooks = Vec::new();
    for signal in SIGNALS {
        let end = sender
            .try_clone()
            .context("app: the signal pipe did not clone")?;
        let hooked = || format!("app: signal {signal} not hooked");
        flag::register_conditional_default(signal, armed.clone()).with_context(hooked)?;
        hooks.push(pipe::register(signal, end).with_context(hooked)?);
    }
    let (told, mut caught) = unbounded();
    std::thread::Builder::new()
        .name("signals".into())
        .spawn(move || {
            let mut byte = [0];
            let read = heard.read_exact(&mut byte);
            armed.store(true, Ordering::SeqCst);
            for hook in hooks {
                unregister(hook);
            }
            match read {
                Ok(()) => {
                    let _ = told.unbounded_send(());
                }
                Err(error) => {
                    log::error!("app: the signal pipe failed, signals kill again: {error}")
                }
            }
        })
        .context("app: the signal thread did not start")?;
    cx.spawn(async move |cx| {
        if caught.next().await.is_none() {
            return;
        }
        log::info!("app: SIGTERM, SIGINT or SIGHUP caught; the workspace saves and the app quits");
        cx.update(|cx| {
            for window in cx.windows() {
                if let Some(workspace) = window.downcast::<Workspace>() {
                    let _ = workspace.update(cx, |this, _, _| this.recall());
                }
            }
            cx.quit();
        });
    })
    .detach();
    log::info!("app: SIGTERM, SIGINT and SIGHUP quit cleanly");
    Ok(())
}
