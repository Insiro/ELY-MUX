//! The later widgets' drawing: files, checkboxes, progress, logs, sections, tabs and a typed question.

use std::sync::Arc;

use ely_gpui_component::{
    buttons::{Button, ButtonVariant, SegmentedControl},
    forms::{Checkbox, Input},
    i18n::text,
    motion::ProgressBar,
    overlays::{ConfirmDialog, Dialog},
    primitives::{Icon, IconName},
    theme::{ActiveTheme, ControlSize, IconSize, Radius, TextSize},
};
use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, relative, rems,
    uniform_list,
};

use super::{Paint, Style, labelled, said};
use crate::ext::{
    tree::{Log, Node, more::typed_ok},
    view::{ExtView, Pressed},
};

/// How many steps a sweep takes across its lane.
const ACROSS: u32 = 16;

impl Paint<'_> {
    /// The chosen path, read-only, and Choose…, which asks the system.
    pub(super) fn file(&self, node: &Node, path: &str, cx: &App) -> AnyElement {
        let Node::Input {
            id,
            label,
            value,
            accept,
            action,
            ..
        } = node
        else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let chosen = self.view.held.files.get(id).or(value.as_ref());
        let shown = match chosen.filter(|path| !path.is_empty()) {
            Some(path) => said(path, Style::Plain, cx),
            None => said(&text(cx, "et.ext.no_file", &[]), Style::Muted, cx),
        };
        let place = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .px_2()
            .py_1()
            .border_1()
            .border_color(theme.colors.border)
            .rounded(theme.radius(Radius::Sm))
            .child(shown);
        let (entity, id, accept, action) = (
            self.entity.clone(),
            id.clone(),
            accept.clone(),
            action.clone(),
        );
        let choose = Button::new(self.id(path), text(cx, "et.ext.choose_button", &[]))
            .icon(IconName::File)
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .on_click(move |_, _, cx| {
                let (id, accept, action) = (id.clone(), accept.clone(), action.clone());
                entity.update(cx, |view, cx| view.choose_file(id, accept, action, cx))
            });
        let field = div()
            .w(rems(24.))
            .flex()
            .items_center()
            .gap_2()
            .child(place)
            .child(choose);
        labelled(label.as_deref(), field.into_any_element(), cx)
    }

    pub(super) fn checkbox(
        &self,
        id: &str,
        label: &str,
        value: Option<bool>,
        action: &Option<String>,
        path: &str,
    ) -> AnyElement {
        let on = self.view.held.checks.get(id).copied().or(value);
        let (entity, id, action) = (self.entity.clone(), id.to_string(), action.clone());
        Checkbox::new(self.id(path), on.unwrap_or(false))
            .label(label.to_string())
            .on_change(move |on, _, cx| {
                entity.update(cx, |view, cx| view.check(&id, on, action.as_deref(), cx))
            })
            .into_any_element()
    }

    /// Ely's bar for a known share; for an unknown one, a sweep the view steps ten times a second, not every frame.
    pub(super) fn progress(
        &self,
        value: Option<f32>,
        words: Option<&str>,
        path: &str,
        cx: &App,
    ) -> AnyElement {
        let theme = cx.theme();
        let bar = match value {
            Some(share) => ProgressBar::new(self.id(path), share).into_any_element(),
            None => {
                let at = (self.view.tick % ACROSS) as f32 / ACROSS as f32;
                let left = if theme.reduced_motion {
                    0.35
                } else {
                    -0.3 + 1.3 * at
                };
                let sweep = div()
                    .absolute()
                    .top_0()
                    .h_full()
                    .w(relative(0.3))
                    .left(relative(left))
                    .rounded_full()
                    .bg(theme.colors.fg);
                div()
                    .relative()
                    .h(theme.progress_thickness())
                    .rounded_full()
                    .overflow_hidden()
                    .bg(theme.colors.border)
                    .child(sweep)
                    .into_any_element()
            }
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(bar)
            .children(words.map(|words| said(words, Style::Muted, cx)))
            .into_any_element()
    }

    /// Only the lines in view draw, so 2000 cost what a screenful does.
    pub(super) fn log(&self, log: &Log, path: &str, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let lines = Arc::clone(&log.lines);
        let (mono, fg) = (theme.mono_family.clone(), theme.colors.fg);
        let list = uniform_list(self.id(path), lines.len(), move |range, _, _| {
            range
                .map(|at| {
                    div()
                        .px_2()
                        .whitespace_nowrap()
                        .text_color(fg)
                        .child(lines[at].clone())
                })
                .collect()
        })
        .size_full();
        let list = match self.view.logs.get(path) {
            Some(handle) => list.track_scroll(handle),
            None => list,
        };
        div()
            .w_full()
            .h(rems(18.))
            .py_1()
            .border_1()
            .border_color(theme.colors.border)
            .rounded(theme.radius(Radius::Sm))
            .font_family(mono)
            .text_size(theme.text_size(TextSize::Xs))
            .child(list)
            .into_any_element()
    }

    /// A bordered group under its title, which folds it.
    pub(super) fn section(
        &self,
        title: &str,
        body: Vec<AnyElement>,
        path: &str,
        cx: &App,
    ) -> AnyElement {
        let theme = cx.theme();
        let folded = self.view.held.folded.get(path).copied().unwrap_or(false);
        let chevron = if folded {
            IconName::ChevronRight
        } else {
            IconName::ChevronDown
        };
        let (entity, at) = (self.entity.clone(), path.to_string());
        let head = div()
            .id(self.id(&format!("{path}.head")))
            .flex()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .text_size(theme.text_size(TextSize::Sm))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.colors.fg)
            .child(Icon::new(chevron).size(IconSize::Sm))
            .child(title.to_string())
            .on_click(move |_, _, cx| entity.update(cx, |view, cx| view.fold(&at, folded, cx)));
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .border_1()
            .border_color(theme.colors.border)
            .rounded(theme.radius(Radius::Md))
            .child(head)
            .when(!folded, |section| section.children(body))
            .into_any_element()
    }

    pub(super) fn tabs(
        &self,
        id: &str,
        value: &str,
        items: &[(String, String)],
        action: &str,
        path: &str,
    ) -> AnyElement {
        let chosen = self.view.held.selects.get(id).map_or(value, String::as_str);
        let control = (items.iter()).fold(
            SegmentedControl::new(self.id(path), chosen.to_string()).size(ControlSize::Sm),
            |control, (value, label)| control.segment(value.clone(), label.clone(), None),
        );
        let (entity, id, action) = (self.entity.clone(), id.to_string(), action.to_string());
        control
            .on_change(move |value, _, cx| {
                entity.update(cx, |view, cx| view.choose(&id, value, Some(&action), cx))
            })
            .into_any_element()
    }
}

