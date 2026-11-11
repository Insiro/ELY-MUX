//! A document edited in place: its editor, the text it is dirty against, and saves that refuse a file changed on disk.

use std::{fs, io, path::Path};

use anyhow::Context as _;
use ely_gpui_component::{
    editor::{CodeEditor, EditorEvent},
    i18n::text,
};
use gpui::{AppContext, Context, Entity, Focusable, Subscription, Window, actions};

use super::{
    Document, Shown,
    kind::{Kind, language},
    read::{Stamp, stamp},
};

actions!(elyterminal, [Save]);

/// The key context a document's content holds.
pub const CONTEXT: &str = "Document";

/// Cmd-S saves a document, Ctrl-S off macOS.
pub fn bind_keys(cx: &mut gpui::App) {
    let save = if cfg!(target_os = "macos") {
        "cmd-s"
    } else {
        "ctrl-s"
    };
    cx.bind_keys([gpui::KeyBinding::new(save, Save, Some(CONTEXT))]);
}

/// Edits held for a document while it shows its editor, or while they are unsaved.
pub struct Editing {
    pub editor: Entity<CodeEditor>,
    /// The text last read or saved, which the editor's is dirty against.
    base: String,
    /// The file's stamp when `base` was read or saved.
    stamp: Option<Stamp>,
    pub dirty: bool,
    /// The editor shows; else the preview, of the edits while dirty.
    pub open: bool,
    /// The file changed on disk under unsaved edits.
    pub changed: bool,
    /// The last save's failure, shown until the next save or discard.
    pub error: Option<String>,
    saving: bool,
    _hook: Subscription,
}

/// Why a save did not write.
#[derive(Debug)]
pub enum Refused {
    /// The file changed since it was read; overwriting asks again.
    Changed,
    Failed(String),
}

/// Whether the file moved on from `base`, read at `known`: a new stamp counts only if its text differs, a file gone always.
pub fn stale(
    base: &str,
    known: Option<Stamp>,
    now: Option<Stamp>,
    disk: impl FnOnce() -> io::Result<String>,
) -> io::Result<bool> {
    match now {
        None => Ok(true),
        Some(now) if Some(now) == known => Ok(false),
        Some(_) => Ok(disk()? != base),
    }
}

/// Writes `text` over `path` through a temp file, its target's mode kept and a link followed, unless the file moved on from `base`; gives the new stamp.
pub fn write(
    path: &Path,
    text: &str,
    (base, known): (&str, Option<Stamp>),
    force: bool,
) -> Result<Stamp, Refused> {
    let failed = |error: anyhow::Error| Refused::Failed(format!("{error:#}"));
    let now = stamp(path).map_err(|error| Refused::Failed(error.to_string()))?;
    if !force {
        let moved = stale(base, known, now, || fs::read_to_string(path));
        if moved.map_err(|error| Refused::Failed(error.to_string()))? {
            return Err(Refused::Changed);
        }
    }
    // A link stays a link: the file it names takes the text.
    let target = match now {
        Some(_) => fs::canonicalize(path)
            .with_context(|| format!("docs: cannot resolve {}", path.display()))
            .map_err(failed)?,
        None => path.to_path_buf(),
    };
    let mode = fs::metadata(&target).ok().map(|meta| meta.permissions());
    crate::atomic::write_if(&target, text, "docs", |temp| match mode {
        Some(mode) => fs::set_permissions(temp, mode)
            .with_context(|| format!("docs: cannot set the mode of {}", temp.display())),
        None => Ok(()),
    })
    .map_err(failed)?;
    match stamp(path) {
        Ok(Some(stamp)) => Ok(stamp),
        Ok(None) => Err(Refused::Failed(format!("{} is gone", path.display()))),
        Err(error) => Err(Refused::Failed(error.to_string())),
    }
}

impl Document {
    /// Whether this document may show an editor: a tab of text.
    pub fn editable(&self) -> bool {
        self.place == super::Place::Tab
            && self.kind != Kind::Image
            && matches!(self.shown, Shown::Text(_) | Shown::Code(_))
    }

    /// Whether edits wait to be saved.
    pub fn dirty(&self) -> bool {
        self.edit.as_ref().is_some_and(|edit| edit.dirty)
    }

    /// Whether the editor shows.
    pub fn editing(&self) -> bool {
        self.edit.as_ref().is_some_and(|edit| edit.open)
    }

    pub fn edit(&self) -> Option<&Editing> {
        self.edit.as_ref()
    }

