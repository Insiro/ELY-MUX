use std::path::PathBuf;

use gpui::px;

use super::*;
use crate::{
    projects::store::{self, Loaded, State},
    workspace::projects::{Listing, Trees, children},
};

fn group(id: u64, open: bool) -> Group {
    Group {
        id,
        name: format!("g{id}"),
        open,
    }
}

#[test]
fn others_is_pinned_first_then_groups_at_their_first_project() {
    use Entry::{Gap, Group as G, Others};
    let p = |at, member| Entry::Project { at, member };
    assert_eq!(
        entries(&grouped(&[None, None]), &[]),
        [Others, p(0, false), p(1, false), Gap]
    );
    assert_eq!(entries(&[], &[]), [Others, Gap]);
    // Projects 0 and 2 lie in group 7, which draws where project 0 stands.
    let of = [Some(7), None, Some(7)];
    let groups = [group(7, true), group(8, true)];
    assert_eq!(
        entries(&grouped(&of), &groups),
        [Others, G(0), p(0, true), p(2, true), p(1, false), G(1), Gap],
        "an empty group draws last"
    );
}

#[test]
fn a_shut_group_hides_its_projects() {
    use Entry::{Gap, Group as G, Others};
    let of = [None, Some(7), Some(7)];
    assert_eq!(
        entries(&grouped(&of), &[group(7, false)]),
        [
            Others,
            Entry::Project {
                at: 0,
                member: false
            },
            G(0),
            Gap
        ]
    );
}

#[test]
fn a_group_s_row_takes_a_drop_in_and_middles_pick_the_rest() {
    let spots = [
        (Spot::Project(1), (px(0.0), px(30.0))),
        (Spot::Group(7), (px(30.0), px(60.0))),
        (Spot::Project(2), (px(60.0), px(90.0))),
    ];
    assert_eq!(
        aim(&spots, px(-20.0), groups_take, |_| None),
        Target::Before(Spot::Project(1))
    );
    assert_eq!(
        aim(&spots, px(20.0), groups_take, |_| None),
        Target::Before(Spot::Group(7))
    );
    assert_eq!(
        aim(&spots, px(31.0), groups_take, |_| None),
        Target::Into(7)
    );
    assert_eq!(
        aim(&spots, px(70.0), groups_take, |_| None),
        Target::Before(Spot::Project(2))
    );
    assert_eq!(aim(&spots, px(80.0), groups_take, |_| None), Target::End);
}

#[test]
fn a_drop_takes_the_group_of_the_row_it_lands_before() {
    // Projects 1 and 3 in group 7, then 2 alone.
    let list = [(1, Some(7)), (3, Some(7)), (2, None)];
    let before = |id| Target::Before(Spot::Project(id));
    assert_eq!(
        landing(&placed(&list), 2, before(3)),
        Some((1, Some(7), None))
    );
    assert_eq!(
        landing(&placed(&list), 1, Target::Before(Spot::Group(7))),
        Some((0, None, None))
    );
    assert_eq!(
        landing(&placed(&list), 3, Target::Into(7)),
        None,
        "already last in it"
    );
    assert_eq!(
        landing(&placed(&list), 2, Target::Into(7)),
        Some((2, Some(7), None))
    );
    assert_eq!(
        landing(&placed(&list), 1, Target::Into(7)),
        Some((1, Some(7), None))
    );
    assert_eq!(
        landing(&placed(&list), 1, Target::End),
        Some((2, None, None))
    );
    assert_eq!(landing(&placed(&list), 2, Target::End), None);
    assert_eq!(landing(&placed(&list), 1, before(1)), None);
    assert_eq!(
        landing(&placed(&list), 9, Target::End),
        None,
        "a gone project"
    );
    assert_eq!(
        landing(&placed(&list), 2, Target::Into(8)),
        Some((2, Some(8), None)),
        "an empty group takes it last"
    );
}

#[test]
fn a_group_s_sole_project_dropped_before_its_row_stays_in_place() {
    let list = [(1, None), (2, Some(7)), (3, None)];
    let before = Target::Before(Spot::Group(7));
    assert_eq!(landing(&placed(&list), 2, before), Some((1, None, None)));
    assert_eq!(landing(&placed(&list), 3, before), Some((1, None, None)));
    assert_eq!(
        landing(&placed(&list), 1, before),
        None,
        "already just before it"
    );
}

#[test]
fn groups_save_by_place_and_come_back_with_their_projects() {
    let groups = [group(4, true), group(9, false)];
    let (kept, places) = saved(&groups, &grouped(&[Some(9), None, Some(4), Some(5)]));
    assert_eq!(kept.len(), 2);
    assert_eq!(
        places,
        [(Some(1), None), (None, None), (Some(0), None), (None, None)],
        "a gone group is none"
    );
    let mut next = 10;
    let (back, ids) = restored(kept, &places, &[100, 101, 102, 103], &mut next);
    assert_eq!(next, 12);
    assert_eq!(
        back[1],
        Group {
            id: 11,
            ..group(9, false)
        }
    );
    assert_eq!(
        ids,
        [
            (Some(11), None),
            (None, None),
            (Some(10), None),
            (None, None)
        ]
    );
}

fn folder() -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ely-groups-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the temp folder");
    dir
}

