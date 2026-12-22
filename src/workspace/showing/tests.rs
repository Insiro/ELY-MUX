use std::path::PathBuf;

use super::*;

const A: TabId = TabId(1);
const B: TabId = TabId(2);
const C: TabId = TabId(3);

fn tree(path: &str) -> Home {
    Home::Tree {
        project: PathBuf::from(path),
        path: PathBuf::from(path),
    }
}

/// `home` on its start screen, `last` shown before.
fn rested(home: &Home, last: TabId) -> Showing {
    let mut showing = Showing::default();
    showing.opens(home, last, OpenWith::None, false);
    showing
}

fn shown(home: &Home, id: TabId) -> Showing {
    let mut showing = Showing::default();
    showing.opens(home, id, OpenWith::LastTab, false);
    showing
}

#[test]
fn a_home_opens_with_its_last_tab_or_none_and_keeps_which_was_last() {
    let home = tree("/a");
    for (with, open) in [(OpenWith::LastTab, Some(A)), (OpenWith::None, None)] {
        let mut showing = Showing::default();
        showing.opens(&home, A, with, false);
        assert_eq!(showing.get(&home), open, "{with:?}");
        assert_eq!(showing.last(&home), Some(A), "{with:?}");
        assert_eq!(showing.last(&Home::Others), None);
        showing.shows(&home, B);
        assert_eq!(showing.last(&home), Some(B), "a tab shown since is last");
    }
}

#[test]
fn what_a_home_opens_with_counts_once_and_its_start_screen_stays() {
    let home = tree("/a");
    let mut showing = shown(&home, A);
    showing.rests(&home);
    showing.rests(&home);
    assert_eq!((showing.get(&home), showing.last(&home)), (None, Some(A)));
    // The folder came back under a home left on its start screen, or on a tab.
    showing.opens(&home, B, OpenWith::LastTab, false);
    assert_eq!((showing.get(&home), showing.last(&home)), (None, Some(A)));
    showing.shows(&home, C);
    showing.opens(&home, B, OpenWith::None, false);
    assert_eq!(showing.get(&home), Some(C));
}

#[test]
fn a_tab_shown_tells_what_stood_before_it() {
    let home = tree("/a");
    let mut showing = rested(&home, A);
    assert_eq!(showing.shows(&home, B), (Some(A), true), "the start screen");
    assert_eq!(showing.shows(&home, B), (None, false), "itself, home again");
    assert_eq!(showing.shows(&home, C), (Some(B), false), "a tab");
    showing.rests(&home);
    assert_eq!(showing.shows(&home, C), (None, true), "itself, rested");
}

#[test]
fn a_diff_opened_from_the_start_screen_closes_back_to_it() {
    let home = tree("/a");
    let mut showing = rested(&home, A);
    let (back, start) = showing.shows(&home, B);
    // Whether its home is in front or not.
    for front in [true, false] {
        assert_eq!(
            showing.closes(&home, B, back, (front, start)),
            Closed::Starts
        );
        assert_eq!((showing.get(&home), showing.last(&home)), (None, Some(A)));
        showing.shows(&home, B);
    }
}

#[test]
fn a_closed_tab_leaves_its_place_to_the_next() {
    let home = tree("/a");
    let mut showing = shown(&home, A);
    assert_eq!(
        showing.closes(&home, B, Some(C), (true, false)),
        Closed::Stays
    );
    assert_eq!(showing.get(&home), Some(A));
    assert_eq!(
        showing.closes(&home, A, Some(B), (true, false)),
        Closed::Shows(B)
    );
    assert_eq!(showing.get(&home), None, "in front, the caller shows it");
    let mut showing = shown(&home, A);
    assert_eq!(
        showing.closes(&home, A, Some(B), (false, false)),
        Closed::Shows(B)
    );
    assert_eq!(showing.get(&home), Some(B));
    assert_eq!(
        showing.closes(&home, B, None, (true, true)),
        Closed::Empty,
        "no tab is left for a start screen to stand over"
    );
    assert_eq!(showing.last(&home), None);
}

