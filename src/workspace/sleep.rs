//! A home's tabs, or one of them, put back to how a start leaves them: each terminal's program ended and its saved form asleep in its place, the start screen in view.

use ely_gpui_component::{
    buttons::{Button, ButtonVariant},
    i18n::text,
    overlays::Dialog,
    theme::{ActiveTheme, TextSize},
};
use gpui::{AnyElement, App, Context, IntoElement, ParentElement, Styled, Window, div};

use super::{
    Asking, Workspace,
    persist::saved,
    projects::notice,
    tabs::{Body, Tab},
};
use crate::projects::{
    Home, TabId,
    store::{SavedTab, SavedTerm},
};

/// What goes to sleep.
#[derive(Clone, Debug, PartialEq)]
pub enum Nap {
    Home(Home),
    Tab(TabId),
}

/// What a sleep takes from the user, by count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Losses {
    /// Agents stopped at work, or as they wait on the user, which resume later.
    working: usize,
    /// Commands ended for good.
    commands: usize,
    /// Agents whose session no one knows, so none resumes it.
    unknown: usize,
    /// Claude Code's proposals, rejected.
    diffs: usize,
    /// Documents with unsaved edits, which stay as they are.
    edited: usize,
    /// Terminals that cannot sleep, whose programs run on.
    awake: usize,
}

/// The programs of a tab put to sleep, as its next start finds them.
pub(super) enum Leaving {
    /// They were asked to end.
    Ending(Vec<u32>),
    /// A start waits for them.
    Awaited,
}

/// A terminal as a sleep finds it.
#[derive(Clone, Copy, Debug)]
struct Running {
    /// It cannot sleep.
    stays: bool,
    /// An agent runs in it, and whether its session is known.
    agent: Option<bool>,
    at_work: bool,
    /// A program runs in its shell.
    runs: bool,
}

impl Losses {
    fn count(&mut self, running: Running) {
        match running.agent {
            _ if running.stays => self.awake += 1,
            Some(false) => self.unknown += 1,
            Some(true) if running.at_work => self.working += 1,
            None if running.runs => self.commands += 1,
            _ => {}
        }
    }

    /// What is lost; what stays as it is counts not.
    fn lost(&self) -> [usize; 4] {
        [self.working, self.commands, self.unknown, self.diffs]
    }

    /// Whether the user is asked first; what stays asks nothing.
    fn ask(&self) -> bool {
        self.lost().iter().any(|count| *count > 0)
    }

    /// Whether more is lost of any kind than `told`, which the user agreed to.
    fn passes(&self, told: &Self) -> bool {
        (self.lost().iter().zip(told.lost())).any(|(now, then)| *now > then)
    }

    /// The words that tell each loss, and its count.
    fn told(&self) -> impl Iterator<Item = (&'static str, usize)> {
        [
            ("et.sleep.working", self.working),
            ("et.sleep.commands", self.commands),
            ("et.sleep.unknown", self.unknown),
            ("et.sleep.diffs", self.diffs),
            ("et.sleep.edited", self.edited),
            ("et.sleep.awake", self.awake),
        ]
        .into_iter()
        .filter(|(_, count)| *count > 0)
    }
}

/// Why a terminal cannot sleep, in words: its agent restarts, or it runs one that its program, not launched `integrated`, could not start again.
fn stays(restarting: bool, agent: bool, integrated: bool) -> Option<&'static str> {
    if restarting {
        return Some("et.sleep.restarting");
    }
    (agent && !integrated).then_some("et.sleep.no_resume")
}

/// `kept`, a terminal as a quit writes it, when a start could use it; else the words that say why it stays awake.
fn asleep(kept: Option<SavedTab>) -> Result<SavedTerm, &'static str> {
    let Some(kept) = kept else {
        return Err("et.sleep.unkept");
    };
    if let Err(why) = kept.keeps() {
        log::error!("workspace: a tab cannot be kept: {why}");
        return Err("et.sleep.unkept");
    }
    match kept {
        SavedTab::Terminal(term) => Ok(term),
        SavedTab::Doc { .. } | SavedTab::Ext { .. } => Err("et.sleep.unkept"),
    }
}

