//! What groups of projects do: made, named, deleted, opened and shut, a project moved in or out, and a project's worktree rows shown or hidden.

use ely_gpui_component::{forms::TextInput, i18n::text, overlays::PromptDialog};
use gpui::{AnyElement, App, AppContext, Context, Entity, IntoElement, Window};

use super::{
    Workspace,
    groups::{self, Entry, Group, Spot, Target, landing},
};
use crate::projects::store::{SavedGroup, State};

/// What a group's name is asked for.
#[derive(Clone, Copy, Debug)]
pub(in crate::workspace) enum Naming {
    /// A new group, project `0` its first.
    New(u64),
    Rename(u64),
}

/// The groups `state` keeps and each project's group by place, taken before its projects become the workspace's.
pub(in crate::workspace) fn take_groups(
    state: &mut State,
) -> (Vec<SavedGroup>, Vec<Option<usize>>) {
    let places = state.projects.iter().map(|p| p.group).collect();
    (std::mem::take(&mut state.groups), places)
}

impl Workspace {
    pub(super) fn group(&self, id: u64) -> Option<&Group> {
        self.groups.iter().find(|group| group.id == id)
    }

    /// The rows a drag aims at, in draw order.
    pub(super) fn spots(&self) -> Vec<Spot> {
        let of: Vec<_> = self.projects.iter().map(|p| p.group).collect();
        (groups::entries(&of, &self.groups, false).into_iter())
            .filter_map(|entry| match entry {
                Entry::Group(at) => Some(Spot::Group(self.groups[at].id)),
                Entry::Project { at, .. } => Some(Spot::Project(self.projects[at].id)),
                Entry::Others => None,
            })
            .collect()
    }

    /// Puts the groups into `state` as it saves.
    pub(in crate::workspace) fn save_groups(&self, state: &mut State) {
        let of: Vec<_> = self.projects.iter().map(|p| p.group).collect();
        let (kept, places) = groups::saved(&self.groups, &of);
        state.groups = kept;
        for (saved, place) in state.projects.iter_mut().zip(places) {
            saved.group = place;
        }
    }

    /// The groups `taken` from the state, given to the restored projects.
    pub(in crate::workspace) fn restore_groups(
        &mut self,
        (saved, places): (Vec<SavedGroup>, Vec<Option<usize>>),
    ) {
        let (kept, ids) = groups::restored(saved, &places, &mut self.next_project);
        for (project, id) in self.projects.iter_mut().zip(ids) {
            project.group = id;
        }
        log::info!("workspace: {} groups restored", kept.len());
        self.groups = kept;
    }

    /// Moves project `id` to place `to` in group `group`, as a drop or a menu asks.
    pub(super) fn land_project(
        &mut self,
        id: u64,
        to: usize,
        group: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        let Some(from) = self.projects.iter().position(|p| p.id == id) else {
            log::info!("app: the project moved is gone");
            return;
        };
        let mut project = self.projects.remove(from);
        project.group = group;
        log::info!(
            "app: project {} moves to {to} in group {group:?}",
            project.folder.display()
        );
        self.projects.insert(to.min(self.projects.len()), project);
        self.dirty(cx);
        cx.notify();
    }

    /// Puts project `id` last in group `group`, or out of any group.
    pub(super) fn move_to_group(&mut self, id: u64, group: Option<u64>, cx: &mut Context<Self>) {
        if let Some(group) = group {
            match landing(&self.placed(), id, Target::Into(group)) {
                Some((to, group)) => self.land_project(id, to, group, cx),
                None => log::info!("app: project {id} is in group {group} already"),
            }
            return;
        }
        let Some(project) = self.projects.iter_mut().find(|p| p.id == id) else {
            return;
        };
        log::info!(
            "app: project {} leaves group {:?}",
            project.folder.display(),
            project.group
        );
        project.group = None;
        self.dirty(cx);
        cx.notify();
    }