#[test]
fn a_neighbor_asleep_takes_a_closed_tab_s_place_under_the_start_screen() {
    let home = tree("/a");
    for front in [true, false] {
        let mut showing = shown(&home, A);
        assert_eq!(
            showing.closes(&home, A, Some(B), (front, true)),
            Closed::Starts
        );
        assert_eq!((showing.get(&home), showing.last(&home)), (None, Some(B)));
    }
}

#[test]
fn a_rested_tab_closed_leaves_the_start_screen_and_its_neighbor_last() {
    let home = tree("/a");
    let mut showing = rested(&home, A);
    assert_eq!(
        showing.closes(&home, A, Some(B), (true, false)),
        Closed::Stays
    );
    assert_eq!((showing.get(&home), showing.last(&home)), (None, Some(B)));
    showing.closes(&home, B, None, (true, false));
    assert_eq!(showing.last(&home), None);
}

#[test]
fn a_tab_moved_is_shown_where_none_was_and_leaves_its_neighbor() {
    let (old, home) = (Home::Others, tree("/a"));
    let homes = (&old, &home);
    let mut showing = shown(&old, A);
    assert!(showing.moves(A, homes, Some(B), false), "it showed");
    assert_eq!((showing.get(&old), showing.get(&home)), (Some(B), Some(A)));

    let mut showing = rested(&old, A);
    assert!(!showing.moves(A, homes, Some(B), false));
    assert_eq!((showing.get(&old), showing.last(&old)), (None, Some(B)));
    assert_eq!(showing.get(&home), Some(A), "the home showed none");

    let mut showing = shown(&old, B);
    showing.moves(A, homes, Some(B), true);
    assert_eq!((showing.get(&old), showing.get(&home)), (Some(B), None));
    assert_eq!(showing.last(&home), Some(A), "selected, its screen stays");

    for with in [OpenWith::LastTab, OpenWith::None] {
        let mut showing = shown(&old, B);
        showing.opens(&home, C, with, false);
        let before = showing.get(&home);
        showing.moves(A, homes, Some(B), false);
        assert_eq!(showing.get(&home), before, "what the home shows stays");
        assert_eq!(showing.last(&home), Some(C));
    }

    let mut showing = shown(&old, A);
    showing.moves(A, homes, None, false);
    assert_eq!(showing.last(&old), None, "no tab is left there");
}

#[test]
fn a_home_put_to_sleep_stands_on_its_start_screen_until_a_tab_shows() {
    let home = tree("/a");
    let mut showing = shown(&home, A);
    showing.sleeps(&home);
    showing.sleeps(&home);
    assert!(showing.slept(&home) && !showing.slept(&Home::Others));
    assert_eq!((showing.get(&home), showing.last(&home)), (None, Some(A)));
    // A neighbor closed leaves it asleep; a tab opened wakes it.
    showing.closes(&home, A, Some(B), (true, false));
    assert!(showing.slept(&home));
    assert_eq!(showing.last(&home), Some(B));
    showing.shows(&home, B);
    assert!(!showing.slept(&home));
    showing.rests(&home);
    assert!(!showing.slept(&home), "a start screen alone is no sleep");
}

#[test]
fn a_home_that_slept_opens_with_its_start_screen_whatever_the_settings_say() {
    let home = tree("/a");
    for with in [OpenWith::LastTab, OpenWith::None] {
        let mut showing = Showing::default();
        showing.opens(&home, A, with, true);
        assert_eq!((showing.get(&home), showing.last(&home)), (None, Some(A)));
        assert!(showing.slept(&home), "{with:?}: it saves back as slept");
    }
    let mut showing = shown(&home, B);
    showing.opens(&home, A, OpenWith::LastTab, true);
    assert!(!showing.slept(&home), "a tab opened in it already");
}

#[test]
fn a_home_left_without_tabs_sleeps_no_more() {
    let (home, other) = (tree("/a"), tree("/b"));
    let slept = || {
        let mut showing = shown(&home, A);
        showing.sleeps(&home);
        showing
    };
    let mut showing = slept();
    showing.closes(&home, A, None, (true, false));
    assert!(!showing.slept(&home));
    let mut showing = slept();
    showing.moves(A, (&home, &other), None, false);
    assert!(!showing.slept(&home) && !showing.slept(&other));
    let mut showing = slept();
    showing.forget(|gone| *gone == home);
    assert!(!showing.slept(&home));
}