/// Whether none of `tabs` runs, each with whether its home was put to sleep and whether it does, and one's home was put to sleep.
fn quiet(tabs: impl IntoIterator<Item = (bool, bool)>) -> bool {
    let mut slept = false;
    for (put, runs) in tabs {
        if runs {
            return false;
        }
        slept |= put;
    }
    slept
}

impl Nap {
    fn takes(&self, tab: &Tab) -> bool {
        match self {
            Nap::Home(home) => tab.home == *home,
            Nap::Tab(id) => tab.id == *id,
        }
    }
}

impl Tab {
    /// The tab it was opened over, when it is a diff.
    fn covers(&self, cx: &App) -> Option<TabId> {
        match &self.body {
            Body::Diff(diff) => diff.read(cx).back,
            _ => None,
        }
    }

    /// Whether a sleep would unload it: a terminal running, or a document without unsaved edits or a view that was opened.
    fn loaded(&self, cx: &App) -> bool {
        match &self.body {
            Body::Term(_) => true,
            Body::Doc(doc) => {
                let doc = doc.read(cx);
                doc.loaded() && !doc.dirty()
            }
            Body::Ext(view) => view.read(cx).loaded(),
            Body::Asleep(_) | Body::Diff(_) => false,
        }
    }
}

impl Workspace {
    /// Whether a sleep of `home` would unload something.
    pub(super) fn awake(&self, home: &Home, cx: &App) -> bool {
        (self.tabs.iter()).any(|tab| tab.home == *home && tab.loaded(cx))
    }

    /// Whether the homes `covers` takes were put to sleep and run no terminal since.
    pub(super) fn lulled(&self, covers: impl Fn(&Home) -> bool) -> bool {
        let live = (self.tabs.iter())
            .filter(|tab| covers(&tab.home))
            .map(|tab| (self.shown.slept(&tab.home), tab.term().is_some()));
        let dormant = (self.dormant.iter())
            .filter(|(home, _)| covers(home))
            .map(|(_, asleep)| (asleep.slept, false));
        quiet(live.chain(dormant))
    }

    /// Whether tab `id` stands asleep, to start only as the user opens it.
    pub(super) fn sleeps(&self, id: TabId) -> bool {
        self.index(id).is_some_and(|at| self.tabs[at].asleep())
    }

    /// Whether `home` shows a diff over a tab asleep, which a restart is not to start in its place.
    pub(super) fn over_sleeper(&self, home: &Home, cx: &App) -> bool {
        (self.shown.get(home).and_then(|id| self.index(id)))
            .and_then(|at| self.tabs[at].covers(cx))
            .is_some_and(|back| self.sleeps(back))
    }

    /// Whether `nap` still has something to put to sleep, in a home with a row.
    fn stands(&self, nap: &Nap) -> bool {
        (self.tabs.iter()).any(|tab| nap.takes(tab) && self.reachable(&tab.home))
    }

    /// Drops the question before a sleep once its home or tab went.
    pub(super) fn unask_sleep(&mut self) {
        if let Some(Asking::Sleep { nap, .. }) = &self.asking
            && !self.stands(nap)
        {
            log::debug!("app: {nap:?} went, and the question of its sleep");
            self.asking = None;
        }
    }

    /// What putting `nap` to sleep takes.
    fn losses(&self, nap: &Nap, cx: &App) -> Losses {
        let mut losses = Losses::default();
        for tab in &self.tabs {
            // An agent's diffs go with it.
            let over = matches!(nap, Nap::Tab(id) if tab.covers(cx) == Some(*id));
            if !nap.takes(tab) && !over {
                continue;
            }
            match &tab.body {
                Body::Term(session) => {
                    let agent = session.agent()
                        || session.watch.owns()
                        || self.restartable(tab.id, cx).is_some();
                    losses.count(Running {
                        agent: agent.then(|| session.agent()),
                        stays: stays(session.restarting, session.agent(), session.integrated)
                            .is_some(),
                        at_work: session.at_work(cx),
                        runs: session.terminal.read(cx).runs(),
                    });
                }
                Body::Diff(_) => losses.diffs += 1,
                Body::Doc(doc) if doc.read(cx).dirty() => losses.edited += 1,
                Body::Asleep(_) | Body::Doc(_) | Body::Ext(_) => {}
            }
        }
        losses
    }

