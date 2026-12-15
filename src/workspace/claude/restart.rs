//! A tab's Claude, or Codex, ended and started again on its session.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use ely_gpui_component::i18n::text;
use gpui::{Context, Window};

use super::super::{Workspace, dialogs::Asking, projects::notice};
use crate::{
    agents::Agent,
    projects::{TabId, claude::Watch},
    sessions::{Hooked, Need, Session},
    term::shell::Start,
};

/// How long the agent has to end once asked.
const END: Duration = Duration::from_secs(10);

/// How long the line typed has to start its command, OSC 133 C.
const START: Duration = Duration::from_secs(5);

/// How often a restart looks again.
const STEP: Duration = Duration::from_millis(100);

/// The programs that run an agent's script.
const RUNTIMES: [&str; 2] = ["node", "bun"];

/// Claude's flags a restart keeps, each with a value.
const VALUED: [&str; 2] = ["--model", "--permission-mode"];

/// Claude's flags a restart keeps alone.
const BARE: [&str; 1] = ["--dangerously-skip-permissions"];

/// Whether `arg` names a program called `name`.
fn named(arg: &str, name: &str) -> bool {
    Path::new(arg).file_name().is_some_and(|file| file == name)
}

/// Where `agent`'s own arguments start in a job's: past its program, run itself or by node or bun.
pub(in crate::workspace) fn agent_at(args: &[String], agent: Agent) -> Option<usize> {
    match args {
        [first, ..] if named(first, agent.word()) => Some(1),
        [first, second, ..]
            if RUNTIMES.iter().any(|runtime| named(first, runtime))
                && named(second, agent.word()) =>
        {
            Some(2)
        }
        _ => None,
    }
}

/// The model and permission flags among Claude's `args`.
pub(in crate::workspace) fn kept(args: &[String]) -> Vec<String> {
    let mut kept = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if BARE.contains(&arg.as_str()) {
            kept.push(arg.clone());
        } else if VALUED.contains(&arg.as_str()) {
            if let Some(value) = args.next() {
                kept.extend([arg.clone(), value.clone()]);
            }
        } else if VALUED
            .iter()
            .any(|flag| arg.starts_with(&format!("{flag}=")))
        {
            kept.push(arg.clone());
        }
    }
    kept
}

/// What a restart runs: Claude resuming `id`, else the folder's last session, or Codex resuming `id`.
pub(in crate::workspace) fn line(agent: Agent, id: Option<&str>, kept: Vec<String>) -> Vec<String> {
    let words = |words: &[&str]| {
        words
            .iter()
            .map(|word| word.to_string())
            .collect::<Vec<_>>()
    };
    match (agent, id) {
        (Agent::Claude, id) => {
            let mut line = words(&["claude"]);
            line.extend(kept);
            match id {
                Some(id) => line.extend(words(&["--resume", id])),
                None => line.push("--continue".into()),
            }
            line
        }
        (Agent::Codex, Some(id)) => words(&["codex", "-c", "tui.resume_cwd=current", "resume", id]),
        (Agent::Codex, None) => words(&["codex", "resume", "--last"]),
    }
}

/// A tab's own `claude` arguments again, resuming `id`, else continuing: those that named a session go.
pub(in crate::workspace) fn respawned(args: &[String], id: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--continue" | "-c" => {}
            "--session-id" => {
                args.next();
            }
            // Its value is optional: without one Claude opens its picker.
            "--resume" | "-r" => {
                args.next_if(|next| !next.starts_with('-'));
            }
            _ if arg.starts_with("--resume=") || arg.starts_with("--session-id=") => {}
            _ => out.push(arg.clone()),
        }
    }
    match id {
        Some(id) => out.extend(["--resume".to_string(), id.to_string()]),
        None => out.push("--continue".into()),
    }
    out
}

/// Whether `session`'s program is `claude` itself, with no shell around it.
fn direct(session: &Session) -> bool {
    named(&session.shell, "claude")
}

/// The session id `session` holds for `agent`.
fn held(session: &Session, agent: Agent) -> Option<String> {
    match agent {
        Agent::Claude => session.claude.clone(),
        Agent::Codex => session.codex.clone(),
    }
}

