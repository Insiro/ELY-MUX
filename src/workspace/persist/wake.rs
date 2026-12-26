//! Each home's saved tabs brought back asleep as it is selected, and one started as it is first shown.

use std::{collections::HashSet, path::Path, time::Duration};

use ely_gpui_component::{buttons::Button, feedback::EmptyState, i18n::text, primitives::IconName};
use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, Window, div};

use super::Workspace;
use crate::{
    projects::{
        Home, TabId,
        claude::{self, Mode},
        store::{SavedTab, SavedTerm},
    },
    settings::SettingsStore,
    term::shell::Start,
    workspace::{
        parked::show_again,
        projects::notice,
        sleep::Leaving,
        tabs::{Body, Tab},
        worktrees::wait_gone,
    },
};

/// How long a tab's start waits for the programs its sleep ended.
const ENDS: Duration = Duration::from_secs(5);

/// The agent `saved` starts, and how: Claude as its transcript stands now, Codex resumed.
fn agent(saved: &SavedTerm) -> Option<(String, Mode)> {
    let Some(id) = &saved.claude else {
        return saved.codex.clone().map(|id| (id, Mode::Codex));
    };
    Some((id.clone(), claude_mode(&saved.shell, id)))
}

/// How Claude's session `id` starts again under `shell`, as its transcript stands now.
pub(in crate::workspace) fn claude_mode(shell: &str, id: &str) -> Mode {
    // A WSL tab's transcripts lie inside its distribution, out of sight.
    let wsl = Path::new(shell)
        .file_stem()
        .is_some_and(|stem| stem.eq_ignore_ascii_case("wsl"));
    match wsl {
        true => Mode::Resume,
        false => claude::mode_now(id, claude::config_dir()),
    }
}

impl Workspace {
    /// Brings `home`'s saved tabs back in their order, its terminals asleep, unless its folder is gone, and shows the last or none, as the settings say.
    pub(in crate::workspace) fn wake(
        &mut self,
        home: &Home,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(asleep) = self.dormant.remove(home) else {
            return;
        };
        if let Home::Tree { path, .. } = home
            && !path.is_dir()
        {
            log::warn!("workspace: {} is missing; its tabs wait", path.display());
            self.dormant.insert(home.clone(), asleep);
            return;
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
        if let Some(&(_, last)) = shown.or(woken.first()) {
            let with = SettingsStore::get(cx).open_with;
            let slept = if asleep.slept { ", asleep" } else { "" };
            log::info!("workspace: {home:?} opens with {with:?}{slept}");
            self.shown.opens(home, last, with, asleep.slept);
        }
    }

    /// The tabs asleep, or not woken yet, of the homes `within` names that hold a Claude or Codex session.
    pub(in crate::workspace) fn sleeping_agents(&self, within: impl Fn(&Home) -> bool) -> usize {
        let sleepers = (self.tabs.iter())
            .filter(|tab| within(&tab.home))
            .filter(|tab| matches!(&tab.body, Body::Asleep(saved) if saved.agent()));
        let dormant = (self.dormant.iter())
            .filter(|(home, _)| within(home))
            .flat_map(|(_, asleep)| &asleep.tabs)
            .filter(|tab| matches!(tab, SavedTab::Terminal(saved) if saved.agent()));
        sleepers.count() + dormant.count()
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
        if self.awaits(self.tabs[at].id, window, cx) {
            return;
        }
        let start = saved.folder.clone().map_or(Start::Home, Start::In);
        let program = (saved.shell.as_str(), saved.args.clone());
        let home = self.tabs[at].home.clone();
        let mut session = match self.session(program, start, &home, agent(&saved), window, cx) {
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

    /// Whether tab `id`'s start waits for the programs its sleep ended, so no agent resumes a session still held; once they went, or after `ENDS`, it starts if it still shows.
    fn awaits(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let pids = match self.leaving.remove(&id) {
            None => return false,
            Some(Leaving::Awaited) => {
                self.leaving.insert(id, Leaving::Awaited);
                return true;
            }
            Some(Leaving::Ending(pids)) => wait_gone(pids, Duration::ZERO),
        };
        if pids.is_empty() {
            return false;
        }
        log::info!("app: tab {} starts once {pids:?} ended", id.0);
        self.leaving.insert(id, Leaving::Awaited);
        cx.spawn_in(window, async move |this, cx| {
            let left = (cx.background_executor())
                .spawn(async move { wait_gone(pids, ENDS) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !left.is_empty() {
                    log::warn!("app: programs {left:?} of tab {} still run", id.0);
                }
                this.leaving.remove(&id);
                if this.current_id() == Some(id) {
                    this.show(id, window, cx);
                }
            });
        })
        .detach();
        true
    }

    /// What shows for tab `id` asleep in view: that its last program still ends, or a word that it did not start and a button that starts it.
    pub(in crate::workspace) fn sleeping(&self, id: TabId, cx: &Context<Self>) -> AnyElement {
        let workspace = cx.entity();
        let start = Button::new("start-tab", text(cx, "et.empty.start", &[]))
            .icon(IconName::RefreshCw)
            .on_click(move |_, window, cx| {
                workspace.update(cx, |this, cx| this.show(id, window, cx))
            });
        let waits = matches!(self.leaving.get(&id), Some(Leaving::Awaited));
        let (title, hint) = match waits {
            true => ("et.sleep.awaited", "et.sleep.awaited_hint"),
            false => ("et.empty.asleep", "et.empty.asleep_hint"),
        };
        let mut state = EmptyState::new("tab-asleep", IconName::Terminal, text(cx, title, &[]))
            .body(text(cx, hint, &[]));
        if !waits {
            state = state.action(start);
        }
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(state)
            .into_any_element()
    }
}
