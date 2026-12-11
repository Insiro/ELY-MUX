//! What the later widgets do: a checkbox, a file chosen, a toggle cell, a section folded, a sweep stepped and a typed question.

use ely_gpui_component::{forms::TextInput, i18n::text, theme::ActiveTheme};
use gpui::{AppContext, Context, Entity, Focusable, PathPromptOptions, Window};

use super::{ExtView, Phase, held};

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
        if self.choosing {
            return log::debug!("ext: a file chooser is already open");
        }
        self.choosing = true;
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(text(cx, "et.ext.choose_file", &[])),
        });
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |this, cx| {
                this.choosing = false;
                let path = match chosen {
                    Ok(Ok(Some(paths))) => paths.into_iter().next(),
                    Ok(Ok(None)) => None,
                    Ok(Err(error)) => {
                        log::warn!("ext: the file chooser failed: {error:#}");
                        return this.tell("error", &error.to_string(), cx);
                    }
                    Err(_) => {
                        log::warn!("ext: the file chooser's answer was dropped");
                        return this.tell("error", "the file chooser gave no answer", cx);
                    }
                };
                let Some(path) = path else {
                    return log::info!("ext: no file chosen");
                };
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
        self.held.cells.insert(key.clone(), on);
        self.act_undo(action, vec![held::cell(row, col, on)], Some(key), cx);
    }

    /// A section's heading pressed; `key` is its id, else its path.
    pub(in crate::ext) fn fold(&mut self, key: &str, folded: bool, cx: &mut Context<Self>) {
        self.held.folded.insert(key.to_string(), !folded);
        self.step(cx);
        cx.notify();
    }

    /// Runs each sweep while its progress shows, outside a folded section, and motion is welcome.
    pub(super) fn step(&mut self, cx: &mut Context<Self>) {
        let live =
            self.visible && matches!(self.phase, Phase::Shown(_)) && !cx.theme().reduced_motion;
        for (path, sweep) in &self.sweeps {
            let on = live && !self.index.hidden(path, &self.held.folded);
            sweep.update(cx, |sweep, cx| sweep.run(on, cx));
        }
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
        // Ely's `Dialog::focus_first` is private to Ely, so focus lands once the dialog has drawn.
        window.defer(cx, move |window, cx| window.focus(&focus, cx));
        self.typed = Some(field.clone());
        field
    }
}