impl Workspace {
    /// The agent tab `id`'s menu offers to restart: one whose session it knows, its own `claude`, or a `claude` its shell runs.
    pub(in crate::workspace) fn restartable(&self, id: TabId, cx: &gpui::App) -> Option<Agent> {
        let session = self.tabs[self.index(id)?].term()?;
        if session.claude.is_some() || direct(session) {
            return Some(Agent::Claude);
        }
        if session.codex.is_some() {
            return Some(Agent::Codex);
        }
        let view = session.terminal.read(cx);
        // Only a busy shell's job is read, so an idle tab costs nothing as the strip draws.
        let (_, args) = view.job().filter(|_| view.busy())?;
        agent_at(&args, Agent::Claude).map(|_| Agent::Claude)
    }

    /// Restarts tab `id`'s agent, asking first while it works or waits on the user.
    pub fn ask_restart(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let busy = (self.index(id))
            .and_then(|at| self.tabs[at].term())
            .is_some_and(|session| matches!(session.need(), Need::Working | Need::Waiting));
        if busy {
            log::debug!("app: tab {}'s agent works, so its restart asks", id.0);
            self.asking = Some(Asking::Restart { id });
            cx.notify();
            return;
        }
        self.restart(id, window, cx);
    }

    /// Ends tab `id`'s agent and starts it again on its session, in the same tab; a failure is told.
    pub(in crate::workspace) fn restart(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(agent) = self.restartable(id, cx) else {
            let why = text(cx, "et.claude.restart_none", &[]);
            return notice(
                "et.claude.restart_failed",
                anyhow::anyhow!("{why}"),
                window,
                cx,
            );
        };
        let Some(session) = self.index(id).and_then(|at| self.tabs[at].term()) else {
            return;
        };
        let session_id = held(session, agent);
        if direct(session) {
            return self.respawn(id, session_id, window, cx);
        }
        let view = session.terminal.read(cx);
        let job = view.job();
        let args = job
            .as_ref()
            .map(|(_, args)| args.as_slice())
            .unwrap_or_default();
        let at = agent_at(args, agent);
        // A job of another program is the user's: it is never ended for the agent.
        if job.is_some() && at.is_none() {
            log::warn!("app: tab {} runs {args:?}, not {}", id.0, agent.word());
            let why = text(cx, "et.claude.restart_other", &[]);
            return notice(
                "et.claude.restart_failed",
                anyhow::anyhow!("{why}"),
                window,
                cx,
            );
        }
        // Windows shows no job to end, so a command still running is left to the user.
        if job.is_none() && view.busy() {
            log::warn!("app: tab {}'s shell runs a command no group names", id.0);
            let why = text(cx, "et.claude.restart_busy", &[]);
            let error = anyhow::anyhow!("{why}");
            return notice("et.claude.restart_failed", error, window, cx);
        }
        let flags = match (agent, at) {
            (Agent::Claude, Some(at)) => kept(&args[at..]),
            _ => Vec::new(),
        };
        if session_id.is_none() {
            log::warn!(
                "app: tab {} knows no session id; {} continues its folder's last",
                id.0,
                agent.word()
            );
        }
        let line = line(agent, session_id.as_deref(), flags);
        log::info!("app: tab {} restarts {} as {line:?}", id.0, agent.word());
        if let Some((group, _)) = job
            && let Err(error) = view.terminate(group)
        {
            return notice("et.claude.restart_failed", error, window, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            let since = Instant::now();
            loop {
                cx.background_executor().timer(STEP).await;
                let Ok(state) = this.update(cx, |this, cx| {
                    let session = this.index(id).and_then(|at| this.tabs[at].term())?;
                    let view = session.terminal.read(cx);
                    // The shell holds the terminal again and marked the job's end.
                    Some(view.job().is_none() && !view.busy())
                }) else {
                    return;
                };
                match state {
                    None => return log::info!("app: tab {} closed while its agent ended", id.0),
                    Some(true) => break,
                    Some(false) if since.elapsed() < END => {}
                    Some(false) => {
                        let _ = this.update_in(cx, |_, window, cx| {
                            let seconds = END.as_secs().to_string();
                            let why = text(cx, "et.claude.restart_slow", &[("seconds", &seconds)]);
                            notice(
                                "et.claude.restart_failed",
                                anyhow::anyhow!("{why}"),
                                window,
                                cx,
                            );
                        });
                        return;
                    }
                }
            }
            log::info!("app: tab {}'s agent ended in {:?}", id.0, since.elapsed());
            let typed = this.update_in(cx, |this, window, cx| {
                let session = this.index(id).and_then(|at| this.tabs[at].term())?;
                let view = session.terminal.read(cx);
                let before = (view.marked(), view.done());
                if let Err(error) = view.type_line(&line) {
                    notice("et.claude.restart_failed", error, window, cx);
                    return None;
                }
                Some(before)
            });
            let Ok(Some((marked, done))) = typed else {
                return;
            };
            let Some(session_id) = session_id else {
                return;
            };
            // A shell that marks commands' starts gets the agent's watch at its C; one that does not keeps it until a D past this one.
            let since = Instant::now();
            while marked && since.elapsed() < START {
                cx.background_executor().timer(STEP).await;
                let busy = this.update(cx, |this, cx| {
                    let session = this.index(id).and_then(|at| this.tabs[at].term())?;
                    Some(session.terminal.read(cx).busy())
                });
                match busy {
                    Ok(Some(true)) => break,
                    Ok(Some(false)) => {}
                    _ => return,
                }
            }
            let _ = this.update(cx, |this, cx| this.rearm(id, agent, session_id, done, cx));
        })
        .detach();
    }

