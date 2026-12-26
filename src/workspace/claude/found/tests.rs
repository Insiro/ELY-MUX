//! Which tab each Codex turn goes to.

use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, SystemTime},
};

use super::{Routed, named, route, twice, unsure};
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
        held: held.is_some(),
        entered: entered.iter().copied().map(at).collect(),
    };
    (candidate, held.map(String::from))
}

#[test]
fn a_tab_whose_own_session_spoke_takes_no_other_s_turn() {
    let tabs = [tab(1, &[-1], Some(HELD))];
    let mut spoke = HashMap::new();
    let found = told(route(
        vec![turn(HELD, 0), turn(OTHER, 1)],
        &tabs,
        &mut spoke,
    ));
    let own = vec![(1, HELD.into())];
    assert_eq!(found, (own, vec![]), "the Enter went to its own session");
}

#[test]
fn the_spent_enter_holds_across_scans() {
    let tabs = [tab(1, &[-1], Some(HELD))];
    let mut spoke = HashMap::new();
    let mut route = |turn, tabs: &[_]| route(vec![turn], tabs, &mut spoke).turns;
    assert_eq!(route(turn(HELD, 0), &tabs), [(1, turn(HELD, 0))]);
    assert!(route(turn(OTHER, 1), &tabs).is_empty());
    let again = [tab(1, &[-1, 3], Some(HELD))];
    let paired = route(turn(OTHER, 3), &again);
    assert_eq!(paired.len(), 1, "a later Enter is its own");
}

#[test]
fn a_fresh_tab_takes_its_first_turn() {
    let tabs = [tab(1, &[-1], None), tab(2, &[], Some(HELD))];
    let paired = route(vec![turn(OTHER, 0)], &tabs, &mut HashMap::new()).turns;
    assert_eq!(
        paired.into_iter().map(|(tab, _)| tab).collect::<Vec<_>>(),
        [1]
    );
}

/// The tab and session of each turn `routed` gave a tab, and the tabs left unsure.
fn told(routed: Routed) -> (Vec<(u64, String)>, Vec<u64>) {
    let mut strays: Vec<u64> = routed.strays.into_iter().collect();
    strays.sort_unstable();
    let turns = routed.turns.into_iter().map(|(tab, turn)| (tab, turn.id));
    (turns.collect(), strays)
}

#[test]
fn two_tabs_in_one_folder_take_each_its_own_first_turn() {
    // The daemon's hook named tab 1 for both; each one's Enter tells them apart.
    let mut spoke = HashMap::new();
    let tabs = [tab(1, &[0], None), tab(2, &[], None)];
    let one = told(route(vec![turn(HELD, 0)], &tabs, &mut spoke));
    assert_eq!(one, (vec![(1, HELD.into())], vec![]));
    let tabs = [tab(1, &[0], Some(HELD)), tab(2, &[2], None)];
    let two = told(route(vec![turn(OTHER, 2)], &tabs, &mut spoke));
    assert_eq!(
        two,
        (vec![(2, OTHER.into())], vec![]),
        "tab 1's Enter is spent"
    );
}

#[test]
fn enters_at_once_leave_both_tabs_unsure_until_one_sends_alone() {
    let mut spoke = HashMap::new();
    let both = [tab(1, &[0], None), tab(2, &[1], None)];
    let turns = vec![turn(HELD, 1), turn(OTHER, 1)];
    assert_eq!(told(route(turns, &both, &mut spoke)), (vec![], vec![1, 2]));
    let later = [tab(1, &[0, 9], None), tab(2, &[1], None)];
    let found = told(route(vec![turn(HELD, 9)], &later, &mut spoke));
    assert_eq!(found, (vec![(1, HELD.into())], vec![]));
}

#[test]
fn two_sessions_that_fit_one_tab_at_once_go_to_none() {
    // Tab 2's Codex started with a prompt, so its turn follows no Enter of its own.
    let tabs = [tab(1, &[0], None), tab(2, &[], None)];
    let turns = vec![turn(HELD, 0), turn(OTHER, 1)];
    let found = told(route(turns, &tabs, &mut HashMap::new()));
    assert_eq!(found, (vec![], vec![1, 2]));
}

