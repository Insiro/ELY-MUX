//! Groups of projects, and projects under projects, in the left column: the rows' order, where a dropped project lands, which worktrees show, and how both save.

use gpui::Pixels;

use super::super::projects::{Project, Tree};
use crate::projects::{Home, store::SavedGroup};

/// A named group of projects, one level above them.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::workspace) struct Group {
    pub id: u64,
    pub name: String,
    /// It shows its projects.
    pub open: bool,
}

/// A row of the left column, in the order it draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Entry {
    Others,
    /// A group's row, by its place among the groups.
    Group(usize),
    /// A project's block, by its place among the projects, under a group's or a project's row or not.
    Project {
        at: usize,
        member: bool,
    },
    /// The room left, between the projects and the extensions of no group.
    Gap,
}

/// A project's id, group and parent project, whether it shows what lies under it, stands for an extension, and draws no row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workspace) struct Placed {
    pub id: u64,
    pub group: Option<u64>,
    pub parent: Option<u64>,
    pub open: bool,
    pub ext: bool,
    pub hidden: bool,
}

/// An extension of no group stands at the column's bottom, after every project.
fn loose(p: &Placed) -> bool {
    p.ext && p.group.is_none()
}

/// The rows: Others first, then each group at its first shown project's place with its projects under it while open, each project of no group, each open project's children under it, and empty groups; then the gap, and the extensions of no group; a hidden entry draws nothing.
pub(super) fn entries(list: &[Placed], groups: &[Group]) -> Vec<Entry> {
    let mut rows = vec![Entry::Others];
    let place = |id: u64| groups.iter().position(|group| group.id == id);
    let nested =
        |p: &Placed| p.hidden || p.parent.is_some_and(|of| list.iter().any(|q| q.id == of));
    let with_children = |rows: &mut Vec<Entry>, at: usize, member: bool| {
        rows.push(Entry::Project { at, member });
        if list[at].open {
            let id = Some(list[at].id);
            let children = (list.iter().enumerate()).filter(|(_, p)| p.parent == id && !p.hidden);
            rows.extend(children.map(|(at, _)| Entry::Project { at, member: true }));
        }
    };
    let mut drawn = vec![false; groups.len()];
    let shown = || list.iter().enumerate().filter(|(_, p)| !nested(p));
    for (at, project) in shown().filter(|(_, p)| !loose(p)) {
        match project.group.and_then(place) {
            None => with_children(&mut rows, at, false),
            Some(g) if !drawn[g] => {
                drawn[g] = true;
                rows.push(Entry::Group(g));
                if groups[g].open {
                    let id = Some(groups[g].id);
                    let members = (list.iter().enumerate()).filter(|(_, p)| p.group == id);
                    for (at, _) in members.filter(|(_, p)| !nested(p)) {
                        with_children(&mut rows, at, true);
                    }
                }
            }
            Some(_) => {}
        }
    }
    rows.extend((0..groups.len()).filter(|g| !drawn[*g]).map(Entry::Group));
    rows.push(Entry::Gap);
    let bottom = shown().filter(|(_, p)| loose(p));
    rows.extend(bottom.map(|(at, _)| Entry::Project { at, member: false }));
    rows
}

/// The place in `rows` a drop at the end draws its line under: for an extension the last row, the gap while no extension stands there; for a project the last above the gap but the empty groups, which stay below it.
pub(super) fn end_row(
    rows: &[Entry],
    list: &[Placed],
    groups: &[Group],
    ext: bool,
) -> Option<usize> {
    if ext {
        return rows.len().checked_sub(1);
    }
    let gap = rows.iter().position(|row| *row == Entry::Gap)?;
    let holds = |g: usize| (list.iter()).any(|p| !p.hidden && p.group == Some(groups[g].id));
    (rows[..gap].iter()).rposition(|row| match row {
        Entry::Group(at) => holds(*at),
        Entry::Project { .. } => true,
        Entry::Others | Entry::Gap => false,
    })
}

/// A row a drag aims at, by id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::workspace) enum Spot {
    Group(u64),
    Project(u64),
}

/// Where a held project would land.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workspace) enum Target {
    Before(Spot),
    /// Last in the group.
    Into(u64),
    /// Last among the project's children.
    Under(u64),
    /// Last among the projects, or an extension last among those at the bottom.
    End,
}

