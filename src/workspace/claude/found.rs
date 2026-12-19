//! Each tab's Claude or Codex found without a hook, every second: the agent among its processes, the session Claude's file names, and the Codex turn its Enter just sent.

use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use gpui::Context;

use super::super::Workspace;
use super::agents::{forgets_found, hand};
use crate::{
    agents::{
        Agent, Started, claude_pid,
        claude_pid::Live,
        install,
        pair::{Candidate, Pairing, pair},
        procs::Running,
        rollouts::{Rollouts, Turn},
    },
    sessions::{Hooked, Session, Source},
};

/// How often the tabs are scanned.
const EVERY: Duration = Duration::from_secs(1);
/// Why a found start started, as a hook's `source` would say.
const FOUND: &str = "found";

/// What a scan needs of a tab, read on the main thread.
struct Seen {
    tab: u64,
    folder: PathBuf,
    entered: Option<SystemTime>,
    /// The Codex session it holds, which its own turns keep.
    codex: Option<String>,
    #[cfg(windows)]
    shell: u32,
    #[cfg(unix)]
    job: Option<(i32, Vec<String>)>,
}

/// What a scan found in a tab: its agents, and the session Claude names.
struct Found {
    tab: u64,
    running: Vec<Running>,
    claude: Option<Live>,
}

/// One scan: every tab whose processes read, and each Codex turn with the tab it pairs with.
struct Scan {
    tabs: Vec<Found>,
    turns: Vec<(u64, Turn)>,
}

/// The agents under each tab, or none read when the process list does not read.
fn running(seen: &[Seen]) -> Option<Vec<Vec<Running>>> {
    #[cfg(windows)]
    {
        use crate::term::procs;
        let processes = procs::processes()
            .inspect_err(|error| log::debug!("agents: the processes do not read: {error}"))
            .ok()?;
        let args = |pid: u32| procs::launch(pid).map(|(args, _)| args).unwrap_or_default();
        Some(
            seen.iter()
                .map(|tab| crate::agents::procs::under(&processes, &args, tab.shell))
                .collect(),
        )
    }
    #[cfg(unix)]
    Some(
        seen.iter()
            .map(|tab| crate::agents::procs::of_job(tab.job.as_ref()))
            .collect(),
    )
}

/// Scans the tabs `seen`, Claude's folder `claude` and Codex's rollouts.
fn scan(seen: &[Seen], claude: Option<&Path>, rollouts: Option<&mut Rollouts>) -> Scan {
    let turns = rollouts.map(Rollouts::scan).unwrap_or_default();
    let Some(running) = running(seen) else {
        return Scan {
            tabs: Vec::new(),
            turns: Vec::new(),
        };
    };
    let tabs: Vec<Found> = seen
        .iter()
        .zip(running)
        .map(|(tab, running)| {
            let pids: Vec<u32> = running
                .iter()
                .filter(|run| run.agent == Agent::Claude)
                .flat_map(|run| run.pids.iter().copied())
                .collect();
            let claude = claude
                .zip(Some(pids))
                .and_then(|(dir, pids)| claude_pid::find(dir, &pids));
            Found {
                tab: tab.tab,
                running,
                claude,
            }
        })
        .collect();
    let codex = |tab: &Seen| {
        let found = tabs.iter().find(|found| found.tab == tab.tab);
        found.is_some_and(|found| found.running.iter().any(|run| run.agent == Agent::Codex))
    };
    let candidates: Vec<(Candidate, &Seen)> = seen
        .iter()
        .map(|tab| {
            let candidate = Candidate {
                pane: tab.tab.to_string(),
                folder: tab.folder.clone(),
                codex: codex(tab),
                entered: tab.entered,
            };
            (candidate, tab)
        })
        .collect();
    let mut paired = Vec::new();
    for turn in turns {
        // A tab running the session already keeps it, whoever else just pressed Enter.
        let holder = candidates
            .iter()
            .any(|(candidate, tab)| candidate.codex && tab.codex.as_deref() == Some(&turn.id));
        if holder {
            continue;
        }
        let list: Vec<Candidate> = candidates
            .iter()
            .map(|(candidate, _)| candidate.clone())
            .collect();
        match pair(&turn, &list) {
            Pairing::Tab(tab) => paired.extend(tab.parse().ok().map(|tab| (tab, turn))),
            Pairing::Ambiguous(count) => log::info!(
                "agents: a Codex turn in {} fits {count} tabs; none takes it",
                turn.cwd.display()
            ),
            Pairing::None => {}
        }
    }
    Scan {
        tabs,
        turns: paired,
    }
}

