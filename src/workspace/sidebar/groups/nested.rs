use std::path::PathBuf;

use gpui::px;

use super::*;
use crate::{
    projects::store::{self, Loaded},
    workspace::projects::{Listing, Trees},
};

/// Project `id`, in group `group`, under project `parent`.
fn at(id: u64, group: Option<u64>, parent: Option<u64>) -> Placed {
    Placed {
        id,
        group,
        parent,
        open: true,
        ext: false,
        hidden: false,
    }
}

fn project(id: u64, parent: Option<u64>, open: bool) -> Project {
    Project {
        id,
        folder: PathBuf::from(format!("/p/{id}")),
        name: None,
        open,
        trees: Trees::Plain,
        listing: Listing::default(),
        group: None,
        parent,
        show_trees: false,
        ext: None,
    }
}

#[test]
fn an_open_project_draws_its_children_under_it_and_a_shut_one_hides_them() {
    use Entry::{Gap, Others};
    let p = |at, member| Entry::Project { at, member };
    // Project 2 lies under 1, though it stands last.
    let mut list = [at(1, None, None), at(3, None, None), at(2, None, Some(1))];
    assert_eq!(
        entries(&list, &[]),
        [Others, p(0, false), p(2, true), p(1, false), Gap]
    );
    list[0].open = false;
    assert_eq!(entries(&list, &[]), [Others, p(0, false), p(1, false), Gap]);
    // A parent the list lacks leaves its child standing alone.
    let lost = [at(2, None, Some(9))];
    assert_eq!(entries(&lost, &[]), [Others, p(0, false), Gap]);
}

#[test]
fn a_project_moves_under_another_last_among_its_children() {
    let list = [at(1, None, None), at(2, None, Some(1)), at(3, None, None)];
    assert_eq!(
        landing(&list, 3, Target::Under(1)),
        Some((2, None, Some(1)))
    );
    assert_eq!(landing(&list, 2, Target::Under(1)), None, "there already");
    assert_eq!(
        landing(&list, 2, Target::Under(3)),
        Some((2, None, Some(3))),
        "a child moves to another parent"
    );
    // Dropped before a child, it joins that child's parent.
    let before = Target::Before(Spot::Project(2));
    assert_eq!(landing(&list, 3, before), Some((1, None, Some(1))));
    assert_eq!(landing(&list, 2, Target::End), Some((2, None, None)));
}

#[test]
fn nesting_never_goes_past_three_levels() {
    let list = [
        at(1, None, None),
        at(2, None, Some(1)),
        at(3, None, None),
        at(4, Some(7), None),
    ];
    let under = |id, to| landing(&list, id, Target::Under(to));
    assert_eq!(
        under(1, 3),
        None,
        "a project holding others goes under none"
    );
    assert_eq!(under(3, 2), None, "a child holds none");
    assert_eq!(under(3, 4), None, "a project in a group holds none");
    assert_eq!(under(3, 3), None, "a project holds not itself");
    assert_eq!(under(3, 9), None, "a gone project");
    assert_eq!(
        landing(&list, 1, Target::Into(7)),
        None,
        "a project holding others joins no group"
    );
    assert_eq!(
        landing(&list, 1, Target::Before(Spot::Project(4))),
        None,
        "nor by a drop beside a member"
    );
    assert_eq!(
        landing(&list, 1, Target::Before(Spot::Project(2))),
        None,
        "nor under itself beside its child"
    );
    assert_eq!(
        landing(&list, 2, Target::Into(7)),
        Some((3, Some(7), None)),
        "a child joins a group, leaving its parent"
    );
    assert_eq!(landing(&list, 1, Target::End), Some((3, None, None)));
}

#[test]
fn a_project_s_middle_takes_a_drop_in_only_where_it_may() {
    let spots = [
        (Spot::Project(1), (px(0.0), px(40.0))),
        (Spot::Project(2), (px(40.0), px(80.0))),
    ];
    let takes = |spot| spot == Spot::Project(1);
    let aim = |at| aim(&spots, px(at), takes, |_| None);
    assert_eq!(aim(5.0), Target::Before(Spot::Project(1)));
    assert_eq!(aim(15.0), Target::Under(1));
    assert_eq!(aim(25.0), Target::Under(1));
    assert_eq!(aim(35.0), Target::Before(Spot::Project(2)));
    assert_eq!(
        aim(55.0),
        Target::Before(Spot::Project(2)),
        "a project that may not nest it takes no drop in"
    );
    assert_eq!(aim(75.0), Target::End);
}

#[test]
fn a_tall_block_takes_a_drop_in_from_its_head_row_s_middle_down() {
    // A head row of 20 over four worktree rows of 20.
    let spots = [
        (Spot::Project(1), (px(0.0), px(100.0))),
        (Spot::Project(2), (px(100.0), px(120.0))),
    ];
    let aim = |at| aim(&spots, px(at), |_| true, |id| (id == 1).then_some(px(20.0)));
    assert_eq!(aim(3.0), Target::Before(Spot::Project(1)));
    assert_eq!(aim(8.0), Target::Under(1), "the head row's middle");
    assert_eq!(aim(60.0), Target::Under(1), "its worktree rows");
    assert_eq!(aim(97.0), Target::Before(Spot::Project(2)));
}

