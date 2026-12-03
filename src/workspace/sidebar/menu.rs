//! What a right press on a project's or a worktree's row offers.

use std::path::PathBuf;

use ely_gpui_component::{
    i18n::text,
    menus::{Menu, MenuItem},
    primitives::IconName,
};
use gpui::{App, ClipboardItem, Entity};

use super::{super::projects::Project, Group, Naming, Workspace};
use crate::{
    agents::Agent,
    projects::{Home, TabId},
};

/// A new terminal in `home`, selected.
fn new_terminal(workspace: &Entity<Workspace>, home: Home, cx: &App) -> MenuItem {
    let workspace = workspace.clone();
    MenuItem::new(text(cx, "et.session.new", &[]))
        .icon(IconName::Plus)
        .on_click(move |window, cx| {
            workspace.update(cx, |this, cx| {
                this.select_home(home.clone(), window, cx);
                this.new_session(window, cx);
            })
        })
}

/// A new tab of `agent` in `home`, selected.
fn new_agent(workspace: &Entity<Workspace>, agent: Agent, home: Home, cx: &App) -> MenuItem {
    let workspace = workspace.clone();
    let key = match agent {
        Agent::Claude => "et.claude.new",
        Agent::Codex => "et.codex.new",
    };
    MenuItem::new(text(cx, key, &[]))
        .icon(IconName::Bot)
        .on_click(move |window, cx| {
            workspace.update(cx, |this, cx| {
                this.new_agent(agent, Some(home.clone()), window, cx)
            })
        })
}

/// Whether the shown tab views a row's worktree: the tab, and whether it is that row's.
pub(super) type Viewer = Option<(TabId, bool)>;

/// The shown tab views `path`, or, where it views it already, follows its shell again.
fn view(
    workspace: &Entity<Workspace>,
    (id, viewed): (TabId, bool),
    path: PathBuf,
    cx: &App,
) -> MenuItem {
    let workspace = workspace.clone();
    let (key, icon) = match viewed {
        true => ("et.worktree.unview", IconName::X),
        false => ("et.worktree.view", IconName::Eye),
    };
    MenuItem::new(text(cx, key, &[]))
        .icon(icon)
        .on_click(move |_, cx| {
            let pick = (!viewed).then(|| path.clone());
            workspace.update(cx, |this, cx| this.view_tree(id, pick, cx))
        })
}

/// `menu` led by the viewing item, when the shown tab may view the row's worktree.
fn viewing(
    menu: Menu,
    workspace: &Entity<Workspace>,
    viewer: Viewer,
    path: PathBuf,
    cx: &App,
) -> Menu {
    match viewer {
        Some(viewer) => menu.item(view(workspace, viewer, path, cx)).separator(),
        None => menu,
    }
}

fn reveal(folder: PathBuf, cx: &App) -> MenuItem {
    MenuItem::new(text(cx, "et.projects.reveal", &[]))
        .icon(IconName::FolderOpen)
        .on_click(move |_, cx| {
            log::info!("app: revealing {}", folder.display());
            cx.open_with_system(&folder);
        })
}

/// Whether a project holds others, and the projects it may move under.
pub(super) struct Nesting {
    pub holds: bool,
    pub hosts: Vec<(u64, String)>,
}

/// Move into project ▸ its hosts, and Remove from project while it lies under one.
fn nesting(
    workspace: &Entity<Workspace>,
    project: &Project,
    hosts: Vec<(u64, String)>,
    cx: &App,
) -> impl Iterator<Item = MenuItem> {
    let id = project.id;
    let moving = (!hosts.is_empty()).then(|| {
        let menu = hosts.into_iter().fold(Menu::new(), |menu, (to, label)| {
            let workspace = workspace.clone();
            menu.item(MenuItem::new(label).on_click(move |_, cx| {
                workspace.update(cx, |this, cx| this.move_under(id, Some(to), cx))
            }))
        });
        MenuItem::submenu(text(cx, "et.projects.nest", &[]), menu)
    });
    let out = project.parent.map(|_| {
        let workspace = workspace.clone();
        MenuItem::new(text(cx, "et.projects.unnest", &[]))
            .icon(IconName::X)
            .on_click(move |_, cx| workspace.update(cx, |this, cx| this.move_under(id, None, cx)))
    });
    moving.into_iter().chain(out)
}

