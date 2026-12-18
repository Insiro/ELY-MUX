//! The later widgets' drawing: files, checkboxes, progress, logs, sections, tabs and a typed question.

use std::sync::Arc;

use ely_gpui_component::{
    buttons::{Button, ButtonVariant, SegmentedControl},
    forms::{Checkbox, Input},
    i18n::text,
    motion::ProgressBar,
    overlays::{ConfirmDialog, Dialog},
    primitives::{FocusRing, Icon, IconName},
    theme::{ActiveTheme, ControlSize, IconSize, Radius, TextSize},
};
use gpui::{
    AnyElement, App, Context, Focusable, FontWeight, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Window, div, rems, transparent_black,
    uniform_list,
};

use super::{Paint, Style, labelled, said};
use crate::ext::{
    tree::{Log, Node, more::typed_ok},
    view::{ExtView, Pressed},
};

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

    /// Ely's bar for a known share; for an unknown one, a sweep in its own entity, stepped ten times a second.
    pub(super) fn progress(
        &self,
        value: Option<f32>,
        words: Option<&str>,
        path: &str,
        cx: &App,
    ) -> AnyElement {
        let bar = match value {
            Some(share) => ProgressBar::new(self.id(path), share).into_any_element(),
            None => match self.view.sweeps.get(path) {
                Some(sweep) => sweep.clone().into_any_element(),
                None => div().into_any_element(),
            },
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

    /// A bordered group under its title, folded by a press, Enter or Space; `key`, its id else its path, keeps its fold.
    pub(super) fn section(
        &self,
        title: &str,
        key: &str,
        folded: bool,
        body: Vec<AnyElement>,
        path: &str,
        cx: &App,
    ) -> AnyElement {
        let theme = cx.theme();
        let chevron = if folded {
            IconName::ChevronRight
        } else {
            IconName::ChevronDown
        };
        let (entity, at) = (self.entity.clone(), key.to_string());
        let head = div()
            .id(self.id(&format!("{path}.head")))
            .flex()
            .items_center()
            .gap_1()
            .tab_index(0)
            .border_1()
            .border_color(transparent_black())
            .rounded(theme.radius(Radius::Sm))
            .focus_ring(cx)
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
            .children(body)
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
    let focus = field.read(cx).focus_handle(cx);
    let dialog = Dialog::new("ext-confirm", title, close)
        .focus_first(focus)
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
                    // The field may have changed since OK was drawn enabled.
                    if !typed_ok(Some(&typed), field.read(cx).text()) {
                        return log::info!("ext: a typed question's text does not match");
                    }
                    close(window, cx);
                    send(&button, cx);
                })
        });
    Some(dialog.into_any_element())
}
