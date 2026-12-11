//! How an extension's view draws: its tree through Ely's components, its loading, failure and questions.

use ely_gpui_component::{
    buttons::{Button, ButtonVariant, IconButton},
    feedback::{EmptyState, InlineMessage},
    forms::{Choice, Input, Select},
    i18n::text,
    layout::SplitPane,
    motion::Spinner,
    navigation::Pagination,
    primitives::{IconName, Severity},
    theme::{ActiveTheme, ControlSize, IconSize, TextSize},
};
use gpui::{
    AnyElement, App, Axis, Context, ElementId, Entity, Focusable, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px, rems,
};
use serde_json::Value;

use super::{
    tree::{Kind, Node, Pager, Style, Variant},
    view::{ExtView, Phase},
};

mod sweep;
mod table;
mod widgets;

pub use sweep::Sweep;

/// What every widget's drawing reads.
struct Paint<'a> {
    view: &'a ExtView,
    entity: Entity<ExtView>,
    key: u64,
}

impl Paint<'_> {
    fn id(&self, path: &str) -> ElementId {
        ElementId::Name(format!("ext{}-{path}", self.key).into())
    }

    fn node(&self, node: &Node, path: &str, window: &mut Window, cx: &mut App) -> AnyElement {
        match node {
            Node::Column(children) => {
                let parts = self.parts(children, path, window, cx);
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(parts)
                    .into_any_element()
            }
            Node::Row(children) => {
                let parts = self.parts(children, path, window, cx);
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap_2()
                    .children(parts)
                    .into_any_element()
            }
            Node::Text { text, style } => said(text, *style, cx),
            Node::Input {
                kind: Kind::File, ..
            } => self.file(node, path, cx),
            Node::Input {
                id,
                label,
                kind,
                mono,
                ..
            } => {
                let Some((_, input)) = self.view.inputs.get(id) else {
                    return div().into_any_element();
                };
                let field = div()
                    .when(*kind == Kind::Textarea, |field| field.w_full())
                    .when(*kind != Kind::Textarea, |field| field.w(rems(14.)))
                    .when(*mono, |field| {
                        field.font_family(cx.theme().mono_family.clone())
                    })
                    .child(Input::new(input).size(ControlSize::Sm));
                labelled(label.as_deref(), field.into_any_element(), cx)
            }
            Node::Select {
                id,
                label,
                value,
                options,
                action,
            } => {
                let choices = options
                    .iter()
                    .map(|(value, label)| Choice::new(value.clone(), label.clone()));
                let mut select = Select::new(self.id(path), choices).size(ControlSize::Sm);
                if let Some(chosen) = self.view.held.selects.get(id).or(value.as_ref()) {
                    select = select.selected(chosen.clone());
                }
                let (entity, id, action) = (self.entity.clone(), id.clone(), action.clone());
                let select = select.on_change(move |value, _, cx| {
                    entity.update(cx, |view, cx| {
                        view.choose(&id, value, action.as_deref(), cx)
                    })
                });
                labelled(
                    label.as_deref(),
                    div().min_w(rems(10.)).child(select).into_any_element(),
                    cx,
                )
            }
            Node::Button {
                label,
                action,
                variant,
                confirm,
                value,
            } => {
                let pressed = super::view::Pressed {
                    action: action.clone(),
                    value: value.clone(),
                    confirm: confirm.clone(),
                    danger: *variant == Variant::Danger
                        || confirm.as_ref().is_some_and(|confirm| confirm.danger),
                };
                let entity = self.entity.clone();
                let shade = match variant {
                    Variant::Primary => ButtonVariant::Primary,
                    Variant::Danger => ButtonVariant::Danger,
                    Variant::Default => ButtonVariant::Secondary,
                };
                Button::new(self.id(path), label.clone())
                    .variant(shade)
                    .size(ControlSize::Sm)
                    .on_click(move |_, _, cx| {
                        entity.update(cx, |view, cx| view.press(pressed.clone(), cx))
                    })
                    .into_any_element()
            }
            Node::Table(table) => table::draw(self, table, path, cx),
            Node::Pager(pager) => self.pager(pager, path, cx),
            Node::Json(_) => self.json(path),
            Node::Split { left, right, ratio } => {
                let left = pane(
                    self.id(&format!("{path}.lp")),
                    self.node(left, &format!("{path}.l"), window, cx),
                );
                let right = pane(
                    self.id(&format!("{path}.rp")),
                    self.node(right, &format!("{path}.r"), window, cx),
                );
                let split = SplitPane::new(self.id(path), Axis::Horizontal, px(160.))
                    .sizes(&[*ratio, 1.0 - *ratio])
                    .pane(left)
                    .pane(right);
                div()
                    .size_full()
                    .min_h(rems(20.))
                    .child(split)
                    .into_any_element()
            }
            Node::Loading(said) => loading(
                self.id(path),
                said.clone()
                    .unwrap_or_else(|| text(cx, "et.ext.loading", &[]).into()),
                cx,
            ),
            Node::Checkbox {
                id,
                label,
                value,
                action,
            } => self.checkbox(id, label, *value, action, path),
            Node::Progress { value, text } => self.progress(*value, text.as_deref(), path, cx),
            Node::Log(log) => self.log(log, path, cx),
            Node::Section {
                id,
                title,
                children,
                ..
            } => {
                let key = id.as_deref().unwrap_or(path);
                let folded = self.view.held.folded.get(key).copied().unwrap_or(false);
                let body = match folded {
                    true => Vec::new(),
                    false => self.parts(children, path, window, cx),
                };
                self.section(title, key, folded, body, path, cx)
            }
            Node::Tabs {
                id,
                value,
                items,
                action,
            } => self.tabs(id, value, items, action, path),
            Node::Error(why) => {
                InlineMessage::new(Severity::Danger, why.clone()).into_any_element()
            }
        }
    }

    fn parts(
        &self,
        children: &[Node],
        path: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        (children.iter().enumerate())
            .map(|(at, child)| self.node(child, &format!("{path}.{at}"), window, cx))
            .collect()
    }

    /// Numbered pages when the total is known, else the one before and after.
    fn pager(&self, pager: &Pager, path: &str, cx: &mut App) -> AnyElement {
        let go = |page: u64| {
            let (entity, action) = (self.entity.clone(), pager.action.clone());
            move |cx: &mut App| {
                entity.update(cx, |view, cx| {
                    view.act(&action, vec![("page".into(), Value::from(page))], cx)
                })
            }
        };
        let row = div().flex().items_center().gap_2();
        if let Some(total) = pager.total {
            let pages = total.div_ceil(pager.size).max(1) as usize;
            let page = (pager.page as usize).min(pages);
            let entity = self.entity.clone();
            let action = pager.action.clone();
            let numbered =
                Pagination::new(self.id(path), page, pages).on_change(move |page, _, cx| {
                    entity.update(cx, |view, cx| {
                        view.act(&action, vec![("page".into(), Value::from(page as u64))], cx)
                    })
                });
            let count = text(cx, "et.ext.total", &[("total", &total.to_string())]);
            return row
                .child(numbered)
                .child(said(&count, Style::Muted, cx))
                .into_any_element();
        }
        let (back, next) = (go(pager.page.saturating_sub(1).max(1)), go(pager.page + 1));
        let before = IconButton::new(self.id(&format!("{path}.back")), IconName::ChevronLeft)
            .size(ControlSize::Sm)
            .disabled(pager.page <= 1)
            .on_click(move |_, _, cx| back(cx));
        let after = IconButton::new(self.id(&format!("{path}.next")), IconName::ChevronRight)
            .size(ControlSize::Sm)
            .disabled(!pager.more)
            .on_click(move |_, _, cx| next(cx));
        let page = text(cx, "et.ext.page", &[("page", &pager.page.to_string())]);
        row.child(before)
            .child(said(&page, Style::Plain, cx))
            .child(after)
            .into_any_element()
    }

    /// JSON in its own entity, so its search draws it alone.
    fn json(&self, path: &str) -> AnyElement {
        let Some(pane) = self.view.panes.get(path) else {
            return div().into_any_element();
        };
        div()
            .flex_1()
            .min_h(rems(16.))
            .h_full()
            .child(pane.clone())
            .into_any_element()
    }
}

