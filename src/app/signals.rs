//! SIGTERM, SIGINT and SIGHUP quit through gpui, the tabs that ended just before kept, as a killed process tree's shells end first.

use std::{io::Read, os::unix::net::UnixStream};

use anyhow::Context as _;
use futures::{StreamExt, channel::mpsc::unbounded};
use gpui::App;
use signal_hook::low_level::pipe;

use crate::workspace::Workspace;

const SIGNALS: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];

/// Hears the signals that would kill the app through a self-pipe, and quits at the first; a second kills it.
pub fn listen(cx: &mut App) -> anyhow::Result<()> {
    let (sender, mut heard) = UnixStream::pair().context("app: the signal pipe did not open")?;
    for signal in SIGNALS {
        let end = sender
            .try_clone()
            .context("app: the signal pipe did not clone")?;
        pipe::register(signal, end).with_context(|| format!("app: signal {signal} not hooked"))?;
    }
    let (told, mut caught) = unbounded();
    std::thread::Builder::new()
        .name("signals".into())
        .spawn(move || {
            let mut byte = [0];
            if let Err(error) = heard.read_exact(&mut byte) {
                log::error!("app: the signal pipe failed: {error}");
                return;
            }
            for signal in SIGNALS {
                // SAFETY: setting a default disposition is always sound.
                unsafe { libc::signal(signal, libc::SIG_DFL) };
            }
            let _ = told.unbounded_send(());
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
