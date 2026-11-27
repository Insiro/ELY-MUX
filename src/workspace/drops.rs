//! Files' nodes dropped in the window: moved inside the tree, opened as a tab on the strip, previewed under the tree.

use std::path::{Path, PathBuf};

use ely_gpui_component::{i18n::text, lists::TreeDrag, overlays::ConfirmDialog};
use gpui::{AnyElement, App, Context, Entity, IntoElement, PromptLevel, SharedString, Window};

use super::{Workspace, dialogs::Asking, projects::notice};
use crate::files::{Files, Move, Moving, Refusal, check, perform};

/// A path's last name, or the path itself.
fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into(),
    )
}

/// Says why a move did not happen; a refusal is no failure, so it logs as info.
fn refused(why: SharedString, window: &mut Window, cx: &mut App) {
    log::info!("app: a move is refused: {why}");
    let (title, close) = (
        text(cx, "et.files.move_refused", &[]),
        text(cx, "et.files.dismiss", &[]),
    );
    let answer = window.prompt(PromptLevel::Info, &title, Some(&why), &[close.as_ref()], cx);
    cx.spawn(async move |_| {
        let _ = answer.await;
    })
    .detach();
}

/// What a refusal says.
fn refusal_text(refusal: &Refusal, cx: &App) -> SharedString {
    match refusal {
        Refusal::Inside => text(cx, "et.files.move_inside", &[]),
        Refusal::Outside => text(cx, "et.files.move_outside", &[]),
        Refusal::Exists(to) => {
            let into = to.parent().unwrap_or(to).display().to_string();
            text(
                cx,
                "et.files.move_exists",
                &[("name", &name_of(to)), ("into", &into)],
            )
        }
    }
}

impl Workspace {
    /// Files' moves ask here.
    pub(super) fn hook_moves(files: &Entity<Files>, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(files, window, |this, _, Move(planned), window, cx| {
            this.move_asked(planned.clone(), window, cx)
        })
        .detach();
    }

    /// The title of a document, a tab or the preview, under `from` holding unsaved edits.
    fn unsaved_under(&self, from: &Path, cx: &App) -> Option<String> {
        let tabs = self.tabs.iter().filter_map(|tab| tab.doc());
        tabs.chain(self.preview.as_ref())
            .map(|doc| doc.read(cx))
            .find(|doc| doc.dirty() && doc.path().starts_with(from))
            .map(|doc| name_of(doc.path()))
    }

    /// A move is checked off the main thread, then asks; a refusal says why.
    fn move_asked(
        &mut self,
        planned: Result<Moving, Refusal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.asking.is_some() {
            log::info!("app: a move waits on no other question; this one is dropped");
            return;
        }
        let moving = match planned {
            Ok(moving) => moving,
            Err(refusal) => return refused(refusal_text(&refusal, cx), window, cx),
        };
        if let Some(name) = self.unsaved_under(&moving.from, cx) {
            let why = text(cx, "et.files.move_unsaved", &[("name", &name)]);
            return refused(why, window, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            let checking = moving.clone();
            let checked = cx
                .background_executor()
                .spawn(async move { check(&checking) })
                .await;
            let shown = this.update_in(cx, |this, window, cx| match checked {
                Err(error) => notice("et.files.move_failed", error, window, cx),
                Ok(Some(refusal)) => refused(refusal_text(&refusal, cx), window, cx),
                Ok(None) if this.asking.is_some() => {
                    log::info!("app: a move checked while another question shows is dropped");
                }
                Ok(None) => {
                    this.asking = Some(Asking::Move(moving));
                    cx.notify();
                }
            });
            if let Err(error) = shown {
                log::debug!("app: a move checked for a closed window: {error:#}");
            }
        })
        .detach();
    }