    /// Puts `nap` to sleep, asking first when that takes something from the user.
    pub fn ask_sleep(&mut self, nap: Nap, window: &mut Window, cx: &mut Context<Self>) {
        let losses = self.losses(&nap, cx);
        if losses.ask() {
            log::debug!("app: {nap:?} holds {losses:?}, so its sleep asks");
            self.asking = Some(Asking::Sleep { nap, losses });
            cx.notify();
        } else {
            self.sleep(&nap, window, cx);
        }
    }

    /// Puts `nap` to sleep as the user agreed to lose `told`, asking again when more would go by now.
    fn agreed(&mut self, nap: Nap, told: Losses, window: &mut Window, cx: &mut Context<Self>) {
        if !self.stands(&nap) {
            return log::debug!("app: {nap:?} went before its sleep");
        }
        match self.losses(&nap, cx).passes(&told) {
            true => self.ask_sleep(nap, window, cx),
            false => self.sleep(&nap, window, cx),
        }
    }

    fn sleep(&mut self, nap: &Nap, window: &mut Window, cx: &mut Context<Self>) {
        let awake = match nap {
            Nap::Home(home) => self.sleep_home(home, window, cx),
            Nap::Tab(id) => self.sleep_tab(*id, window, cx),
        };
        self.dirty(cx);
        cx.notify();
        if !awake.is_empty() {
            let error = anyhow::anyhow!(awake.join("\n"));
            notice("et.sleep.failed", error, window, cx);
        }
    }

    /// Unloads every tab of `home` and leaves it on its start screen; the tabs that stay awake, each with why.
    fn sleep_home(
        &mut self,
        home: &Home,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<String> {
        let tabs = self.tabs.iter().filter(|tab| tab.home == *home);
        let (diffs, tabs): (Vec<&Tab>, Vec<&Tab>) = tabs.partition(|tab| !tab.kept());
        let ids = |tabs: Vec<&Tab>| tabs.into_iter().map(|tab| tab.id).collect::<Vec<_>>();
        let (diffs, tabs) = (ids(diffs), ids(tabs));
        log::info!("app: {home:?} goes to sleep with {} tabs", tabs.len());
        // Its start screen stands first, so a diff that closes shows no neighbor.
        if self.selected == *home
            && let Some(tab) = self.current()
        {
            tab.hide(window, cx);
        }
        self.shown.sleeps(home);
        for id in diffs {
            self.close(id, window, cx);
        }
        let awake = (tabs.into_iter())
            .filter_map(|id| self.unload(id, window, cx))
            .collect();
        if self.selected == *home {
            self.show_none(window, cx);
        }
        awake
    }

    /// Unloads tab `id`, its home on its start screen if it showed there; its name with why, when it stays awake.
    fn sleep_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) -> Vec<String> {
        let Some(home) = self.index(id).map(|at| self.tabs[at].home.clone()) else {
            return Vec::new();
        };
        if let Some(why) = self.unload(id, window, cx) {
            return vec![why];
        }
        let last = self.shown.last(&home);
        let over = (last.and_then(|last| self.index(last)))
            .is_some_and(|at| self.tabs[at].covers(cx) == Some(id));
        if last == Some(id) || over {
            if self.selected == home
                && let Some(tab) = self.current()
            {
                tab.hide(window, cx);
            }
            self.shown.sleeps(&home);
        }
        // Its diffs go after the start screen stands, so none shows a neighbor.
        let diffs: Vec<TabId> = (self.tabs.iter())
            .filter(|tab| tab.covers(cx) == Some(id))
            .map(|tab| tab.id)
            .collect();
        for diff in diffs {
            self.close(diff, window, cx);
        }
        if self.selected == home && self.current().is_none() {
            self.show_none(window, cx);
        }
        Vec::new()
    }

