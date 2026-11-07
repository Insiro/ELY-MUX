//! Each tab's agent as its SessionStart hook names it, read from the spool every second.

use std::time::Duration;

use gpui::{BorrowAppContext, Context};

use super::super::Workspace;
use crate::{
    agents::{Agent, Hooks, Started},
    sessions::Session,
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

/// What a tab holding `held` does with `started`.
pub(in crate::workspace) fn take(held: Option<(Agent, &str)>, started: &Started) -> Take {
    match held {
        None => Take::Set,
        Some((agent, _)) if agent != started.agent => Take::Keep,
        Some((_, id)) if id == started.id => Take::Set,
        // A clear, a compaction or a resume moves the tab's own session to a new id.
        Some(_) if started.source != "startup" => Take::Set,
        Some(_) => Take::Keep,
    }
}

/// The agent `session` holds.
fn held(session: &Session) -> Option<(Agent, &str)> {
    match (&session.claude, &session.codex) {
        (Some(id), _) => Some((Agent::Claude, id)),
        (None, Some(id)) => Some((Agent::Codex, id)),
        (None, None) => None,
    }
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
                false => None,
            };
            if let Some(started) = heard {
                if take(held(session), &started) == Take::Keep {
                    log::info!(
                        "app: tab {} keeps its agent; {:?} {} is another's",
                        tab.0,
                        started.agent,
                        started.id
                    );
                } else if held(session) != Some((started.agent, started.id.as_str())) {
                    log::info!("app: tab {} runs {:?} {}", tab.0, started.agent, started.id);
                    // A tab that started its agent follows its marks; one typed follows its shell.
                    session.hooked |= held(session).is_none();
                    let id = Some(started.id);
                    (session.claude, session.codex) = match started.agent {
                        Agent::Claude => (id, None),
                        Agent::Codex => (None, id),
                    };
                    session.agent_folder = started.cwd;
                    changed = true;
                }
            }
            let ended = session.hooked && session.reports && !session.terminal.read(cx).busy();
            if ended {
                log::info!(
                    "app: tab {}'s shell runs no command; its agent is forgotten",
                    tab.0
                );
                (session.claude, session.codex) = (None, None);
                (session.hooked, session.agent_folder) = (false, None);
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
            take(held, &started(Agent::Claude, two, "resume")),
            Take::Set
        );
        assert_eq!(
            take(held, &started(Agent::Claude, two, "startup")),
            Take::Keep
        );
        assert_eq!(take(held, &started(Agent::Codex, two, "clear")), Take::Keep);
    }
}
