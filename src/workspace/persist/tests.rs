use std::{collections::HashMap, path::PathBuf};

use super::{shape::*, *};
use crate::{
    projects::{
        Worktree, home_of,
        store::{SavedProject, SavedSpace, SavedTab, SavedTerm, SavedTree},
    },
    workspace::{
        projects::Trees,
        tabs::{Body, Tab},
    },
};

fn tab(folder: &str, name: &str) -> SavedTab {
    SavedTab::Terminal(SavedTerm {
        name: name.into(),
        shell: "/bin/zsh".into(),
        args: vec!["-l".into()],
        folder: (!folder.is_empty()).then(|| PathBuf::from(folder)),
        claude: (name == "claude").then(|| "6f1c2b3a-1d2e-4f5a-8b6c-7d8e9f0a1b2c".into()),
        ..SavedTerm::default()
    })
}

fn tree(project: &str, path: &str) -> Home {
    Home::Tree {
        project: PathBuf::from(project),
        path: PathBuf::from(path),
    }
}

/// A state as the snapshot writes it: spaces by path, worktrees as labels.
fn saved_state() -> State {
    let mut state = State::empty();
    state.selected = tree("/p/app", "/p/app-feat");
    state.projects = vec![
        SavedProject {
            folder: PathBuf::from("/p/app"),
            name: Some("App".into()),
            open: true,
            worktrees: vec![
                Worktree {
                    path: PathBuf::from("/p/app"),
                    branch: Some("main".into()),
                    head: None,
                },
                Worktree {
                    path: PathBuf::from("/p/app-feat"),
                    branch: None,
                    head: Some("abcdef0123456789".into()),
                },
            ],
            spaces: vec![
                SavedTree {
                    path: PathBuf::from("/p/app"),
                    shown: 0,
                    tabs: vec![tab("/p/app", "")],
                },
                SavedTree {
                    path: PathBuf::from("/p/app-feat"),
                    shown: 1,
                    tabs: vec![tab("/p/app-feat", "one"), tab("/p/app-feat/src", "claude")],
                },
            ],
            group: None,
            parent: None,
            show_worktrees: true,
            extension: None,
        },
        SavedProject {
            folder: PathBuf::from("/p/notes"),
            name: None,
            open: false,
            worktrees: Vec::new(),
            spaces: Vec::new(),
            group: None,
            parent: None,
            show_worktrees: false,
            extension: None,
        },
    ];
    state.others = SavedSpace {
        shown: 0,
        tabs: vec![tab("/tmp", "x"), tab("", "home")],
    };
    state
}

#[test]
fn a_restored_state_saves_as_it_was_while_dormant() {
    let original = saved_state();
    let mut next = 0;
    let (projects, dormant, selected) = parts(original.clone(), &mut next);
    assert_eq!(next, 2);
    assert_eq!(dormant.len(), 3);
    assert_eq!(selected, tree("/p/app", "/p/app-feat"));
    let Trees::Git(trees) = &projects[0].trees else {
        panic!("the cache lists worktrees");
    };
    assert_eq!(trees[1].label, "abcdef0", "a detached head shows short");
    assert!(
        trees.iter().all(|tree| !tree.missing),
        "no disk read at restore"
    );
    assert_eq!(state(&projects, Vec::new(), &dormant, &selected), original);
}

#[test]
fn live_tabs_save_in_order_with_the_one_shown() {
    let original = saved_state();
    let mut next = 0;
    let (projects, mut dormant, selected) = parts(original.clone(), &mut next);
    // The feature worktree woke: its tabs live, the second shown.
    let feat = tree("/p/app", "/p/app-feat");
    let asleep = dormant.remove(&feat).expect("dormant feature tabs");
    let live = asleep
        .tabs
        .into_iter()
        .enumerate()
        .map(|(at, saved)| (feat.clone(), saved, at == 1))
        .collect();
    assert_eq!(state(&projects, live, &dormant, &selected), original);
}