pub(super) fn project(
    workspace: &Entity<Workspace>,
    (project, groups, nested): (&Project, &[Group], Nesting),
    viewer: Viewer,
    cx: &App,
) -> Menu {
    let id = project.id;
    let (refresh, rename, remove) = (workspace.clone(), workspace.clone(), workspace.clone());
    let (trees, grouped) = (workspace.clone(), workspace.clone());
    let others = groups
        .iter()
        .filter(|group| Some(group.id) != project.group);
    let moves = others.fold(Menu::new(), |menu, group| {
        let (workspace, to) = (workspace.clone(), group.id);
        menu.item(MenuItem::new(group.name.clone()).on_click(move |_, cx| {
            workspace.update(cx, |this, cx| this.move_to_group(id, Some(to), cx))
        }))
    });
    // A project holding others stays out of any group.
    let movable = !nested.holds && groups.iter().any(|group| Some(group.id) != project.group);
    let out = project.group.map(|_| {
        let workspace = workspace.clone();
        MenuItem::new(text(cx, "et.groups.leave", &[]))
            .icon(IconName::X)
            .on_click(move |_, cx| {
                workspace.update(cx, |this, cx| this.move_to_group(id, None, cx))
            })
    });
    let show = MenuItem::check(
        text(cx, "et.projects.show_worktrees", &[]),
        project.show_trees,
    )
    .on_click(move |_, cx| trees.update(cx, |this, cx| this.toggle_trees(id, cx)));
    let new = MenuItem::new(text(cx, "et.groups.new", &[]))
        .icon(IconName::FolderPlus)
        .on_click(move |window, cx| {
            grouped.update(cx, |this, cx| {
                this.ask_group_name(Naming::New(id), window, cx)
            })
        });
    let new = (!nested.holds).then_some(new);
    let moving = movable.then(|| MenuItem::submenu(text(cx, "et.groups.move", &[]), moves));
    let nests = nesting(workspace, project, nested.hosts, cx);
    let grouping = [show]
        .into_iter()
        .chain(new)
        .chain(moving)
        .chain(out)
        .chain(nests);
    let menu = viewing(Menu::new(), workspace, viewer, project.folder.clone(), cx)
        .item(new_terminal(workspace, project.home(), cx))
        .item(new_agent(workspace, Agent::Claude, project.home(), cx))
        .item(new_agent(workspace, Agent::Codex, project.home(), cx))
        .item(
            MenuItem::new(text(cx, "et.projects.refresh", &[]))
                .icon(IconName::RefreshCw)
                .on_click(move |_, cx| refresh.update(cx, |this, cx| this.refresh(id, cx))),
        )
        .item(
            MenuItem::new(text(cx, "et.projects.rename", &[]))
                .icon(IconName::Pencil)
                .on_click(move |window, cx| {
                    rename.update(cx, |this, cx| this.ask_rename_project(id, window, cx))
                }),
        )
        .item(reveal(project.folder.clone(), cx))
        .separator();
    grouping.fold(menu, Menu::item).separator().item(
        MenuItem::new(text(cx, "et.projects.remove", &[]))
            .icon(IconName::Trash2)
            .on_click(move |_, cx| remove.update(cx, |this, cx| this.ask_remove(id, cx))),
    )
}

/// A group's menu: rename it, or delete it, its projects kept.
pub(super) fn group(workspace: &Entity<Workspace>, id: u64, cx: &App) -> Menu {
    let (rename, delete) = (workspace.clone(), workspace.clone());
    Menu::new()
        .item(
            MenuItem::new(text(cx, "et.groups.rename", &[]))
                .icon(IconName::Pencil)
                .on_click(move |window, cx| {
                    rename.update(cx, |this, cx| {
                        this.ask_group_name(Naming::Rename(id), window, cx)
                    })
                }),
        )
        .separator()
        .item(
            MenuItem::new(text(cx, "et.groups.delete", &[]))
                .icon(IconName::Trash2)
                .on_click(move |_, cx| delete.update(cx, |this, cx| this.delete_group(id, cx))),
        )
}

/// A linked worktree's menu; `removable` names its project and branch when git may remove it.
pub(super) fn worktree(
    workspace: &Entity<Workspace>,
    (home, path): (Home, PathBuf),
    removable: Option<(u64, Option<String>)>,
    viewer: Viewer,
    cx: &App,
) -> Menu {
    let copied = path.clone();
    let remove = removable.map(|(project, branch)| {
        let (workspace, path) = (workspace.clone(), path.clone());
        MenuItem::new(text(cx, "et.worktree.remove", &[]))
            .icon(IconName::Trash2)
            .on_click(move |window, cx| {
                let asked = (project, path.clone());
                workspace.update(cx, |this, cx| {
                    this.ask_remove_worktree(asked, branch.clone(), window, cx)
                })
            })
    });
    let menu = viewing(Menu::new(), workspace, viewer, path.clone(), cx)
        .item(new_terminal(workspace, home.clone(), cx))
        .item(new_agent(workspace, Agent::Claude, home.clone(), cx))
        .item(new_agent(workspace, Agent::Codex, home, cx))
        .item(
            MenuItem::new(text(cx, "et.files.copy_path", &[]))
                .icon(IconName::Copy)
                .on_click(move |_, cx| match copied.to_str() {
                    Some(text) => {
                        log::info!("app: copied {text}");
                        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                    }
                    None => log::error!("app: {} is no UTF-8 to copy", copied.display()),
                }),
        )
        .item(reveal(path, cx));
    match remove {
        Some(remove) => menu.separator().item(remove),
        None => menu,
    }
}