/// A line of text in `style`, from the theme.
fn said(words: &str, style: Style, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let line = div()
        .text_size(theme.text_size(TextSize::Sm))
        .text_color(theme.colors.fg)
        .child(words.to_string());
    match style {
        Style::Plain => line,
        Style::Muted => line.text_color(theme.colors.fg_muted),
        Style::Title => line
            .text_size(theme.text_size(TextSize::Lg))
            .font_weight(FontWeight::SEMIBOLD),
        Style::Error => line.text_color(theme.colors.danger),
        Style::Mono => line.font_family(theme.mono_family.clone()),
    }
    .into_any_element()
}

/// A field under its label, if it has one.
fn labelled(label: Option<&str>, field: AnyElement, cx: &App) -> AnyElement {
    let Some(label) = label else {
        return field;
    };
    let theme = cx.theme();
    let caption = div()
        .text_size(theme.text_size(TextSize::Xs))
        .text_color(theme.colors.fg_muted)
        .child(label.to_string());
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(caption)
        .child(field)
        .into_any_element()
}

/// A pane of a split that scrolls on its own.
fn pane(id: ElementId, body: AnyElement) -> AnyElement {
    div()
        .id(id)
        .size_full()
        .overflow_y_scroll()
        .p_2()
        .child(body)
        .into_any_element()
}