#[test]
fn tabs_asleep_save_back_as_they_were_in_their_places() {
    let mut original = saved_state();
    let feat = &mut original.projects[0].spaces[1].tabs;
    if let SavedTab::Terminal(term) = &mut feat[0] {
        (term.title, term.screen, term.screen_at) = ("vim".into(), "$ ls\nsrc".into(), 9);
        term.viewed = Some("/p/app".into());
    }
    // A document between them opened as the home woke.
    let doc = SavedTab::Doc {
        path: "/p/app-feat/README.md".into(),
    };
    feat.insert(1, doc.clone());
    original.projects[0].spaces[1].shown = 2;
    let (projects, mut dormant, selected) = parts(original.clone(), &mut 0);
    let home = tree("/p/app", "/p/app-feat");
    let asleep = dormant.remove(&home).expect("dormant feature tabs");
    let tabs: Vec<Option<Tab>> = (asleep.tabs.into_iter().enumerate())
        .map(|(at, saved)| match saved {
            SavedTab::Terminal(saved) => Some(Tab {
                id: TabId(at as u64),
                home: home.clone(),
                body: Body::Asleep(Box::new(saved)),
            }),
            _ => None,
        })
        .collect();
    let sleepers = || tabs.iter().flatten();
    assert_eq!(sleepers().count(), 2);
    assert!(sleepers().all(|tab| tab.asleep() && tab.term().is_none() && tab.kept()));
    assert_eq!(
        sleepers().filter_map(|tab| tab.claude()).count(),
        1,
        "its session waits with it"
    );
    let live = tabs
        .iter()
        .enumerate()
        .map(|(at, tab)| {
            let kept = tab.as_ref().map(|tab| match &tab.body {
                Body::Asleep(saved) => asleep_as(saved),
                _ => unreachable!("each is asleep"),
            });
            (
                home.clone(),
                kept.unwrap_or_else(|| doc.clone()),
                at == asleep.shown,
            )
        })
        .collect();
    assert_eq!(state(&projects, live, &dormant, &selected), original);
}

#[test]
fn a_home_opens_with_its_last_tab_or_none_and_keeps_which_was_last() {
    use super::wake::{last_shown, opens};
    use crate::settings::OpenWith;
    let home = tree("/p/app", "/p/app-feat");
    let last = TabId(7);
    for (with, open) in [(OpenWith::LastTab, Some(last)), (OpenWith::None, None)] {
        let (mut shown, mut resting) = (HashMap::new(), HashMap::new());
        assert_eq!(opens(with, &home, last, &mut shown, &mut resting), open);
        assert_eq!(shown.get(&home).copied(), open, "{with:?}");
        assert_eq!(last_shown(&home, &shown, &resting), Some(last), "{with:?}");
        assert_eq!(last_shown(&Home::Others, &shown, &resting), None);
        // A tab shown since is the last one.
        shown.insert(home.clone(), TabId(9));
        assert_eq!(last_shown(&home, &shown, &resting), Some(TabId(9)));
    }
}

#[test]
fn what_a_home_opens_with_counts_once_and_its_start_screen_stays() {
    use super::wake::{last_shown, opens, rests};
    use crate::settings::OpenWith;
    let home = tree("/p/app", "/p/app-feat");
    let (_, mut dormant, _) = parts(saved_state(), &mut 0);
    let (mut shown, mut resting) = (HashMap::new(), HashMap::new());
    // As `turn` picks the tab to show, `last` each home's saved one.
    let mut enter = |with, shown: &mut HashMap<Home, TabId>, resting: &mut HashMap<Home, TabId>| {
        let woken = dormant.remove(&home).map(|_| TabId(1));
        woken
            .and_then(|last| opens(with, &home, last, shown, resting))
            .or_else(|| shown.get(&home).copied())
    };
    assert_eq!(enter(OpenWith::None, &mut shown, &mut resting), None);
    assert_eq!(
        enter(OpenWith::LastTab, &mut shown, &mut resting),
        None,
        "left on its start screen"
    );
    (_, _) = (resting.remove(&home), shown.insert(home.clone(), TabId(2)));
    assert_eq!(
        enter(OpenWith::None, &mut shown, &mut resting),
        Some(TabId(2)),
        "left on a tab"
    );
    assert_eq!(rests(&home, &mut shown, &mut resting), Some(TabId(2)));
    assert_eq!(enter(OpenWith::LastTab, &mut shown, &mut resting), None);
    assert_eq!(last_shown(&home, &shown, &resting), Some(TabId(2)), "saved");
    assert_eq!(
        rests(&home, &mut shown, &mut resting),
        None,
        "there already"
    );
    assert_eq!(last_shown(&home, &shown, &resting), Some(TabId(2)));
}

#[test]
fn live_and_dormant_tabs_of_one_home_both_save() {
    let others = Home::Others;
    let dormant = HashMap::from([(
        others.clone(),
        Dormant {
            shown: 0,
            tabs: vec![tab("/b", "")],
        },
    )]);
    let live = vec![(others.clone(), tab("/a", ""), true)];
    let saved = state(&[], live, &dormant, &others);
    assert_eq!(saved.others.tabs, vec![tab("/a", ""), tab("/b", "")]);
    assert_eq!(saved.others.shown, 0);
}

