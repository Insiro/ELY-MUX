//! The questions the workspace asks over its window.

use ely_gpui_component::{
    forms::TextInput,
    i18n::text,
    overlays::{ConfirmDialog, PromptDialog},
};
use gpui::{AnyElement, AppContext, Context, Entity, IntoElement, SharedString, Window};

use super::{
    Workspace,
    projects::{folder_name, tabs_of},
    tabs::Body,
};
use crate::projects::TabId;

/// What the workspace is asking.
pub(super) enum Asking {
    RenameTab {
        id: TabId,
        field: Entity<TextInput>,
    },
    RenameProject {
        id: u64,
        field: Entity<TextInput>,
    },
    RemoveProject {
        id: u64,
    },
    NameGroup {
        naming: super::sidebar::Naming,
        field: Entity<TextInput>,
    },
    /// Closing a tab Claude still runs in.
    CloseClaude {
        id: TabId,
    },
    /// Restarting an agent that works or waits on the user.
    Restart {
        id: TabId,
    },
    /// A restart that failed, and may be tried again.
    RestartFailed {
        id: TabId,
        why: SharedString,
    },
    /// Closing a document tab with unsaved edits.
    CloseDoc {
        id: TabId,
    },
    RemoveWorktree(super::worktrees::Removal),
    /// Moving a Files node into another folder.
    Move(crate::files::Moving),
    /// Saving for later a tab whose shell runs a command.
    Park {
        id: TabId,
    },
    /// Putting to sleep a home, or a tab, that would lose something.
    Sleep {
        nap: super::sleep::Nap,
        losses: super::sleep::Losses,
    },
    DeleteParked(crate::projects::store::Parked),
    ParkedScreen(crate::projects::store::Parked),
    RenameParked {
        parked: crate::projects::store::Parked,
        field: Entity<TextInput>,
    },
}