fn loading(id: ElementId, words: String, cx: &App) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(Spinner::new(id).size(IconSize::Sm))
        .child(said(&words, Style::Muted, cx))
        .into_any_element()
}

impl Render for ExtView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.fields(window, cx);
        let entity = cx.entity();
        let key = entity.entity_id().as_u64();
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle(cx));
        let body = match &self.phase {
            Phase::Idle | Phase::Loading => {
                let words = text(cx, "et.ext.loading", &[]).to_string();
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(loading("ext-loading".into(), words, cx))
                    .into_any_element()
            }
            Phase::Failed(why, retries) => {
                let retry = entity.clone();
                let button = Button::new("ext-retry", text(cx, "et.ext.retry", &[]))
                    .icon(IconName::RotateCw)
                    .on_click(move |_, _, cx| retry.update(cx, |view, cx| view.open(cx)));
                let state = EmptyState::new(
                    "ext-failed",
                    IconName::CircleX,
                    text(cx, "et.ext.failed", &[]),
                )
                .body(why.clone());
                let state = if *retries {
                    state.action(button)
                } else {
                    state
                };
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(state)
                    .into_any_element()
            }
            Phase::Disabled => {
                let ext = self.ext.clone();
                let button = Button::new("ext-enable", text(cx, "et.ext.enable", &[]))
                    .icon(IconName::Power)
                    .on_click(move |_, _, cx| {
                        if let Err(error) = super::control::set_enabled(&ext, true, cx) {
                            log::error!("ext: {ext} stays disabled: {error:#}");
                        }
                    });
                let state = EmptyState::new(
                    "ext-disabled",
                    IconName::Puzzle,
                    text(cx, "et.ext.disabled", &[]),
                )
                .action(button);
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(state)
                    .into_any_element()
            }
            Phase::Shown(node) => {
                let paint = Paint {
                    view: self,
                    entity: entity.clone(),
                    key,
                };
                let drawn = paint.node(node, "r", window, cx);
                match node {
                    Node::Split { .. } => div()
                        .flex_1()
                        .min_h_0()
                        .p_2()
                        .child(drawn)
                        .into_any_element(),
                    _ => div()
                        .id("ext-body")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p_3()
                        .child(drawn)
                        .into_any_element(),
                }
            }
        };
        let banner = self.banner.clone().map(|(severity, message)| {
            let dismiss = entity.clone();
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_3()
                .py_1()
                .child(InlineMessage::new(severity, message))
                .child(
                    IconButton::new("ext-dismiss", IconName::X)
                        .size(ControlSize::Sm)
                        .tooltip(text(cx, "et.files.dismiss", &[]))
                        .on_click(move |_, _, cx| dismiss.update(cx, |view, cx| view.dismiss(cx))),
                )
        });
        let busy = (self.busy > 0 && matches!(self.phase, Phase::Shown(_))).then(|| {
            div().px_3().child(loading(
                "ext-busy".into(),
                text(cx, "et.ext.working", &[]).into(),
                cx,
            ))
        });
        let confirm = widgets::question(self, window, cx);
        root.children(banner)
            .children(busy)
            .child(body)
            .children(confirm)
    }
}