/// The target a pointer at `at` picks among `spots` in draw order: a row that `takes` the held project takes it in, a group's whole row, a project's block past its head row's first quarter and short of its last quarter-row, the head `head` measures, else the block; else it goes before the first row whose middle lies past it, else last.
pub(in crate::workspace) fn aim(
    spots: &[(Spot, (Pixels, Pixels))],
    at: Pixels,
    takes: impl Fn(Spot) -> bool,
    head: impl Fn(u64) -> Option<Pixels>,
) -> Target {
    let inside = spots.iter().find_map(|(spot, (top, bottom))| {
        let zone = match spot {
            Spot::Group(_) => (*top, *bottom),
            Spot::Project(id) => {
                let quarter = head(*id).unwrap_or(*bottom - *top) / 4.0;
                (*top + quarter, *bottom - quarter)
            }
        };
        let target = match spot {
            Spot::Group(id) => Target::Into(*id),
            Spot::Project(id) => Target::Under(*id),
        };
        (zone.0 <= at && at < zone.1 && takes(*spot)).then_some(target)
    });
    let before = || {
        spots
            .iter()
            .find(|(_, (top, bottom))| *top + (*bottom - *top) / 2.0 > at)
            .map_or(Target::End, |(spot, _)| Target::Before(*spot))
    };
    inside.unwrap_or_else(before)
}

/// `target` as `id` would land there: an extension aimed out of every group goes first among those at the bottom, and a project aimed among those goes last among the projects.
pub(in crate::workspace) fn settled(list: &[Placed], id: u64, target: Target) -> Target {
    let find = |id: u64| list.iter().find(|p| p.id == id);
    let (Some(held), Target::Before(spot)) = (find(id), target) else {
        return target;
    };
    let row = match spot {
        Spot::Project(at) => find(at),
        Spot::Group(_) => None,
    };
    match held.ext {
        true if row.is_some_and(|p| p.ext || p.group.is_some()) => target,
        true => (list.iter().find(|p| loose(p) && !p.hidden))
            .map_or(Target::End, |p| Target::Before(Spot::Project(p.id))),
        false if row.is_some_and(loose) => Target::End,
        false => target,
    }
}

/// Where a project lands: its place, group and parent project.
pub(in crate::workspace) type Landed = (usize, Option<u64>, Option<u64>);

/// Project `id`'s new place, group and parent among `list` for `target`; none when no row would move or it would lie too deep: a project holding others sits in no group and under no project, and one under a project holds none.
pub(in crate::workspace) fn landing(list: &[Placed], id: u64, target: Target) -> Option<Landed> {
    let from = list.iter().position(|p| p.id == id)?;
    let rest: Vec<_> = list.iter().filter(|p| p.id != id).collect();
    let end = rest.len();
    let landed = match target {
        Target::Before(Spot::Project(at)) => {
            let at = rest.iter().position(|p| p.id == at)?;
            (at, rest[at].group, rest[at].parent)
        }
        Target::Before(Spot::Group(group)) => {
            // Its first project's place, counted without the held one; the held one keeps its own.
            let first = list.iter().position(|p| p.group == Some(group));
            let at = first.map_or(end, |at| if at > from { at - 1 } else { at });
            (at, None, None)
        }
        Target::Into(group) => {
            let last = rest.iter().rposition(|p| p.group == Some(group));
            (last.map_or(end, |at| at + 1), Some(group), None)
        }
        Target::Under(parent) => {
            let at = rest.iter().position(|p| p.id == parent)?;
            if rest[at].parent.is_some() || rest[at].group.is_some() || rest[at].ext {
                return None;
            }
            let last = rest.iter().rposition(|p| p.parent == Some(parent));
            (last.map_or(at, |last| last.max(at)) + 1, None, Some(parent))
        }
        Target::End => (end, None, None),
    };
    let holds = list.iter().any(|p| p.parent == Some(id));
    if holds && (landed.1.is_some() || landed.2.is_some()) {
        return None;
    }
    let held = list[from];
    // An extension's entry lies under no project.
    if held.ext && landed.2.is_some() {
        return None;
    }
    // Projects and the extensions at the bottom draw apart, so passing the other kind moves nothing.
    let passed = &rest[from.min(landed.0)..from.max(landed.0)];
    let stays = (landed.1, landed.2) == (held.group, held.parent)
        && passed.iter().all(|p| loose(p) != loose(&held));
    (!stays).then_some(landed)
}

