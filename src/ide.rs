//! ELY Mux as an IDE for Claude Code: a WebSocket MCP server, its lock file, and tools that open documents and diffs.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Context as _;
use futures::{StreamExt as _, channel::mpsc};
use gpui::{App, BorrowAppContext as _, Global, Task, WindowHandle};
use serde_json::{Value, json};

use crate::{projects::Home, settings::SettingsStore, term::Launch, workspace::Workspace};

pub mod diff;
pub mod lock;
pub mod mcp;
pub mod server;
#[cfg(test)]
mod tests;
pub mod tools;

/// The variables a tab's shell hands Claude Code, so it connects on its own.
pub const PORT: &str = "CLAUDE_CODE_SSE_PORT";
pub const ENABLE: &str = "ENABLE_IDE_INTEGRATION";
/// How often the windows' folders are read again for the lock.
const TICK: Duration = Duration::from_secs(2);

/// A running server, its lock and the folders the lock names.
pub struct Opened {
    pub server: server::Server,
    pub lock: PathBuf,
    token: String,
    claude: PathBuf,
    pub folders: Arc<Mutex<Vec<String>>>,
}

impl Opened {
    pub fn port(&self) -> u16 {
        self.server.port
    }

    /// Writes the lock naming `folders`.
    pub fn write(&self, folders: &[String]) -> anyhow::Result<()> {
        let lock = lock::Lock {
            pid: std::process::id(),
            workspace_folders: folders,
            ide_name: crate::identity::NAME,
            transport: "ws",
            auth_token: &self.token,
        };
        lock::write(&self.claude, self.port(), &lock)?;
        Ok(())
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        match lock::remove(&self.lock) {
            Ok(()) => log::info!("ide: removed {}", self.lock.display()),
            Err(error) => log::error!("{error:#}"),
        }
    }
}

