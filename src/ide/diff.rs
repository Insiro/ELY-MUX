//! openDiff's proposals, each a tab of its home until the user or Claude Code answers it.

use std::rc::Rc;

use ely_gpui_component::{
    buttons::{Button, ButtonVariant},
    git::{DiffLayout, DiffViewer, Stretch},
    i18n::text,
    menus::{Menu, MenuItem},
    primitives::IconName,
    theme::ControlSize,
};
use gpui::{
    App, Context, FocusHandle, Focusable, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, WeakEntity, Window, WindowHandle, div,
};
use serde_json::{Value, json};

use super::{
    Ide,
    mcp::{Proposal, success},
    server::Peer,
};
use crate::{projects::TabId, workspace::Workspace};

/// A proposal, who waits on it, and the tab that shows it.
pub struct Pending {
    pub serial: u64,
    pub peer: Peer,
    pub rpc: Value,
    pub path: String,
    pub contents: String,
    pub tab: String,
    pub window: Option<(WindowHandle<Workspace>, WeakEntity<Workspace>, TabId)>,
}

/// The proposals in the order asked.
#[derive(Default)]
pub struct Diffs {
    pub list: Vec<Pending>,
    next: u64,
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
    /// Queues `proposal`; one of the same peer and tab name is taken out and returned.
    pub fn add(&mut self, peer: Peer, rpc: Value, proposal: &Proposal) -> (u64, Vec<Pending>) {
        let replaced = self.take(|kept| kept.peer.id == peer.id && kept.tab == proposal.tab);
        self.next += 1;
        self.list.push(Pending {
            serial: self.next,
            peer,
            rpc,
            path: proposal.path.to_string_lossy().into_owned(),
            contents: proposal.contents.clone(),
            tab: proposal.tab.clone(),
            window: None,
        });
        (self.next, replaced)
    }

    /// Takes every proposal `which` picks.
    pub fn take(&mut self, which: impl Fn(&Pending) -> bool) -> Vec<Pending> {
        let (taken, kept) = std::mem::take(&mut self.list).into_iter().partition(which);
        self.list = kept;
        taken
    }
}

/// Sends each answer, queued for its client's writer.
pub fn tell(taken: &[Pending], accepted: bool) {
    for pending in taken {
        let word = if accepted { "accepted" } else { "rejected" };
        log::info!("ide: the diff of {} is {word}", pending.path);
        if let Err(error) = pending.peer.send(&answer(pending, accepted)) {
            log::warn!("ide: client {} heard no answer: {error}", pending.peer.id);
        }
    }
}

/// Answers each proposal and closes its tab, from outside its window.
pub fn settle(taken: Vec<Pending>, accepted: bool, cx: &mut App) {
    tell(&taken, accepted);
    for (window, _, id) in taken.into_iter().filter_map(|pending| pending.window) {
        let _ = window.update(cx, |workspace, window, cx| workspace.close(id, window, cx));
    }
}

fn take(serial: u64, cx: &mut App) -> Vec<Pending> {
    if cx.try_global::<Ide>().is_none() {
        return Vec::new();
    }
    (cx.global_mut::<Ide>().diffs).take(|pending| pending.serial == serial)
}

/// A diff tab closed: its proposal, while it waits, is rejected.
pub fn closed(serial: u64, cx: &mut App) {
    tell(&take(serial, cx), false);
}

/// The user's answer from the tab's buttons or menu, in the tab's own window.
pub fn decide(serial: u64, accepted: bool, window: &mut Window, cx: &mut App) {
    let taken = take(serial, cx);
    tell(&taken, accepted);
    for (_, owner, id) in taken.into_iter().filter_map(|pending| pending.window) {
        if let Some(owner) = owner.upgrade() {
            owner.update(cx, |workspace, cx| workspace.close(id, window, cx));
        }
    }
}

/// A proposal as a tab: Ely's diff, its layout, and the answers.
pub struct DiffTab {
    pub serial: u64,
    pub path: SharedString,
    stretches: Rc<Vec<Stretch>>,
    layout: DiffLayout,
    focus: FocusHandle,
    /// The tab shown before it, shown again once it closes.
    pub back: Option<TabId>,
    /// The start screen stood before it, `back` the tab shown before that.
    pub from_start: bool,
    /// The user opened it; till then its strip mark asks for attention.
    pub seen: bool,
}

impl DiffTab {
    pub fn new(serial: u64, proposal: Proposal, cx: &mut App) -> Self {
        Self {
            serial,
            path: proposal.path.to_string_lossy().into_owned().into(),
            stretches: Rc::new(proposal.stretches),
            layout: DiffLayout::Unified,
            focus: cx.focus_handle(),
            back: None,
            from_start: false,
            seen: false,
        }
    }

    /// The strip's title: the file's name.
    pub fn title(&self, cx: &App) -> String {
        let name = std::path::Path::new(self.path.as_ref())
            .file_name()
            .map_or_else(
                || self.path.to_string(),
                |name| name.to_string_lossy().into(),
            );
        text(cx, "et.ide.diff_tab", &[("name", &name)]).into()
    }
}

impl Focusable for DiffTab {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The tab's ⋯ menu: accept or reject.
pub fn menu(serial: u64, cx: &App) -> Menu {
    Menu::new()
        .item(
            MenuItem::new(text(cx, "et.ide.accept", &[]))
                .icon(IconName::Check)
                .on_click(move |window, cx| decide(serial, true, window, cx)),
        )
        .item(
            MenuItem::new(text(cx, "et.ide.reject", &[]))
                .icon(IconName::X)
                .on_click(move |window, cx| decide(serial, false, window, cx)),
        )
}

impl Render for DiffTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let serial = self.serial;
        let title = text(cx, "et.ide.diff_title", &[("path", &self.path)]);
        let button = |id: &'static str, words: &str, accepted: bool| {
            Button::new((id, serial), text(cx, words, &[]))
                .size(ControlSize::Sm)
                .on_click(move |_, window, cx| decide(serial, accepted, window, cx))
        };
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .child(div().flex_1().min_w_0().truncate().child(title))
            .child(
                button("ide-diff-reject", "et.ide.reject", false).variant(ButtonVariant::Secondary),
            )
            .child(button("ide-diff-accept", "et.ide.accept", true).primary());
        let pick = cx.entity();
        let viewer = DiffViewer::from_stretches(
            ("ide-diff-lines", serial),
            self.path.clone(),
            self.stretches.clone(),
        )
        .layout(self.layout)
        .on_layout(move |layout, _, cx| {
            pick.update(cx, |tab, cx| {
                tab.layout = layout;
                cx.notify();
            })
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .child(header)
            .child(div().flex_1().min_h_0().child(viewer))
    }
}