/// Project `id` out from under its parent, right after the parent's block; none while it lies under none.
pub(in crate::workspace) fn freed(list: &[Placed], id: u64) -> Option<Landed> {
    let parent = list.iter().find(|p| p.id == id)?.parent?;
    let rest: Vec<_> = list.iter().filter(|p| p.id != id).collect();
    let at = rest.iter().position(|p| p.id == parent)?;
    let last = rest.iter().rposition(|p| p.parent == Some(parent));
    Some((last.map_or(at, |last| last.max(at)) + 1, None, None))
}

/// Project `id` may join a group: it holds no project.
pub(in crate::workspace) fn groupable(list: &[Placed], id: u64) -> bool {
    !list.iter().any(|p| p.parent == Some(id))
}

/// The worktree rows `project` shows: all while it shows worktrees, else only the selected home's, so the user keeps their place.
pub(in crate::workspace) fn shown_trees(
    project: &Project,
    trees: Vec<Tree>,
    selected: &Home,
) -> Vec<Tree> {
    if project.show_trees {
        return trees;
    }
    let chosen = |tree: &Tree| matches!(selected, Home::Tree { project: of, path } if *of == project.folder && *path == tree.path);
    trees.into_iter().filter(chosen).collect()
}

/// `home` lies in a project under `project` while it is shut, so its row marks for it, as a shut group's does.
pub(in crate::workspace) fn beneath(project: &Project, projects: &[Project], home: &Home) -> bool {
    let Home::Tree { project: of, .. } = home else {
        return false;
    };
    !project.open && (projects.iter()).any(|p| p.parent == Some(project.id) && p.folder == *of)
}

/// Takes group `id` out of `groups`, its projects out of it and kept; the group and how many it held.
pub(in crate::workspace) fn delete(
    groups: &mut Vec<Group>,
    projects: &mut [Project],
    id: u64,
) -> Option<(Group, usize)> {
    let at = groups.iter().position(|group| group.id == id)?;
    let members = projects.iter_mut().filter(|p| p.group == Some(id));
    let count = members.map(|project| project.group = None).count();
    Some((groups.remove(at), count))
}

/// Project `id`'s children out from under it, kept in place; how many.
pub(in crate::workspace) fn orphan(projects: &mut [Project], id: u64) -> usize {
    let children = projects.iter_mut().filter(|p| p.parent == Some(id));
    children.map(|project| project.parent = None).count()
}

/// Each project's group and parent, by place.
pub(in crate::workspace) type Places = Vec<(Option<usize>, Option<usize>)>;

/// The groups to save, and each project's group by its place among them and parent by its place among the projects.
pub(in crate::workspace) fn saved(groups: &[Group], list: &[Placed]) -> (Vec<SavedGroup>, Places) {
    let kept = groups
        .iter()
        .map(|group| SavedGroup {
            name: group.name.clone(),
            open: group.open,
        })
        .collect();
    let places = list
        .iter()
        .map(|p| {
            let group = p
                .group
                .and_then(|id| groups.iter().position(|g| g.id == id));
            let parent = p.parent.and_then(|id| list.iter().position(|q| q.id == id));
            (group, parent)
        })
        .collect();
    (kept, places)
}

/// A project's group and parent project, by id.
pub(in crate::workspace) type Ids = (Option<u64>, Option<u64>);

/// The groups `saved` holds, ids counted from `next`, and each project's group and parent by id from its places, the projects' ids `ids`.
pub(in crate::workspace) fn restored(
    saved: Vec<SavedGroup>,
    places: &Places,
    ids: &[u64],
    next: &mut u64,
) -> (Vec<Group>, Vec<Ids>) {
    let groups: Vec<Group> = saved
        .into_iter()
        .map(|group| {
            *next += 1;
            Group {
                id: *next - 1,
                name: group.name,
                open: group.open,
            }
        })
        .collect();
    let of = places
        .iter()
        .map(|(group, parent)| {
            let group = group.and_then(|at| groups.get(at)).map(|group| group.id);
            (group, parent.and_then(|at| ids.get(at).copied()))
        })
        .collect();
    (groups, of)
}

#[cfg(test)]
mod exts;
#[cfg(test)]
mod nested;
#[cfg(test)]
mod tests;
