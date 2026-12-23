//! Extensions' entries: at the column's bottom while in no group, else among their group's projects; they never nest, and a hidden one draws nothing.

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
fn an_entry_draws_in_its_group_or_at_the_bottom_and_a_hidden_one_draws_nothing() {
    use Entry::{Gap, Group as G, Others};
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
            G(0),
            p(2, true),
            p(4, true),
            p(3, false),
            Gap,
            p(0, false)
        ],
        "the group draws at its first shown member"
    );
    let only = [at(2, Some(7), None, GONE)];
    assert_eq!(
        entries(&only, &[group(7)]),
        [Others, G(0), Gap],
        "a group of hidden entries draws empty, last"
    );
}

/// Where entry `id` lands as a drag aims it at `target`.
fn drop_at(list: &[Placed], id: u64, target: Target) -> Option<Landed> {
    landing(list, id, settled(list, id, target))
}

const fn before(id: u64) -> Target {
    Target::Before(Spot::Project(id))
}

/// Projects 1 and 4 and entries 2, 3 and 5 of no group, mixed as an older build kept them, and entry 6 in group 7.
fn mixed() -> [Placed; 6] {
    [
        at(1, None, None, PLAIN),
        at(2, None, None, EXT),
        at(6, Some(7), None, EXT),
        at(3, None, None, EXT),
        at(4, None, None, PLAIN),
        at(5, None, None, EXT),
    ]
}

/// The ids in the order `list` draws them after `id` lands at `target`.
fn drawn(list: &[Placed], id: u64, target: Target) -> Vec<u64> {
    let mut list = list.to_vec();
    if let Some((to, group, parent)) = drop_at(&list, id, target) {
        let from = list.iter().position(|p| p.id == id).expect("the entry");
        let held = list.remove(from);
        let held = Placed {
            group,
            parent,
            ..held
        };
        list.insert(to, held);
    }
    (entries(&list, &[group(7), group(8)]).into_iter())
        .filter_map(|entry| match entry {
            Entry::Project { at, .. } => Some(list[at].id),
            _ => None,
        })
        .collect()
}

#[test]
fn entries_of_no_group_stand_below_the_gap_in_their_own_order() {
    use Entry::{Gap, Group as G, Others};
    let p = |at, member| Entry::Project { at, member };
    let (list, groups) = (mixed(), [group(7), group(8)]);
    let rows = entries(&list, &groups);
    assert_eq!(
        rows,
        [
            Others,
            p(0, false),
            G(0),
            p(2, true),
            p(4, false),
            G(1),
            Gap,
            p(1, false),
            p(3, false),
            p(5, false)
        ],
        "an empty group stays above the gap"
    );
    assert_eq!(
        end_row(&rows, &list, &groups, false),
        Some(4),
        "a project's line passes the empty group"
    );
    assert_eq!(end_row(&rows, &list, &groups, true), Some(9));
    let bare = entries(&list[..1], &[]);
    assert_eq!(bare[end_row(&bare, &list[..1], &[], true).unwrap()], Gap);
}

#[test]
fn a_project_dropped_among_the_bottom_entries_lands_last_among_projects() {
    let list = mixed();
    for target in [before(2), before(3), before(5), Target::End] {
        assert_eq!(settled(&list, 1, target), Target::End);
        assert_eq!(drawn(&list, 1, target), [6, 4, 1, 2, 3, 5]);
        assert_eq!(drop_at(&list, 4, target), None, "it is last already");
    }
    assert_eq!(settled(&list, 4, before(6)), before(6), "a grouped entry");
    assert_eq!(drawn(&list, 4, before(6)), [1, 4, 6, 2, 3, 5]);
    assert_eq!(
        drop_at(&list, 1, before(4)),
        Some((3, None, None)),
        "past the group's row"
    );
    let apart = [list[0], list[1], list[4]];
    assert_eq!(
        drop_at(&apart, 1, before(4)),
        None,
        "the entry kept between them draws elsewhere"
    );
}

#[test]
fn an_entry_moves_among_the_bottom_ones_and_lands_first_there_from_the_projects() {
    let list = mixed();
    assert_eq!(drawn(&list, 5, before(3)), [1, 6, 4, 2, 5, 3]);
    assert_eq!(drawn(&list, 2, Target::End), [1, 6, 4, 3, 5, 2]);
    assert_eq!(drop_at(&list, 5, Target::End), None);
    for target in [before(1), before(4), Target::Before(Spot::Group(7))] {
        assert_eq!(settled(&list, 5, target), before(2));
        assert_eq!(drawn(&list, 5, target), [1, 6, 4, 5, 2, 3]);
        assert_eq!(drop_at(&list, 2, target), None, "it is first already");
        assert_eq!(
            drawn(&list, 6, target),
            [1, 4, 6, 2, 3, 5],
            "it leaves its group for the bottom"
        );
    }
    assert_eq!(drawn(&list, 5, Target::Into(7)), [1, 6, 5, 4, 2, 3]);
    assert_eq!(drawn(&list, 5, before(6)), [1, 5, 6, 4, 2, 3]);
    let alone = [list[0], list[2], at(9, None, None, GONE)];
    assert_eq!(
        settled(&alone, 6, before(1)),
        Target::End,
        "a hidden entry holds no line"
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
        drop_at(&list, 3, Target::Before(Spot::Project(2))),
        None,
        "nor beside a child"
    );
    assert_eq!(freed(&list, 3), None, "it lies under none");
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
