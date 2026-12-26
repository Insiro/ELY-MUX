//! The wait, once a tab's agent is asked to end, for its shell to read again.

use std::{
    path::Path,
    time::{Duration, Instant},
};

/// How long the agent has to end, its exit hooks among it.
pub const END: Duration = Duration::from_secs(30);

/// How long the shell then has to read, its prompt's own jobs among it.
pub const BACK: Duration = Duration::from_secs(10);

/// What a terminal shows after its agent was asked to end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sees {
    /// The agent's group still leads it.
    Ending,
    /// Another job leads it, by its program's name.
    Held(String),
    /// The shell leads it and has yet to mark the command's end.
    Runs,
    /// The shell's group leads it and reads no raw keys: its prompt still runs, a program of its own group may read.
    Quiet,
    /// The shell's line editor reads.
    Reads,
}

/// What a wait does next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    Wait,
    Type,
    Stop(Stuck),
}

/// The session a restart starts its agent on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum On {
    Id(String),
    /// The folder's last.
    Last,
    /// None yet, so the agent starts afresh.
    New,
}

/// The session `on` a restart may start its agent on: none known once a turn no tab took may be its own, `stray`, the folder's last may be another's, `shared`, or an Enter may have moved one without a turn to a session, not `quiet`.
pub fn sure(
    on: Option<On>,
    stray: bool,
    shared: impl FnOnce() -> bool,
    quiet: impl FnOnce() -> bool,
) -> Option<On> {
    match on? {
        _ if stray => None,
        On::Last if shared() => None,
        On::New if !quiet() => None,
        on => Some(on),
    }
}

/// Why a shell does not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stuck {
    Slow,
    Held(String),
    Runs,
}

/// The program that leads `group`, by its arguments; a login shell without its dash.
fn program(group: i32, args: &[String]) -> String {
    (args.first())
        .and_then(|arg| Path::new(arg).file_name()?.to_str())
        .map(|name| name.trim_start_matches('-'))
        .filter(|name| !name.is_empty())
        .map_or_else(|| format!("process group {group}"), str::to_string)
}

/// What a terminal led by `job` shows, `group` the agent's asked to end, its shell `busy` or reading keys.
pub fn sees(group: Option<i32>, job: Option<&(i32, Vec<String>)>, busy: bool, reads: bool) -> Sees {
    match job {
        // An exiting leader's arguments do not read, so the group alone tells.
        Some((now, _)) if Some(*now) == group => Sees::Ending,
        Some((now, args)) => Sees::Held(program(*now, args)),
        None if busy => Sees::Runs,
        None if !reads => Sees::Quiet,
        None => Sees::Reads,
    }
}

/// A wait for a shell to read, the agent's end timed apart from what the prompt runs.
#[derive(Debug)]
pub struct Wait {
    since: Instant,
    ending: bool,
}

impl Wait {
    pub fn new(now: Instant) -> Self {
        Self {
            since: now,
            ending: true,
        }
    }

