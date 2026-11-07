//! Each tab's agent as its SessionStart hook names it, read from the spool every second.

use std::time::Duration;

use gpui::{BorrowAppContext, Context};

use super::super::Workspace;
use crate::{
    agents::{Agent, Hooks, Started},
    sessions::{Hooked, Session},
};

/// How often the spool is read.
const EVERY: Duration = Duration::from_secs(1);

/// What a tab does with a start its hook heard.
#[derive(Debug, PartialEq)]
pub(in crate::workspace) enum Take {
    /// It runs this session now.
    Set,
    /// The one it holds stays: a start of another agent, or a fresh one beside it, is a child's.
    Keep,
}

/// What a tab holding `held`, its agent running, does with `started`.
pub(in crate::workspace) fn take(held: Option<(Agent, &str)>, started: &Started) -> Take {
    match held {
        None => Take::Set,
        Some((agent, _)) if agent != started.agent => Take::Keep,
        Some((_, id)) if id == started.id => Take::Set,
        // A clear or a compaction moves the tab's own session; a fresh start or a resume beside it is a child's.
        Some(_) if matches!(started.source.as_str(), "clear" | "compact") => Take::Set,
        Some(_) => Take::Keep,
    }
}

/// The agent `session` holds while it runs: a kept one gives way to the next.
fn held(session: &Session) -> Option<(Agent, &str)> {
    if session.hooked == Hooked::Kept {
        return None;
    }
    match (&session.claude, &session.codex) {
        (Some(id), _) => Some((Agent::Claude, id)),
        (None, Some(id)) => Some((Agent::Codex, id)),
        (None, None) => None,
    }
}

/// How a typed agent goes: by its shell's marks while they show its command running, else kept.
fn follows(busy: bool) -> Hooked {
    if busy { Hooked::Followed } else { Hooked::Kept }
}

/// Whether a typed agent is gone: its marked command ended.
fn forgets(hooked: Hooked, busy: bool) -> bool {
    hooked == Hooked::Followed && !busy
}

/// Hands `session` of tab `tab` the start `started`, its shell `busy` or not; whether it changed.
fn hand(session: &mut Session, tab: u64, started: Started, busy: bool) -> bool {
    let before = held(session);
    if take(before, &started) == Take::Keep {
        let (agent, id) = (started.agent, &started.id);
        log::info!("app: tab {tab} keeps its agent; {agent:?} {id} is another's");
        return false;
    }
    if before == Some((started.agent, started.id.as_str())) {
        return false;
    }
    log::info!("app: tab {tab} runs {:?} {}", started.agent, started.id);
    // One typed follows its shell's marks, or stays where none tell its command.
    if before.is_none() {
        session.hooked = follows(busy);
    }
    let id = Some(started.id);
    (session.claude, session.codex) = match started.agent {
        Agent::Claude => (id, None),
        Agent::Codex => (None, id),
    };
    session.agent_folder = started.cwd;
    true
}

impl Workspace {
    /// Reads the spool off the main thread every second, while the window lives.
    pub(in crate::workspace) fn hear_agents(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                let Ok(spool) = this.update(cx, |_, cx| Hooks::spool(cx)) else {
                    break;
                };
                let started = match spool {
                    Some(spool) => {
                        let read = async move {
                            let mut spool =
                                spool.lock().unwrap_or_else(|poison| poison.into_inner());
                            spool.read()
                        };
                        cx.background_executor().spawn(read).await
                    }
                    None => Vec::new(),
                };
                if this
                    .update(cx, |this, cx| this.agents_heard(started, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// Hands each tab here the start its hook heard, and forgets a hooked agent once its shell runs no command.
    fn agents_heard(&mut self, started: Vec<Started>, cx: &mut Context<Self>) {
        let mut changed = false;
        let has = cx.has_global::<Hooks>();
        if has && !started.is_empty() {
            cx.update_global::<Hooks, _>(|hooks, _| hooks.hear(started));
        }
        for index in 0..self.tabs.len() {
            let tab = self.tabs[index].id;
            let Some(session) = self.tabs[index].term_mut() else {
                continue;
            };
            let heard = match has && !session.pane.is_empty() {
                true => cx.update_global::<Hooks, _>(|hooks, _| hooks.take(&session.pane)),
                false => Vec::new(),
            };
            let busy = session.terminal.read(cx).busy();
            for started in heard {
                changed |= hand(session, tab.0, started, busy);
            }
            let ended = forgets(session.hooked, busy);
            if ended {
                log::info!(
                    "app: tab {}'s shell runs no command; its agent is forgotten",
                    tab.0
                );
                (session.claude, session.codex) = (None, None);
                (session.hooked, session.agent_folder) = (Hooked::No, None);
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
mod tests {
    use super::*;

    const ONE: &str = "6f1c2b3a-4d5e-4f60-8a7b-9c0d1e2f3a4b";

    fn started(agent: Agent, id: &str, source: &str) -> Started {
        let pane = "0b5f8c4e-6b7a-4d2e-9f1a-2c3d4e5f6a7b".into();
        let (id, source) = (id.into(), source.into());
        Started {
            pane,
            agent,
            id,
            cwd: None,
            source,
        }
    }

    #[test]
    fn a_tab_keeps_its_agent_against_a_child_s_start() {
        let two = "019a3f2e-7b6c-7d5e-8f40-1a2b3c4d5e6f";
        assert_eq!(
            take(None, &started(Agent::Codex, two, "startup")),
            Take::Set
        );
        let held = Some((Agent::Claude, ONE));
        assert_eq!(
            take(held, &started(Agent::Claude, ONE, "startup")),
            Take::Set
        );
        assert_eq!(take(held, &started(Agent::Claude, two, "clear")), Take::Set);
        assert_eq!(
            take(held, &started(Agent::Claude, two, "compact")),
            Take::Set
        );
        let resume = started(Agent::Claude, two, "resume");
        assert_eq!(
            take(held, &resume),
            Take::Keep,
            "a running agent's resume beside it is a child's"
        );
        assert_eq!(
            take(held, &started(Agent::Claude, two, "startup")),
            Take::Keep
        );
        assert_eq!(take(held, &started(Agent::Codex, two, "clear")), Take::Keep);
    }

    #[test]
    fn an_agent_no_mark_tells_stays_and_one_marked_goes_with_its_command() {
        // bash 3.2 sends no C, so its shell reads idle while claude runs.
        assert_eq!(follows(false), Hooked::Kept);
        assert!(!forgets(follows(false), false));
        assert!(!forgets(follows(true), true));
        assert!(forgets(follows(true), false));
        assert!(
            !forgets(Hooked::No, false),
            "a tab that started it follows its watch"
        );
    }
}
