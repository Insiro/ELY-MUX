//! Extensions' entries in `workspace.json`: kept like projects, checked, and their tabs moved in from older files.

use std::fs;

use super::{corrupt, folder, json, state, tab};
use crate::projects::{
    Home,
    store::{Loaded, SavedGroup, SavedPanel, SavedProject, SavedTab, SavedTree, load, save},
};

fn view(ext: &str, view: &str) -> SavedTab {
    SavedTab::Ext {
        extension: ext.into(),
        view: view.into(),
        label: view.into(),
    }
}

fn entry(id: &str, tabs: Vec<SavedTab>) -> SavedProject {
    let mut entry = SavedProject::ext(id, format!("/c/extensions/{id}").into());
    entry.spaces = vec![SavedTree {
        path: entry.folder.clone(),
        shown: 1,
        tabs,
        slept: false,
    }];
    entry
}

#[test]
fn an_entry_keeps_its_place_group_shut_state_and_tabs() {
    let folder = folder("ws-ext-round");
    let path = folder.join("workspace.json");
    let mut saved = state(None);
    let mut acme = entry("acme", vec![view("acme", "logs"), tab(None)]);
    acme.group = Some(0);
    acme.open = false;
    saved.projects.insert(0, acme);
    saved.projects[1].group = Some(0);
    saved.groups = vec![SavedGroup {
        name: "Work".into(),
        open: true,
    }];
    saved.selected = Home::Ext("acme".into());
    saved.panels.push(SavedPanel {
        home: Home::Ext("acme".into()),
        tab: None,
        preview: None,
        open: Vec::new(),
    });
    save(&path, &saved).expect("saves");
    let text = fs::read_to_string(&path).expect("reads");
    assert!(text.contains(r#""extension": "acme""#), "{text}");
    assert!(text.contains(r#""ext": "acme""#), "{text}");
    assert!(!text.contains("shut_sections"), "{text}");
    assert_eq!(load(&path).expect("loads"), Loaded::Ok(saved));
    fs::remove_dir_all(folder).expect("cleanup");
}

#[test]
fn an_entry_that_nests_or_repeats_makes_the_file_unusable() {
    corrupt(
        "ws-ext-parent",
        &json(|state| {
            let mut acme = entry("acme", Vec::new());
            acme.parent = Some(0);
            state.projects.push(acme);
        }),
    );
    corrupt(
        "ws-ext-host",
        &json(|state| {
            state.projects.insert(0, entry("acme", Vec::new()));
            state.projects[1].parent = Some(0);
        }),
    );
    corrupt(
        "ws-ext-twice",
        &json(|state| {
            state.projects.push(entry("acme", Vec::new()));
            state.projects.push(entry("acme", Vec::new()));
        }),
    );
    corrupt(
        "ws-ext-spaces",
        &json(|state| {
            let mut acme = entry("acme", vec![view("acme", "a")]);
            acme.spaces.push(acme.spaces[0].clone());
            state.projects.push(acme);
        }),
    );
    corrupt(
        "ws-ext-id",
        &json(|state| state.projects.push(entry(".bad", Vec::new()))),
    );
    corrupt(
        "ws-ext-home",
        &json(|state| state.selected = Home::Ext("a/b".into())),
    );
}

#[test]
fn an_older_file_loads_and_its_extension_tabs_move_to_their_entries() {
    let folder = folder("ws-ext-old");
    let path = folder.join("workspace.json");
    let mut old = state(None);
    old.projects[0].spaces[0].tabs = vec![view("acme", "logs"), tab(None), view("beta", "a")];
    old.projects[0].spaces[0].shown = 1;
    old.others.tabs = vec![view("acme", "logs"), view("acme", "audit")];
    old.others.shown = 1;
    let mut text = serde_json::to_string(&old).expect("encodes");
    text = text.replacen('{', r#"{"shut_sections":["acme","acme#0"],"#, 1);
    fs::write(&path, &text).expect("writes");
    let Loaded::Ok(mut state) = load(&path).expect("loads") else {
        panic!("an older file loads");
    };
    assert_eq!(state.shut_sections, ["acme", "acme#0"]);
    let root = folder.join("extensions");
    assert_eq!(state.migrate_ext(|id| root.join(id)), 4);
    let app = &state.projects[0].spaces[0];
    assert_eq!((app.shown, app.tabs.clone()), (0, vec![tab(None)]));
    assert!(state.others.tabs.is_empty());
    let entries: Vec<_> = (state.projects.iter().skip(1))
        .map(|p| {
            (
                p.extension.clone(),
                p.folder.clone(),
                p.spaces[0].tabs.clone(),
            )
        })
        .collect();
    assert_eq!(
        entries,
        [
            (
                Some("acme".into()),
                root.join("acme"),
                vec![view("acme", "logs"), view("acme", "audit")]
            ),
            (
                Some("beta".into()),
                root.join("beta"),
                vec![view("beta", "a")]
            ),
        ]
    );
    assert_eq!(state.migrate_ext(|id| root.join(id)), 0);
    save(&path, &state).expect("saves");
    let text = fs::read_to_string(&path).expect("reads");
    assert!(!text.contains("shut_sections"), "{text}");
    fs::remove_dir_all(folder).expect("cleanup");
}
