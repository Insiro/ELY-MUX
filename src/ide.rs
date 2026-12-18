//! ELY Mux as an IDE for Claude Code: a WebSocket MCP server, its lock file, and tools that open documents and diffs.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Context as _;
use futures::{StreamExt as _, channel::mpsc};
use gpui::{App, BorrowAppContext as _, Global, Task, WindowHandle};

use crate::{projects::Home, settings::SettingsStore, term::Launch, workspace::Workspace};

mod act;
pub mod diff;
pub mod lock;
pub mod mcp;
pub mod server;
#[cfg(test)]
mod tests;
pub mod tools;
pub mod ws;

/// The variables a tab's shell hands Claude Code, so it connects on its own.
pub const PORT: &str = "CLAUDE_CODE_SSE_PORT";
pub const ENABLE: &str = "ENABLE_IDE_INTEGRATION";
/// How often the windows' folders are read again for the lock.
const TICK: Duration = Duration::from_secs(2);

/// A running server, its lock and the folders the lock names.
pub struct Opened {
    pub server: server::Server,
    pub keeper: Arc<lock::Keeper>,
    pub folders: Arc<Mutex<Vec<String>>>,
}

impl Opened {
    pub fn port(&self) -> u16 {
        self.server.port
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        match self.keeper.remove() {
            Ok(()) => log::info!("ide: removed {}", self.keeper.path().display()),
            Err(error) => log::error!("{error:#}"),
        }
    }
}

/// Sweeps the locks a crashed run left in `claude`, then starts a server whose lock names `folders`.
pub fn open(
    claude: &Path,
    folders: Vec<String>,
    heard: mpsc::UnboundedSender<server::Heard>,
    limits: server::Limits,
) -> anyhow::Result<Opened> {
    // This process's own locks belong to a server that runs, or ran a moment ago.
    let alive = |pid| pid == std::process::id() || lock::alive(pid);
    for stale in lock::sweep(
        claude,
        &[crate::identity::NAME, crate::identity::DEV],
        alive,
    ) {
        log::info!("ide: removed a stale lock, {}", stale.display());
    }
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).context("ide: the system gave no random bytes")?;
    let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let shared = Arc::new(Mutex::new(folders.clone()));
    let server = server::start(token.clone(), shared.clone(), heard, limits)?;
    let keeper = Arc::new(lock::Keeper::new(claude.to_path_buf(), server.port, token));
    let opened = Opened {
        server,
        keeper,
        folders: shared,
    };
    opened.keeper.keep(&folders, true)?;
    log::info!("ide: wrote {}", opened.keeper.path().display());
    Ok(opened)
}

/// The server while the setting asks for it, and the diffs waiting.
#[derive(Default)]
pub struct Ide {
    /// Counts starts and stops, so a start that lands late is dropped.
    turn: u64,
    running: Option<(Opened, Task<()>, Task<()>)>,
    pub diffs: diff::Diffs,
}

impl Global for Ide {}

/// Follows the `ide_server` setting, and stops at quit.
pub fn init(cx: &mut App) {
    cx.set_global(Ide::default());
    let mut on = SettingsStore::get(cx).ide_server;
    if on {
        start(cx);
    }
    cx.observe_global::<SettingsStore>(move |cx| {
        let now = SettingsStore::get(cx).ide_server;
        if now != on {
            on = now;
            if on { start(cx) } else { stop(false, cx) }
        }
    })
    .detach();
    cx.on_app_quit(|cx| {
        stop(true, cx);
        async {}
    })
    .detach();
}

/// The port while the server listens.
pub fn port(cx: &App) -> Option<u16> {
    let ide = cx.try_global::<Ide>()?;
    ide.running.as_ref().map(|(opened, ..)| opened.port())
}

/// Hands `launch`'s shell the port while the server runs.
pub fn env(launch: &mut Launch, cx: &App) {
    let Some(port) = port(cx) else {
        return;
    };
    launch.env.push((PORT.into(), port.to_string()));
    launch.env.push((ENABLE.into(), "true".into()));
}

