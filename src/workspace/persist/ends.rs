//! A tab whose program ended closes at once, but the file keeps it for a grace, so shells killed just before the app are not lost.

use std::time::{Duration, Instant};

use gpui::{Context, Window};

use super::{Workspace, shape::saved};
use crate::projects::{Home, TabId, store::SavedTab};

/// How long a closed tab's saved form outlives it, unless the app quits by a signal meanwhile.
pub(in crate::workspace) const GRACE: Duration = Duration::from_secs(5);

/// A tab whose program ended, as it was saved: its home, its place in that home's strip and whether it showed.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::workspace) struct Ended {
    /// The tab it was, which a tab taking its place names.
    pub id: TabId,
    pub at: Instant,
    pub home: Home,
    pub index: usize,
    pub shown: bool,
    pub tab: SavedTab,
}

/// Drops the ends past their grace at `now`; whether any went.
pub(in crate::workspace) fn expire(ended: &mut Vec<Ended>, now: Instant) -> bool {
    let before = ended.len();
    ended.retain(|end| now.duration_since(end.at) < GRACE);
    ended.len() != before
}

/// At a quit the ends stay saved only when a signal quits: tabs closed before a plain quit are gone for good.
pub(in crate::workspace) fn at_quit(ended: &mut Vec<Ended>, recalled: bool) {
    if !recalled {
        ended.clear();
    }
}

/// `live` with each end back in its place, the last closed first, so each finds the strip it left; one that showed shows again.
pub(in crate::workspace) fn merged(
    mut live: Vec<(Home, SavedTab, bool)>,
    ended: &[Ended],
) -> Vec<(Home, SavedTab, bool)> {
    for end in ended.iter().rev() {
        let places: Vec<usize> = (0..live.len())
            .filter(|&at| live[at].0 == end.home)
            .collect();
        let at = places
            .get(end.index)
            .copied()
            .unwrap_or_else(|| places.last().map_or(live.len(), |last| last + 1));
        if end.shown {
            for place in places {
                live[place].2 = false;
            }
        }
        live.insert(at, (end.home.clone(), end.tab.clone(), end.shown));
    }
    live
}

impl Workspace {
    /// Tab `id`'s program ended: it closes, its saved form kept for `GRACE`; while the app quits it is passed by.
    pub(in crate::workspace) fn ended(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.index(id) else {
            return;
        };
        if self.persist.as_ref().is_some_and(|persist| persist.closed) {
            log::info!("workspace: tab {} ended while the app quits; kept", id.0);
            return;
        }
        let (home, index) = self.strip_place(at);
        // Only a terminal's program ends.
        let Some(tab) = saved(&self.tabs[at].body, cx) else {
            return;
        };
        let end = Ended {
            id,
            at: Instant::now(),
            shown: self.shown.get(&home) == Some(&id),
            tab,
            home,
            index,
        };
        if let Some(persist) = self.persist.as_mut() {
            log::info!("workspace: tab {} is kept in the file for {GRACE:?}", id.0);
            persist.ended.push(end);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(GRACE).await;
                let _ = this.update(cx, |this, cx| this.expire(cx));
            })
            .detach();
        }
        self.close(id, window, cx);
    }

    /// The home of the tab at `at` and its place among that home's saved tabs.
    fn strip_place(&self, at: usize) -> (Home, usize) {
        let home = self.tabs[at].home.clone();
        let index = (self.tabs[..at].iter())
            .filter(|tab| tab.home == home && (tab.term().is_some() || tab.doc().is_some()))
            .count();
        (home, index)
    }

    /// Where tab `id`'s end left it: its home and place there.
    pub(in crate::workspace) fn end_place(&self, id: TabId) -> Option<(Home, usize)> {
        let ended = &self.persist.as_ref()?.ended;
        let end = ended.iter().find(|end| end.id == id)?;
        Some((end.home.clone(), end.index))
    }

    /// Takes tab `id`'s end out of the file, as a tab taking its place is saved itself.
    pub(in crate::workspace) fn take_end(&mut self, id: TabId) {
        let Some(persist) = self.persist.as_mut() else {
            return;
        };
        if let Some(at) = persist.ended.iter().position(|end| end.id == id) {
            persist.ended.remove(at);
            log::info!(
                "workspace: tab {}'s end leaves the file; another takes its place",
                id.0
            );
        }
    }

    /// Forgets the ends past their grace, and saves their removal.
    fn expire(&mut self, cx: &mut Context<Self>) {
        let Some(persist) = self.persist.as_mut().filter(|persist| !persist.closed) else {
            return;
        };
        if expire(&mut persist.ended, Instant::now()) {
            log::info!("workspace: ended tabs leave the file");
            self.dirty(cx);
        }
    }

    /// The app quits by a signal: the tabs that ended in their grace stay in the file, as killed with it.
    pub fn recall(&mut self) {
        if let Some(persist) = self.persist.as_mut() {
            log::info!(
                "workspace: {} ended tabs stay for the next start",
                persist.ended.len()
            );
            persist.recalled = true;
        }
    }
}

#[cfg(test)]
mod tests;
