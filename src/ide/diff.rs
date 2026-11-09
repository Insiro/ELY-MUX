//! openDiff's proposals waiting on the user, one shown at a time in their window, and the answers they give.

use std::rc::Rc;

use ely_gpui_component::{
    buttons::{Button, ButtonVariant},
    git::{DiffLayout, DiffViewer, Stretch},
    i18n::text,
    overlays::Dialog,
};
use gpui::{AnyElement, App, EntityId, IntoElement, ParentElement as _, WeakEntity};
use serde_json::{Value, json};

use super::{
    Ide,
    mcp::{Proposal, success},
    server::Peer,
};
use crate::workspace::Workspace;

/// A proposal and who waits on it.
pub struct Pending {
    pub serial: u64,
    pub peer: Peer,
    pub rpc: Value,
    pub path: String,
    pub contents: String,
    pub tab: String,
    pub stretches: Rc<Vec<Stretch>>,
    pub owner: WeakEntity<Workspace>,
}

/// The proposals in the order asked, and the layout the dialog shows.
pub struct Diffs {
    pub list: Vec<Pending>,
    next: u64,
    layout: DiffLayout,
}

impl Default for Diffs {
    fn default() -> Self {
        Self {
            list: Vec::new(),
            next: 0,
            layout: DiffLayout::Unified,
        }
    }
}

/// What a press, a close or a call made of a proposal.
pub fn answer(pending: &Pending, accepted: bool) -> Value {
    let result = match accepted {
        true => json!({"content": [
            {"type": "text", "text": "FILE_SAVED"},
            {"type": "text", "text": pending.contents},
        ]}),
        false => json!({"content": [
            {"type": "text", "text": "DIFF_REJECTED"},
            {"type": "text", "text": pending.tab},
        ]}),
    };
    success(pending.rpc.clone(), result)
}

impl Diffs {
    /// Queues `proposal` for `owner`; a proposal of the same peer and tab name is replaced, and returned.
    pub fn add(
        &mut self,
        peer: Peer,
        rpc: Value,
        proposal: Proposal,
        owner: WeakEntity<Workspace>,
    ) -> Vec<Pending> {
        let replaced = self.take(|kept| kept.peer.id == peer.id && kept.tab == proposal.tab);
        self.next += 1;
        self.list.push(Pending {
            serial: self.next,
            peer,
            rpc,
            path: proposal.path.to_string_lossy().into_owned(),
            contents: proposal.contents,
            tab: proposal.tab,
            stretches: Rc::new(proposal.stretches),
            owner,
        });
        replaced
    }

    /// Takes every proposal `which` picks.
    pub fn take(&mut self, which: impl Fn(&Pending) -> bool) -> Vec<Pending> {
        let (taken, kept) = std::mem::take(&mut self.list).into_iter().partition(which);
        self.list = kept;
        taken
    }
}

/// Sends each answer and redraws the windows that showed them.
pub fn settle(taken: Vec<Pending>, accepted: bool, cx: &mut App) {
    for pending in taken {
        let word = if accepted { "accepted" } else { "rejected" };
        log::info!("ide: the diff of {} is {word}", pending.path);
        if let Err(error) = pending.peer.send(&answer(&pending, accepted)) {
            log::warn!(
                "ide: client {} heard no answer to its diff: {error}",
                pending.peer.id
            );
        }
        if let Some(owner) = pending.owner.upgrade() {
            owner.update(cx, |_, cx| cx.notify());
        }
    }
}

/// Answers the proposal `serial`, while it waits.
fn resolve(serial: u64, accepted: bool, cx: &mut App) {
    if cx.try_global::<Ide>().is_none() {
        return;
    }
    let taken = (cx.global_mut::<Ide>().diffs).take(|pending| pending.serial == serial);
    settle(taken, accepted, cx);
}

/// The first proposal waiting in `owner`'s window, full screen.
pub fn dialog(owner: EntityId, cx: &App) -> Option<AnyElement> {
    let diffs = &cx.try_global::<Ide>()?.diffs;
    let pending = diffs
        .list
        .iter()
        .find(|pending| pending.owner.entity_id() == owner)?;
    let serial = pending.serial;
    let waiting = diffs
        .list
        .iter()
        .filter(|other| other.owner.entity_id() == owner)
        .count();
    let title = text(cx, "et.ide.diff_title", &[("path", &pending.path)]);
    let mut dialog = Dialog::new(("ide-diff", serial), title, move |_, cx| {
        resolve(serial, false, cx)
    })
    .fullscreen()
    .action({
        let words = text(cx, "et.ide.reject", &[]);
        move |close| {
            Button::new(("ide-diff-reject", serial), words)
                .variant(ButtonVariant::Secondary)
                .on_click(move |_, window, cx| close(window, cx))
        }
    })
    .action({
        let words = text(cx, "et.ide.accept", &[]);
        move |close| {
            Button::new(("ide-diff-accept", serial), words)
                .primary()
                .on_click(move |_, window, cx| {
                    resolve(serial, true, cx);
                    close(window, cx)
                })
        }
    });
    if waiting > 1 {
        let more = (waiting - 1).to_string();
        dialog = dialog.detail(text(cx, "et.ide.diff_more", &[("count", &more)]));
    }
    let viewer = DiffViewer::from_stretches(
        ("ide-diff-lines", serial),
        pending.path.clone(),
        pending.stretches.clone(),
    )
    .layout(diffs.layout)
    .on_layout(move |layout, _, cx| {
        if cx.try_global::<Ide>().is_some() {
            cx.global_mut::<Ide>().diffs.layout = layout;
            cx.refresh_windows();
        }
    });
    Some(dialog.child(viewer).into_any_element())
}
