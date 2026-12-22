//! The tabs each home holds, and which one each home shows.

use gpui::{Context, EntityId, Focusable, Window};

use super::{Asking, Workspace, showing::Closed, sleep::Nap};
use crate::{
    projects::{Home, TabId},
    sessions::Session,
};

/// A tab of the strip: what it shows, and the home it lives in.
pub struct Tab {
    pub id: TabId,
    pub home: Home,
    pub body: Body,
}

pub use body::Body;

/// The places, in order, of the tabs that live in `home`.
pub fn strip<'a>(homes: impl IntoIterator<Item = &'a Home>, home: &Home) -> Vec<usize> {
    homes
        .into_iter()
        .enumerate()
        .filter_map(|(index, of)| (of == home).then_some(index))
        .collect()
}

/// The tab a strip shows once `closed` leaves it: the next, else the one before.
pub fn neighbor(strip: &[TabId], closed: TabId) -> Option<TabId> {
    let at = strip.iter().position(|&id| id == closed)?;
    strip
        .get(at + 1)
        .or_else(|| at.checked_sub(1).and_then(|before| strip.get(before)))
        .copied()
}

/// The place after `at`, or before it, round the ends of `count`.
pub fn step(at: usize, count: usize, forward: bool) -> usize {
    if forward {
        (at + 1) % count
    } else {
        (at + count - 1) % count
    }
}

/// The places in the whole list of a move from strip place `from` to `to`.
pub fn moved(strip: &[usize], from: usize, to: usize) -> Option<(usize, usize)> {
    Some((*strip.get(from)?, *strip.get(to)?))
}

/// The place a step from `at` among `count` tabs lands on; from none shown, an end.
fn stepped(at: Option<usize>, count: usize, forward: bool) -> Option<usize> {
    match at {
        Some(at) => Some(step(at, count, forward)),
        None if forward => (count > 0).then_some(0),
        None => count.checked_sub(1),
    }
}

impl Workspace {
    /// Every session, in the tabs' order.
    pub fn sessions(&self) -> impl Iterator<Item = &Session> {
        self.tabs.iter().filter_map(Tab::term)
    }

    pub(super) fn index(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    /// The tab whose terminal is `terminal`.
    pub(super) fn holding(&self, terminal: EntityId) -> Option<usize> {
        self.tabs.iter().position(|tab| {
            tab.term()
                .is_some_and(|s| s.terminal.entity_id() == terminal)
        })
    }

    /// The tab the selected home shows.
    pub(super) fn current(&self) -> Option<&Tab> {
        let id = self.shown.get(&self.selected)?;
        self.tabs.iter().find(|tab| tab.id == id)
    }

    pub(super) fn current_id(&self) -> Option<TabId> {
        self.current().map(|tab| tab.id)
    }

    /// The selected home's tabs, in order.
    pub(super) fn strip(&self) -> Vec<TabId> {
        strip(self.tabs.iter().map(|tab| &tab.home), &self.selected)
            .into_iter()
            .map(|index| self.tabs[index].id)
            .collect()
    }

    /// Shows tab `id` in its home, started if asleep, selects that home, clears its marks and gives its terminal the keys.
    pub fn show(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.index(id) else {
            return;
        };
        if self.current_id() == Some(id) && !self.tabs[index].asleep() {
            return self.refocus(window, cx);
        }
        if let Some(hidden) = self.current().filter(|tab| tab.id != id) {
            hidden.hide(window, cx);
        }
        let home = self.tabs[index].home.clone();
        if !self.reachable(&home) {
            log::info!("app: tab {} lies in {home:?}, which has no row", id.0);
            return self.select_home(Home::Others, window, cx);
        }
        self.start(index, window, cx);
        let turned = home != self.selected;
        self.enter(&home, window, cx);
        let tab = &mut self.tabs[index];
        self.selected = home.clone();
        let (before, rested) = self.shown.shows(&home, id);
        match &mut tab.body {
            Body::Term(session) => {
                session.bell = false;
                session.waiting = false;
                session
                    .terminal
                    .update(cx, |view, _| view.set_front(true, window));
                window.focus(&session.terminal.focus_handle(cx), cx);
                let folder = session.viewing().to_path_buf();
                self.follow(&folder, cx);
            }
            // It did not start: its next opening tries again.
            Body::Asleep(_) => {
                window.focus(&self.focus, cx);
                self.follow_home(&home, cx);
            }
            // The panels keep their folder while a document shows, unless the home turned.
            Body::Doc(doc) => {
                doc.update(cx, |doc, cx| doc.set_visible(true, window, cx));
                window.focus(&doc.focus_handle(cx), cx);
                if turned {
                    self.follow_home(&home, cx);
                }
            }
            Body::Ext(view) => {
                view.update(cx, |view, cx| view.set_visible(true, cx));
                window.focus(&view.focus_handle(cx), cx);
                if turned {
                    self.follow_home(&home, cx);
                }
            }
            // A diff takes no keys, so Escape or typing never answers it.
            Body::Diff(diff) => {
                diff.update(cx, |diff, _| {
                    diff.seen = true;
                    // Its home selected again changes neither.
                    if before.is_some() || rested {
                        (diff.back, diff.from_start) = (before.or(diff.back), rested);
                    }
                });
                if turned {
                    self.follow_home(&home, cx);
                }
            }
        }
        log::debug!("app: tab {} shown", id.0);
        self.dirty(cx);
        self.retitle(window, cx);
        cx.notify();
    }

    /// Leaves the shown tab, its program running, for the start screen.
    pub(super) fn show_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.current() else {
            return;
        };
        tab.hide(window, cx);
        log::info!("app: tab {} leaves for the start screen", tab.id.0);
        self.shown.rests(&self.selected);
        self.dirty(cx);
        self.show_none(window, cx);
    }

