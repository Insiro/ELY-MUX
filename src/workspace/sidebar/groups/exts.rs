//! Extensions' entries among projects: they join groups and move like projects, never nest, and a hidden one draws nothing.

use super::*;

/// Entry `id` in group `group` under project `parent`; `ext` stands for an extension, `hidden` draws no row.
fn at(id: u64, group: Option<u64>, parent: Option<u64>, (ext, hidden): (bool, bool)) -> Placed {
    Placed {
        id,
        group,
        parent,
        open: true,
        ext,
        hidden,
    }
}

const PLAIN: (bool, bool) = (false, false);
const EXT: (bool, bool) = (true, false);
const GONE: (bool, bool) = (true, true);

fn group(id: u64) -> Group {
    Group {
        id,
        name: format!("g{id}"),
        open: true,
    }
}

#[test]
fn an_entry_draws_in_its_place_and_group_and_a_hidden_one_draws_nothing() {
    use Entry::{Group as G, Others};
    let p = |at, member| Entry::Project { at, member };
    let list = [
        at(1, None, None, EXT),
        at(2, Some(7), None, GONE),
        at(3, Some(7), None, EXT),
        at(4, None, None, PLAIN),
        at(5, Some(7), None, PLAIN),
        at(6, None, None, GONE),
    ];
    assert_eq!(
        entries(&list, &[group(7)]),
        [
            Others,
            p(0, false),
            G(0),
            p(2, true),
            p(4, true),
            p(3, false)
        ],
        "the group draws at its first shown member"
    );
    let only = [at(2, Some(7), None, GONE)];
    assert_eq!(
        entries(&only, &[group(7)]),
        [Others, G(0)],
        "a group of hidden entries draws empty, last"
    );
}

#[test]
fn an_entry_neither_holds_a_project_nor_lies_under_one() {
    let list = [
        at(1, None, None, PLAIN),
        at(2, None, Some(1), PLAIN),
        at(3, None, None, EXT),
        at(4, None, None, PLAIN),
    ];
    assert_eq!(landing(&list, 3, Target::Under(1)), None, "under a project");
    assert_eq!(landing(&list, 4, Target::Under(3)), None, "under an entry");
    assert_eq!(
        landing(&list, 3, Target::Before(Spot::Project(2))),
        None,
        "nor beside a child"
    );
    assert_eq!(freed(&list, 3), None, "it lies under none");
    assert_eq!(
        landing(&list, 3, Target::Before(Spot::Project(1))),
        Some((0, None, None)),
        "it moves among projects"
    );
    assert_eq!(landing(&list, 3, Target::Into(7)), Some((3, Some(7), None)));
    assert!(groupable(&list, 3));
    let spots = [
        (Spot::Project(1), (gpui::px(0.0), gpui::px(40.0))),
        (Spot::Project(3), (gpui::px(40.0), gpui::px(80.0))),
    ];
    let takes = |spot| match spot {
        Spot::Project(id) => landing(&list, 4, Target::Under(id)).is_some(),
        Spot::Group(_) => false,
    };
    assert_eq!(
        aim(&spots, gpui::px(55.0), takes, |_| None),
        Target::Before(Spot::Project(3)),
        "an entry's middle takes no drop in"
    );
}
