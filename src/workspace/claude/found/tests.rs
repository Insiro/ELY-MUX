//! Which tab each Codex turn goes to.

use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, SystemTime},
};

use super::{route, twice};
use crate::agents::{pair::Candidate, rollouts::Turn};

#[cfg(windows)]
const DIR: &str = r"D:\Dev\x";
#[cfg(unix)]
const DIR: &str = "/dev/x";
const HELD: &str = "019a3f2e-7b6c-7d5e-8f40-1a2b3c4d5e6f";
const OTHER: &str = "01a28854-b91e-7891-ac2b-1568eb28d6a9";

fn at(seconds: i64) -> SystemTime {
    let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    if seconds < 0 {
        base - Duration::from_secs(seconds.unsigned_abs())
    } else {
        base + Duration::from_secs(seconds.unsigned_abs())
    }
}

fn turn(id: &str, seconds: i64) -> Turn {
    Turn {
        id: id.into(),
        cwd: PathBuf::from(DIR),
        at: at(seconds),
    }
}

fn tab(pane: u64, entered: &[i64], held: Option<&str>) -> (Candidate, Option<String>) {
    let candidate = Candidate {
        pane: pane.to_string(),
        folder: PathBuf::from(DIR),
        codex: true,
        entered: entered.iter().copied().map(at).collect(),
    };
    (candidate, held.map(String::from))
}

#[test]
fn a_tab_whose_own_session_spoke_takes_no_other_s_turn() {
    let tabs = [tab(1, &[-1], Some(HELD))];
    let mut spoke = HashMap::new();
    let paired = route(vec![turn(HELD, 0), turn(OTHER, 1)], &tabs, &mut spoke);
    assert!(paired.is_empty(), "the Enter went to its own session");
}

#[test]
fn the_spent_enter_holds_across_scans() {
    let tabs = [tab(1, &[-1], Some(HELD))];
    let mut spoke = HashMap::new();
    assert!(route(vec![turn(HELD, 0)], &tabs, &mut spoke).is_empty());
    assert!(route(vec![turn(OTHER, 1)], &tabs, &mut spoke).is_empty());
    let again = [tab(1, &[-1, 2], Some(HELD))];
    let paired = route(vec![turn(OTHER, 3)], &again, &mut spoke);
    assert_eq!(paired.len(), 1, "a later Enter is its own");
}

#[test]
fn a_fresh_tab_takes_its_first_turn() {
    let tabs = [tab(1, &[-1], None), tab(2, &[], Some(HELD))];
    let paired = route(vec![turn(OTHER, 0)], &tabs, &mut HashMap::new());
    assert_eq!(
        paired.into_iter().map(|(tab, _)| tab).collect::<Vec<_>>(),
        [1]
    );
}

#[test]
fn a_tab_forgets_only_after_two_scans_in_a_row_miss() {
    let mut missed = std::collections::HashSet::new();
    assert!(!twice(&mut missed, 1, true));
    assert!(!twice(&mut missed, 1, false), "seen again");
    assert!(!twice(&mut missed, 1, true));
    assert!(twice(&mut missed, 1, true));
    assert!(!twice(&mut missed, 1, true), "counted afresh after");
}
