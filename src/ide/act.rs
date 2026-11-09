//! The main thread's part of a call: documents and diffs opened as tabs, tabs closed, tabs listed.

use gpui::{App, AppContext as _, BorrowAppContext as _};
use serde_json::{Value, json};

use super::{Ide, diff, mcp, place, server, tools, workspaces};

fn reply(peer: &server::Peer, message: Value) {
    if let Err(error) = peer.send(&message) {
        log::warn!("ide: client {} heard no answer: {error}", peer.id);
    }
}

/// A call, or a client gone.
pub(super) fn act(heard: server::Heard, cx: &mut App) {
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
                workspace.open_for_ide(home, path.clone(), window, cx)
            });
            let shown = path.display().to_string();
            let answer = match (opened, front) {
                (Err(_), _) => none(),
                (Ok(()), true) => mcp::success(rpc, mcp::text(format!("Opened file: {shown}"))),
                (Ok(()), false) => {
                    let language = tools::language(&path);
                    let answer = json!({"success": true, "filePath": shown, "languageId": language, "lineCount": lines});
                    mcp::success(rpc, mcp::text(answer.to_string()))
                }
            };
            reply(&peer, answer);
        }
        mcp::Work::OpenDiff(proposal) => {
            let Some((window, home)) = place(&proposal.path, cx) else {
                return reply(&peer, none());
            };
            log::info!(
                "ide: client {} proposes a diff of {}",
                peer.id,
                proposal.path.display()
            );
            let (serial, replaced) =
                cx.update_global::<Ide, _>(|ide, _| ide.diffs.add(peer, rpc, &proposal));
            diff::settle(replaced, false, cx);
            let opened = window.update(cx, |workspace, window, cx| {
                let view = cx.new(|cx| diff::DiffTab::new(serial, proposal, cx));
                let id = workspace.open_ide_diff(home, view, window, cx);
                (cx.entity().downgrade(), id)
            });
            let taken = cx.update_global::<Ide, _>(|ide, _| match opened {
                Ok((owner, id)) => {
                    let found = ide.diffs.list.iter_mut().find(|p| p.serial == serial);
                    if let Some(pending) = found {
                        pending.window = Some((window, owner, id));
                    }
                    Vec::new()
                }
                Err(_) => ide.diffs.take(|pending| pending.serial == serial),
            });
            diff::tell(&taken, false);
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
                    let label = (path.file_name())
                        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
                    tabs.push(json!({
                        "uri": tools::uri(&path),
                        "isActive": active,
                        "label": label,
                        "languageId": tools::language(&path),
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