/// The open question: Ely's confirm dialog, or, when it asks text typed, a dialog whose OK waits for it.
pub(super) fn question(
    view: &mut ExtView,
    window: &mut Window,
    cx: &mut Context<ExtView>,
) -> Option<AnyElement> {
    let button = view.confirm.clone()?;
    let asked = button.confirm.clone()?;
    let entity = cx.entity();
    let closed = entity.clone();
    let close = move |_: &mut Window, cx: &mut App| {
        closed.update(cx, |view, cx| {
            view.confirm = None;
            view.typed = None;
            cx.notify();
        })
    };
    let title = text(cx, "et.ext.confirm_title", &[]);
    let label = text(cx, "et.ext.confirm", &[]);
    let Some(typed) = asked.typed.clone() else {
        let (confirmed, danger) = (entity.clone(), button.danger);
        let dialog = ConfirmDialog::new("ext-confirm", title, asked.message, close)
            .confirm(label)
            .on_confirm(move |_, cx| confirmed.update(cx, |view, cx| view.send(&button, cx)));
        let dialog = if danger { dialog.destructive() } else { dialog };
        return Some(dialog.into_any_element());
    };
    let field = view.typed_field(window, cx);
    let ready = typed_ok(Some(&typed), field.read(cx).text());
    let hint = text(cx, "et.ext.type_to_confirm", &[("text", &typed)]);
    let body = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(said(&asked.message, Style::Plain, cx))
        .child(said(&hint, Style::Muted, cx))
        .child(Input::new(&field));
    let variant = if button.danger {
        ButtonVariant::Danger
    } else {
        ButtonVariant::Primary
    };
    let cancel = text(cx, "dialog.cancel", &[]);
    let send = move |button: &Pressed, cx: &mut App| {
        entity.update(cx, |view, cx| {
            view.confirm = None;
            view.typed = None;
            view.send(button, cx)
        })
    };
    let dialog = Dialog::new("ext-confirm", title, close)
        .child(body)
        .action(move |close| {
            Button::new("ext-confirm-cancel", cancel)
                .variant(ButtonVariant::Ghost)
                .on_click(move |_, window, cx| close(window, cx))
        })
        .action(move |close| {
            Button::new("ext-confirm-ok", label)
                .variant(variant)
                .disabled(!ready)
                .on_click(move |_, window, cx| {
                    close(window, cx);
                    send(&button, cx);
                })
        });
    Some(dialog.into_any_element())
}
