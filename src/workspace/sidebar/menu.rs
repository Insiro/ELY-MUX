//! What a right press on a project's, an extension's or a worktree's row offers.

use std::path::PathBuf;

use ely_gpui_component::{
    i18n::text,
    menus::{Menu, MenuItem},
    primitives::IconName,
};
use gpui::{App, ClipboardItem, Entity};

use super::{
    super::{projects::Project, sleep::Nap},
    Group, Naming, Workspace,
};
use crate::{
    agents::Agent,
    ext::manifest::Section,
    projects::{Home, TabId},
};

/// A new terminal in `home`, selected.
fn new_terminal(workspace: &Entity<Workspace>, home: Home, cx: &App) -> MenuItem {
    let workspace = workspace.clone();
    MenuItem::new(text(cx, "et.session.new", &[]))
        .icon(IconName::Plus)
        .on_click(move |window, cx| {
            workspace.update(cx, |this, cx| {
                this.make_room(home.clone(), window, cx);
                this.new_session(window, cx);
            })
        })
}

/// Puts `home`'s tabs to sleep, no press taken while none is `awake`.
fn sleep(workspace: &Entity<Workspace>, home: Home, awake: bool, cx: &App) -> MenuItem {
    let workspace = workspace.clone();
    MenuItem::new(text(cx, "et.sleep.sleep", &[]))
        .icon(IconName::Moon)
        .disabled(!awake)
        .on_click(move |window, cx| {
            workspace.update(cx, |this, cx| {
                this.ask_sleep(Nap::Home(home.clone()), window, cx)
            })
        })
}

/// Others' menu: its tabs put to sleep.
pub(super) fn others(workspace: &Entity<Workspace>, awake: bool, cx: &App) -> Menu {
    Menu::new().item(sleep(workspace, Home::Others, awake, cx))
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

/// New group…, Move to group ▸ the other groups, and Remove from group while it lies in one; a project holding others stays out of any group.
fn grouping(
    workspace: &Entity<Workspace>,
    (project, groups): (&Project, &[Group]),
    holds: bool,
    cx: &App,
) -> impl Iterator<Item = MenuItem> {
    let id = project.id;
    let grouped = workspace.clone();
    let others = groups
        .iter()
        .filter(|group| Some(group.id) != project.group);
    let moves = others.fold(Menu::new(), |menu, group| {
        let (workspace, to) = (workspace.clone(), group.id);
        menu.item(MenuItem::new(group.name.clone()).on_click(move |_, cx| {
            workspace.update(cx, |this, cx| this.move_to_group(id, Some(to), cx))
        }))
    });
    let movable = !holds && groups.iter().any(|group| Some(group.id) != project.group);
    let out = project.group.map(|_| {
        let workspace = workspace.clone();
        MenuItem::new(text(cx, "et.groups.leave", &[]))
            .icon(IconName::X)
            .on_click(move |_, cx| {
                workspace.update(cx, |this, cx| this.move_to_group(id, None, cx))
            })
    });
    let new = MenuItem::new(text(cx, "et.groups.new", &[]))
        .icon(IconName::FolderPlus)
        .on_click(move |window, cx| {
            grouped.update(cx, |this, cx| {
                this.ask_group_name(Naming::New(id), window, cx)
            })
        });
    let new = (!holds).then_some(new);
    let moving = movable.then(|| MenuItem::submenu(text(cx, "et.groups.move", &[]), moves));
    new.into_iter().chain(moving).chain(out)
}

pub(super) fn project(
    workspace: &Entity<Workspace>,
    (project, groups, nested): (&Project, &[Group], Nesting),
    viewer: Viewer,
    awake: bool,
    cx: &App,
) -> Menu {
    let id = project.id;
    let (refresh, rename, remove) = (workspace.clone(), workspace.clone(), workspace.clone());
    let trees = workspace.clone();
    let show = MenuItem::check(
        text(cx, "et.projects.show_worktrees", &[]),
        project.show_trees,
    )
    .on_click(move |_, cx| trees.update(cx, |this, cx| this.toggle_trees(id, cx)));
    let nests = nesting(workspace, project, nested.hosts, cx);
    let grouping = [show]
        .into_iter()
        .chain(grouping(workspace, (project, groups), nested.holds, cx))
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
        .item(sleep(workspace, project.home(), awake, cx))
        .separator();
    grouping.fold(menu, Menu::item).separator().item(
        MenuItem::new(text(cx, "et.projects.remove", &[]))
            .icon(IconName::Trash2)
            .on_click(move |_, cx| remove.update(cx, |this, cx| this.ask_remove(id, cx))),
    )
}

/// An extension's entry's menu: Open view ▸ its items, a terminal, a reload, its settings, a sleep, then its group; it neither holds nor lies under a project.
pub(super) fn ext(
    workspace: &Entity<Workspace>,
    (project, groups): (&Project, &[Group]),
    (id, sections): (&str, &[Section]),
    awake: bool,
    cx: &App,
) -> Menu {
    let items = sections.iter().flat_map(|section| &section.items);
    let views =
        items.fold(Menu::new(), |menu, item| {
            let workspace = workspace.clone();
            let chosen = (id.to_string(), item.view.clone(), item.label.clone());
            menu.item(MenuItem::new(item.label.clone()).icon(item.icon).on_click(
                move |window, cx| {
                    workspace.update(cx, |this, cx| this.open_ext(chosen.clone(), window, cx))
                },
            ))
        });
    let views =
        (!sections.is_empty()).then(|| MenuItem::submenu(text(cx, "et.ext.open_view", &[]), views));
    let (reloaded, asked) = (id.to_string(), id.to_string());
    let menu = (views.into_iter())
        .fold(Menu::new(), Menu::item)
        .item(new_terminal(workspace, project.home(), cx))
        .item(
            MenuItem::new(text(cx, "et.ext.reload_extension", &[]))
                .icon(IconName::RotateCw)
                .on_click(move |_, cx| crate::ext::control::restart(&reloaded, cx)),
        )
        .item(
            MenuItem::new(text(cx, "et.ext.settings", &[]))
                .icon(IconName::Settings)
                .on_click(move |_, cx| crate::settings::window::extensions::open(&asked, cx)),
        )
        .item(sleep(workspace, project.home(), awake, cx));
    let grouped: Vec<MenuItem> = grouping(workspace, (project, groups), false, cx).collect();
    match grouped.is_empty() {
        true => menu,
        false => grouped.into_iter().fold(menu.separator(), Menu::item),
    }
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
    awake: bool,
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
        .item(new_agent(workspace, Agent::Codex, home.clone(), cx))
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
        .item(reveal(path, cx))
        .item(sleep(workspace, home, awake, cx));
    match remove {
        Some(remove) => menu.separator().item(remove),
        None => menu,
    }
}
