//! The left column's rows: Others pinned first, then each project, its linked worktrees and the projects under it, and each extension's entry, at the bottom while in no group.

use std::{path::Path, time::Instant};

use ely_gpui_component::{
    i18n::text,
    layout::Collapsible,
    lists::ListItem,
    menus::ContextMenu,
    primitives::{Disclosure, Icon, IconName},
    theme::{ActiveTheme, IconSize},
};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div,
};

use super::{
    Tab, Workspace,
    projects::{Project, Row, Tree, Trees, children},
};
use crate::{
    projects::{Home, TabId},
    sessions::{self, Need, Session, orb::Look},
    settings::SettingsStore,
};

mod drag;
mod extrow;
mod grouping;
mod groups;
mod menu;

pub(super) use drag::{Hold, moved, place};
pub(super) use grouping::{Naming, take_groups};
use groups::{Entry, Spot, beneath, shown_trees};
pub(super) use groups::{Group, orphan};

impl Workspace {
    /// Selects `home`, waking it, showing the tab it showed last, else nothing.
    pub(super) fn select_home(&mut self, home: Home, window: &mut Window, cx: &mut Context<Self>) {
        self.turn(home, true, window, cx)
    }

    /// Selects `home` for a tab about to open in it, so the tab it showed sleeps on if asleep.
    pub(super) fn make_room(&mut self, home: Home, window: &mut Window, cx: &mut Context<Self>) {
        self.turn(home, false, window, cx)
    }

    fn turn(&mut self, home: Home, start: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.reachable(&home) {
            log::info!("app: {home:?} has no row; Others is selected");
            return self.turn(Home::Others, start, window, cx);
        }
        self.wake(&home, window, cx);
        let shown = self.shown.get(&home);
        match shown.filter(|id| start || !self.sleeps(*id)) {
            Some(id) => self.show(id, window, cx),
            None => {
                if let Some(tab) = self.current() {
                    tab.hide(window, cx);
                }
                log::info!("app: home {home:?} selected");
                self.enter(&home, window, cx);
                self.selected = home;
                self.dirty(cx);
                self.show_none(window, cx);
            }
        }
    }

    /// The tab of `row` that asks the most of the user, when one asks anything.
    fn loudest(&self, row: &Row) -> Option<&Session> {
        self.loudest_where(|home| row.covers(home))
    }

    /// The tab of a home `covers` takes that asks the most of the user.
    fn loudest_where(&self, covers: impl Fn(&Home) -> bool) -> Option<&Session> {
        self.tabs
            .iter()
            .filter(|tab| covers(&tab.home))
            .filter_map(Tab::term)
            .filter(|session| session.need() > Need::Calm || session.look.is_some())
            .max_by_key(|session| session.need())
    }

    /// Some tab's orb moves `now`, so a row may draw it.
    pub(super) fn marks_move(&self, now: Instant) -> bool {
        self.tabs
            .iter()
            .filter_map(Tab::term)
            .any(|session| !rung(session) && session.moves(now))
    }

    /// The projects of group `id` whose rows show.
    fn members(&self, id: u64) -> impl Iterator<Item = &Project> + Clone {
        (self.projects.iter())
            .filter(move |p| p.group == Some(id))
            .filter(|p| self.row_shown(p))
    }

    /// A shut group's mark: its projects' most pressing tab's.
    fn group_mark(&self, group: &Group, now: Instant, cx: &Context<Self>) -> Option<AnyElement> {
        let rows = self.members(group.id).map(|project| project.row(false));
        let loudest = rows
            .filter_map(|row| self.loudest(&row))
            .max_by_key(|s| s.need());
        look(loudest?, now, cx)
    }

    /// A group's row: a press opens or shuts it, a right press offers its menu.
    fn group_row(&self, group: &Group, now: Instant, cx: &Context<Self>) -> AnyElement {
        let workspace = cx.entity();
        let id = group.id;
        let disclosure = Disclosure::new(("group-open", id as usize), group.open);
        let icon = match group.open {
            true => IconName::FolderOpen,
            false => IconName::Folder,
        };
        let leading = div()
            .flex()
            .items_center()
            .gap_1()
            .child(slot(Some(disclosure), cx))
            .child(Icon::new(icon));
        let members = self.members(id);
        let holds = (members.clone()).any(|project| project.row(false).covers(&self.selected));
        let toggle = workspace.clone();
        let mut item = ListItem::new(("group", id as usize), group.name.clone())
            .leading(leading)
            .description(members.count().to_string())
            .selected(!group.open && holds)
            .on_click(move |_, _, cx| toggle.update(cx, |this, cx| this.toggle_group(id, cx)));
        if !group.open
            && let Some(mark) = self.group_mark(group, now, cx)
        {
            item = item.trailing(mark);
        }
        let menu = menu::group(&workspace, id, cx);
        ContextMenu::new(("group-menu", id as usize), menu)
            .child(item)
            .into_any_element()
    }
}