    /// Shows the editor, or the preview: clean edits go, dirty ones stay under the preview.
    pub fn set_editing(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if open && !self.editable() {
            log::warn!("docs: {} cannot edit", self.path.display());
            return;
        }
        if open == self.editing() {
            return;
        }
        log::info!(
            "docs: {} shows its {}",
            self.path.display(),
            if open { "editor" } else { "preview" }
        );
        if open && self.edit.is_none() {
            self.edit = self.start_edit(window, cx);
        }
        let Some(edit) = &mut self.edit else {
            return;
        };
        edit.open = open;
        let editor = edit.editor.clone();
        if !open && !edit.dirty {
            self.edit = None;
        }
        // A text document's editor is its view: it locks for the preview.
        if matches!(&self.shown, Shown::Code(shown) if *shown == editor) {
            editor.update(cx, |editor, cx| editor.set_read_only(!open, cx));
        }
        if open {
            window.focus(&editor.focus_handle(cx), cx);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Edits of what shows: a text document's own editor, else a new one on its text.
    fn start_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Editing> {
        let editor = match &self.shown {
            Shown::Code(editor) => editor.clone(),
            Shown::Text(body) => {
                let (body, name) = (body.to_string(), language(&self.path));
                cx.new(|cx| CodeEditor::new(body, window, cx).language(name))
            }
            _ => return None,
        };
        let base = editor.read(cx).text().to_string();
        let hook = cx.subscribe(&editor, |doc, _, event, cx| {
            if *event == EditorEvent::Changed {
                doc.edited(cx);
            }
        });
        Some(Editing {
            editor,
            base,
            stamp: self.stamp,
            dirty: false,
            open: false,
            changed: false,
            error: None,
            saving: false,
            _hook: hook,
        })
    }

    /// The editor's text changed: dirty when it differs from the text last read or saved.
    fn edited(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.edit else {
            return;
        };
        let dirty = edit.editor.read(cx).text() != edit.base;
        if dirty != edit.dirty {
            log::info!(
                "docs: {} is {}",
                self.path.display(),
                if dirty { "dirty" } else { "clean" }
            );
            edit.dirty = dirty;
            cx.notify();
        }
    }

    /// A read of a file changed on disk under edits: clean ones take it, dirty ones stay and say so; true when the read is taken.
    pub(super) fn reread(
        &mut self,
        body: Option<&str>,
        now: Option<Stamp>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edit) = &mut self.edit else {
            return true;
        };
        if edit.dirty {
            if !edit.changed {
                log::warn!(
                    "docs: {} changed on disk under unsaved edits; they stay",
                    self.path.display()
                );
                edit.changed = true;
                cx.notify();
            }
            return false;
        }
        // A file that no longer reads as text has nothing to edit.
        let Some(body) = body else {
            log::info!(
                "docs: {} no longer reads as text; editing ends",
                self.path.display()
            );
            self.edit = None;
            return true;
        };
        edit.base = body.to_string();
        edit.stamp = now;
        let editor = edit.editor.clone();
        if !matches!(&self.shown, Shown::Code(shown) if *shown == editor) {
            editor.update(cx, |editor, cx| {
                if editor.text() != body {
                    editor.set_text(body.to_string(), cx);
                }
            });
        }
        true
    }

    /// Saves the editor's text, refused when the file changed since it was read unless `force`.
    pub fn save(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.edit else {
            log::debug!("docs: {} has no edits to save", self.path.display());
            return;
        };
        if edit.saving || (!edit.dirty && !force) {
            return;
        }
        edit.saving = true;
        let text = edit.editor.read(cx).text().to_string();
        let (path, base, known) = (self.path.clone(), edit.base.clone(), edit.stamp);
        log::info!(
            "docs: {} saves{}",
            path.display(),
            if force { " over the disk's" } else { "" }
        );
        let written = cx.background_spawn({
            let text = text.clone();
            async move { write(&path, &text, (&base, known), force) }
        });
        self.saving = cx.spawn_in(window, async move |doc, cx| {
            let written = written.await;
            doc.update(cx, |doc, cx| doc.saved(text, written, cx)).ok();
        });
    }

    fn saved(&mut self, body: String, written: Result<Stamp, Refused>, cx: &mut Context<Self>) {
        let path = self.path.display().to_string();
        let Some(edit) = &mut self.edit else {
            return;
        };
        edit.saving = false;
        match written {
            Ok(now) => {
                log::info!("docs: {path} saved");
                edit.dirty = edit.editor.read(cx).text() != body;
                edit.base = body.clone();
                (edit.stamp, edit.changed, edit.error) = (Some(now), false, None);
                self.stamp = Some(now);
                self.missing = false;
                if let Shown::Text(_) = self.shown {
                    self.shown = Shown::Text(body.into());
                }
                if !edit.open && !edit.dirty {
                    self.edit = None;
                }
            }
            Err(Refused::Changed) => {
                log::warn!("docs: {path} changed on disk since it was read; the save is refused");
                edit.changed = true;
                edit.error = Some(text(cx, "et.doc.save_changed", &[]).to_string());
            }
            Err(Refused::Failed(why)) => {
                log::error!("docs: {path} does not save: {why}");
                edit.error = Some(why);
            }
        }
        cx.notify();
    }

    /// Drops the edits and reads the file again.
    pub fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.edit.take() else {
            return;
        };
        log::info!("docs: {} drops its edits", self.path.display());
        if matches!(&self.shown, Shown::Code(shown) if *shown == edit.editor) {
            edit.editor.update(cx, |editor, cx| {
                editor.set_text(edit.base.clone(), cx);
                editor.set_read_only(true, cx);
            });
        }
        // Read again whatever the stamp says.
        self.stamp = None;
        window.focus(&self.focus, cx);
        self.check(window, cx);
        cx.notify();
    }
}