#[test]
fn a_selected_home_whose_project_is_gone_is_others() {
    let mut state = State::empty();
    state.selected = tree("/p/gone", "/p/gone");
    let (_, dormant, selected) = parts(state, &mut 0);
    assert_eq!(selected, Home::Others);
    assert!(dormant.is_empty());
}

#[test]
fn the_command_lines_folder_opens_in_its_home() {
    let (projects, ..) = parts(saved_state(), &mut 0);
    let listed: Vec<(PathBuf, Vec<PathBuf>)> = projects
        .iter()
        .map(|project| {
            let paths = match &project.trees {
                Trees::Git(trees) => trees.iter().map(|tree| tree.path.clone()).collect(),
                _ => Vec::new(),
            };
            (project.folder.clone(), paths)
        })
        .collect();
    let home = |folder: &str| home_of(&listed, std::path::Path::new(folder));
    assert_eq!(home("/p/app-feat/src"), tree("/p/app", "/p/app-feat"));
    assert_eq!(home("/p/app/docs"), tree("/p/app", "/p/app"));
    assert_eq!(home("/p/notes"), tree("/p/notes", "/p/notes"));
    assert_eq!(home("/elsewhere"), Home::Others);
}

#[test]
fn saves_land_in_order_and_an_older_one_passes_by() {
    let folder = tempfile_dir();
    let path = folder.join("workspace.json");
    let writer = Writer::new(path.clone(), None);
    let mut first = State::empty();
    first.selected = tree("/p/a", "/p/a");
    let second = State::empty();
    assert!(writer.write(2, &second).expect("the second saves"));
    assert!(!writer.write(1, &first).expect("the first passes by"));
    assert!(!writer.write(2, &first).expect("a repeat passes by"));
    assert!(
        !writer
            .write(3, &second)
            .expect("the same state writes nothing")
    );
    match store::load(&path).expect("the file reads") {
        store::Loaded::Ok(state) => assert_eq!(state, second),
        other => panic!("not saved: {other:?}"),
    }
    std::fs::remove_dir_all(folder).expect("the temp folder goes");
}

#[test]
fn a_corrupt_file_starts_empty_and_names_its_backup() {
    let folder = tempfile_dir();
    let path = folder.join("workspace.json");
    std::fs::write(&path, "{ not json").expect("the file writes");
    let Loaded::Corrupt { backup } = store::load(&path).expect("the file reads") else {
        panic!("a corrupt file loads as corrupt");
    };
    assert!(backup.is_file());
    assert!(!path.exists());
    // The writer saw no file, so the first save writes a fresh one.
    let writer = Writer::new(path.clone(), modified(&path));
    assert!(writer.write(1, &State::empty()).expect("a fresh save"));
    std::fs::remove_dir_all(folder).expect("the temp folder goes");
}