    /// What to do as the terminal shows `sees` at `now`; a job that passes is waited out.
    pub fn next(&mut self, sees: Sees, now: Instant) -> Next {
        let ending = sees == Sees::Ending;
        if self.ending && !ending {
            log::debug!("agents: the agent's group left the terminal");
            (self.ending, self.since) = (false, now);
        }
        let limit = if ending { END } else { BACK };
        let over = now.saturating_duration_since(self.since) >= limit;
        match sees {
            Sees::Reads => Next::Type,
            _ if !over => Next::Wait,
            Sees::Ending => Next::Stop(Stuck::Slow),
            Sees::Held(program) => Next::Stop(Stuck::Held(program)),
            Sees::Runs | Sees::Quiet => Next::Stop(Stuck::Runs),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOK: Duration = Duration::from_millis(100);

    fn job(group: i32, args: &[&str]) -> (i32, Vec<String>) {
        (group, args.iter().map(|arg| arg.to_string()).collect())
    }

    #[test]
    fn the_agent_s_group_is_still_ending_though_its_arguments_do_not_read() {
        for args in [
            &[][..],
            &["claude", "--resume"],
            &["codex"],
            &["(claude)"],
            &["node"],
        ] {
            let job = job(7, args);
            assert_eq!(sees(Some(7), Some(&job), true, false), Sees::Ending);
        }
    }

    #[test]
    fn a_terminal_reads_only_as_its_shell_leads_it_marked_its_end_and_reads_keys() {
        assert_eq!(sees(Some(7), None, true, true), Sees::Runs);
        assert_eq!(sees(Some(7), None, false, false), Sees::Quiet);
        assert_eq!(sees(Some(7), None, false, true), Sees::Reads);
        let held = |args: &[&str]| sees(Some(7), Some(&job(9, args)), false, true);
        assert_eq!(held(&["/usr/bin/git", "status"]), Sees::Held("git".into()));
        assert_eq!(held(&["-zsh"]), Sees::Held("zsh".into()));
        assert_eq!(held(&[]), Sees::Held("process group 9".into()));
    }

    #[test]
    fn a_prompt_s_job_is_waited_out_then_the_line_goes() {
        let start = Instant::now();
        let mut wait = Wait::new(start);
        let git = Sees::Held("git".into());
        for (look, sees) in [Sees::Ending, git.clone(), Sees::Runs, git, Sees::Quiet]
            .into_iter()
            .enumerate()
        {
            let now = start + LOOK * look as u32;
            assert_eq!(wait.next(sees.clone(), now), Next::Wait, "{sees:?}");
        }
        assert_eq!(wait.next(Sees::Reads, start + LOOK * 6), Next::Type);
    }

    #[test]
    fn a_job_that_stays_stops_the_wait_by_its_name() {
        let start = Instant::now();
        let mut wait = Wait::new(start);
        let zsh = || Sees::Held("zsh".into());
        assert_eq!(wait.next(zsh(), start), Next::Wait);
        assert_eq!(wait.next(zsh(), start + BACK - LOOK), Next::Wait);
        let stop = Next::Stop(Stuck::Held("zsh".into()));
        assert_eq!(wait.next(zsh(), start + BACK), stop);
    }

    #[test]
    fn a_slow_end_leaves_the_prompt_its_own_time() {
        let start = Instant::now();
        let mut wait = Wait::new(start);
        let late = start + END - LOOK;
        assert_eq!(wait.next(Sees::Ending, late), Next::Wait);
        let git = || Sees::Held("git".into());
        assert_eq!(wait.next(git(), late + LOOK), Next::Wait);
        assert_eq!(wait.next(git(), late + BACK), Next::Wait);
        let mut slow = Wait::new(start);
        assert_eq!(
            slow.next(Sees::Ending, start + END),
            Next::Stop(Stuck::Slow)
        );
    }

    #[test]
    fn a_session_that_may_be_another_is_not_sure() {
        let (yes, no) = (|| true, || false);
        let id = Some(On::Id("x".into()));
        assert_eq!(sure(id.clone(), false, yes, no), id, "its line names it");
        assert_eq!(sure(id, true, no, yes), None, "`/new` went untaken");
        assert_eq!(sure(Some(On::New), false, yes, yes), Some(On::New));
        assert_eq!(sure(Some(On::New), false, no, no), None, "`/resume` picked");
        assert_eq!(sure(Some(On::New), true, no, yes), None);
        assert_eq!(sure(Some(On::Last), false, no, no), Some(On::Last));
        assert_eq!(sure(Some(On::Last), false, yes, yes), None);
        assert_eq!(sure(None, false, no, yes), None);
    }

    #[test]
    fn a_shell_whose_line_editor_never_reads_is_never_typed_into() {
        let start = Instant::now();
        let mut wait = Wait::new(start);
        assert_eq!(wait.next(Sees::Runs, start), Next::Wait);
        assert_eq!(wait.next(Sees::Runs, start + BACK), Next::Stop(Stuck::Runs));
        // git asking a prompt hook's `$(...)` for a name reads there, in the shell's own group.
        assert_eq!(
            wait.next(Sees::Quiet, start + BACK),
            Next::Stop(Stuck::Runs)
        );
        assert_eq!(wait.next(Sees::Reads, start + BACK), Next::Type);
    }
}
