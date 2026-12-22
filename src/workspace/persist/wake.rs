//! Each home's saved tabs brought back asleep as it is selected, and one started as it is first shown.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use ely_gpui_component::{buttons::Button, feedback::EmptyState, i18n::text, primitives::IconName};
use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, Window, div};

use super::Workspace;
use crate::{
    projects::{
        Home, TabId,
        claude::{self, Mode},
        store::{SavedTab, SavedTerm},
    },
    settings::{OpenWith, SettingsStore},
    term::shell::Start,
    workspace::{
        parked::show_again,
        projects::notice,
        tabs::{Body, Tab},
    },
};

/// The agent `saved` starts, and how: Claude as its transcript stands now, Codex resumed.
fn agent(saved: &SavedTerm) -> Option<(String, Mode)> {
    let Some(id) = &saved.claude else {
        return saved.codex.clone().map(|id| (id, Mode::Codex));
    };
    // A WSL tab's transcripts lie inside its distribution, out of sight.
    let wsl = Path::new(&saved.shell)
        .file_stem()
        .is_some_and(|stem| stem.eq_ignore_ascii_case("wsl"));
    let mode = match wsl {
        true => Mode::Resume,
        false => claude::mode_now(id, claude::config_dir()),
    };
    Some((id.clone(), mode))
}

/// Keeps `last` as the tab `home` shows, or as the one it showed while it opens with none; the tab to show.
pub(super) fn opens(
    with: OpenWith,
    home: &Home,
    last: TabId,
    shown: &mut HashMap<Home, TabId>,
    resting: &mut HashMap<Home, TabId>,
) -> Option<TabId> {
    let (kept, open) = match with {
        OpenWith::LastTab => (shown, Some(last)),
        OpenWith::None => (resting, None),
    };
    kept.entry(home.clone()).or_insert(last);
    open
}

/// `home` shows no tab, the one it showed kept as its last; that tab.
pub(in crate::workspace) fn rests(
    home: &Home,
    shown: &mut HashMap<Home, TabId>,
    resting: &mut HashMap<Home, TabId>,
) -> Option<TabId> {
    let last = shown.remove(home)?;
    resting.insert(home.clone(), last);
    Some(last)
}

/// The tab `home` shows, else the last it showed.
pub(super) fn last_shown(
    home: &Home,
    shown: &HashMap<Home, TabId>,
    resting: &HashMap<Home, TabId>,
) -> Option<TabId> {
    shown.get(home).or_else(|| resting.get(home)).copied()
}

impl Workspace {
    /// `home`'s saved tabs in their order, its terminals asleep, unless its folder is gone; the tab to show, none if the settings open it with none.
    pub(in crate::workspace) fn wake(
        &mut self,
        home: &Home,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let asleep = self.dormant.remove(home)?;
        if let Home::Tree { path, .. } = home
            && !path.is_dir()
        {
            log::warn!("workspace: {} is missing; its tabs wait", path.display());
            self.dormant.insert(home.clone(), asleep);
            return None;
        }
        log::info!("workspace: {} tabs of {home:?} wake", asleep.tabs.len());
        let mut woken = Vec::new();
        let mut views = HashSet::new();
        for (at, tab) in asleep.tabs.into_iter().enumerate() {
            let id = match tab {
                SavedTab::Terminal(saved) => self.sleeper(saved, home.clone()),
                // A document opens though its file is gone, which its banner says.
                SavedTab::Doc { path } => self.add_doc(path, home.clone(), window, cx),
                // An extension's view opens once shown, once a home.
                SavedTab::Ext {
                    extension,
                    view,
                    label,
                } => {
                    if !views.insert((extension.clone(), view.clone())) {
                        log::warn!(
                            "workspace: view {view} of {extension} was kept twice in {home:?}; once wakes"
                        );
                        continue;
                    }
                    self.add_ext((extension, view, label), home.clone(), cx)
                }
            };
            woken.push((at, id));
        }
        self.dirty(cx);
        let shown = woken.iter().find(|(at, _)| *at == asleep.shown);
        let shown = shown.or(woken.first()).map(|(_, id)| *id)?;
        let with = SettingsStore::get(cx).open_with;
        log::info!("workspace: {home:?} opens with {with:?}");
        opens(with, home, shown, &mut self.shown, &mut self.resting)
    }

    /// A tab of `saved` in `home`, last in the list, asleep until shown.
    fn sleeper(&mut self, saved: SavedTerm, home: Home) -> TabId {
        let id = self.mint();
        log::info!("app: tab {} sleeps in {home:?}", id.0);
        self.tabs.push(Tab {
            id,
            home,
            body: Body::Asleep(Box::new(saved)),
        });
        id
    }

    /// Starts the tab at `at`, if asleep, in its place; one that fails sleeps on, and is told.
    pub(in crate::workspace) fn start(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Body::Asleep(saved) = &self.tabs[at].body else {
            return;
        };
        let saved = (**saved).clone();
        let start = saved.folder.clone().map_or(Start::Home, Start::In);
        let program = (saved.shell.as_str(), saved.args.clone());
        let mut session = match self.session(program, start, agent(&saved), window, cx) {
            Ok(session) => session,
            Err(error) => {
                let folder = saved.folder.as_deref().unwrap_or(Path::new("~"));
                let error = error.context(folder.display().to_string());
                return notice("et.store.wake_failed", error, window, cx);
            }
        };
        // Its program's first title takes the kept one's place.
        (session.name, session.title) = (saved.name, saved.title);
        // A pick whose worktree went is dropped, since no row is left to stop it.
        session.viewed = saved.viewed.filter(|pick| pick.is_dir());
        // An agent's tab resumes its own conversation instead.
        if !session.agent() {
            show_again(&mut session, &saved.screen, saved.screen_at, cx);
        }
        let tab = &mut self.tabs[at];
        session.opens(tab.id, &tab.home, cx);
        tab.body = Body::Term(Box::new(session));
        self.dirty(cx);
    }

    /// What shows for tab `id` asleep in view: a word that it did not start, and a button that starts it.
    pub(in crate::workspace) fn sleeping(&self, id: TabId, cx: &Context<Self>) -> AnyElement {
        let workspace = cx.entity();
        let start = Button::new("start-tab", text(cx, "et.empty.start", &[]))
            .icon(IconName::RefreshCw)
            .on_click(move |_, window, cx| {
                workspace.update(cx, |this, cx| this.show(id, window, cx))
            });
        let title = text(cx, "et.empty.asleep", &[]);
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                EmptyState::new("tab-asleep", IconName::Terminal, title)
                    .body(text(cx, "et.empty.asleep_hint", &[]))
                    .action(start),
            )
            .into_any_element()
    }
}
