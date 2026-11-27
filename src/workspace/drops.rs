//! Files' nodes dropped in the window: moved inside the tree, opened as a tab on the strip, previewed under the tree.

use std::path::{Path, PathBuf};

use ely_gpui_component::{i18n::text, lists::TreeDrag, overlays::ConfirmDialog};
use gpui::{AnyElement, App, Context, Entity, IntoElement, Window};

use super::{Workspace, dialogs::Asking, projects::notice};
use crate::files::{Files, Move, Moving, Refusal, perform};

/// A path's last name, or the path itself.
fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into(),
    )
}

impl Workspace {
    /// Files' moves ask here.
    pub(super) fn hook_moves(files: &Entity<Files>, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(files, window, |this, _, Move(planned), window, cx| {
            this.move_asked(planned.clone(), window, cx)
        })
        .detach();
    }

    /// A move asks first; a refusal says why.
    fn move_asked(
        &mut self,
        planned: Result<Moving, Refusal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let why = match planned {
            Ok(moving) => {
                self.asking = Some(Asking::Move(moving));
                cx.notify();
                return;
            }
            Err(Refusal::Same) => return,
            Err(Refusal::Root) => text(cx, "et.files.move_root", &[]),
            Err(Refusal::Inside) => text(cx, "et.files.move_inside", &[]),
            Err(Refusal::Outside) => text(cx, "et.files.move_outside", &[]),
            Err(Refusal::Exists(to)) => {
                let (name, into) = (
                    name_of(&to),
                    to.parent().unwrap_or(&to).display().to_string(),
                );
                text(
                    cx,
                    "et.files.move_exists",
                    &[("name", &name), ("into", &into)],
                )
            }
        };
        notice(
            "et.files.move_refused",
            anyhow::anyhow!("{why}"),
            window,
            cx,
        );
    }

    /// Asks whether `moving` should go ahead.
    pub(super) fn move_dialog(
        &self,
        moving: &Moving,
        closed: impl Fn(&mut Window, &mut App) + 'static,
        cx: &Context<Self>,
    ) -> AnyElement {
        let name = name_of(&moving.from);
        let from = moving
            .from
            .parent()
            .unwrap_or(&moving.from)
            .display()
            .to_string();
        let into = moving.into.display().to_string();
        let title = text(cx, "et.files.move_title", &[("name", &name)]);
        let message = text(
            cx,
            "et.files.move_body",
            &[("name", &name), ("from", &from), ("into", &into)],
        );
        let (submit, moving) = (cx.entity(), moving.clone());
        ConfirmDialog::new("move-file", title, message, closed)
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

    /// The file a Files drag names, or none for a folder or a node gone.
    fn dragged_file(&self, drag: &TreeDrag, onto: &str, cx: &App) -> Option<PathBuf> {
        let Some(path) = self.files.read(cx).path(drag.key()) else {
            log::warn!(
                "app: a tree drag of {} onto {onto} names nothing",
                drag.key()
            );
            return None;
        };
        if path.is_dir() {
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
