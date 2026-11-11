//! A document tab's bar: Preview or Edit, Save, the unsaved mark, and a save's trouble.

use ely_gpui_component::{
    buttons::{Button, ButtonVariant, SegmentedControl},
    feedback::InlineMessage,
    i18n::text,
    primitives::{IconName, Severity},
    theme::{ActiveTheme, ControlSize},
};
use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, div};

use super::Document;

impl Document {
    /// The bar over an editable tab; none in the preview or for an image.
    pub(super) fn bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.editable() && self.edit.is_none() {
            return None;
        }
        let colors = cx.theme().colors.clone();
        let chosen = if self.editing() { "edit" } else { "preview" };
        let doc = cx.entity();
        let mode = SegmentedControl::new(self.id("doc-mode", cx), chosen)
            .segment(
                "preview",
                text(cx, "et.doc.preview", &[]),
                Some(IconName::Eye),
            )
            .segment("edit", text(cx, "et.doc.edit", &[]), Some(IconName::Pencil))
            .size(ControlSize::Sm)
            .on_change(move |value, window, cx| {
                doc.update(cx, |doc, cx| doc.set_editing(value == "edit", window, cx))
            });
        let unsaved = self.dirty().then(|| {
            div()
                .text_color(colors.fg_muted)
                .child(text(cx, "et.doc.unsaved", &[]))
        });
        let save = self.dirty().then(|| {
            let doc = cx.entity();
            Button::new(self.id("doc-save", cx), text(cx, "et.doc.save", &[]))
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .on_click(move |_, window, cx| {
                    doc.update(cx, |doc, cx| doc.save(false, window, cx))
                })
        });
        let row = div()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .px_3()
            .py_1()
            .children(unsaved)
            .children(save)
            .child(mode);
        Some(
            div()
                .flex()
                .flex_col()
                .child(row)
                .children(self.trouble(cx))
                .into_any_element(),
        )
    }

    /// Why the last save failed, or that the file moved on under the edits, with Overwrite and Discard.
    fn trouble(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let edit = self.edit.as_ref()?;
        let words = match (&edit.error, edit.changed) {
            (Some(error), _) => error.clone().into(),
            (None, true) => text(cx, "et.doc.changed_on_disk", &[]),
            (None, false) => return None,
        };
        let severity = match edit.error {
            Some(_) => Severity::Danger,
            None => Severity::Warning,
        };
        let mut row = div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .child(div().flex_1().child(InlineMessage::new(severity, words)));
        if edit.changed {
            let (over, drop) = (cx.entity(), cx.entity());
            row = row
                .child(
                    Button::new(
                        self.id("doc-overwrite", cx),
                        text(cx, "et.doc.overwrite", &[]),
                    )
                    .variant(ButtonVariant::Danger)
                    .size(ControlSize::Sm)
                    .on_click(move |_, window, cx| {
                        over.update(cx, |doc, cx| doc.save(true, window, cx))
                    }),
                )
                .child(
                    Button::new(self.id("doc-discard", cx), text(cx, "et.doc.discard", &[]))
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .on_click(move |_, window, cx| {
                            drop.update(cx, |doc, cx| doc.discard(window, cx))
                        }),
                );
        }
        Some(row.into_any_element())
    }
}
