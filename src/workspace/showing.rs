//! Which tab each home shows, or showed last while its start screen stands.

use std::collections::{HashMap, HashSet};

use crate::{
    projects::{Home, TabId},
    settings::OpenWith,
};

/// A home is in one map at most.
#[derive(Default)]
pub(super) struct Showing {
    shown: HashMap<Home, TabId>,
    /// The tab each home on its start screen showed last.
    resting: HashMap<Home, TabId>,
    /// The homes put to sleep with no tab opened since, each opening with its start screen.
    slept: HashSet<Home>,
}

/// What a home shows once a tab of its closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Closed {
    /// What it showed.
    Stays,
    Shows(TabId),
    /// Its start screen, over the tabs it holds.
    Starts,
    /// Nothing, as no tab is left.
    Empty,
}

impl Showing {
    pub fn get(&self, home: &Home) -> Option<TabId> {
        self.shown.get(home).copied()
    }

    /// The tab `home` shows, else the last it showed.
    pub fn last(&self, home: &Home) -> Option<TabId> {
        (self.shown.get(home).or_else(|| self.resting.get(home))).copied()
    }

    pub fn homes(&self) -> impl Iterator<Item = &Home> {
        self.shown.keys().chain(self.resting.keys())
    }

    /// `home` wakes, `last` the tab it showed when saved, on its start screen if `slept`; one a tab opened in already stays as it is.
    pub fn opens(&mut self, home: &Home, last: TabId, with: OpenWith, slept: bool) {
        if self.last(home).is_some() {
            return;
        }
        match with {
            OpenWith::LastTab if !slept => self.shown.insert(home.clone(), last),
            _ => self.resting.insert(home.clone(), last),
        };
        if slept {
            self.slept.insert(home.clone());
        }
    }

    /// `home` goes to its start screen, which stands over a restart too, until a tab of it shows.
    pub fn sleeps(&mut self, home: &Home) {
        self.rests(home);
        self.slept.insert(home.clone());
    }

    /// Whether `home` was put to sleep, no tab of it opened since.
    pub fn slept(&self, home: &Home) -> bool {
        self.slept.contains(home)
    }

    /// `home` shows `id`: the other tab it showed last, and whether its start screen stood.
    pub fn shows(&mut self, home: &Home, id: TabId) -> (Option<TabId>, bool) {
        self.slept.remove(home);
        let rested = self.resting.remove(home);
        let before = self.shown.insert(home.clone(), id).or(rested);
        (before.filter(|before| *before != id), rested.is_some())
    }

    /// `home` goes to its start screen.
    pub fn rests(&mut self, home: &Home) {
        if let Some(last) = self.shown.remove(home) {
            self.resting.insert(home.clone(), last);
        }
    }

    /// Tab `id` of `home` closed, `next` the tab to take its place, or the start screen over it if `start`; what a home in `front` is to show is the caller's to show.
    pub fn closes(
        &mut self,
        home: &Home,
        id: TabId,
        next: Option<TabId>,
        (front, start): (bool, bool),
    ) -> Closed {
        if self.resting.get(home) == Some(&id) {
            put(&mut self.resting, home, next);
        }
        if next.is_none() {
            self.slept.remove(home);
        }
        if self.get(home) != Some(id) {
            return Closed::Stays;
        }
        self.shown.remove(home);
        match next {
            Some(next) if start => {
                self.resting.insert(home.clone(), next);
                Closed::Starts
            }
            Some(next) => {
                if !front {
                    self.shown.insert(home.clone(), next);
                }
                Closed::Shows(next)
            }
            None => Closed::Empty,
        }
    }

    /// Tab `id` moves from `old`, where `next` takes its place, to `home`; whether it showed. A home that shows none takes it, on its start screen while `selected`, as nothing shows it there.
    pub fn moves(
        &mut self,
        id: TabId,
        (old, home): (&Home, &Home),
        next: Option<TabId>,
        selected: bool,
    ) -> bool {
        let showed = self.get(old) == Some(id);
        if showed {
            put(&mut self.shown, old, next);
        }
        if self.resting.get(old) == Some(&id) {
            put(&mut self.resting, old, next);
        }
        if next.is_none() {
            self.slept.remove(old);
        }
        if showed {
            self.shows(home, id);
        } else if self.last(home).is_none() {
            match selected {
                true => self.resting.insert(home.clone(), id),
                false => self.shown.insert(home.clone(), id),
            };
        }
        showed
    }

    /// Forgets the homes `gone` names.
    pub fn forget(&mut self, gone: impl Fn(&Home) -> bool) {
        self.shown.retain(|home, _| !gone(home));
        self.resting.retain(|home, _| !gone(home));
        self.slept.retain(|home| !gone(home));
    }
}

fn put(map: &mut HashMap<Home, TabId>, home: &Home, next: Option<TabId>) {
    match next {
        Some(next) => map.insert(home.clone(), next),
        None => map.remove(home),
    };
}

#[cfg(test)]
mod tests;
