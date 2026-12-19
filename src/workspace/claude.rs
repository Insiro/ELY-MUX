//! Agent tabs: a shell whose integration starts `claude` at its first prompt, by id, or `codex`, afresh or by id.

mod agents;
mod found;
mod restart;

use std::{path::Path, time::Duration};

use ely_gpui_component::i18n::text;
use gpui::{App, ClipboardItem, Context, Window};

use super::{
    Workspace,
    dialogs::Asking,
    folder::said,
    projects::notice,
    session::{Gone, set_shell},
};
use crate::{
    agents::Agent,
    projects::{
        Home, TabId,
        claude::{self, End, Heard, KEY, Mode, Watch},
    },
    term::{Launch, shell},
};

/// How long a Claude tab waits, from its first prompt, for Claude's command to start.
const START: Duration = Duration::from_secs(20);

/// How a Claude tab hears Claude.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hearing {
    /// cmd marks no command, so Claude's end goes unheard.
    Blind,
    Marks,
    /// fish runs Claude's line at `KEY`, sent once its first prompt reads, so it waits for fish's own questions to the terminal.
    Key,
}

/// Hands `launch`'s shell Claude's id and the prelude; refuses a shell whose integration cannot start it.
pub(super) fn ready(
    launch: &mut Launch,
    id: &str,
    mode: Mode,
    prelude: &str,
    cx: &App,
) -> anyhow::Result<Hearing> {
    match mode {
        Mode::CodexNew => anyhow::ensure!(id.is_empty(), "claude: a fresh Codex takes no id"),
        _ => anyhow::ensure!(claude::valid(id), "claude: {id:?} is no session id"),
    }
    let program = match &launch.program {
        Some((program, _)) => program.clone(),
        None => shell::default_shell()?,
    };
    let name = Path::new(&program)
        .file_name()
        .map_or(program.clone(), |name| name.to_string_lossy().into_owned());
    if !launch.reports {
        let why = text(cx, "et.claude.unsupported", &[("shell", &name)]);
        anyhow::bail!("{why}");
    }
    let mut names = vec!["ELY_CLAUDE", "ELY_MUX_AGENT"];
    launch
        .env
        .push(("ELY_CLAUDE".into(), claude::env(id, mode)));
    // Stays for the user's rc files and the agent's own shells: the integration never unsets it.
    let agent = match mode {
        Mode::New | Mode::Resume => Agent::Claude,
        Mode::Codex | Mode::CodexNew => Agent::Codex,
    };
    launch
        .env
        .push(("ELY_MUX_AGENT".into(), agent.word().into()));
    if !prelude.is_empty() {
        names.push("ELY_CLAUDE_PRELUDE");
        launch
            .env
            .push(("ELY_CLAUDE_PRELUDE".into(), prelude.to_string()));
    }
    // WSL hands a Windows variable to the distribution only as WSLENV names it.
    if let Some((_, shared)) = launch.env.iter_mut().find(|(name, _)| name == "WSLENV") {
        for name in names {
            shared.push(':');
            shared.push_str(name);
        }
    }
    log::info!("claude: a tab starts {}", claude::env(id, mode));
    // cmd has no prompt hook: it runs Claude as its own command, and no mark tells its end.
    #[cfg(windows)]
    if launch.quote == crate::term::Quote::Cmd {
        let command = claude::cmd_line(id, mode, prelude)?;
        if let Some((_, args)) = launch.program.as_mut() {
            *args = vec!["/k".into(), command];
        }
        return Ok(Hearing::Blind);
    }
    let fish = Path::new(&name)
        .file_stem()
        .is_some_and(|stem| stem == "fish");
    Ok(if fish { Hearing::Key } else { Hearing::Marks })
}

impl Workspace {
    /// A tab of `agent` in the set shell in `home`, else the selected one, where a new tab starts; a failure is told.
    pub fn new_agent(
        &mut self,
        agent: Agent,
        home: Option<Home>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(home) = home {
            self.select_home(home, window, cx);
        }
        let mut gone = Gone::new();
        let Some(start) = self.start_in(&mut gone, window, cx) else {
            return;
        };
        let shell = set_shell(&mut gone, cx);
        said(gone, window, cx);
        let place = (self.selected.clone(), None);
        // A fresh Codex names its id only through its hook.
        if agent == Agent::Codex && crate::agents::Hooks::spool(cx).is_none() {
            log::warn!("app: no fresh Codex tab while Codex's sessions go untracked");
            let why = text(cx, "et.codex.untracked", &[]);
            return notice("et.codex.failed", anyhow::anyhow!("{why}"), window, cx);
        }
        let (claude, failed) = match agent {
            Agent::Claude => ((claude::new_id(), Mode::New), "et.claude.failed"),
            Agent::Codex => ((String::new(), Mode::CodexNew), "et.codex.failed"),
        };
        log::info!("app: a new {} tab", agent.word());
        if let Err(error) = self.open((&shell, Vec::new()), start, place, Some(claude), window, cx)
        {
            notice(failed, error, window, cx);
        }
    }