    /// Shows no tab: the workspace takes the keys, and the panels show the home's folder.
    pub(super) fn show_none(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.follow_home(&self.selected.clone(), cx);
        log::debug!("app: home {:?} shows no tab", self.selected);
        self.retitle(window, cx);
        cx.notify();
    }

    /// The panels show `home`'s folder; a gone worktree's shows its project, else the home folder.
    fn follow_home(&mut self, home: &Home, cx: &mut Context<Self>) {
        let folder = match home {
            Home::Tree { path, .. } if path.is_dir() => Some(path.clone()),
            Home::Tree { project, .. } if project.is_dir() => Some(project.clone()),
            _ => dirs::home_dir(),
        };
        match folder {
            Some(folder) => self.follow(&folder, cx),
            None => log::error!("app: no home folder for the panels"),
        }
    }

    /// Closes tab `id`; its program hangs up, and its home shows a neighbor or nothing.
    pub fn close(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.index(id) else {
            return;
        };
        let home = self.tabs[index].home.clone();
        let strip: Vec<TabId> = strip(self.tabs.iter().map(|tab| &tab.home), &home)
            .into_iter()
            .map(|at| self.tabs[at].id)
            .collect();
        let current = self.current_id() == Some(id);
        if matches!(&self.asking, Some(Asking::RenameTab { id: asked, .. } | Asking::CloseClaude { id: asked } | Asking::CloseDoc { id: asked } | Asking::Park { id: asked } | Asking::Sleep { nap: Nap::Tab(asked), .. }) if *asked == id)
        {
            self.asking = None;
        }
        let tab = self.tabs.remove(index);
        // A diff closed is rejected, and the tab or start screen it covered shows again.
        let (back, from_start) = match &tab.body {
            Body::Diff(diff) => {
                let diff = diff.read(cx);
                let (serial, back, from_start) = (diff.serial, diff.back, diff.from_start);
                crate::ide::diff::closed(serial, cx);
                let back = back.filter(|back| strip.contains(back));
                // The tab it covered was put to sleep since, and starts for no one.
                let slept = (back.and_then(|back| self.index(back)))
                    .is_some_and(|at| self.tabs[at].asleep());
                (back, from_start || slept)
            }
            _ => (None, false),
        };
        match tab.term() {
            Some(session) => {
                log::info!(
                    "app: tab {} of {} closes",
                    id.0,
                    session.terminal.read(cx).pid()
                );
                // Its textures leave the window's atlas with it.
                session
                    .terminal
                    .update(cx, |view, _| view.set_front(false, window));
            }
            None if tab.asleep() => log::info!("app: tab {} closes, never started", id.0),
            None => log::info!("app: document tab {} closes", id.0),
        }
        self.dirty(cx);
        let next = back.or_else(|| neighbor(&strip, id));
        // An agent that restarts takes this place in a moment, so no tab wakes for it.
        let respawns = tab.term().is_some_and(|session| session.restarting)
            && (next.and_then(|next| self.index(next))).is_some_and(|at| self.tabs[at].asleep());
        let screen = (current, from_start || respawns);
        match self.shown.closes(&home, id, next, screen) {
            Closed::Shows(next) if current => return self.show(next, window, cx),
            Closed::Starts if current => return self.show_none(window, cx),
            Closed::Empty => log::info!("app: no tab left in {home:?}"),
            _ => {}
        }
        if home == self.selected && self.current().is_none() && !self.reachable(&home) {
            log::info!("app: {home:?} lost its row with its last tab");
            self.select_home(Home::Others, window, cx);
        } else if current {
            self.show_none(window, cx);
        }
        cx.notify();
    }

    /// Shows the selected home's next tab, or the one before, round the ends; with none shown, the first or the last.
    pub(super) fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let strip = self.strip();
        let at = self
            .current_id()
            .and_then(|id| strip.iter().position(|&tab| tab == id));
        if let Some(next) = stepped(at, strip.len(), forward) {
            self.show(strip[next], window, cx);
        }
    }

    /// Moves the strip's tab `from` to place `to`, as a drag asks.
    pub fn reorder(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let places = strip(self.tabs.iter().map(|tab| &tab.home), &self.selected);
        let Some((at, into)) = moved(&places, from, to).filter(|(at, into)| at != into) else {
            return;
        };
        let tab = self.tabs.remove(at);
        log::info!(
            "app: tab {} moves from strip place {from} to {to}",
            tab.id.0
        );
        self.tabs.insert(into, tab);
        self.dirty(cx);
        cx.notify();
    }
}

pub mod body;
#[cfg(test)]
mod tests;