    /// What the dialog warns of: tabs open inside the node, and a project or worktree it holds.
    fn move_warnings(&self, from: &Path, cx: &App) -> Vec<SharedString> {
        let mut warnings = Vec::new();
        let open: Vec<String> = (self.tabs.iter())
            .filter(|tab| match (tab.doc(), tab.term()) {
                (Some(doc), _) => doc.read(cx).path().starts_with(from),
                (_, Some(session)) => session.folder.starts_with(from),
                _ => false,
            })
            .map(|tab| tab.title(cx).to_string())
            .collect();
        if !open.is_empty() {
            let names = open.join(", ");
            warnings.push(text(cx, "et.files.move_tabs", &[("names", &names)]));
        }
        let trees = self.projects.iter().flat_map(|project| {
            let linked = match &project.trees {
                super::projects::Trees::Git(trees) => trees.iter().map(|t| &t.path).collect(),
                _ => Vec::new(),
            };
            std::iter::once(&project.folder).chain(linked)
        });
        if let Some(home) = trees.into_iter().find(|path| path.starts_with(from)) {
            let name = name_of(home);
            warnings.push(text(cx, "et.files.move_project", &[("name", &name)]));
        }
        warnings
    }

    /// Asks whether `moving` should go ahead.
    pub(super) fn move_dialog(
        &self,
        moving: &Moving,
        closed: impl Fn(&mut Window, &mut App) + 'static,
        cx: &Context<Self>,
    ) -> AnyElement {
        let name = name_of(&moving.from);
        let from = (moving.from.parent().unwrap_or(&moving.from))
            .display()
            .to_string();
        let into = moving.into.display().to_string();
        let title = text(cx, "et.files.move_title", &[("name", &name)]);
        let body = text(
            cx,
            "et.files.move_body",
            &[("name", &name), ("from", &from), ("into", &into)],
        );
        let mut parts = vec![body];
        parts.extend(self.move_warnings(&moving.from, cx));
        let message: Vec<&str> = parts.iter().map(AsRef::as_ref).collect();
        let (submit, moving) = (cx.entity(), moving.clone());
        ConfirmDialog::new("move-file", title, message.join(" "), closed)
            .confirm(text(cx, "et.files.move_confirm", &[]))
            .on_confirm(move |window, cx| {
                let moving = moving.clone();
                submit.update(cx, |this, cx| this.move_now(moving, window, cx))
            })
            .into_any_element()
    }

    /// Renames off the main thread; Files reads again, and a failure shows its words.
    fn move_now(&mut self, moving: Moving, window: &mut Window, cx: &mut Context<Self>) {
        log::info!(
            "app: moving {} to {}",
            moving.from.display(),
            moving.to.display()
        );
        cx.spawn_in(window, async move |this, cx| {
            let done = moving.clone();
            let moved = cx
                .background_executor()
                .spawn(async move { perform(&done) })
                .await;
            let shown = this.update_in(cx, |this, window, cx| {
                match moved {
                    Ok(()) => log::info!(
                        "app: moved {} to {}",
                        moving.from.display(),
                        moving.to.display()
                    ),
                    Err(error) => notice("et.files.move_failed", error, window, cx),
                }
                this.files.update(cx, |files, cx| files.refresh(cx));
            });
            if let Err(error) = shown {
                log::debug!("app: a move ended for a closed window: {error:#}");
            }
        })
        .detach();
    }

    /// The file a Files drag names; a folder, or a key Files does not list, such as a document's own tree, passes by.
    fn dragged_file(&self, drag: &TreeDrag, onto: &str, cx: &App) -> Option<PathBuf> {
        let Some((path, folder)) = self.files.read(cx).known(drag.key()) else {
            log::debug!(
                "app: a tree drag of {} onto {onto} is no Files node",
                drag.key()
            );
            return None;
        };
        if folder {
            log::info!("app: folder {} dropped on {onto} passes by", path.display());
            return None;
        }
        log::info!("app: {} dropped on {onto}", path.display());
        Some(path)
    }

    /// A Files node dropped on the strip opens as a tab.
    pub(super) fn dropped_on_strip(
        &mut self,
        drag: &TreeDrag,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = self.dragged_file(drag, "the tab strip", cx) {
            self.open_doc(path, window, cx);
        }
    }

    /// A Files node dropped on the preview previews.
    pub(super) fn dropped_on_preview(
        &mut self,
        drag: &TreeDrag,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = self.dragged_file(drag, "the preview", cx) {
            self.preview(path, window, cx);
        }
    }
}
