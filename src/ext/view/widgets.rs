//! What the later widgets do: a checkbox, a file chosen, a toggle cell, a section folded, a sweep stepped and a typed question.

use std::time::Duration;

use ely_gpui_component::{forms::TextInput, i18n::text, theme::ActiveTheme};
use gpui::{AppContext, Context, Entity, Focusable, PathPromptOptions, Window};

use super::{ExtView, Phase, held};

/// How often an unknown progress's sweep steps.
const STEP: Duration = Duration::from_millis(100);

impl ExtView {
    /// A checkbox changed, sent when it names an action.
    pub(in crate::ext) fn check(
        &mut self,
        id: &str,
        on: bool,
        action: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.held.checks.insert(id.to_string(), on);
        match action {
            Some(action) => self.act(action, Vec::new(), cx),
            None => cx.notify(),
        }
    }

    /// Asks the system for a file; one whose extension `accept` lacks is refused in the banner.
    pub(in crate::ext) fn choose_file(
        &mut self,
        id: String,
        accept: Vec<String>,
        action: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(text(cx, "et.ext.choose_file", &[])),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return log::info!("ext: no file chosen");
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if !held::accepted(&path, &accept) {
                    log::info!("ext: a chosen file's extension is not accepted");
                    let listed = accept.join(", ");
                    let why = text(cx, "et.ext.not_accepted", &[("accept", &listed)]);
                    return this.tell("error", &why, cx);
                }
                let Some(path) = path.to_str() else {
                    log::warn!("ext: a chosen file's path is not UTF-8");
                    let why = text(cx, "et.ext.not_utf8", &[]);
                    return this.tell("error", &why, cx);
                };
                log::info!("ext: a file chosen, {} characters", path.chars().count());
                this.held.files.insert(id, path.to_string());
                match action {
                    Some(action) => this.act(&action, Vec::new(), cx),
                    None => cx.notify(),
                }
            });
        })
        .detach();
    }

    /// A toggle cell changed: drawn so until the next tree, and sent as `$cell`.
    pub(in crate::ext) fn toggle_cell(
        &mut self,
        table: &str,
        row: &str,
        col: &str,
        on: bool,
        action: &str,
        cx: &mut Context<Self>,
    ) {
        let key = (table.to_string(), row.to_string(), col.to_string());
        self.held.cells.insert(key, on);
        self.act(action, vec![held::cell(row, col, on)], cx);
    }

    /// A section's heading pressed.
    pub(in crate::ext) fn fold(&mut self, path: &str, folded: bool, cx: &mut Context<Self>) {
        self.held.folded.insert(path.to_string(), !folded);
        cx.notify();
    }

    /// Steps the sweep while an unknown progress shows and motion is welcome; else stops it.
    pub(super) fn step(&mut self, cx: &mut Context<Self>) {
        let wanted = self.visible
            && self.index.sweeps
            && matches!(self.phase, Phase::Shown(_))
            && !cx.theme().reduced_motion;
        if !wanted {
            self.sweep = None;
            return;
        }
        if self.sweep.is_some() {
            return;
        }
        self.sweep = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(STEP).await;
                let stepped = this.update(cx, |this, cx| {
                    this.tick = this.tick.wrapping_add(1);
                    cx.notify();
                });
                if stepped.is_err() {
                    return;
                }
            }
        }));
    }

    /// The field a typed question reads, made once it shows.
    pub(in crate::ext) fn typed_field(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextInput> {
        if let Some(field) = &self.typed {
            return field.clone();
        }
        let field = cx.new(|cx| TextInput::new(window, cx));
        cx.observe(&field, |_, _, cx| cx.notify()).detach();
        let focus = field.read(cx).focus_handle(cx);
        window.defer(cx, move |window, cx| window.focus(&focus, cx));
        self.typed = Some(field.clone());
        field
    }
}