    /// Puts tab `id` back to how a start leaves it, in its place under its id, unless it is so already or holds unsaved edits; its name with why, when it stays awake.
    fn unload(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        let at = self.index(id)?;
        let tab = &self.tabs[at];
        if !tab.loaded(cx) {
            return None;
        }
        let body = match &tab.body {
            Body::Term(session) => {
                let stays = stays(session.restarting, session.agent(), session.integrated);
                match stays.map_or_else(|| asleep(saved(&tab.body, cx)), Err) {
                    Ok(term) => {
                        let programs = session.terminal.read(cx).programs();
                        self.leaving.insert(id, Leaving::Ending(programs));
                        log::info!(
                            "app: tab {} sleeps, its program {} ended, {} bytes of screen kept",
                            id.0,
                            session.terminal.read(cx).pid(),
                            term.screen.len()
                        );
                        Body::Asleep(Box::new(term))
                    }
                    Err(why) => {
                        log::warn!("app: tab {} stays awake: {why}", id.0);
                        return Some(format!("{}: {}", tab.title(cx), text(cx, why, &[])));
                    }
                }
            }
            Body::Doc(doc) => {
                let path = doc.read(cx).path().to_path_buf();
                log::info!("app: tab {} drops {} until shown", id.0, path.display());
                Body::Doc(self.doc(path, window, cx))
            }
            Body::Ext(view) => {
                let view = view.read(cx);
                let (ext, view, label) = (view.ext.clone(), view.view.clone(), view.label.clone());
                log::info!("app: tab {} drops view {view} of {ext} until shown", id.0);
                Body::Ext(self.ext_view((ext, view, label), cx))
            }
            Body::Asleep(_) | Body::Diff(_) => return None,
        };
        // Its textures leave the window's atlas; its late events find no tab.
        self.tabs[at].hide(window, cx);
        self.tabs[at].body = body;
        None
    }

    /// Asks before `nap` sleeps, saying what `losses` it takes.
    pub(super) fn sleep_dialog(
        &self,
        nap: &Nap,
        losses: &Losses,
        closed: impl Fn(&mut Window, &mut App) + 'static,
        cx: &Context<Self>,
    ) -> AnyElement {
        let title = match nap {
            Nap::Home(home) => {
                let name = (self.home_label(home))
                    .unwrap_or_else(|| text(cx, "et.projects.others", &[]).to_string());
                text(cx, "et.sleep.home_title", &[("name", &name)])
            }
            Nap::Tab(_) => text(cx, "et.sleep.tab_title", &[]),
        };
        // Ely's `ConfirmDialog` cuts a message at one line; each loss takes lines of its own here.
        let told = losses
            .told()
            .map(|(key, count)| div().child(text(cx, key, &[("count", &count.to_string())])));
        let theme = cx.theme();
        let told = div()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(theme.text_size(TextSize::Sm))
            .text_color(theme.colors.fg_muted)
            .children(told);
        let (cancel, sleep) = (
            text(cx, "dialog.cancel", &[]),
            text(cx, "et.sleep.sleep", &[]),
        );
        let (submit, nap, losses) = (cx.entity(), nap.clone(), *losses);
        Dialog::new("sleep", title, closed)
            .child(told)
            .action(move |close| {
                Button::new("sleep-cancel", cancel)
                    .variant(ButtonVariant::Ghost)
                    .on_click(move |_, window, cx| close(window, cx))
            })
            .action(move |close| {
                Button::new("sleep-confirm", sleep)
                    .variant(ButtonVariant::Danger)
                    .on_click(move |_, window, cx| {
                        close(window, cx);
                        submit.update(cx, |this, cx| this.agreed(nap.clone(), losses, window, cx));
                    })
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;
