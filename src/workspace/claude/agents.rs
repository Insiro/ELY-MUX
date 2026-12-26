//! Each tab's agent as its SessionStart hook names it, read from the spool every second.

use std::time::Duration;

use gpui::{BorrowAppContext, Context};

use super::super::Workspace;
use crate::{
    agents::{Agent, Hooks, Started},
    projects::claude::Watch,
    sessions::{Hooked, Session, Source},
};

/// How often the spool is read.
const EVERY: Duration = Duration::from_secs(1);

/// How long after a started agent's end a start heard is still taken for its own, read late.
const LATE: Duration = Duration::from_secs(3);

/// What a tab does with a start its hook heard.
#[derive(Debug, PartialEq)]
pub(in crate::workspace) enum Take {
    /// It runs this session now.
    Set,
    /// The one it holds stays: a start of another agent, or a fresh one beside it, is a child's.
    Keep,
}

/// What a tab holding `held`, its agent running, its watch `watch`, does with `started`.
pub(in crate::workspace) fn take(
    held: Option<(Agent, &str)>,
    watch: Watch,
    started: &Started,
) -> Take {
    match held {
        // A fresh Codex the tab started takes only Codex's start.
        None if watch.owns() && started.agent != Agent::Codex => Take::Keep,
        // A start read after the tab's own agent ended is that agent's.
        None if matches!(watch, Watch::Ended(at) if at.elapsed() < LATE) => Take::Keep,
        None => Take::Set,
        Some((agent, _)) if agent != started.agent => Take::Keep,
        Some((_, id)) if id == started.id => Take::Set,
        // A fresh start beside a running agent is a child's; a clear, a compaction or `/resume` moves the tab's own session.
        Some(_) if started.source == "startup" => Take::Keep,
        Some(_) => Take::Set,
    }
}

/// The agent `session` holds while it runs: a kept one gives way to the next.
fn held(session: &Session) -> Option<(Agent, &str)> {
    if matches!(session.hooked, Hooked::Kept(_)) {
        return None;
    }
    match (&session.claude, &session.codex) {
        (Some(id), _) => Some((Agent::Claude, id)),
        (None, Some(id)) => Some((Agent::Codex, id)),
        (None, None) => None,
    }
}

/// How a typed agent goes: by C and D where its shell marks commands' starts, else by the next D past `done`.
fn follows(marked: bool, done: u64) -> Hooked {
    if marked {
        Hooked::Followed
    } else {
        Hooked::Kept(done)
    }
}

/// Whether a typed agent is gone: its marked command ended, or a D came past its start.
fn forgets(hooked: Hooked, busy: bool, done: u64) -> bool {
    match hooked {
        Hooked::Followed => !busy,
        Hooked::Kept(at) => done > at,
        Hooked::No => false,
    }
}

/// Whether a tab whose id came from `held` takes one from `from`: a hook's id gives way only to a hook.
fn yields(held: Source, from: Source) -> bool {
    !(held == Source::Hook && from == Source::Found)
}

/// Whether a scan that sees no agent forgets the tab's: only an id a scan found.
pub(super) fn forgets_found(source: Source) -> bool {
    source == Source::Found
}

/// Whether a tab holding Claude `claude` or Codex `codex` already runs `started`'s session, kept or not.
fn holding(claude: Option<&str>, codex: Option<&str>, started: &Started) -> bool {
    let id = match started.agent {
        Agent::Claude => claude,
        Agent::Codex => codex,
    };
    id == Some(started.id.as_str())
}

