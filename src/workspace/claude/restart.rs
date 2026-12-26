//! A tab's Claude, or Codex, ended and started again on its session.

use std::time::{Duration, Instant};

use ely_gpui_component::i18n::text;
use gpui::{Context, Window};

use super::super::{Workspace, dialogs::Asking, persist::claude_mode, projects::notice};
use crate::{
    agents::{
        Agent,
        ended::{END, Next, On, Stuck, Try, Wait, sees},
        procs::named,
    },
    projects::{
        Home, TabId,
        claude::{Mode, Watch},
    },
    sessions::{Hooked, Job, Session},
    term::shell::Start,
};

/// How long the line typed has to start its command, OSC 133 C.
const START: Duration = Duration::from_secs(5);

/// How often a restart looks again.
const STEP: Duration = Duration::from_millis(100);

/// How long the shell's editor has to take its line's clearing before the line.
const SETTLE: Duration = Duration::from_millis(150);

/// How long a busy tab's job, read as the strip draws, is trusted.
const SEEN: Duration = Duration::from_secs(2);

mod again;
pub(super) mod args;
mod last;

use again::{first, own};
use args::{CLAUDE, CODEX, Cut, flags, job_of, kept, line, respawned, untyped};

/// Logs what a restart carries over: flag names alone, since a value may be a secret.
fn tell(tab: TabId, agent: Agent, kept: &[String], cut: &Cut) {
    let names = flags(kept);
    log::info!(
        "app: tab {} restarts {} with {names:?}",
        tab.0,
        agent.word()
    );
    for flag in names.iter().filter(|flag| cut.dangerous.contains(flag)) {
        log::info!("app: tab {}'s restart carries {flag}", tab.0);
    }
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

/// The agent a restart of `session`, its shell running `job`, starts again; at its prompt, first the one whose restart failed.
fn agent_of(session: &Session, job: Job) -> Option<Agent> {
    let again = (session.again.as_ref())
        .filter(|again| again.next(None, &session.folder).is_some())
        .map(|again| again.agent);
    match job {
        Job::Agent(agent) => Some(agent),
        Job::Idle if let Some(agent) = again => Some(agent),
        Job::Idle if session.claude.is_some() => Some(Agent::Claude),
        Job::Idle if session.codex.is_some() => Some(Agent::Codex),
        Job::Idle | Job::Other | Job::Hidden => None,
    }
}

/// The cut for `agent`'s arguments.
fn cut(agent: Agent) -> &'static Cut {
    match agent {
        Agent::Claude => &CLAUDE,
        Agent::Codex => &CODEX,
    }
}

/// What one look at a restarting tab did.
enum Turn {
    Gone,
    Wait,
    /// The shell's line was emptied.
    Cleared,
    /// The agent's line was typed: whether the shell had marked a command, and its ends so far.
    Typed(bool, u64),
    Stuck(Stuck),
    Failed(anyhow::Error),
}

/// Why `stuck` stopped a restart, and what to do, in words.
fn words(stuck: &Stuck, cx: &gpui::App) -> anyhow::Error {
    let why = match stuck {
        Stuck::Slow => {
            let seconds = END.as_secs().to_string();
            text(cx, "et.claude.restart_slow", &[("seconds", &seconds)])
        }
        Stuck::Held(program) => text(cx, "et.claude.restart_held", &[("program", program)]),
        Stuck::Runs => text(cx, "et.claude.restart_not_prompt", &[]),
    };
    anyhow::anyhow!("{why}")
}

/// Tells why a restart did not happen.
fn refuse(key: &str, window: &mut Window, cx: &mut gpui::App) {
    let why = text(cx, key, &[]);
    notice(
        "et.claude.restart_failed",
        anyhow::anyhow!("{why}"),
        window,
        cx,
    );
}

impl Workspace {
    /// The agent tab `id`'s menu offers to restart: its own `claude`, or one its integrated shell runs or knows the session of; none past what the system can end.
    pub(in crate::workspace) fn restartable(&self, id: TabId, cx: &gpui::App) -> Option<Agent> {
        let session = self.tabs[self.index(id)?].term()?;
        if direct(session) {
            return cfg!(unix).then_some(Agent::Claude);
        }
        let view = session.terminal.read(cx);
        if !session.reports || !view.integrated() {
            return None;
        }
        // Where no group shows a tab's job, its session alone tells its agent.
        if cfg!(windows) && !session.agent() && session.again.is_none() {
            return None;
        }
        let busy = view.busy();
        let job = match session.job.get() {
            _ if !busy && view.marked() => Job::Idle,
            // What a tab runs is read once in a while, not at each frame.
            Some((done, at, job))
                if done == view.done() && at.elapsed() < SEEN && !(busy && job == Job::Idle) =>
            {
                job
            }
            _ => {
                let job = job_of(view.runs(), view.job().as_ref());
                session.job.set(Some((view.done(), Instant::now(), job)));
                job
            }
        };
        agent_of(session, job)
    }

