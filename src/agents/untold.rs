//! A tab's Codex whose session no turn told, and whether an Enter may have moved it to one.

use std::time::SystemTime;

/// A Codex process whose tab holds no session of it, since when a scan sees it, and whether an Enter reached it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Untold {
    pid: u32,
    since: SystemTime,
    sent: bool,
}

impl Untold {
    /// What a scan at `now` makes of `was`, `codex` running and the terminal's Enters `entered`; another process starts anew, and none keeps what stood.
    pub fn seen(
        was: Option<Self>,
        codex: Option<u32>,
        entered: &[SystemTime],
        now: SystemTime,
    ) -> Option<Self> {
        let Some(pid) = codex else {
            return was;
        };
        let mut it = was.filter(|was| was.pid == pid).unwrap_or(Self {
            pid,
            since: now,
            sent: false,
        });
        it.sent |= entered.iter().any(|at| *at > it.since);
        Some(it)
    }

    /// Whether process `group` was seen and no Enter reached it, the ones since the last scan, `entered`, among them.
    pub fn quiet(it: Option<Self>, group: Option<i32>, entered: &[SystemTime]) -> bool {
        it.is_some_and(|it| {
            i32::try_from(it.pid).ok() == group
                && !it.sent
                && !entered.iter().any(|at| *at > it.since)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn at(seconds: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + seconds)
    }

    #[test]
    fn a_codex_is_quiet_until_an_enter_reaches_it() {
        // The Enter that ran `codex` came before a scan saw it.
        let first = Untold::seen(None, Some(7), &[at(0)], at(1));
        assert!(Untold::quiet(first, Some(7), &[at(0)]));
        assert!(!Untold::quiet(first, Some(7), &[at(0), at(2)]), "just now");
        assert!(!Untold::quiet(first, Some(9), &[]), "another process");
        assert!(!Untold::quiet(None, Some(7), &[]), "not seen yet");
    }

    #[test]
    fn an_enter_counts_though_the_terminal_forgot_it() {
        let first = Untold::seen(None, Some(7), &[], at(1));
        let sent = Untold::seen(first, Some(7), &[at(2)], at(3));
        let later = Untold::seen(sent, Some(7), &[], at(30));
        assert!(!Untold::quiet(later, Some(7), &[]));
        let missed = Untold::seen(later, None, &[], at(31));
        assert_eq!(missed, later, "one scan missed it");
        let next = Untold::seen(missed, Some(9), &[at(31)], at(32));
        assert!(Untold::quiet(next, Some(9), &[]), "a Codex started later");
    }
}
