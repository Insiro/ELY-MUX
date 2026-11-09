//! Tabs saved for later: a terminal closed with where it ran and what it showed, resumed in its home.

use std::path::{Path, PathBuf};

use ely_gpui_component::{forms::TextInput, i18n::text};
use gpui::{App, AppContext, Context, Window};

use super::{Asking, Workspace, projects::notice};
use crate::{
    projects::{Home, TabId, claude::Mode, store::Parked},
    sessions::{Restored, Session},
    settings::SettingsStore,
    term::shell::Start,
    usage::time,
};

mod view;

/// Shows `screen`, saved at `at`, again in `session`'s fresh terminal, dimmed under a line saying when, while the settings ask; it keeps them until its shell ends a command.
pub(super) fn show_again(session: &mut Session, screen: &str, at: u64, cx: &mut App) {
    if screen.is_empty() || !SettingsStore::get(cx).restore_screen {
        return;
    }
    let when = view::ago(at, cx);
    let label = text(cx, "et.store.restored_screen", &[("when", &when)]);
    let terminal = &session.terminal;
    if let Some(shown) = terminal.read(cx).replay(screen, &label) {
        let (screen, done) = (screen.to_string(), terminal.read(cx).done());
        let label = label.to_string();
        session.restored = Some(Restored {
            screen,
            at,
            done,
            shown,
            label,
        });
        terminal.update(cx, |_, cx| cx.notify());
    }
}

/// The most tabs kept for later; past it the oldest go.
pub(super) const KEPT: usize = 50;

/// Drops the oldest of `parked` past `KEPT`; how many went.
pub(super) fn cap(parked: &mut Vec<Parked>) -> usize {
    let mut dropped = 0;
    while parked.len() > KEPT {
        let oldest = (0..parked.len())
            .min_by_key(|at| parked[*at].saved)
            .expect("a saved tab past the cap");
        let gone = parked.remove(oldest);
        log::info!("app: saved tab {:?} goes, past {KEPT} kept", gone.name);
        dropped += 1;
    }
    dropped
}

/// `path` when `workspace.json` can keep it: absolute and UTF-8.
fn keepable(path: &Path) -> Option<PathBuf> {
    (path.is_absolute() && path.to_str().is_some()).then(|| path.to_path_buf())
}

/// What a saved tab is called: the user's name, else its program's title, else its command, else the app's name.
pub(super) fn label(name: &str, title: &str, shell: &str, args: &[String]) -> String {
    if let Some(shown) = [name, title]
        .into_iter()
        .map(str::trim)
        .find(|s| !s.is_empty())
    {
        return shown.to_string();
    }
    let program = Path::new(shell).file_name().and_then(|n| n.to_str());
    let words: Vec<&str> = std::iter::once(program.unwrap_or(shell))
        .chain(args.iter().map(String::as_str))
        .filter(|word| !word.is_empty())
        .collect();
    match words.is_empty() {
        true => crate::identity::name().to_string(),
        false => words.join(" "),
    }
}

/// Whether `kept` is the saved tab `asked` names, by its home and when it was saved, whatever a rename changed since.
pub(super) fn same(kept: &Parked, asked: &Parked) -> bool {
    kept.saved == asked.saved && kept.home == asked.home
}

/// `home`'s saved tabs, newest first.
pub(super) fn of_home<'a>(parked: &'a [Parked], home: &Home) -> Vec<&'a Parked> {
    let mut listed: Vec<&Parked> = parked.iter().rev().filter(|p| p.home == *home).collect();
    listed.sort_by_key(|p| std::cmp::Reverse(p.saved));
    listed
}

/// Names `parked` `name`, trimmed, as the user's own; an empty one changes nothing.
pub(super) fn rename(parked: &mut Parked, name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() {
        return false;
    }
    parked.name = name.to_string();
    parked.renamed = true;
    true
}

/// What `session` of `home` keeps as it is saved for later at `saved`.
pub(super) fn record(home: Home, session: &Session, screen: String, saved: u64) -> Parked {
    let folder = (session.agent_folder.as_deref().and_then(keepable))
        .or_else(|| keepable(&session.folder))
        .or_else(|| session.start.as_deref().and_then(keepable));
    Parked {
        home,
        name: label(&session.name, &session.title, &session.shell, &session.args),
        renamed: !session.name.is_empty(),
        folder,
        shell: session.shell.clone(),
        args: session.args.clone(),
        claude: session.claude.clone(),
        codex: session.codex.clone(),
        saved,
        screen,
    }
}

/// Where a resume starts and how: its folder, else its home's when `is_dir` finds it gone, which then says so; none is home. Claude resumes by its id only in its own folder, since Claude ties a conversation to it.
#[derive(Debug, PartialEq)]
pub(super) struct Resume {
    pub folder: Option<PathBuf>,
    pub moved: bool,
    pub claude: Option<(String, Mode)>,
}

