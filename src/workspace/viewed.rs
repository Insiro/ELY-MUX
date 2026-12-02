//! A tab's worktree picked in the sidebar or the tab's menu: its panels show it, and its shell stays where it is.

use std::path::{Path, PathBuf};

use ely_gpui_component::{
    i18n::text,
    menus::{Menu, MenuItem},
    primitives::IconName,
};
use gpui::{App, Context};

use super::{
    Workspace,
    projects::{Project, Trees},
};
use crate::projects::{Home, TabId};

/// The worktrees a tab of `home` may view: `project`'s as git lists them, the main one too, each with its label and whether it is `pick`.
pub(super) fn view_choices(
    project: &Project,
    home: &Home,
    pick: Option<&Path>,
) -> Vec<(PathBuf, String, bool)> {
    let ours = matches!(home, Home::Tree { project: of, .. } if *of == project.folder);
    let Trees::Git(trees) = &project.trees else {
        return Vec::new();
    };
    (trees.iter())
        .filter(|tree| ours && !tree.missing)
        .map(|tree| {
            let picked = pick == Some(tree.path.as_path());
            (tree.path.clone(), tree.label.clone(), picked)
        })
        .collect()
}

impl Workspace {
    /// Tab `id`'s panels view worktree `pick`, its shell left alone; none follows its shell again.
    pub(super) fn view_tree(&mut self, id: TabId, pick: Option<PathBuf>, cx: &mut Context<Self>) {
        let shown = self.current_id() == Some(id);
        let Some(session) = self.index(id).and_then(|at| self.tabs[at].term_mut()) else {
            return;
        };
        if session.viewed == pick {
            return;
        }
        match &pick {
            Some(path) => log::info!("app: tab {}'s panels view {}", id.0, path.display()),
            None => log::info!("app: tab {}'s panels follow its shell's folder again", id.0),
        }
        session.viewed = pick;
        let folder = session.viewing().to_path_buf();
        if shown {
            self.follow(&folder, cx);
        }
        self.dirty(cx);
        cx.notify();
    }

    /// Terminal tab `id`'s View worktree submenu, while its project lists worktrees.
    pub(super) fn view_menu(&self, id: TabId, cx: &Context<Self>) -> Option<MenuItem> {
        let tab = &self.tabs[self.index(id)?];
        let session = tab.term()?;
        let Home::Tree { project, .. } = &tab.home else {
            return None;
        };
        let project = self.projects.iter().find(|p| p.folder == *project)?;
        let choices = view_choices(project, &tab.home, session.viewed.as_deref());
        if choices.is_empty() {
            return None;
        }
        let workspace = cx.entity();
        let pick = move |path: Option<PathBuf>, cx: &mut App| {
            workspace.update(cx, |this, cx| this.view_tree(id, path, cx))
        };
        let pick = std::rc::Rc::new(pick);
        let viewing = session.viewed.is_some();
        let menu = choices
            .into_iter()
            .fold(Menu::new(), |menu, (path, label, on)| {
                let pick = pick.clone();
                menu.item(
                    MenuItem::check(label, on).on_click(move |_, cx| pick(Some(path.clone()), cx)),
                )
            });
        let stop = viewing.then(|| {
            MenuItem::new(text(cx, "et.worktree.unview", &[]))
                .icon(IconName::X)
                .on_click(move |_, cx| pick(None, cx))
        });
        let menu = match stop {
            Some(stop) => menu.separator().item(stop),
            None => menu,
        };
        Some(MenuItem::submenu(text(cx, "et.tab.view_tree", &[]), menu).icon(IconName::Eye))
    }
}