impl Workspace {
    /// Asks what tab `id` should be called, the name it has selected and its program's title beneath.
    pub fn rename(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.index(id) else {
            return;
        };
        let (name, title) = match &self.tabs[index].body {
            Body::Term(session) => (session.name.clone(), session.title.clone()),
            Body::Asleep(saved) => (saved.name.clone(), saved.title.clone()),
            _ => return,
        };
        let field = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_text(name, cx);
            input.set_placeholder(
                if title.is_empty() {
                    crate::identity::name().into()
                } else {
                    title
                },
                cx,
            );
            input
        });
        log::debug!("app: tab {} asks for a name", id.0);
        self.asking = Some(Asking::RenameTab { id, field });
        cx.notify();
    }

    /// Names tab `id` `name`, trimmed; empty gives the title back to its program.
    fn name(&mut self, id: TabId, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.index(id) else {
            log::debug!("app: the tab renamed is gone");
            return;
        };
        let Some(kept) = self.tabs[index].name_mut() else {
            return;
        };
        *kept = name.trim().to_string();
        if kept.is_empty() {
            log::info!("app: tab {} takes its program's title again", id.0);
        } else {
            log::info!("app: tab {} is named {kept:?}", id.0);
        }
        self.dirty(cx);
        self.retitle(window, cx);
        cx.notify();
    }

    /// Asks what project `id` should be called, its folder's name beneath.
    pub fn ask_rename_project(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.project(id) else {
            return;
        };
        let (name, folder) = (
            project.name.clone().unwrap_or_default(),
            folder_name(&project.folder),
        );
        let field = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_text(name, cx);
            input.set_placeholder(folder, cx);
            input
        });
        log::debug!("app: project {id} asks for a name");
        self.asking = Some(Asking::RenameProject { id, field });
        cx.notify();
    }

    /// Gives the shown tab the keys again, else the workspace.
    pub(super) fn refocus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.current().and_then(|tab| tab.handle(cx));
        window.focus(handle.as_ref().unwrap_or(&self.focus), cx);
    }

    pub(super) fn dialog(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let close = cx.entity();
        let closed = move |window: &mut Window, cx: &mut gpui::App| {
            close.update(cx, |this, cx| {
                this.asking = None;
                this.refocus(window, cx);
                cx.notify();
            })
        };
        let submit = cx.entity();
        Some(match self.asking.as_ref()? {
            Asking::RemoveWorktree(removal) => self.removal_dialog(removal, closed, cx)?,
            Asking::Move(moving) => self.move_dialog(moving, closed, cx),
            Asking::NameGroup { naming, field } => self.group_dialog(*naming, field, closed, cx),
            Asking::Sleep { nap, losses } => self.sleep_dialog(nap, losses, closed, cx),
            asking @ (Asking::Park { .. }
            | Asking::DeleteParked(_)
            | Asking::ParkedScreen(_)
            | Asking::RenameParked { .. }) => self.parked_dialog(asking, closed, cx)?,
            Asking::RenameTab { id, field } => {
                let id = *id;
                PromptDialog::new(
                    "rename-tab",
                    text(cx, "et.tab.rename_title", &[]),
                    field,
                    closed,
                )
                .submit(text(cx, "et.tab.rename_submit", &[]))
                .on_submit(move |name, window, cx| {
                    submit.update(cx, |this, cx| {
                        this.name(id, name, window, cx);
                        this.refocus(window, cx);
                    })
                })
                .into_any_element()
            }
            Asking::RenameProject { id, field } => {
                let id = *id;
                let title = text(cx, "et.projects.rename_title", &[]);
                PromptDialog::new("rename-project", title, field, closed)
                    .submit(text(cx, "et.tab.rename_submit", &[]))
                    .on_submit(move |name, window, cx| {
                        submit.update(cx, |this, cx| {
                            this.name_project(id, name, window, cx);
                            this.refocus(window, cx);
                        })
                    })
                    .into_any_element()
            }
            Asking::RemoveProject { id } => {
                let id = *id;
                let project = self.project(id)?;
                let open = tabs_of(self.tabs.iter().map(|tab| (tab.id, &tab.home)), project);
                let label = project.label();
                let title = text(cx, "et.projects.remove_title", &[("name", &label)]);
                let message = match open.len() {
                    0 => text(cx, "et.projects.remove_body", &[]),
                    count => text(
                        cx,
                        "et.projects.remove_running",
                        &[("count", &count.to_string())],
                    ),
                };
                let claude = open
                    .iter()
                    .filter_map(|id| self.index(*id))
                    .filter(|at| self.tabs[*at].term().is_some_and(|s| s.agent()))
                    .count();
                let message = match claude {
                    0 => message,
                    count => {
                        let count = count.to_string();
                        let more = text(cx, "et.projects.remove_claude", &[("count", &count)]);
                        format!("{message} {more}").into()
                    }
                };
                let message = match self.sleeping_agents(|home| project.holds(home)) {
                    0 => message,
                    count => {
                        let count = count.to_string();
                        let more = text(cx, "et.projects.remove_asleep", &[("count", &count)]);
                        format!("{message} {more}").into()
                    }
                };
                ConfirmDialog::new("remove-project", title, message, closed)
                    .confirm(text(cx, "et.projects.remove_confirm", &[]))
                    .destructive()
                    .on_confirm(move |window, cx| {
                        submit.update(cx, |this, cx| this.remove_project(id, window, cx))
                    })
                    .into_any_element()
            }
            Asking::CloseDoc { id } => {
                let id = *id;
                let name = self.index(id).map(|at| self.tabs[at].title(cx))?;
                let title = text(cx, "et.doc.close_title", &[]);
                let message = text(cx, "et.doc.close_body", &[("name", &name)]);
                ConfirmDialog::new("close-doc", title, message, closed)
                    .confirm(text(cx, "et.doc.close_confirm", &[]))
                    .destructive()
                    .on_confirm(move |window, cx| {
                        submit.update(cx, |this, cx| {
                            this.close(id, window, cx);
                            this.refocus(window, cx);
                        })
                    })
                    .into_any_element()
            }
            Asking::RestartFailed { id, why } => self.failed_dialog(*id, why, closed, cx),
            Asking::Restart { id } => {
                let id = *id;
                let title = text(cx, "et.claude.restart_title", &[]);
                let message = text(cx, "et.claude.restart_body", &[]);
                ConfirmDialog::new("restart-agent", title, message, closed)
                    .confirm(text(cx, "et.claude.restart_confirm", &[]))
                    .destructive()
                    .on_confirm(move |window, cx| {
                        submit.update(cx, |this, cx| {
                            this.restart(id, window, cx);
                            this.refocus(window, cx);
                        })
                    })
                    .into_any_element()
            }
            Asking::CloseClaude { id } => {
                let id = *id;
                let (codex, asleep) = match &self.tabs[self.index(id)?].body {
                    // A fresh Codex holds no id until its hook names one; a Claude the tab started always does.
                    Body::Term(s) => (
                        s.codex.is_some() || (s.claude.is_none() && s.watch.owns()),
                        false,
                    ),
                    Body::Asleep(saved) => (saved.claude.is_none(), true),
                    _ => return None,
                };
                let (title, message) = match (codex, asleep) {
                    (true, false) => ("et.codex.close_title", "et.codex.close_body"),
                    (true, true) => ("et.codex.close_title", "et.codex.close_asleep"),
                    (false, false) => ("et.claude.close_title", "et.claude.close_body"),
                    (false, true) => ("et.claude.close_title", "et.claude.close_asleep"),
                };
                let (title, message) = (text(cx, title, &[]), text(cx, message, &[]));
                ConfirmDialog::new("close-claude", title, message, closed)
                    .confirm(text(cx, "et.claude.close_confirm", &[]))
                    .destructive()
                    .on_confirm(move |window, cx| {
                        submit.update(cx, |this, cx| {
                            this.close(id, window, cx);
                            this.refocus(window, cx);
                        })
                    })
                    .into_any_element()
            }
        })
    }
}
