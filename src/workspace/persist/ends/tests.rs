use std::{collections::HashMap, path::PathBuf};

use super::*;
use crate::{projects::store::SavedTerm, workspace::persist::shape::state};

fn tab(name: &str) -> SavedTab {
    SavedTab::Terminal(SavedTerm {
        name: name.into(),
        shell: "/bin/zsh".into(),
        folder: Some(PathBuf::from("/p/a")),
        claude: (name == "claude").then(|| "6f1c2b3a-1d2e-4f5a-8b6c-7d8e9f0a1b2c".into()),
        ..SavedTerm::default()
    })
}

fn a() -> Home {
    Home::Tree {
        project: PathBuf::from("/p/a"),
        path: PathBuf::from("/p/a"),
    }
}

fn end(at: Instant, index: usize, shown: bool, name: &str) -> Ended {
    Ended {
        id: TabId(index as u64),
        at,
        home: a(),
        index,
        shown,
        tab: tab(name),
    }
}

fn names(live: &[(Home, SavedTab, bool)]) -> Vec<String> {
    live.iter()
        .map(|(_, tab, shown)| match tab {
            SavedTab::Terminal(SavedTerm { name, .. }) => {
                format!("{name}{}", if *shown { "*" } else { "" })
            }
            SavedTab::Doc { .. } | SavedTab::Ext { .. } => "doc".into(),
        })
        .collect()
}

#[test]
fn ended_tabs_go_back_in_their_places_within_the_grace() {
    let now = Instant::now();
    // Strip 1 2* 3 4, then 2 ends (3 shows), then 3 ends (4 shows).
    let live = vec![
        (Home::Others, tab("o"), true),
        (a(), tab("1"), false),
        (a(), tab("4"), true),
    ];
    let ended = [end(now, 1, true, "2"), end(now, 1, true, "3")];
    let merged = merged(live, &ended);
    assert_eq!(names(&merged), ["o*", "1", "2*", "3", "4"]);
    let saved = state(&[], merged, &HashMap::new(), &Home::Others, |_| false);
    assert_eq!(saved.others.tabs, vec![tab("o")]);
}

#[test]
fn an_end_past_its_strip_goes_last_in_its_home() {
    let now = Instant::now();
    let live = vec![(a(), tab("1"), true), (Home::Others, tab("o"), true)];
    let merged = merged(live, &[end(now, 5, false, "claude")]);
    assert_eq!(names(&merged), ["1*", "claude", "o*"]);
}

#[test]
fn ends_leave_after_their_grace() {
    let now = Instant::now();
    let mut ended = vec![end(now, 0, false, "1"), end(now + GRACE / 2, 0, false, "2")];
    assert!(!expire(&mut ended, now + GRACE / 3));
    assert_eq!(ended.len(), 2);
    assert!(expire(&mut ended, now + GRACE));
    assert_eq!(ended, vec![end(now + GRACE / 2, 0, false, "2")]);
    assert!(expire(&mut ended, now + GRACE * 2));
    assert!(ended.is_empty(), "two quick exits both go");
    assert_eq!(names(&merged(Vec::new(), &ended)), Vec::<String>::new());
}

#[test]
fn a_signal_quit_keeps_the_ends_and_a_plain_one_drops_them() {
    let now = Instant::now();
    let ended = vec![end(now, 0, true, "1"), end(now, 0, false, "claude")];
    let mut recalled = ended.clone();
    at_quit(&mut recalled, true);
    let live = vec![(a(), tab("2"), true)];
    assert_eq!(
        names(&merged(live.clone(), &recalled)),
        ["1*", "claude", "2"]
    );
    let mut plain = ended;
    at_quit(&mut plain, false);
    assert_eq!(names(&merged(live, &plain)), ["2*"]);
}