/// The agent `session` holds, if any.
fn holds(session: &Session) -> Option<Agent> {
    match (&session.claude, &session.codex) {
        (Some(_), _) => Some(Agent::Claude),
        (None, Some(_)) => Some(Agent::Codex),
        (None, None) => None,
    }
}

impl Workspace {
    /// Scans the tabs off the main thread every second, while the window lives.
    pub(in crate::workspace) fn find_agents(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let homes = async { (install::claude_home(), install::codex_home()) };
            let (claude, codex) = cx.background_executor().spawn(homes).await;
            let mut rollouts = codex.map(Rollouts::new);
            loop {
                cx.background_executor().timer(EVERY).await;
                let Ok(seen) = this.update(cx, |this, cx| this.seen(cx)) else {
                    break;
                };
                let claude = claude.clone();
                let mut kept = rollouts.take();
                let read = async move {
                    let scan = scan(&seen, claude.as_deref(), kept.as_mut());
                    (scan, kept)
                };
                let (scan, kept) = cx.background_executor().spawn(read).await;
                rollouts = kept;
                if this
                    .update(cx, |this, cx| this.agents_found(scan, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// What a scan needs of each terminal tab not restarting its agent.
    fn seen(&self, cx: &mut Context<Self>) -> Vec<Seen> {
        self.tabs
            .iter()
            .filter_map(|tab| Some((tab.id, tab.term()?)))
            .filter(|(_, session)| !session.restarting)
            .map(|(id, session)| {
                let view = session.terminal.read(cx);
                Seen {
                    tab: id.0,
                    folder: session.folder.clone(),
                    entered: view.entered(),
                    codex: session.codex.clone(),
                    #[cfg(windows)]
                    shell: view.pid(),
                    #[cfg(unix)]
                    job: view.job(),
                }
            })
            .collect()
    }

    /// Hands each tab the agent a scan found, and forgets one a scan found once it no longer runs.
    fn agents_found(&mut self, scan: Scan, cx: &mut Context<Self>) {
        let mut changed = false;
        let Scan { tabs, mut turns } = scan;
        for found in tabs {
            let Some(index) = self.tabs.iter().position(|tab| tab.id.0 == found.tab) else {
                continue;
            };
            let Some(session) = self.tabs[index].term_mut() else {
                continue;
            };
            if session.restarting {
                continue;
            }
            let view = session.terminal.read(cx);
            let marks = (view.marked(), view.done());
            let mut started: Vec<Started> = Vec::new();
            if let Some(live) = found.claude {
                started.push(Started {
                    pane: session.pane.clone(),
                    agent: Agent::Claude,
                    id: live.id,
                    cwd: live.cwd,
                    source: FOUND.into(),
                });
            }
            for (_, turn) in turns.extract_if(.., |(tab, _)| *tab == found.tab) {
                started.push(Started {
                    pane: session.pane.clone(),
                    agent: Agent::Codex,
                    id: turn.id,
                    cwd: Some(turn.cwd),
                    source: FOUND.into(),
                });
            }
            for started in started {
                changed |= hand(session, found.tab, started, marks, Source::Found);
            }
            let gone = holds(session)
                .is_some_and(|agent| !found.running.iter().any(|run| run.agent == agent));
            if gone && forgets_found(session.source) && !session.watch.owns() {
                log::info!(
                    "app: tab {} runs no agent a scan found; it is forgotten",
                    found.tab
                );
                (session.claude, session.codex) = (None, None);
                (session.hooked, session.agent_folder) = (Hooked::No, None);
                session.source = Source::None;
                changed = true;
            }
        }
        if changed {
            self.dirty(cx);
            cx.notify();
        }
    }
}