/// The mark a row shows for `session`: a bell or a hidden wait draws a bell.
fn look(session: &Session, now: Instant, cx: &Context<Workspace>) -> Option<AnyElement> {
    match session {
        session if rung(session) => Some(
            Icon::new(IconName::Bell)
                .color(cx.theme().colors.warning)
                .into_any_element(),
        ),
        session => sessions::mark(session, now, cx),
    }
}

impl Workspace {
    /// `row`'s trailing marks: a moon while it was put to sleep, how many tabs it holds saved for later, then its most pressing tab's mark.
    fn marks(&self, row: &Row, now: Instant, cx: &Context<Self>) -> Option<AnyElement> {
        self.marks_where(|home| row.covers(home), now, cx)
    }

    /// The trailing marks of the homes `covers` takes.
    fn marks_where(
        &self,
        covers: impl Fn(&Home) -> bool,
        now: Instant,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let count = self.parked.iter().filter(|p| covers(&p.home)).count();
        let muted = cx.theme().colors.fg_muted;
        let saved = (count > 0).then(|| {
            div()
                .flex()
                .items_center()
                .gap_0p5()
                .text_xs()
                .text_color(muted)
                .child(Icon::new(IconName::Archive).size(IconSize::Xs).color(muted))
                .child(count.to_string())
        });
        let mark = (self.loudest_where(&covers)).and_then(|session| look(session, now, cx));
        let moon = (self.lulled(&covers))
            .then(|| Icon::new(IconName::Moon).size(IconSize::Xs).color(muted));
        if saved.is_none() && mark.is_none() && moon.is_none() {
            return None;
        }
        let marks = div()
            .flex()
            .items_center()
            .gap_1()
            .children(moon)
            .children(saved);
        Some(marks.children(mark).into_any_element())
    }

    /// The shown terminal tab, when it lives in `project`'s homes, and the worktree it views.
    fn viewer(&self, project: &Project) -> Option<(TabId, Option<std::path::PathBuf>)> {
        let tab = self.current()?;
        let ours = matches!(&tab.home, Home::Tree { project: of, .. } if *of == project.folder);
        ours.then_some(())?;
        Some((tab.id, tab.term()?.viewed.clone()))
    }

    /// The projects `project`, holding others or not, may move under, each id and label: those of no group and no parent, and no extension's entry, as `landing` allows.
    fn hosts(&self, project: &Project, holds: bool) -> Vec<(u64, String)> {
        if holds {
            return Vec::new();
        }
        (self.projects.iter())
            .filter(|p| p.id != project.id && Some(p.id) != project.parent)
            .filter(|p| p.parent.is_none() && p.group.is_none() && p.ext.is_none())
            .map(|p| (p.id, p.label()))
            .collect()
    }