#[test]
fn a_file_without_groups_loads_and_a_file_with_them_round_trips() {
    let dir = folder();
    let path = dir.join("workspace.json");
    let old = r#"{"version":1,"selected":"others","projects":[{"folder":"/p/a","name":null,"open":true,"worktrees":[],"spaces":[]}],"others":{"shown":0,"tabs":[]}}"#;
    std::fs::write(&path, old).expect("the file writes");
    let Loaded::Ok(mut state) = store::load(&path).expect("the file reads") else {
        panic!("an older file loads");
    };
    assert!(state.groups.is_empty());
    assert_eq!(state.projects[0].group, None);
    assert!(
        !state.projects[0].show_worktrees,
        "worktrees hide by default"
    );
    let text = serde_json::to_string(&state).expect("encodes");
    assert!(
        !text.contains("groups") && !text.contains("show_worktrees"),
        "{text}"
    );
    state.groups = vec![store::SavedGroup {
        name: "Work".into(),
        open: false,
    }];
    state.projects[0].group = Some(0);
    state.projects[0].show_worktrees = true;
    store::save(&path, &state).expect("saves");
    let Loaded::Ok(back) = store::load(&path).expect("the file reads") else {
        panic!("the saved file loads");
    };
    assert_eq!(back, state);
    // A project naming a group the file lacks makes the file unusable.
    let mut broken: State = back;
    broken.projects[0].group = Some(3);
    store::save(&path, &broken).expect("saves");
    assert!(matches!(store::load(&path), Ok(Loaded::Corrupt { .. })));
    std::fs::remove_dir_all(dir).expect("the temp folder goes");
}

fn tree(path: &str) -> Tree {
    Tree {
        path: PathBuf::from(path),
        label: path.into(),
        branch: None,
        head: None,
        missing: false,
    }
}

fn app(group: Option<u64>) -> Project {
    Project {
        id: 0,
        folder: PathBuf::from("/p/app"),
        name: None,
        open: true,
        trees: Trees::Git(vec![tree("/p/app"), tree("/p/app-a"), tree("/p/app-b")]),
        listing: Listing::default(),
        group,
        parent: None,
        show_trees: false,
        ext: None,
    }
}

#[test]
fn a_deleted_group_leaves_its_projects_out_of_any_group() {
    let mut groups = vec![group(4, true), group(9, true)];
    let mut projects = [app(Some(4)), app(Some(9)), app(Some(4)), app(None)];
    let (gone, count) = delete(&mut groups, &mut projects, 4).expect("a group");
    assert_eq!((gone.id, count), (4, 2));
    assert_eq!(groups, [group(9, true)]);
    let left: Vec<_> = projects.iter().map(|p| p.group).collect();
    assert_eq!(left, [None, Some(9), None, None], "every project stays");
    assert!(delete(&mut groups, &mut projects, 4).is_none());
}

#[test]
fn a_tab_views_its_project_s_listed_worktrees_the_main_one_too() {
    use crate::workspace::viewed::view_choices;
    let mut project = app(None);
    let picked = PathBuf::from("/p/app-b");
    let choices = view_choices(&project, Some(&picked));
    let shown: Vec<_> = choices
        .iter()
        .map(|(p, _, on)| (p.to_str().unwrap(), *on))
        .collect();
    assert_eq!(
        shown,
        [("/p/app", false), ("/p/app-a", false), ("/p/app-b", true)]
    );
    if let Trees::Git(trees) = &mut project.trees {
        trees[2].missing = true;
    }
    assert_eq!(
        view_choices(&project, None).len(),
        2,
        "a missing one is passed by"
    );
    project.trees = Trees::Plain;
    assert!(view_choices(&project, None).is_empty());
}

#[test]
fn hidden_worktrees_keep_only_the_selected_one() {
    let mut project = Project {
        id: 0,
        folder: PathBuf::from("/p/app"),
        name: None,
        open: true,
        trees: Trees::Git(vec![tree("/p/app"), tree("/p/app-a"), tree("/p/app-b")]),
        listing: Listing::default(),
        group: None,
        parent: None,
        show_trees: false,
        ext: None,
    };
    let home = |path: &str| Home::Tree {
        project: PathBuf::from("/p/app"),
        path: PathBuf::from(path),
    };
    let rows = |project: &Project, selected: &Home| {
        let rows = shown_trees(project, children(project, []), selected);
        rows.into_iter().map(|tree| tree.path).collect::<Vec<_>>()
    };
    assert!(rows(&project, &home("/p/app")).is_empty(), "off shows none");
    assert!(rows(&project, &Home::Others).is_empty());
    assert_eq!(
        rows(&project, &home("/p/app-b")),
        [PathBuf::from("/p/app-b")]
    );
    project.show_trees = true;
    assert_eq!(
        rows(&project, &Home::Others).len(),
        2,
        "on shows every linked one"
    );
}

/// Projects of ids 100 on in groups `of`, none under another, all open.
pub(super) fn grouped(of: &[Option<u64>]) -> Vec<Placed> {
    let list: Vec<_> = (100..).zip(of.iter().copied()).collect();
    placed(&list)
}

/// Projects of the ids and groups `list` names, none under another, all open.
pub(super) fn placed(list: &[(u64, Option<u64>)]) -> Vec<Placed> {
    let place = |(id, group): &(u64, Option<u64>)| Placed {
        id: *id,
        group: *group,
        parent: None,
        open: true,
        ext: false,
        hidden: false,
    };
    list.iter().map(place).collect()
}

/// Groups take the held project in, projects not.
fn groups_take(spot: Spot) -> bool {
    matches!(spot, Spot::Group(_))
}