    /// Restarts tab `id`'s agent, asking first while it works or waits on the user.
    pub fn ask_restart(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let busy = (self.index(id))
            .and_then(|at| self.tabs[at].term())
            .is_some_and(|session| session.at_work(cx));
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
        let Some(session) = self.index(id).and_then(|at| self.tabs[at].term()) else {
            return;
        };
        if session.restarting {
            log::warn!("app: tab {} restarts already", id.0);
            return refuse("et.claude.restart_running", window, cx);
        }
        if direct(session) {
            return self.respawn(id, window, cx);
        }
        let view = session.terminal.read(cx);
        if !session.reports || !view.integrated() {
            log::warn!("app: tab {}'s program has no shell integration", id.0);
            return refuse("et.claude.restart_other", window, cx);
        }
        let found = view.job();
        let from =
            (session.again.as_ref()).and_then(|again| again.next(found.as_ref(), &session.folder));
        let (again, from) = match (session.again.clone(), from) {
            (Some(again), Some(from)) => {
                log::info!("app: tab {}'s restart is tried again, {from:?}", id.0);
                (again, from)
            }
            _ => {
                let job = job_of(view.runs(), found.as_ref());
                let Some(agent) = agent_of(session, job) else {
                    log::warn!("app: tab {} runs {job:?}, no agent to restart", id.0);
                    let key = match job {
                        Job::Idle => "et.claude.restart_none",
                        Job::Hidden => "et.claude.restart_busy",
                        Job::Agent(_) | Job::Other => "et.claude.restart_other",
                    };
                    return refuse(key, window, cx);
                };
                let on = match agent {
                    Agent::Claude => Some(On::Last),
                    Agent::Codex => args::codex_on(own(agent, found.as_ref())),
                };
                let again = first(agent, on, &session.folder, found.as_ref());
                let from = again.group.map_or(Try::Look, Try::End);
                (again, from)
            }
        };
        let agent = again.agent;
        let again = self.settled(id, again, from, cx);
        let Some(on) = again.on.clone() else {
            log::warn!("app: tab {}'s Codex session is not known", id.0);
            self.keep(id, Some(again));
            let why = text(cx, "et.codex.restart_unsure", &[]);
            return self.failed(id, anyhow::anyhow!("{why}"), cx);
        };
        let kept = again.kept.clone();
        tell(id, agent, &kept, cut(agent));
        log::info!("app: tab {} starts {} on {on:?}", id.0, agent.word());
        if let Some(flag) = untyped(&kept, |word| view.takes(word)) {
            log::warn!("app: tab {}'s shell cannot take {flag}'s value typed", id.0);
            let why = text(cx, "et.claude.restart_flag", &[("flag", &flag)]);
            let why = anyhow::anyhow!("{why}");
            return notice("et.claude.restart_failed", why, window, cx);
        }
        let shell = session.shell.clone();
        let (group, asked) = match from {
            Try::End(group) => (Some(group), view.terminate(group)),
            Try::Look => (None, Ok(())),
        };
        self.keep(id, Some(again));
        if let Err(error) = asked {
            return self.failed(id, error, cx);
        }
        self.restarting(id, true);
        cx.spawn_in(window, async move |this, cx| {
            let typed = async {
                let since = Instant::now();
                let mut wait = Wait::new(since);
                // The line to type, once the shell's own is emptied.
                let mut ready: Option<Vec<String>> = None;
                let (marked, done) = loop {
                    let pause = if ready.is_some() { SETTLE } else { STEP };
                    cx.background_executor().timer(pause).await;
                    let turn = this.update(cx, |this, cx| {
                        this.look(id, group, &mut wait, ready.as_deref(), cx)
                    });
                    let error = match turn.unwrap_or(Turn::Gone) {
                        Turn::Gone => {
                            return log::info!("app: tab {} closed while its agent ended", id.0);
                        }
                        Turn::Wait => {
                            ready = None;
                            continue;
                        }
                        Turn::Cleared => {
                            log::info!(
                                "app: tab {}'s shell reads after {:?}",
                                id.0,
                                since.elapsed()
                            );
                            let (shell, which) = (shell.clone(), on.clone());
                            // Claude writes its last turn as it ends, so its transcript is read now.
                            let mode = cx.background_executor().spawn(async move {
                                match which {
                                    On::Id(held) if agent == Agent::Claude => {
                                        claude_mode(&shell, &held)
                                    }
                                    _ => Mode::Resume,
                                }
                            });
                            let mode = mode.await;
                            ready = Some(line(agent, &on, mode, kept.clone()));
                            continue;
                        }
                        Turn::Typed(marked, done) => break (marked, done),
                        Turn::Stuck(stuck) => {
                            log::warn!("app: tab {}'s shell does not read: {stuck:?}", id.0);
                            match cx.update(|_, cx| words(&stuck, cx)) {
                                Ok(error) => error,
                                Err(_) => return,
                            }
                        }
                        Turn::Failed(error) => error,
                    };
                    let _ = this.update(cx, |this, cx| this.failed(id, error, cx));
                    return;
                };
                let _ = this.update(cx, |this, _| this.keep(id, None));
                let On::Id(session_id) = on else {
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
            };
            typed.await;
            let _ = this.update(cx, |this, _| this.restarting(id, false));
        })
        .detach();
    }

    /// One look at tab `id`, its agent of `group` asked to end: only while its shell reads is its line emptied, or `ready` typed once it was.
    fn look(
        &self,
        id: TabId,
        group: Option<i32>,
        wait: &mut Wait,
        ready: Option<&[String]>,
        cx: &gpui::App,
    ) -> Turn {
        let Some(session) = self.index(id).and_then(|at| self.tabs[at].term()) else {
            return Turn::Gone;
        };
        let view = session.terminal.read(cx);
        let sees = sees(group, view.job().as_ref(), view.runs(), view.reads_keys());
        match (wait.next(sees, Instant::now()), ready) {
            (Next::Wait, _) => Turn::Wait,
            (Next::Stop(stuck), _) => Turn::Stuck(stuck),
            (Next::Type, None) => {
                view.leave_alternate();
                view.clear_line();
                Turn::Cleared
            }
            (Next::Type, Some(line)) => {
                let (marked, done) = (view.marked(), view.done());
                match view.type_line(line) {
                    Ok(()) => Turn::Typed(marked, done),
                    Err(error) => Turn::Failed(error),
                }
            }
        }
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

    /// Where a tab goes to stand `index`th among `home`'s saved tabs.
    fn place_in(&self, home: &Home, index: usize) -> usize {
        let places: Vec<usize> = (0..self.tabs.len())
            .filter(|&at| {
                let tab = &self.tabs[at];
                &tab.home == home && tab.kept()
            })
            .collect();
        match places.get(index) {
            Some(&at) => at,
            None => places.last().map_or(self.tabs.len(), |last| last + 1),
        }
    }

    /// Tab `id`'s own `claude` ends, and a tab of it resuming its session takes its place.
    fn respawn(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.index(id) else {
            return;
        };
        let home = self.tabs[at].home.clone();
        let shown = self.current_id() == Some(id);
        let led = self.shown.get(&home) == Some(id);
        let Some(session) = self.tabs[at].term() else {
            return;
        };
        let session_id = session.claude.clone();
        let (shell, name) = (session.shell.clone(), session.name.clone());
        let folder = (session.agent_folder.clone()).unwrap_or_else(|| session.folder.clone());
        let args = session.args.clone();
        tell(id, Agent::Claude, &kept(&args, &CLAUDE), &CLAUDE);
        let view = session.terminal.read(cx);
        let Ok(group) = i32::try_from(view.pid()) else {
            return log::error!("app: tab {}'s program has no process group", id.0);
        };
        log::info!("app: tab {} respawns {shell} in {}", id.0, folder.display());
        if let Err(error) = view.terminate(group) {
            return self.failed(id, error, cx);
        }
        self.restarting(id, true);
        cx.spawn_in(window, async move |this, cx| {
            let since = Instant::now();
            // Its program's end closes the tab.
            while this
                .update(cx, |this, _| this.index(id).is_some())
                .unwrap_or(false)
            {
                if since.elapsed() >= END {
                    log::warn!("app: tab {}'s claude did not end in {END:?}", id.0);
                    let _ = this.update(cx, |this, cx| {
                        let why = words(&Stuck::Slow, cx);
                        this.failed(id, why, cx);
                    });
                    return;
                }
                cx.background_executor().timer(STEP).await;
            }
            let (held, program) = (session_id.clone(), shell.clone());
            // Claude writes its last turn as it ends, so its transcript is read now.
            let mode = cx.background_executor().spawn(async move {
                held.map_or(Mode::Resume, |held| claude_mode(&program, &held))
            });
            let args = respawned(&args, session_id.as_deref(), mode.await);
            let _ = this.update_in(cx, |this, window, cx| {
                // Where its end left it, as tabs may have moved since the restart began.
                let ended = this.end_place(id);
                let home = ended.as_ref().map_or(home, |(home, _)| home.clone());
                let program = (shell.as_str(), args);
                let place = (home.clone(), None);
                let new = match this.begin(program, Start::In(folder), place, None, window, cx) {
                    Ok(new) => new,
                    Err(error) => return notice("et.claude.restart_failed", error, window, cx),
                };
                this.take_end(id);
                let tab = this.tabs.pop().expect("the tab just added");
                let to = match ended {
                    Some((_, index)) => this.place_in(&home, index),
                    None => at.min(this.tabs.len()),
                };
                this.tabs.insert(to, tab);
                if let Some(session) = this.index(new).and_then(|at| this.tabs[at].term_mut()) {
                    (session.name, session.claude) = (name, session_id);
                }
                log::info!("app: tab {} takes tab {}'s place", new.0, id.0);
                if shown {
                    this.show(new, window, cx);
                } else if led && this.selected != home {
                    this.shown.shows(&home, new);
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