    /// Tab `id` runs `agent`'s session `session_id` again, its watch on the command running, else kept past `done` ends.
    fn rearm(
        &mut self,
        id: TabId,
        agent: Agent,
        session_id: String,
        done: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.index(id).and_then(|at| self.tabs[at].term_mut()) else {
            return;
        };
        let busy = session.terminal.read(cx).busy();
        log::info!(
            "app: tab {} runs {} {session_id} again, its command marked {busy}",
            id.0,
            agent.word()
        );
        (session.claude, session.codex) = match agent {
            Agent::Claude => (Some(session_id), None),
            Agent::Codex => (None, Some(session_id)),
        };
        (session.hooked, session.watch) = match busy {
            true => (Hooked::No, Watch::Running),
            false => (Hooked::Kept(done), Watch::Off),
        };
        let terminal = session.terminal.clone();
        terminal.update(cx, |view, _| view.watch_marks(busy));
        self.dirty(cx);
        cx.notify();
    }

    /// Tab `id`'s own `claude` ends, and a tab of it resuming `session_id` takes its place.
    fn respawn(
        &mut self,
        id: TabId,
        session_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.index(id) else {
            return;
        };
        let (tab, shown) = (&self.tabs[at], self.current_id() == Some(id));
        let Some(session) = tab.term() else {
            return;
        };
        let home = tab.home.clone();
        let (shell, name) = (session.shell.clone(), session.name.clone());
        let folder = session
            .agent_folder
            .clone()
            .unwrap_or_else(|| session.folder.clone());
        let args = respawned(&session.args, session_id.as_deref());
        let view = session.terminal.read(cx);
        let Ok(group) = i32::try_from(view.pid()) else {
            return log::error!("app: tab {}'s program has no process group", id.0);
        };
        log::info!(
            "app: tab {} respawns {shell} with {args:?} in {}",
            id.0,
            folder.display()
        );
        if let Err(error) = view.terminate(group) {
            return notice("et.claude.restart_failed", error, window, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            let since = Instant::now();
            // Its program's end closes the tab.
            while this
                .update(cx, |this, _| this.index(id).is_some())
                .unwrap_or(false)
            {
                if since.elapsed() >= END {
                    let _ = this.update_in(cx, |_, window, cx| {
                        let seconds = END.as_secs().to_string();
                        let why = text(cx, "et.claude.restart_slow", &[("seconds", &seconds)]);
                        notice(
                            "et.claude.restart_failed",
                            anyhow::anyhow!("{why}"),
                            window,
                            cx,
                        );
                    });
                    return;
                }
                cx.background_executor().timer(STEP).await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let program = (shell.as_str(), args);
                let place = (home, None);
                let new = match this.begin(program, Start::In(folder), place, None, window, cx) {
                    Ok(new) => new,
                    Err(error) => return notice("et.claude.restart_failed", error, window, cx),
                };
                let tab = this.tabs.pop().expect("the tab just added");
                this.tabs.insert(at.min(this.tabs.len()), tab);
                if let Some(session) = this.index(new).and_then(|at| this.tabs[at].term_mut()) {
                    (session.name, session.claude) = (name, session_id);
                }
                log::info!("app: tab {} takes tab {}'s place", new.0, id.0);
                if shown {
                    this.show(new, window, cx);
                }
                this.dirty(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests;