    /// The homes' rows, each with the mark of its most pressing tab.
    pub(super) fn homes(&self, now: Instant, cx: &Context<Self>) -> impl IntoElement {
        let workspace = cx.entity();
        let home_dir = dirs::home_dir();
        let others = {
            let mut row = ListItem::new("home-others", text(cx, "et.projects.others", &[]))
                .leading(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(slot(None::<gpui::Div>, cx))
                        .child(Icon::new(IconName::Terminal)),
                )
                .selected(self.selected == Home::Others)
                .on_click(move |_, window, cx| {
                    workspace.update(cx, |this, cx| this.select_home(Home::Others, window, cx))
                });
            if let Some(mark) = self.marks(&Row::Others, now, cx) {
                row = row.trailing(mark);
            }
            let menu = menu::others(&cx.entity(), self.awake(&Home::Others, cx), cx);
            ContextMenu::new("others-menu", menu).child(row)
        };
        let drags = SettingsStore::get(cx).drag_sessions;
        let entries = groups::entries(&self.placed(), &self.groups);
        let end = self.end_row(&entries);
        let mut others = Some(others.into_any_element());
        let rows = entries.into_iter().enumerate().filter_map(|(ix, entry)| {
            let (spot, row) = match entry {
                Entry::Others => return others.take(),
                Entry::Gap => return Some(self.gap(end == Some(ix), cx)),
                Entry::Group(at) => {
                    let group = &self.groups[at];
                    (Spot::Group(group.id), self.group_row(group, now, cx))
                }
                Entry::Project { at, member } => {
                    let project = &self.projects[at];
                    let block = match &project.ext {
                        Some(ext) => self.ext_block(project, ext, now, cx),
                        None => self.project_block(project, now, home_dir.as_deref(), cx),
                    };
                    let block = match member {
                        true => div().pl_3().child(block).into_any_element(),
                        false => block,
                    };
                    (Spot::Project(project.id), block)
                }
            };
            Some(match drags {
                true => self.slot(spot, row, end == Some(ix), cx),
                false => row,
            })
        });
        let rows = div()
            .id("home-rows")
            .flex_grow_1()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .children(rows.collect::<Vec<_>>());
        let rows = if drags { self.track(rows, cx) } else { rows };
        let list = div()
            .id("homes")
            .size_full()
            .overflow_y_scroll()
            .p_2()
            .flex()
            .flex_col()
            .child(rows);
        let summary = SettingsStore::get(cx).usage_summary;
        let summary = summary.then(|| crate::usage::summary::element(self.usage.view.clone(), cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(list))
            .children(summary)
    }

    /// A project's row, its menu, and its linked worktrees beneath while open.
    fn project_block(
        &self,
        project: &Project,
        now: Instant,
        home_dir: Option<&Path>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let workspace = cx.entity();
        let (id, home) = (project.id, project.home());
        let homes = self.tabs.iter().map(|tab| &tab.home);
        let trees = children(project, homes.chain(self.dormant.keys()));
        let parked = self.parked.iter().map(|parked| &parked.home);
        let trees = trees_with(trees, children(project, parked));
        let trees = shown_trees(project, trees, &self.selected);
        let holds = self.projects.iter().any(|p| p.parent == Some(id));
        let under = |home: &Home| beneath(project, &self.projects, home);
        let toggle = workspace.clone();
        let disclosure = (!trees.is_empty() || holds).then(|| {
            div()
                .id(("project-disclose", id as usize))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    toggle.update(cx, |this, cx| this.toggle_project(id, cx))
                })
                .child(Disclosure::new(("project-open", id as usize), project.open))
        });
        let leading = div()
            .flex()
            .items_center()
            .gap_1()
            .child(slot(disclosure, cx))
            .child(match project.listing.error {
                Some(_) => Icon::new(IconName::TriangleAlert).color(cx.theme().colors.warning),
                None => Icon::new(IconName::Folder),
            });
        let description = match (&project.listing.error, &project.trees) {
            (Some(_), _) => Some(text(cx, "et.projects.failed", &[]).to_string()),
            (None, Trees::Git(_)) => project.branch().map(str::to_string),
            (None, Trees::Plain) => Some(sessions::shown(&project.folder, home_dir)),
            (None, Trees::Pending) => None,
        };
        // Hidden worktrees mark the project's row, as a shut project's do.
        let row = Row::Project {
            folder: project.folder.clone(),
            open: project.open && project.show_trees,
        };
        let select = workspace.clone();
        let chosen = home.clone();
        let mut item = ListItem::new(("project", id as usize), project.label())
            .leading(leading)
            .selected(
                self.selected == home
                    || (!project.open && row.covers(&self.selected))
                    || under(&self.selected),
            )
            .on_click(move |_, window, cx| {
                select.update(cx, |this, cx| this.select_home(chosen.clone(), window, cx))
            });
        if let Some(description) = description {
            item = item.description(description);
        }
        let viewer = self.viewer(project);
        // The project's row is its main worktree, while git lists one there.
        let main = project.branch().map(|_| project.folder.as_path());
        let viewed = viewer
            .as_ref()
            .zip(main)
            .map(|((id, pick), main)| (*id, pick.as_deref() == Some(main)));
        // A worktree row drawn under an open project marks for itself.
        let drawn: Vec<&std::path::PathBuf> = match project.open {
            true => trees.iter().map(|tree| &tree.path).collect(),
            false => Vec::new(),
        };
        let covers = |home: &Home| {
            (row.covers(home)
                && !matches!(home, Home::Tree { path, .. } if path != &project.folder && drawn.contains(&path)))
                || under(home)
        };
        if let Some(mark) = with_eye(viewed, self.marks_where(covers, now, cx), cx) {
            item = item.trailing(mark);
        }
        let awake = self.awake(&home, cx);
        let nesting = menu::Nesting {
            holds,
            hosts: self.hosts(project, holds),
        };
        let menu = menu::project(
            &workspace,
            (project, &self.groups, nesting),
            viewed,
            awake,
            cx,
        );
        let head = ContextMenu::new(("project-menu", id as usize), menu).child(item);
        let head = if SettingsStore::get(cx).drag_sessions {
            self.draggable(id, project.label().into(), head, cx)
        } else {
            head.into_any_element()
        };
        let rows = trees.into_iter().map(|tree| {
            let home = Home::Tree {
                project: project.folder.clone(),
                path: tree.path.clone(),
            };
            let key = format!("{id}:{}", tree.path.display());
            let select = workspace.clone();
            let chosen = home.clone();
            let mut item = ListItem::new(gpui::ElementId::Name(key.clone().into()), tree.label)
                .leading(Icon::new(IconName::GitBranch))
                .selected(self.selected == home)
                .on_click(move |_, window, cx| {
                    select.update(cx, |this, cx| this.select_home(chosen.clone(), window, cx))
                });
            item = item.description(if tree.missing {
                text(cx, "et.projects.missing", &[]).to_string()
            } else {
                sessions::shown(&tree.path, home_dir)
            });
            let viewed = (viewer.as_ref().filter(|_| !tree.missing))
                .map(|(id, pick)| (*id, pick.as_deref() == Some(tree.path.as_path())));
            let marks = self.marks(&Row::Tree(home.clone()), now, cx);
            if let Some(mark) = with_eye(viewed, marks, cx) {
                item = item.trailing(mark);
            }
            let awake = self.awake(&home, cx);
            // git lists the main worktree first; only a linked one it lists may go.
            let removable = match &project.trees {
                Trees::Git(listed) => listed
                    .iter()
                    .skip(1)
                    .any(|listed| listed.path == tree.path)
                    .then(|| (id, tree.branch.clone())),
                _ => None,
            };
            let menu = menu::worktree(&workspace, (home, tree.path), removable, viewed, awake, cx);
            ContextMenu::new(gpui::ElementId::Name(format!("menu:{key}").into()), menu)
                .pl_4()
                .child(item)
        });
        div()
            .flex()
            .flex_col()
            .child(head)
            .child(Collapsible::new(("project-trees", id as usize), project.open).children(rows))
            .into_any_element()
    }
}