    /// Opens or shuts group `id`'s projects.
    pub(super) fn toggle_group(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(group) = self.groups.iter_mut().find(|group| group.id == id) else {
            return;
        };
        group.open = !group.open;
        log::info!("app: group {:?} open: {}", group.name, group.open);
        self.dirty(cx);
        cx.notify();
    }

    /// Deletes group `id`; its projects stay, out of any group.
    pub(super) fn delete_group(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some((group, count)) = groups::delete(&mut self.groups, &mut self.projects, id) else {
            return;
        };
        log::info!(
            "app: group {:?} deleted, {count} projects leave it",
            group.name
        );
        self.dirty(cx);
        cx.notify();
    }

    /// Shows or hides project `id`'s worktree rows.
    pub(super) fn toggle_trees(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(project) = self.projects.iter_mut().find(|p| p.id == id) else {
            return;
        };
        project.show_trees = !project.show_trees;
        log::info!(
            "app: project {} shows worktrees: {}",
            project.folder.display(),
            project.show_trees
        );
        if project.show_trees {
            self.refresh(id, cx);
        }
        self.dirty(cx);
        cx.notify();
    }

    /// Asks a group's name, for a new group or group `naming` renames.
    pub(super) fn ask_group_name(
        &mut self,
        naming: Naming,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = match naming {
            Naming::Rename(id) => match self.group(id) {
                Some(group) => group.name.clone(),
                None => return,
            },
            Naming::New(_) => String::new(),
        };
        let placeholder = self.default_group_name(cx);
        let field = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_text(name, cx);
            input.set_placeholder(placeholder, cx);
            input
        });
        log::debug!("app: a group's name is asked, {naming:?}");
        self.asking = Some(super::super::Asking::NameGroup { naming, field });
        cx.notify();
    }

    fn default_group_name(&self, cx: &App) -> String {
        let n = (self.groups.len() + 1).to_string();
        text(cx, "et.groups.default", &[("n", &n)]).to_string()
    }

    /// Names a new group, its project put in it, or renames one; a new one empty takes the default name, a rename empty changes nothing.
    fn name_group(&mut self, naming: Naming, name: &str, cx: &mut Context<Self>) {
        let name = name.trim().to_string();
        match naming {
            Naming::New(project) if self.project(project).is_none() => {
                log::info!("app: project {project} is gone; no group is made");
                return;
            }
            Naming::New(project) => {
                let name = if name.is_empty() {
                    self.default_group_name(cx)
                } else {
                    name
                };
                let id = self.next_project;
                self.next_project += 1;
                log::info!("app: group {name:?} created with project {project}");
                self.groups.push(Group {
                    id,
                    name,
                    open: true,
                });
                if let Some(project) = self.projects.iter_mut().find(|p| p.id == project) {
                    project.group = Some(id);
                }
            }
            Naming::Rename(_) if name.is_empty() => {
                log::info!("app: an empty group name changes nothing");
                return;
            }
            Naming::Rename(id) => {
                let Some(group) = self.groups.iter_mut().find(|group| group.id == id) else {
                    log::debug!("app: the group renamed is gone");
                    return;
                };
                log::info!("app: group {:?} is named {name:?}", group.name);
                group.name = name;
            }
        }
        self.dirty(cx);
        cx.notify();
    }

    pub(in crate::workspace) fn group_dialog(
        &self,
        naming: Naming,
        field: &Entity<TextInput>,
        closed: impl Fn(&mut Window, &mut App) + 'static,
        cx: &Context<Self>,
    ) -> AnyElement {
        let submit = cx.entity();
        let (title, button) = match naming {
            Naming::New(_) => ("et.groups.new_title", "et.groups.create"),
            Naming::Rename(_) => ("et.groups.rename_title", "et.tab.rename_submit"),
        };
        PromptDialog::new("name-group", text(cx, title, &[]), field, closed)
            .submit(text(cx, button, &[]))
            .on_submit(move |name, window, cx| {
                submit.update(cx, |this, cx| {
                    this.name_group(naming, name, cx);
                    this.refocus(window, cx);
                })
            })
            .into_any_element()
    }
}