fn start(cx: &mut App) {
    let turn = cx.update_global::<Ide, _>(|ide, _| {
        ide.turn += 1;
        ide.turn
    });
    let folders = gather(cx);
    let (sender, mut heard) = mpsc::unbounded();
    let opening = cx.background_executor().spawn(async move {
        let claude = crate::agents::install::claude_home()
            .context("ide: no Claude config folder is known")?;
        open(&claude, folders, sender, server::Limits::default())
    });
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| {
            let opened = match opened {
                Ok(opened) => opened,
                Err(error) => return log::error!("ide: the server did not start: {error:#}"),
            };
            if cx.global::<Ide>().turn != turn {
                return log::info!("ide: a start landed after a stop; it goes");
            }
            let listen = cx.spawn(async move |cx| {
                while let Some(heard) = heard.next().await {
                    cx.update(|cx| act::act(heard, cx));
                }
            });
            let tick = cx.spawn(async move |cx| {
                loop {
                    cx.background_executor().timer(TICK).await;
                    cx.update(refresh);
                }
            });
            cx.update_global::<Ide, _>(|ide, _| ide.running = Some((opened, listen, tick)));
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Stops the server; off the main thread unless the app quits, when the lock must go before it ends.
fn stop(quit: bool, cx: &mut App) {
    if cx.try_global::<Ide>().is_none() {
        return;
    }
    let (running, waiting) = cx.update_global::<Ide, _>(|ide, _| {
        ide.turn += 1;
        (ide.running.take(), ide.diffs.take(|_| true))
    });
    diff::settle(waiting, false, cx);
    if let Some((opened, _, _)) = running.filter(|_| !quit) {
        cx.background_executor()
            .spawn(async move { drop(opened) })
            .detach();
    }
    cx.refresh_windows();
}

/// The windows' folders, front first, each once.
fn gather(cx: &App) -> Vec<String> {
    let mut folders: Vec<String> = Vec::new();
    for (_, homes) in workspaces(cx) {
        for (folder, _) in homes {
            match folder.to_str() {
                Some(text) if !folders.iter().any(|kept| kept == text) => folders.push(text.into()),
                Some(_) => {}
                None => log::debug!(
                    "ide: {} is not UTF-8; the lock leaves it out",
                    folder.display()
                ),
            }
        }
    }
    folders
}

/// Writes the lock off the main thread when the folders changed or it went, and rejects diffs whose window closed.
fn refresh(cx: &mut App) {
    let folders = gather(cx);
    let gone = cx.update_global::<Ide, _>(|ide, _| {
        let open = |pending: &diff::Pending| {
            (pending.window.as_ref()).is_some_and(|(_, owner, _)| owner.upgrade().is_some())
        };
        ide.diffs.take(|pending| !open(pending))
    });
    diff::tell(&gone, false);
    let Some((opened, ..)) = cx.global::<Ide>().running.as_ref() else {
        return;
    };
    *opened.folders.lock().unwrap_or_else(|p| p.into_inner()) = folders.clone();
    let keeper = opened.keeper.clone();
    cx.background_executor()
        .spawn(async move {
            match keeper.keep(&folders, false) {
                Ok(true) => log::info!("ide: the lock names {} folders", folders.len()),
                Ok(false) => {}
                Err(error) => log::error!("{error:#}"),
            }
        })
        .detach();
}

/// A workspace window and its homes' folders.
type Held = (WindowHandle<Workspace>, Vec<(PathBuf, Home)>);

/// Each restored workspace window, front first, with its homes' folders.
fn workspaces(cx: &App) -> Vec<Held> {
    let order = cx.window_stack().unwrap_or_else(|| cx.windows());
    order
        .into_iter()
        .filter_map(|window| window.downcast::<Workspace>())
        .filter_map(|handle| {
            // A window still opening has no projects of its own yet.
            let workspace = handle
                .read(cx)
                .ok()
                .filter(|workspace| workspace.restored())?;
            let homes = workspace.ide_homes();
            Some((handle, homes))
        })
        .collect()
}

/// Of `held`, the window and home whose folder holds `path` deepest.
pub fn deepest<W: Clone>(held: &[(W, Vec<(PathBuf, Home)>)], path: &Path) -> Option<(W, Home)> {
    held.iter()
        .flat_map(|(window, homes)| {
            homes
                .iter()
                .map(move |(folder, home)| (window, folder, home))
        })
        .filter(|(_, folder, _)| path.starts_with(folder))
        .max_by_key(|(_, folder, _)| folder.components().count())
        .map(|(window, _, home)| (window.clone(), home.clone()))
}

/// The window `path` belongs in and its home, else the front window as it stands.
fn place(path: &Path, cx: &App) -> Option<(WindowHandle<Workspace>, Option<Home>)> {
    let held = workspaces(cx);
    if let Some((window, home)) = deepest(&held, path) {
        return Some((window, Some(home)));
    }
    held.into_iter().next().map(|(window, _)| (window, None))
}