/// Hands `session` of tab `tab` the start `started`, heard `from` its hook or found, its shell marking commands' starts or not and its ends so far; whether it changed.
pub(super) fn hand(
    session: &mut Session,
    tab: u64,
    started: Started,
    (marked, done): (bool, u64),
    from: Source,
) -> bool {
    let held_now = holding(
        session.claude.as_deref(),
        session.codex.as_deref(),
        &started,
    );
    if held_now || !yields(session.source, from) {
        return false;
    }
    let before = held(session);
    if take(before, session.watch, &started) == Take::Keep {
        let (agent, id) = (started.agent, &started.id);
        log::info!("app: tab {tab} keeps its agent; {agent:?} {id} is another's");
        return false;
    }
    if before == Some((started.agent, started.id.as_str())) {
        return false;
    }
    log::info!("app: tab {tab} runs {:?} {}", started.agent, started.id);
    // One typed follows its shell's marks, or stays where none tell its command; one the tab started ends as its watch says.
    if before.is_none() && !session.watch.owns() {
        session.hooked = follows(marked, done);
    }
    let id = Some(started.id);
    (session.claude, session.codex) = match started.agent {
        Agent::Claude => (id, None),
        Agent::Codex => (None, id),
    };
    session.agent_folder = started.cwd;
    session.source = from;
    session.stray = None;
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
            let view = session.terminal.read(cx);
            let (busy, marked, done) = (view.busy(), view.marked(), view.done());
            for started in heard {
                changed |= hand(session, tab.0, started, (marked, done), Source::Hook);
            }
            let ended = forgets(session.hooked, busy, done);
            if ended {
                log::info!(
                    "app: tab {}'s shell runs no command; its agent is forgotten",
                    tab.0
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
mod tests {
    use super::*;

    #[test]
    fn a_found_start_does_not_move_a_hooked_tab() {
        assert!(!yields(Source::Hook, Source::Found));
        assert!(yields(Source::Found, Source::Found));
        assert!(yields(Source::None, Source::Found));
        assert!(yields(Source::Found, Source::Hook));
        assert!(yields(Source::Hook, Source::Hook));
    }

    #[test]
    fn a_restored_tab_is_not_forgotten_by_a_scan() {
        assert!(!forgets_found(Source::None));
        assert!(!forgets_found(Source::Hook));
        assert!(forgets_found(Source::Found));
    }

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
            take(None, Watch::Off, &started(Agent::Codex, two, "startup")),
            Take::Set
        );
        let held = Some((Agent::Claude, ONE));
        assert_eq!(
            take(held, Watch::Off, &started(Agent::Claude, ONE, "startup")),
            Take::Set
        );
        assert_eq!(
            take(held, Watch::Off, &started(Agent::Claude, two, "clear")),
            Take::Set
        );
        assert_eq!(
            take(held, Watch::Off, &started(Agent::Claude, two, "compact")),
            Take::Set
        );
        let resume = started(Agent::Claude, two, "resume");
        assert_eq!(
            take(held, Watch::Off, &resume),
            Take::Set,
            "/resume moves the tab"
        );
        assert_eq!(
            take(held, Watch::Off, &started(Agent::Claude, two, "startup")),
            Take::Keep
        );
        assert_eq!(
            take(held, Watch::Off, &started(Agent::Codex, two, "clear")),
            Take::Keep
        );
    }

    #[test]
    fn a_fresh_codex_takes_only_codex_and_no_late_start() {
        let two = "019a3f2e-7b6c-7d5e-8f40-1a2b3c4d5e6f";
        for watch in [Watch::Starting, Watch::Running, Watch::Blind] {
            let claude = started(Agent::Claude, ONE, "startup");
            assert_eq!(take(None, watch, &claude), Take::Keep, "{watch:?}");
            let codex = started(Agent::Codex, two, "startup");
            assert_eq!(take(None, watch, &codex), Take::Set, "{watch:?}");
        }
        let ended = Watch::Ended(std::time::Instant::now());
        let late = started(Agent::Codex, two, "startup");
        assert_eq!(take(None, ended, &late), Take::Keep, "read after its end");
        let long = Watch::Ended(std::time::Instant::now() - LATE);
        assert_eq!(take(None, long, &late), Take::Set, "one typed later");
    }

    #[test]
    fn a_tab_already_holding_the_session_changes_nothing() {
        let claude = started(Agent::Claude, ONE, "found");
        assert!(holding(Some(ONE), None, &claude));
        assert!(!holding(None, Some(ONE), &claude), "another agent");
        assert!(!holding(Some("x"), None, &claude));
        assert!(!holding(None, None, &claude));
        let codex = started(Agent::Codex, ONE, "found");
        assert!(holding(None, Some(ONE), &codex));
    }

    #[test]
    fn an_agent_goes_with_its_marked_command_or_the_next_end() {
        // zsh marks C, so even an agent quit within a second goes with its command.
        assert_eq!(follows(true, 4), Hooked::Followed);
        assert!(!forgets(follows(true, 4), true, 4));
        assert!(forgets(follows(true, 4), false, 4));
        // bash 3.2 sends no C, only a D once its command ended.
        assert_eq!(follows(false, 4), Hooked::Kept(4));
        assert!(!forgets(follows(false, 4), false, 4));
        assert!(forgets(follows(false, 4), false, 5));
        assert!(
            !forgets(Hooked::No, false, 9),
            "a tab that started it follows its watch"
        );
    }
}
