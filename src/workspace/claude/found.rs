//! Each tab's Claude or Codex found without a hook, every second: the agent among its processes, the session Claude's file names, and the Codex turn its Enter just sent.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use gpui::{Context, EntityId};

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
    /// The terminal it had, as a tab that sleeps and wakes takes another.
    terminal: EntityId,
    folder: PathBuf,
    entered: Vec<SystemTime>,
    /// The Codex session it holds, which its own turns keep.
    codex: Option<String>,
    #[cfg(windows)]
    shell: u32,
    #[cfg(unix)]
    job: Option<(i32, Vec<String>)>,
}

/// What a scan found in a tab: its agents, none known when they did not read, and the session Claude names.
struct Found {
    tab: u64,
    terminal: EntityId,
    running: Option<Vec<Running>>,
    claude: Option<Live>,
}

/// One scan: every tab, and each Codex turn with the tab it pairs with.
struct Scan {
    tabs: Vec<Found>,
    turns: Vec<(u64, Turn)>,
}

/// What the scans keep between them: when each tab's own Codex session last took a turn, and the tabs whose agent one scan missed.
#[derive(Default)]
struct Memory {
    spoke: HashMap<u64, SystemTime>,
    missed: HashSet<u64>,
}

/// The agents under each tab, none known for a tab whose processes do not read.
fn running(seen: &[Seen]) -> Vec<Option<Vec<Running>>> {
    #[cfg(windows)]
    {
        use crate::term::procs;
        let Ok(processes) = procs::processes()
            .inspect_err(|error| log::debug!("agents: the processes do not read: {error}"))
        else {
            return seen.iter().map(|_| None).collect();
        };
        seen.iter()
            .map(|tab| {
                crate::agents::procs::under(&processes, &procs::command, &procs::started, tab.shell)
            })
            .collect()
    }
    // No job is the shell's own prompt; a read that failed is logged, and two scans in a row miss before a tab forgets.
    #[cfg(unix)]
    seen.iter()
        .map(|tab| Some(crate::agents::procs::of_job(tab.job.as_ref())))
        .collect()
}

/// When process `pid` started, in the ticks Claude's file names it by.
fn born(pid: u32) -> Option<u64> {
    #[cfg(windows)]
    return crate::term::procs::started(pid);
    #[cfg(unix)]
    {
        let _ = pid;
        None
    }
}

/// Each turn's tab. A turn of a session a Codex tab holds stays that tab's, and the Enters before it are spent, so another session's turn takes none of them.
fn route(
    turns: Vec<Turn>,
    tabs: &[(Candidate, Option<String>)],
    spoke: &mut HashMap<u64, SystemTime>,
) -> Vec<(u64, Turn)> {
    let holder = |turn: &Turn| {
        tabs.iter()
            .find(|(tab, held)| tab.codex && held.as_deref() == Some(turn.id.as_str()))
            .and_then(|(tab, _)| tab.pane.parse::<u64>().ok())
    };
    for turn in &turns {
        if let Some(tab) = holder(turn) {
            let at = spoke.entry(tab).or_insert(turn.at);
            *at = (*at).max(turn.at);
        }
    }
    let list: Vec<Candidate> = tabs
        .iter()
        .map(|(tab, _)| {
            let spent = tab
                .pane
                .parse::<u64>()
                .ok()
                .and_then(|pane| spoke.get(&pane).copied());
            let mut tab = tab.clone();
            tab.entered
                .retain(|at| spent.is_none_or(|spent| *at > spent));
            tab
        })
        .collect();
    let mut paired = Vec::new();
    for turn in turns {
        if holder(&turn).is_some() {
            continue;
        }
        match pair(&turn, &list) {
            Pairing::Tab(tab) => paired.extend(tab.parse().ok().map(|tab| (tab, turn))),
            Pairing::Ambiguous(count) => log::info!(
                "agents: a Codex turn in {} fits {count} tabs; none takes it",
                turn.cwd.display()
            ),
            Pairing::None => {}
        }
    }
    paired
}

/// Scans the tabs `seen`, Claude's folder `claude` and Codex's rollouts.
fn scan(
    seen: &[Seen],
    claude: Option<&Path>,
    rollouts: Option<&mut Rollouts>,
    memory: &mut Memory,
) -> Scan {
    let turns = rollouts.map(Rollouts::scan).unwrap_or_default();
    let tabs: Vec<Found> = seen
        .iter()
        .zip(running(seen))
        .map(|(tab, running)| {
            let root = running
                .iter()
                .flatten()
                .find(|run| run.agent == Agent::Claude)
                .map(|run| run.pid);
            let claude = claude
                .zip(root)
                .and_then(|(dir, pid)| claude_pid::find(dir, pid, born(pid)));
            Found {
                tab: tab.tab,
                terminal: tab.terminal,
                running,
                claude,
            }
        })
        .collect();
    memory
        .spoke
        .retain(|tab, _| seen.iter().any(|seen| seen.tab == *tab));
    let candidates: Vec<(Candidate, Option<String>)> = seen
        .iter()
        .zip(&tabs)
        .map(|(tab, found)| {
            let codex = found
                .running
                .iter()
                .flatten()
                .any(|run| run.agent == Agent::Codex);
            let candidate = Candidate {
                pane: tab.tab.to_string(),
                folder: tab.folder.clone(),
                codex,
                entered: tab.entered.clone(),
            };
            (candidate, tab.codex.clone())
        })
        .collect();
    let turns = route(turns, &candidates, &mut memory.spoke);
    Scan { tabs, turns }
}

/// Whether tab `tab` is `gone` for the second scan in a row; one scan may miss a process mid-exec.
fn twice(missed: &mut HashSet<u64>, tab: u64, gone: bool) -> bool {
    if !gone {
        missed.remove(&tab);
        return false;
    }
    if missed.insert(tab) {
        log::debug!("agents: tab {tab} shows no agent once");
        return false;
    }
    missed.remove(&tab);
    true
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
            let mut memory = Some(Memory::default());
            loop {
                cx.background_executor().timer(EVERY).await;
                let Ok(seen) = this.update(cx, |this, cx| this.seen(cx)) else {
                    break;
                };
                let claude = claude.clone();
                let (mut kept, mut held) = (rollouts.take(), memory.take().unwrap_or_default());
                let read = async move {
                    let scan = scan(&seen, claude.as_deref(), kept.as_mut(), &mut held);
                    (scan, kept, held)
                };
                let (scan, kept, mut held) = cx.background_executor().spawn(read).await;
                rollouts = kept;
                let found =
                    this.update(cx, |this, cx| this.agents_found(scan, &mut held.missed, cx));
                memory = Some(held);
                if found.is_err() {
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
                    terminal: session.terminal.entity_id(),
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

    /// Hands each tab the agent a scan found, and forgets one a scan found once two scans in a row see it no longer run; `missed` holds the tabs one scan missed.
    fn agents_found(&mut self, scan: Scan, missed: &mut HashSet<u64>, cx: &mut Context<Self>) {
        let mut changed = false;
        let Scan { tabs, mut turns } = scan;
        for found in tabs {
            let Some(index) = self.holding(found.terminal) else {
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
            let Some(running) = found.running else {
                continue;
            };
            let gone = holds(session)
                .is_some_and(|agent| !running.iter().any(|run| run.agent == agent))
                && forgets_found(session.source)
                && !session.watch.owns();
            if twice(missed, found.tab, gone) {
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

#[cfg(test)]
mod tests;
