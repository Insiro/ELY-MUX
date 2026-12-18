//! A Markdown code block drawn as Ely draws one, its code selectable by drag, with a copy button.

use std::{ops::Range, time::Duration};

use ely_gpui_component::{
    buttons::{ButtonVariant, IconButton},
    forms::{Copy, SelectAll, code_highlights},
    i18n::text,
    primitives::IconName,
    theme::{ActiveTheme, ControlSize, Radius, TextSize},
};
use gpui::{
    AnyElement, App, ClipboardItem, CursorStyle, ElementId, FocusHandle, HighlightStyle, Hsla,
    InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString, Styled, StyledText,
    Task, TextLayout, Window, div, prelude::*,
};

/// How long the button shows its check after a copy.
const COPIED: Duration = Duration::from_millis(1400);

/// A drag over the code: where it began and where it is.
struct Drag {
    focus: FocusHandle,
    anchor: usize,
    head: usize,
    dragging: bool,
}

impl Drag {
    fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
}

/// The copy button's check, while it shows.
#[derive(Default)]
struct Copied(Option<Task<()>>);

/// `styles`, sorted and apart, with `wash` behind `selection`, split where either starts or ends.
pub fn overlay(
    styles: &[(Range<usize>, HighlightStyle)],
    selection: Range<usize>,
    wash: Hsla,
) -> Vec<(Range<usize>, HighlightStyle)> {
    if selection.is_empty() {
        return styles.to_vec();
    }
    let mut edges: Vec<usize> = (styles.iter())
        .flat_map(|(range, _)| [range.start, range.end])
        .chain([selection.start, selection.end])
        .collect();
    edges.sort_unstable();
    edges.dedup();
    let mut out = Vec::new();
    let mut next = 0;
    for pair in edges.windows(2) {
        let piece = pair[0]..pair[1];
        while next < styles.len() && styles[next].0.end <= piece.start {
            next += 1;
        }
        let style = (styles.get(next))
            .filter(|(range, _)| range.start <= piece.start)
            .map(|(_, style)| *style);
        let chosen = selection.start <= piece.start && piece.end <= selection.end;
        if style.is_none() && !chosen {
            continue;
        }
        let mut style = style.unwrap_or_default();
        if chosen {
            style.background_color = Some(wash);
        }
        out.push((piece, style));
    }
    out
}

fn index_at(layout: &TextLayout, position: gpui::Point<gpui::Pixels>) -> usize {
    match layout.index_for_position(position) {
        Ok(ix) | Err(ix) => ix,
    }
}

/// Writes `code` to the clipboard, logged.
fn copy(code: &str, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(code.to_string()));
    log::info!("docs: {} characters of code copied", code.chars().count());
}

/// The copy button over a block's top right; a check shows for a moment after a press.
fn copy_button(
    id: &ElementId,
    code: SharedString,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let state = window.use_keyed_state((id.clone(), "copied"), cx, |_, _| Copied::default());
    let copied = state.read(cx).0.is_some();
    let (icon, tip) = match copied {
        true => (IconName::Check, text(cx, "et.doc.code_copied", &[])),
        false => (IconName::Copy, text(cx, "et.doc.code_copy", &[])),
    };
    IconButton::new((id.clone(), "copy"), icon)
        .variant(ButtonVariant::Ghost)
        .size(ControlSize::Sm)
        .tooltip(tip)
        .on_click(move |_, window, cx| {
            copy(&code, cx);
            let weak = state.downgrade();
            let reset = window.spawn(cx, async move |cx| {
                cx.background_executor().timer(COPIED).await;
                let cleared = cx.update(|_, cx| {
                    weak.update(cx, |copied, cx| {
                        copied.0 = None;
                        cx.notify();
                    })
                });
                if let Err(error) = cleared.and_then(|inner| inner) {
                    log::debug!("docs: the copy check outlived its block: {error:#}");
                }
            });
            state.update(cx, |copied, cx| {
                copied.0 = Some(reset);
                cx.notify();
            });
        })
        .into_any_element()
}

/// A fenced block: its language, its code in the syntax palette and selectable, and a copy button.
#[derive(IntoElement)]
pub struct Block {
    pub id: ElementId,
    pub language: Option<SharedString>,
    pub code: SharedString,
}

