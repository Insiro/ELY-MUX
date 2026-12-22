use std::path::PathBuf;

use super::*;

fn tree(path: &str) -> Home {
    Home::Tree {
        project: PathBuf::from(path),
        path: PathBuf::from(path),
    }
}

#[test]
fn a_strip_holds_its_home_s_tabs_in_order() {
    let homes = [
        Home::Others,
        tree("/a"),
        Home::Others,
        tree("/b"),
        Home::Others,
    ];
    assert_eq!(strip(&homes, &Home::Others), [0, 2, 4]);
    assert_eq!(strip(&homes, &tree("/a")), [1]);
    assert!(strip(&homes, &tree("/c")).is_empty());
}

#[test]
fn closing_shows_the_next_tab_else_the_one_before() {
    let ids = [TabId(4), TabId(7), TabId(9)];
    assert_eq!(neighbor(&ids, TabId(4)), Some(TabId(7)), "the first went");
    assert_eq!(
        neighbor(&ids, TabId(7)),
        Some(TabId(9)),
        "a middle one went"
    );
    assert_eq!(neighbor(&ids, TabId(9)), Some(TabId(7)), "the last went");
    assert_eq!(neighbor(&[TabId(1)], TabId(1)), None, "the only one went");
    assert_eq!(neighbor(&ids, TabId(5)), None, "not in the strip");
}

#[test]
fn stepping_goes_round_the_ends() {
    assert_eq!(step(0, 3, true), 1);
    assert_eq!(step(2, 3, true), 0);
    assert_eq!(step(0, 3, false), 2);
    assert_eq!(step(1, 3, false), 0);
    assert_eq!(step(0, 1, true), 0);
    assert_eq!(step(0, 1, false), 0);
}

#[test]
fn stepping_from_none_shown_starts_at_an_end() {
    assert_eq!(stepped(None, 3, true), Some(0));
    assert_eq!(stepped(None, 3, false), Some(2));
    assert_eq!(stepped(None, 0, true), None);
    assert_eq!(stepped(None, 0, false), None);
    assert_eq!(stepped(Some(2), 3, true), Some(0));
}

#[test]
fn a_move_in_the_strip_moves_the_tab_among_all() {
    let mut homes = vec![
        (Home::Others, 'a'),
        (tree("/x"), 'x'),
        (Home::Others, 'b'),
        (tree("/y"), 'y'),
        (Home::Others, 'c'),
    ];
    let shown = |homes: &[(Home, char)]| -> String {
        let all: Vec<Home> = homes.iter().map(|(home, _)| home.clone()).collect();
        strip(&all, &Home::Others)
            .into_iter()
            .map(|at| homes[at].1)
            .collect()
    };
    let drag = |homes: &mut Vec<(Home, char)>, from, to| {
        let all: Vec<Home> = homes.iter().map(|(home, _)| home.clone()).collect();
        let (from, to) = moved(&strip(&all, &Home::Others), from, to).expect("in the strip");
        let tab = homes.remove(from);
        homes.insert(to, tab);
    };
    drag(&mut homes, 0, 2);
    assert_eq!(shown(&homes), "bca", "the first went last");
    drag(&mut homes, 2, 0);
    assert_eq!(shown(&homes), "abc", "and back");
    drag(&mut homes, 1, 0);
    assert_eq!(shown(&homes), "bac");
    let others: String = homes
        .iter()
        .filter(|(home, _)| *home != Home::Others)
        .map(|(_, name)| *name)
        .collect();
    assert_eq!(others, "xy", "other homes keep their order");
    assert_eq!(moved(&[0, 2], 0, 2), None, "past the strip");
}

#[test]
fn a_tab_asleep_is_called_by_its_name_then_its_last_title() {
    use super::body::sleeper_title;
    use crate::projects::store::SavedTerm;
    let id = || Some("6f1c2b3a-1d2e-4f5a-8b6c-7d8e9f0a1b2c".to_string());
    let mut saved = SavedTerm {
        name: "Build".into(),
        title: "cargo".into(),
        folder: Some("/p/app".into()),
        claude: id(),
        ..SavedTerm::default()
    };
    assert_eq!(sleeper_title(&saved), "Build");
    saved.name.clear();
    assert_eq!(sleeper_title(&saved), "cargo");
    saved.title.clear();
    assert_eq!(sleeper_title(&saved), "Claude");
    (saved.claude, saved.codex) = (None, id());
    assert_eq!(sleeper_title(&saved), "Codex");
    saved.codex = None;
    assert_eq!(sleeper_title(&saved), "app");
    saved.folder = None;
    assert_eq!(sleeper_title(&saved), crate::identity::name());
}