pub(super) fn resume(parked: &Parked, is_dir: impl Fn(&Path) -> bool) -> Resume {
    let home = match &parked.home {
        Home::Tree { path, .. } if is_dir(path) => Some(path.clone()),
        _ => None,
    };
    let (folder, moved) = match &parked.folder {
        Some(folder) if is_dir(folder) => (Some(folder.clone()), false),
        Some(_) => (home, true),
        None => (None, false),
    };
    let codex = (parked.codex.clone()).map(|id| (id, Mode::Codex));
    let claude = (parked.claude.clone().map(|id| (id, Mode::Resume)))
        .or(codex)
        .filter(|_| !moved);
    Resume {
        folder,
        moved,
        claude,
    }
}

impl Workspace {
    /// Saves tab `id` for later, asking first while its shell runs a command other than Claude.
    pub fn ask_park(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.index(id).and_then(|at| self.tabs[at].term()) else {
            return;
        };
        if !session.agent() && session.terminal.read(cx).busy() {
            log::debug!("app: tab {} runs a command, so saving asks", id.0);
            self.asking = Some(Asking::Park { id });
            cx.notify();
        } else {
            self.park(id, window, cx);
        }
    }

    /// Keeps tab `id`'s record among the saved, then closes it.
    pub(super) fn park(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.index(id) else {
            return;
        };
        let home = self.tabs[at].home.clone();
        let Some(session) = self.tabs[at].term() else {
            return;
        };
        let screen = session.terminal.read(cx).screen_text();
        let parked = record(home, session, screen, time::now().max(0) as u64);
        log::info!(
            "app: tab {} saved for later as {:?}, {} bytes of screen",
            id.0,
            parked.name,
            parked.screen.len()
        );
        self.parked.push(parked);
        cap(&mut self.parked);
        self.close(id, window, cx);
        self.dirty(cx);
    }

    /// Opens `parked` again as a tab of its home, and drops it from the saved; a failure keeps it.
    pub(super) fn unpark(&mut self, parked: &Parked, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.parked.iter().position(|kept| same(kept, parked)) else {
            log::debug!("app: the saved tab to resume is gone");
            return;
        };
        let plan = resume(parked, Path::is_dir);
        let start = plan.folder.clone().map_or(Start::Home, Start::In);
        let place = (parked.home.clone(), None);
        let program = (parked.shell.as_str(), parked.args.clone());
        log::info!("app: resuming {:?} in {:?}", parked.name, plan.folder);
        match self.open(program, start, place, plan.claude, window, cx) {
            Ok(()) => {
                self.parked.remove(at);
                let id = self.current_id();
                let shown = id.and_then(|id| self.index(id));
                if let Some(session) = shown.and_then(|at| self.tabs[at].term_mut()) {
                    if parked.renamed {
                        session.name = parked.name.clone();
                    }
                    if !session.agent() {
                        show_again(session, &parked.screen, parked.saved, cx);
                    }
                }
                self.dirty(cx);
                cx.notify();
                if plan.moved {
                    let gone = parked.folder.as_deref().unwrap_or(Path::new(""));
                    let gone = gone.display();
                    match parked.claude.as_ref().or(parked.codex.as_ref()) {
                        Some(id) => {
                            let error = anyhow::anyhow!("{gone} is gone; Claude conversation {id}");
                            notice("et.parked.claude_folder_gone", error, window, cx)
                        }
                        None => {
                            let error = anyhow::anyhow!("{gone} is gone");
                            notice("et.parked.folder_gone", error, window, cx)
                        }
                    }
                }
            }
            Err(error) => notice("et.parked.resume_failed", error, window, cx),
        }
    }

    /// Asks what saved tab `parked` should be called.
    pub(super) fn ask_rename_parked(
        &mut self,
        parked: Parked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_text(parked.name.clone(), cx);
            input
        });
        log::debug!("app: saved tab {:?} asks for a name", parked.name);
        self.asking = Some(Asking::RenameParked { parked, field });
        cx.notify();
    }

    /// Names saved tab `parked` `name`; an empty name keeps the one it had.
    pub(super) fn name_parked(&mut self, parked: &Parked, name: &str, cx: &mut Context<Self>) {
        let Some(kept) = self.parked.iter_mut().find(|kept| same(kept, parked)) else {
            log::debug!("app: the saved tab renamed is gone");
            return;
        };
        if rename(kept, name) {
            log::info!("app: saved tab {:?} is named {:?}", parked.name, kept.name);
            self.dirty(cx);
            cx.notify();
        } else {
            log::info!(
                "app: saved tab {:?} keeps its name: the new one is empty",
                parked.name
            );
        }
    }

    /// Drops `parked` from the saved.
    pub(super) fn forget_parked(&mut self, parked: &Parked, cx: &mut Context<Self>) {
        let before = self.parked.len();
        self.parked.retain(|kept| !same(kept, parked));
        if self.parked.len() != before {
            log::info!("app: saved tab {:?} deleted", parked.name);
            self.dirty(cx);
            cx.notify();
        }
    }

    /// Drops the saved tabs of every home `gone` says left.
    pub(super) fn drop_parked(&mut self, gone: impl Fn(&Home) -> bool) {
        let before = self.parked.len();
        self.parked.retain(|parked| !gone(&parked.home));
        let dropped = before - self.parked.len();
        if dropped > 0 {
            log::info!("app: {dropped} saved tabs left with their home");
        }
    }
}

#[cfg(test)]
mod tests;