#[test]
fn one_session_goes_to_no_two_tabs() {
    let tabs = [tab(1, &[0], None), tab(2, &[9], None)];
    let turns = vec![turn(HELD, 0), turn(HELD, 9)];
    let found = told(route(turns, &tabs, &mut HashMap::new()));
    assert_eq!(found, (vec![], vec![1, 2]));
}

#[test]
fn a_turn_no_tab_sent_leaves_the_folder_s_unnamed_codex_unsure() {
    let (mut elsewhere, held) = tab(3, &[], None);
    elsewhere.folder = PathBuf::from(DIR).join("sub");
    let tabs = [
        tab(1, &[], None),
        tab(2, &[], Some(HELD)),
        (elsewhere, held),
    ];
    let found = told(route(vec![turn(OTHER, 0)], &tabs, &mut HashMap::new()));
    assert_eq!(found, (vec![], vec![1]));
}

#[test]
fn a_restored_tab_s_wrong_session_gives_way_to_the_one_it_sends() {
    let tabs = [tab(1, &[5], Some(HELD))];
    let found = told(route(vec![turn(OTHER, 5)], &tabs, &mut HashMap::new()));
    assert_eq!(found, (vec![(1, OTHER.into())], vec![]));
}

#[test]
fn a_tab_holding_a_session_keeps_it_as_another_codex_speaks_after_its_enter() {
    // Its own turn is not read yet, so its Enter is not spent.
    let tabs = [tab(1, &[0], Some(HELD)), tab(2, &[], None)];
    let found = told(route(vec![turn(OTHER, 2)], &tabs, &mut HashMap::new()));
    assert_eq!(found, (vec![], vec![1, 2]), "it may be tab 1's `/new`");
}

#[test]
fn a_slow_turn_of_a_tab_holding_a_session_goes_to_no_tab_beside_it() {
    // Tab 1 sent `/new`'s first message at 0, written at 1; tab 2 pressed Enter in a menu.
    let tabs = [tab(1, &[0], Some(HELD)), tab(2, &[-1], None)];
    let found = told(route(vec![turn(OTHER, 1)], &tabs, &mut HashMap::new()));
    assert_eq!(found, (vec![], vec![1, 2]));
    let mut spoke = HashMap::new();
    let own = told(route(vec![turn(HELD, 1)], &tabs, &mut spoke));
    assert_eq!(own, (vec![(1, HELD.into())], vec![]), "its own is its own");
}

#[test]
fn a_codex_started_on_a_session_holds_it_from_its_first_turn() {
    let args = |words: &[&str]| -> Vec<String> { words.iter().map(|w| w.to_string()).collect() };
    let held = named(&args(&["codex", "-mo3", "resume", HELD]));
    assert_eq!(held.as_deref(), Some(HELD));
    assert_eq!(named(&args(&["codex", "resume", "--last"])), None);
    assert_eq!(named(&args(&["codex"])), None);
    assert_eq!(named(&[]), None);
    let found = |id: &str| {
        let tabs = [tab(1, &[0], held.as_deref())];
        told(route(vec![turn(id, 1)], &tabs, &mut HashMap::new()))
    };
    assert_eq!(found(HELD), (vec![(1, HELD.into())], vec![]));
    assert_eq!(found(OTHER), (vec![], vec![1]), "`/new` may have left it");
}

#[test]
fn a_tab_stays_unsure_until_another_codex_runs() {
    assert_eq!(unsure(None, false, Some(7)), None);
    assert_eq!(unsure(None, true, Some(7)), Some(7));
    assert_eq!(unsure(Some(7), false, Some(7)), Some(7));
    assert_eq!(unsure(Some(7), false, None), Some(7), "one scan missed it");
    assert_eq!(unsure(Some(7), false, Some(9)), None);
    assert_eq!(unsure(Some(7), true, Some(9)), Some(9));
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