/// The chevron's fixed room, so names line up whether a row has one or not.
fn slot(chevron: Option<impl IntoElement>, cx: &Context<Workspace>) -> gpui::Div {
    let width = cx.theme().icon_size(IconSize::Xs);
    div().w(width).flex_none().children(chevron)
}

/// `trees`, then each of `more` whose folder it lacks.
fn trees_with(mut trees: Vec<Tree>, more: Vec<Tree>) -> Vec<Tree> {
    for tree in more {
        if !trees.iter().any(|kept| kept.path == tree.path) {
            trees.push(tree);
        }
    }
    trees
}

/// `marks` after an eye in the accent color, while the shown tab views the row's worktree.
fn with_eye(
    viewed: Option<(TabId, bool)>,
    marks: Option<AnyElement>,
    cx: &Context<Workspace>,
) -> Option<AnyElement> {
    if !viewed.is_some_and(|(_, viewed)| viewed) {
        return marks;
    }
    let eye = Icon::new(IconName::Eye)
        .size(IconSize::Xs)
        .color(cx.theme().colors.accent);
    let row = div().flex().items_center().gap_1().child(eye);
    Some(row.children(marks).into_any_element())
}

/// A bell, or a wait heard while hidden that its orb does not show.
fn rung(session: &Session) -> bool {
    let need = session.need();
    need == Need::Bell
        || (need == Need::Waiting && !matches!(session.look, Some((Look::Waiting, _))))
}