    /// Closes tab `id`, asking first while Claude runs in it or its document holds unsaved edits.
    pub fn ask_close(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let dirty = (self.index(id))
            .and_then(|at| self.tabs[at].doc())
            .is_some_and(|doc| doc.read(cx).dirty());
        if dirty {
            log::debug!("app: tab {} holds unsaved edits, so closing asks", id.0);
            self.asking = Some(Asking::CloseDoc { id });
            cx.notify();
            return;
        }
        let running = self
            .index(id)
            .and_then(|at| self.tabs[at].term())
            .is_some_and(|session| session.agent() || session.watch.owns());
        if running {
            log::debug!("app: tab {} runs an agent, so closing asks", id.0);
            self.asking = Some(Asking::CloseClaude { id });
            cx.notify();
        } else {
            self.close(id, window, cx);
        }
    }

    /// Copies tab `id`'s Claude session id.
    pub fn copy_claude(&self, id: TabId, cx: &mut App) {
        let claude = self
            .index(id)
            .and_then(|at| self.tabs[at].term()?.claude.clone());
        match claude {
            Some(claude) => {
                log::info!("app: copied Claude session {claude}");
                cx.write_to_clipboard(ClipboardItem::new_string(claude));
            }
            None => log::error!("app: tab {} runs no Claude to copy", id.0),
        }
    }

    /// Tab `index`'s terminal heard `mark`; Claude's end, or word that it does not start, drops its id, so the tab is a shell again.
    pub(super) fn claude_marked(
        &mut self,
        index: usize,
        mark: Heard,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = self.tabs[index].id;
        let Some(session) = self.tabs[index].term_mut() else {
            return;
        };
        if !session.watch.listening() {
            return;
        }
        let held = session.claude.clone().or_else(|| session.codex.clone());
        let before = session.watch;
        let end = session.watch.hear(mark);
        if mark == Heard::Input && std::mem::take(&mut session.keyed) {
            log::info!("app: tab {}'s fish reads; Claude's key goes", tab.0);
            let terminal = session.terminal.clone();
            terminal.update(cx, |view, _| view.type_bytes(KEY.as_bytes()));
        }
        if !before.prompted() && self.tabs[index].term().is_some_and(|s| s.watch.prompted()) {
            self.time_claude((tab, held), window, cx);
        }
        match end {
            Some(End::Exited) => log::info!("app: Claude in tab {} ended, {mark:?}", tab.0),
            Some(End::Skipped) => log::warn!("app: Claude in tab {} did not start", tab.0),
            None => return,
        }
        self.drop_claude(index, cx);
    }

    /// Tab `index` runs Claude no more.
    fn drop_claude(&mut self, index: usize, cx: &mut Context<Self>) {
        let tab = self.tabs[index].id;
        let Some(session) = self.tabs[index].term_mut() else {
            return;
        };
        if let Some(id) = session.claude.take() {
            log::info!("app: tab {} forgets Claude {id}", tab.0);
        }
        if let Some(id) = session.codex.take() {
            log::info!("app: tab {} forgets Codex {id}", tab.0);
        }
        (session.hooked, session.agent_folder) = (Default::default(), None);
        session.source = Default::default();
        session.watch = Watch::Ended(std::time::Instant::now());
        let terminal = session.terminal.clone();
        terminal.update(cx, |view, _| view.watch_marks(false));
        self.dirty(cx);
        cx.notify();
    }

    /// Tab `id` runs Claude, or Codex as `mode` says, by id `claude`, heard as `hearing` says.
    pub(super) fn watch_claude(
        &mut self,
        (id, claude): (TabId, String),
        mode: Mode,
        hearing: Hearing,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.index(id) else {
            return;
        };
        let Some(session) = self.tabs[index].term_mut() else {
            return;
        };
        match mode {
            Mode::Codex => session.codex = Some(claude),
            Mode::New | Mode::Resume => session.claude = Some(claude),
            // Its hook names it, as one typed.
            Mode::CodexNew => {}
        }
        let watched = hearing != Hearing::Blind;
        session.watch = if watched {
            Watch::Starting
        } else {
            Watch::Blind
        };
        session.keyed = hearing == Hearing::Key;
        let terminal = session.terminal.clone();
        terminal.update(cx, |view, _| view.watch_marks(watched));
    }

    /// Tells and forgets tab `id`'s agent, held as `held`, if its command has not started 20 s after the shell's first prompt: a slow rc or a cold WSL counts not.
    fn time_claude(
        &mut self,
        (id, held): (TabId, Option<String>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(START).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(index) = this.index(id) else {
                    return;
                };
                let Some(session) = this.tabs[index].term() else {
                    return;
                };
                // A hook that moved the id meanwhile says the agent runs.
                let now = session.claude.as_ref().or(session.codex.as_ref());
                if now != held.as_ref() || !session.watch.waiting() {
                    return;
                }
                log::warn!("app: the agent in tab {} did not start in {START:?}", id.0);
                this.drop_claude(index, cx);
                let why = text(cx, "et.claude.not_started_body", &[]);
                notice(
                    "et.claude.not_started",
                    anyhow::anyhow!("{why}"),
                    window,
                    cx,
                );
            });
        })
        .detach();
    }
}