/// Sweeps the locks a crashed run left in `claude`, then starts a server whose lock names `folders`.
pub fn open(
    claude: &Path,
    folders: Vec<String>,
    heard: mpsc::UnboundedSender<server::Heard>,
) -> anyhow::Result<Opened> {
    // A lock of this process now is a leftover too.
    let alive = |pid| pid != std::process::id() && lock::alive(pid);
    for stale in lock::sweep(claude, crate::identity::NAME, alive) {
        log::info!("ide: removed a stale lock, {}", stale.display());
    }
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).context("ide: the system gave no random bytes")?;
    let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let shared = Arc::new(Mutex::new(folders.clone()));
    let server = server::start(token.clone(), shared.clone(), heard)?;
    let opened = Opened {
        lock: lock::path(claude, server.port),
        server,
        token,
        claude: claude.to_path_buf(),
        folders: shared,
    };
    opened.write(&folders)?;
    log::info!("ide: wrote {}", opened.lock.display());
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
            if on { start(cx) } else { stop(cx) }
        }
    })
    .detach();
    cx.on_app_quit(|cx| {
        stop(cx);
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
    let Some((opened, ..)) = cx.try_global::<Ide>().and_then(|ide| ide.running.as_ref()) else {
        return;
    };
    launch.env.push((PORT.into(), opened.port().to_string()));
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
        open(&claude, folders, sender)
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
                    cx.update(|cx| act(heard, cx));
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

fn stop(cx: &mut App) {
    if cx.try_global::<Ide>().is_none() {
        return;
    }
    let (running, waiting) = cx.update_global::<Ide, _>(|ide, _| {
        ide.turn += 1;
        (ide.running.take(), ide.diffs.take(|_| true))
    });
    diff::settle(waiting, false, cx);
    drop(running);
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

/// Writes the lock again when the folders changed, and rejects diffs whose window closed.
fn refresh(cx: &mut App) {
    let folders = gather(cx);
    let gone = cx.update_global::<Ide, _>(|ide, _| {
        ide.diffs.take(|pending| pending.owner.upgrade().is_none())
    });
    diff::settle(gone, false, cx);
    let Some((opened, ..)) = cx.global::<Ide>().running.as_ref() else {
        return;
    };
    let mut shared = opened.folders.lock().unwrap_or_else(|p| p.into_inner());
    if *shared == folders {
        return;
    }
    *shared = folders.clone();
    drop(shared);
    log::info!("ide: the lock names {} folders now", folders.len());
    if let Err(error) = opened.write(&folders) {
        log::error!("{error:#}");
    }
}

/// A workspace window and its homes' folders.
type Held = (WindowHandle<Workspace>, Vec<(PathBuf, Home)>);

/// Each workspace window, front first, with its homes' folders.
fn workspaces(cx: &App) -> Vec<Held> {
    let order = cx.window_stack().unwrap_or_else(|| cx.windows());
    order
        .into_iter()
        .filter_map(|window| window.downcast::<Workspace>())
        .filter_map(|handle| {
            let homes = handle.read(cx).ok()?.ide_homes();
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

fn reply(peer: &server::Peer, message: Value) {
    if let Err(error) = peer.send(&message) {
        log::warn!("ide: client {} heard no answer: {error}", peer.id);
    }
}

/// The main thread's part of a call, or a client gone.
fn act(heard: server::Heard, cx: &mut App) {
    let (peer, rpc, work) = match heard {
        server::Heard::Call(peer, rpc, work) => (peer, rpc, work),
        server::Heard::Gone(id) => {
            let left = cx
                .update_global::<Ide, _>(|ide, _| ide.diffs.take(|pending| pending.peer.id == id));
            for pending in &left {
                log::info!("ide: the diff of {} goes with its client", pending.path);
            }
            return diff::settle(left, false, cx);
        }
    };
    let none = || mcp::failure(rpc.clone(), mcp::FAILED, "No ELY Mux window is open");
    match work {
        mcp::Work::OpenFile { path, front, lines } => {
            let Some((window, home)) = place(&path, cx) else {
                return reply(&peer, none());
            };
            let opened = window.update(cx, |workspace, window, cx| {
                workspace.open_for_ide(home, path.clone(), window, cx);
                if front {
                    window.activate_window();
                }
            });
            let shown = path.display().to_string();
            reply(
                &peer,
                match (opened, front) {
                    (Err(_), _) => none(),
                    (Ok(()), true) => mcp::success(rpc, mcp::text(format!("Opened file: {shown}"))),
                    (Ok(()), false) => {
                        let language = path
                            .extension()
                            .map_or("plaintext".into(), |e| e.to_string_lossy().into_owned());
                        let answer = json!({"success": true, "filePath": shown, "languageId": language, "lineCount": lines});
                        mcp::success(rpc, mcp::text(answer.to_string()))
                    }
                },
            );
        }
        mcp::Work::OpenDiff(proposal) => {
            let Some((window, _)) = place(&proposal.path, cx) else {
                return reply(&peer, none());
            };
            let Ok(owner) = window.update(cx, |_, window, cx| {
                window.activate_window();
                cx.notify();
                cx.entity().downgrade()
            }) else {
                return reply(&peer, none());
            };
            log::info!(
                "ide: client {} proposes a diff of {}",
                peer.id,
                proposal.path.display()
            );
            let replaced =
                cx.update_global::<Ide, _>(|ide, _| ide.diffs.add(peer, rpc, proposal, owner));
            diff::settle(replaced, false, cx);
        }
        mcp::Work::CloseTab(tab) => {
            let closed = cx.update_global::<Ide, _>(|ide, _| {
                ide.diffs
                    .take(|pending| pending.peer.id == peer.id && pending.tab == tab)
            });
            diff::settle(closed, false, cx);
            reply(&peer, mcp::success(rpc, mcp::text("TAB_CLOSED")));
        }
        mcp::Work::CloseAllDiffs => {
            let closed = cx.update_global::<Ide, _>(|ide, _| {
                ide.diffs.take(|pending| pending.peer.id == peer.id)
            });
            let count = closed.len();
            diff::settle(closed, false, cx);
            reply(
                &peer,
                mcp::success(rpc, mcp::text(format!("CLOSED_{count}_DIFF_TABS"))),
            );
        }
        mcp::Work::OpenEditors => {
            let mut tabs = Vec::new();
            for (handle, _) in workspaces(cx) {
                let Ok(workspace) = handle.read(cx) else {
                    continue;
                };
                for (path, active) in workspace.doc_paths(cx) {
                    let label = path
                        .file_name()
                        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
                    let language = path
                        .extension()
                        .map_or("plaintext".into(), |e| e.to_string_lossy().into_owned());
                    tabs.push(json!({
                        "uri": tools::uri(&path),
                        "isActive": active,
                        "label": label,
                        "languageId": language,
                        "isDirty": false,
                    }));
                }
            }
            reply(
                &peer,
                mcp::success(rpc, mcp::text(json!({"tabs": tabs}).to_string())),
            );
        }
    }
}