#[test]
fn a_group_that_may_not_take_it_draws_a_place_line_instead() {
    let spots = [
        (Spot::Project(1), (px(0.0), px(30.0))),
        (Spot::Group(7), (px(30.0), px(60.0))),
    ];
    let aim = |at| aim(&spots, px(at), |_| false, |_| None);
    assert_eq!(aim(35.0), Target::Before(Spot::Group(7)));
    assert_eq!(aim(50.0), Target::End);
}

#[test]
fn a_child_dropped_before_a_group_stands_alone_and_a_member_goes_under_a_project() {
    let list = [
        at(1, None, None),
        at(2, None, Some(1)),
        at(3, Some(7), None),
    ];
    assert_eq!(
        landing(&list, 2, Target::Before(Spot::Group(7))),
        Some((1, None, None)),
        "it keeps its place, its parent gone"
    );
    assert_eq!(
        landing(&list, 3, Target::Under(1)),
        Some((2, None, Some(1))),
        "a member leaves its group"
    );
}

#[test]
fn a_child_listed_before_its_parent_lands_after_the_parent() {
    let list = [at(2, None, Some(3)), at(1, None, None), at(3, None, None)];
    assert_eq!(
        landing(&list, 1, Target::Under(3)),
        Some((2, None, Some(3)))
    );
}

#[test]
fn a_freed_child_lands_after_its_former_parent_s_block() {
    let list = [
        at(1, None, None),
        at(2, None, Some(1)),
        at(3, None, Some(1)),
        at(4, None, None),
    ];
    assert_eq!(freed(&list, 2), Some((2, None, None)));
    assert_eq!(freed(&list, 4), None, "under none, nothing moves");
    assert_eq!(freed(&list, 9), None);
}

#[test]
fn a_project_holding_others_makes_no_group() {
    let list = [at(1, None, None), at(2, None, Some(1))];
    assert!(!groupable(&list, 1));
    assert!(groupable(&list, 2));
}

#[test]
fn a_removed_parent_leaves_its_children_standing_alone() {
    let mut projects = [
        project(2, Some(1), true),
        project(3, Some(1), true),
        project(4, Some(9), true),
    ];
    assert_eq!(orphan(&mut projects, 1), 2);
    let left: Vec<_> = projects.iter().map(|p| p.parent).collect();
    assert_eq!(left, [None, None, Some(9)]);
    assert_eq!(orphan(&mut projects, 1), 0);
}

#[test]
fn a_shut_parent_marks_for_its_children_and_an_open_one_for_itself_alone() {
    let mut parent = project(1, None, false);
    let projects = [
        project(1, None, false),
        project(2, Some(1), true),
        project(3, None, true),
    ];
    let home = |id: u64| Home::Tree {
        project: PathBuf::from(format!("/p/{id}")),
        path: PathBuf::from(format!("/p/{id}")),
    };
    assert!(beneath(&parent, &projects, &home(2)));
    assert!(!beneath(&parent, &projects, &home(3)));
    assert!(
        !beneath(&parent, &projects, &home(1)),
        "its own homes mark as before"
    );
    assert!(!beneath(&parent, &projects, &Home::Others));
    parent.open = true;
    assert!(
        !beneath(&parent, &projects, &home(2)),
        "an open one draws its child's row"
    );
}

#[test]
fn parents_save_by_place_and_come_back_by_id() {
    let list = [
        at(5, None, None),
        at(6, None, Some(5)),
        at(7, None, Some(5)),
    ];
    let (_, places) = saved(&[], &list);
    assert_eq!(places, [(None, None), (None, Some(0)), (None, Some(0))]);
    let mut next = 50;
    let (_, of) = restored(Vec::new(), &places, &[20, 21, 22], &mut next);
    assert_eq!(of, [(None, None), (None, Some(20)), (None, Some(20))]);
}

#[test]
fn a_file_s_nesting_round_trips_and_a_bad_one_is_unusable() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ely-nest-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the temp folder");
    let path = dir.join("workspace.json");
    let mut state = store::State::empty();
    let saved = |folder: &str, parent| store::SavedProject {
        folder: PathBuf::from(folder),
        name: None,
        open: true,
        worktrees: Vec::new(),
        spaces: Vec::new(),
        group: None,
        parent,
        show_worktrees: false,
        extension: None,
    };
    state.projects = vec![saved("/p/a", None), saved("/p/b", Some(0))];
    store::save(&path, &state).expect("saves");
    assert!(
        !std::fs::read_to_string(&path)
            .expect("reads")
            .contains("\"parent\":null"),
        "a project under none writes no parent"
    );
    let Loaded::Ok(back) = store::load(&path).expect("the file reads") else {
        panic!("the saved file loads");
    };
    assert_eq!(back, state);
    let broken: [fn(&mut store::State); 4] = [
        |s| s.projects[1].parent = Some(5),
        |s| s.projects[1].parent = Some(1),
        |s| s.projects[0].parent = Some(1),
        |s| {
            s.groups.push(store::SavedGroup {
                name: "g".into(),
                open: true,
            });
            s.projects[0].group = Some(0);
        },
    ];
    for (n, breaks) in broken.into_iter().enumerate() {
        let mut bad = state.clone();
        breaks(&mut bad);
        store::save(&path, &bad).expect("saves");
        assert!(
            matches!(store::load(&path), Ok(Loaded::Corrupt { .. })),
            "case {n}"
        );
    }
    std::fs::remove_dir_all(dir).expect("the temp folder goes");
}