impl RenderOnce for Block {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        block(self.id, self.language, self.code, window, cx)
    }
}

fn block(
    id: ElementId,
    language: Option<SharedString>,
    code: SharedString,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let code: SharedString = code.trim_end_matches('\n').to_string().into();
    let drag = window.use_keyed_state((id.clone(), "drag"), cx, |_, cx| Drag {
        focus: cx.focus_handle(),
        anchor: 0,
        head: 0,
        dragging: false,
    });
    let (focus, range) = {
        let drag = drag.read(cx);
        (
            drag.focus.clone(),
            drag.range().start.min(code.len())..drag.range().end.min(code.len()),
        )
    };
    let theme = cx.theme();
    let colors = theme.colors.clone();
    let styles: Vec<_> = (code_highlights(&code, cx).into_iter())
        .map(|(range, light)| {
            let style = HighlightStyle {
                color: Some(light.color),
                background_color: light.background,
                ..HighlightStyle::default()
            };
            (range, style)
        })
        .collect();
    let styled =
        StyledText::new(code.clone()).with_highlights(overlay(&styles, range, colors.selection));
    let layout = styled.layout().clone();
    let (down, moved, up, out, keys, all, pressed) = (
        drag.clone(),
        drag.clone(),
        drag.clone(),
        drag.clone(),
        drag.clone(),
        drag.clone(),
        drag,
    );
    let (down_layout, move_layout) = (layout.clone(), layout);
    let (copied, keyed, every) = (code.clone(), code.clone(), code.len());
    let text = div()
        .id((id.clone(), "code"))
        .track_focus(&focus)
        .cursor(CursorStyle::IBeam)
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            let ix = index_at(&down_layout, event.position);
            down.update(cx, |drag, cx| {
                window.focus(&drag.focus, cx);
                if !event.modifiers.shift {
                    drag.anchor = ix;
                }
                (drag.head, drag.dragging) = (ix, true);
                cx.notify();
            });
        })
        .on_mouse_move(move |event, _, cx| {
            moved.update(cx, |drag, cx| {
                if drag.dragging && event.dragging() {
                    drag.head = index_at(&move_layout, event.position);
                    cx.notify();
                }
            })
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            up.update(cx, |drag, _| drag.dragging = false)
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
            out.update(cx, |drag, _| drag.dragging = false)
        })
        .on_action(move |_: &Copy, _, cx| {
            let range = keys.read(cx).range();
            if let Some(chosen) = copied.get(range).filter(|chosen| !chosen.is_empty()) {
                copy(chosen, cx);
            }
        })
        .on_action(move |_: &SelectAll, _, cx| {
            all.update(cx, |drag, cx| {
                (drag.anchor, drag.head) = (0, every);
                cx.notify();
            })
        })
        // No binding takes these keys outside Ely's inputs, so they arrive as keys.
        .on_key_down(move |event, _, cx| {
            let stroke = &event.keystroke;
            if !stroke.modifiers.secondary(cx) {
                return;
            }
            match stroke.key.as_str() {
                "c" => {
                    let range = pressed.read(cx).range();
                    if let Some(chosen) = keyed.get(range).filter(|chosen| !chosen.is_empty()) {
                        copy(chosen, cx);
                    }
                }
                "a" => pressed.update(cx, |drag, cx| {
                    (drag.anchor, drag.head) = (0, every);
                    cx.notify();
                }),
                _ => return,
            }
            cx.stop_propagation();
        })
        .child(styled);
    div()
        .relative()
        .flex()
        .flex_col()
        .gap_1()
        .p_3()
        .rounded(theme.radius(Radius::Md))
        .bg(colors.sunken)
        .font_family(theme.mono_family.clone())
        .text_size(theme.text_size(TextSize::Sm))
        .text_color(colors.syntax.variable)
        .children(language.map(|name| {
            div()
                .text_size(theme.text_size(TextSize::Xs))
                .text_color(colors.fg_subtle)
                .child(name)
        }))
        .child(text)
        .child(
            div()
                .absolute()
                .top_1()
                .right_1()
                .child(copy_button(&id, code, window, cx)),
        )
        .into_any_element()
}