fn tempfile_dir() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("time")
        .as_nanos();
    let folder = std::env::temp_dir().join(format!("ely-persist-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("the temp folder");
    folder
}

#[test]
fn a_document_whose_file_is_gone_waits_to_wake_as_any_tab() {
    let mut original = State::empty();
    let gone = SavedTab::Doc {
        path: PathBuf::from("/nowhere/elyterminal-gone.md"),
    };
    original.others.tabs = vec![tab("/a", ""), gone.clone()];
    original.others.shown = 1;
    let mut next = 0;
    let (projects, dormant, selected) = parts(original.clone(), &mut next);
    let asleep = &dormant[&Home::Others];
    assert_eq!(asleep.tabs[1], gone);
    assert_eq!(state(&projects, Vec::new(), &dormant, &selected), original);
}

#[test]
fn a_plain_tab_keeps_its_screen_and_an_agent_s_keeps_none() {
    let read = || "$ ls\nsrc".to_string();
    assert_eq!(
        kept_screen(true, false, None, read, 9),
        ("$ ls\nsrc".into(), 9)
    );
    assert_eq!(kept_screen(true, true, None, read, 9), (String::new(), 0));
    assert_eq!(kept_screen(false, false, None, read, 9), (String::new(), 0));
    assert_eq!(
        kept_screen(true, false, None, String::new, 9),
        (String::new(), 0)
    );
    let woke = Some(("old", 3));
    assert_eq!(
        kept_screen(true, false, woke, read, 9),
        ("old".into(), 3),
        "nothing new keeps the old"
    );
    assert_eq!(kept_screen(true, true, woke, read, 9), (String::new(), 0));
}

#[test]
fn a_saved_screen_round_trips_and_none_writes_none() {
    let mut kept = tab("/p", "plain");
    if let SavedTab::Terminal(term) = &mut kept {
        (term.screen, term.screen_at) = ("$ make\nok".into(), 1_700_000_000);
    }
    let text = serde_json::to_string(&kept).unwrap();
    assert!(text.contains("\"screen\":\"$ make\\nok\""), "{text}");
    assert_eq!(serde_json::from_str::<SavedTab>(&text).unwrap(), kept);
    let bare = serde_json::to_string(&tab("/p", "plain")).unwrap();
    assert!(!bare.contains("screen"), "{bare}");
}

#[test]
fn an_older_file_s_homes_keep_every_tab_through_load_and_save() {
    let folder = tempfile_dir();
    let path = folder.join("workspace.json");
    let old = |dir: &str| {
        format!(
            r#"{{"kind":"terminal","name":"","shell":"","args":[],"folder":"{dir}","claude":null}}"#
        )
    };
    let space = |dir: &str| {
        format!(
            r#"{{"path":"{dir}","shown":2,"tabs":[{0},{0},{0}]}}"#,
            old(dir)
        )
    };
    let project = |dir: &str| {
        format!(
            r#"{{"folder":"{dir}","name":null,"open":true,"worktrees":[],"spaces":[{}]}}"#,
            space(dir)
        )
    };
    let text = format!(
        r#"{{"version":1,"selected":{{"tree":{{"project":"/p/a","path":"/p/a"}}}},"projects":[{},{}],"others":{{"shown":0,"tabs":[{},{}]}},"panels":[]}}"#,
        project("/p/a"),
        project("/p/b"),
        old("/tmp"),
        old("/tmp"),
    );
    std::fs::write(&path, text).expect("the file writes");
    let Loaded::Ok(loaded) = store::load(&path).expect("the file reads") else {
        panic!("an older file loads");
    };
    let mut next = 0;
    let (projects, dormant, selected) = parts(loaded.clone(), &mut next);
    let counts = |home: &Home| dormant[home].tabs.len();
    assert_eq!(counts(&tree("/p/a", "/p/a")), 3);
    assert_eq!(counts(&tree("/p/b", "/p/b")), 3);
    assert_eq!(counts(&Home::Others), 2);
    let again = state(&projects, Vec::new(), &dormant, &selected);
    assert_eq!(again.projects, loaded.projects);
    assert_eq!(again.others, loaded.others);
    let writer = Writer::new(path.clone(), modified(&path));
    assert!(writer.write(1, &again).expect("a save"));
    let Loaded::Ok(back) = store::load(&path).expect("the file reads") else {
        panic!("the saved file loads");
    };
    assert_eq!(back.projects, loaded.projects);
    std::fs::remove_dir_all(folder).expect("the temp folder goes");
}

#[test]
fn an_extension_s_entry_restores_hidden_with_its_tabs_and_saves_back() {
    let mut original = saved_state();
    let mut acme = SavedProject::ext("acme", PathBuf::from("/c/extensions/acme"));
    let logs = SavedTab::Ext {
        extension: "acme".into(),
        view: "logs".into(),
        label: "Logs".into(),
    };
    acme.spaces = vec![SavedTree {
        path: acme.folder.clone(),
        shown: 1,
        tabs: vec![logs, tab("", "")],
    }];
    acme.open = false;
    original.projects.insert(0, acme);
    original.selected = Home::Ext("acme".into());
    let (projects, dormant, selected) = parts(original.clone(), &mut 0);
    assert_eq!(selected, Home::Ext("acme".into()));
    assert_eq!(projects[0].home(), Home::Ext("acme".into()));
    assert_eq!(projects[0].trees, Trees::Plain);
    let ext = projects[0].ext.as_ref().expect("an extension's entry");
    assert!(!ext.live, "hidden until the extensions are read");
    assert_eq!(dormant[&Home::Ext("acme".into())].tabs.len(), 2);
    assert_eq!(state(&projects, Vec::new(), &dormant, &selected), original);
    let mut gone = State::empty();
    gone.selected = Home::Ext("gone".into());
    assert_eq!(parts(gone, &mut 0).2, Home::Others);
}
