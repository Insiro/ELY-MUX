//! A table in the look of Ely's: a header, rows with hairlines, the selected one lit, a press sent.

use ely_gpui_component::{
    forms::{Checkbox, Switch},
    i18n::text,
    theme::{ActiveTheme, TextSize},
};
use gpui::{
    AnyElement, App, Div, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, rems,
};

use super::{Paint, said};
use crate::ext::tree::{Column, Style, Table, shown};
use serde_json::Value;

/// The most rows a table draws.
pub const ROWS: usize = 500;

/// A cell's box: its column's width, else a share of what is left.
fn cell(column: &Column) -> Div {
    let cell = div()
        .px_2()
        .py_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis();
    match column.width {
        Some(width) => cell.flex_none().w(px(width)),
        None => cell.flex_1(),
    }
}

/// The box of a multi-select table's checkboxes.
fn mark() -> Div {
    div().flex_none().w(rems(2.)).px_2().py_1()
}

pub(super) fn draw(paint: &Paint, table: &Table, path: &str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let colors = &theme.colors;
    let head = div()
        .flex()
        .border_b_1()
        .border_color(colors.border)
        .text_size(theme.text_size(TextSize::Xs))
        .font_weight(FontWeight::MEDIUM)
        .text_color(colors.fg_muted)
        .when(table.multi, |head| head.child(mark()))
        .children(
            table
                .columns
                .iter()
                .map(|column| cell(column).child(column.label.clone())),
        );
    let selected = (paint.view.held.tables.get(&table.id))
        .or(table.selected.as_ref())
        .map_or(&[][..], Vec::as_slice);
    let rows = table.rows.iter().take(ROWS).enumerate().map(|(at, row)| {
        let lit = selected.contains(&row.key);
        let cells = table.columns.iter().enumerate().map(|(col, column)| {
            if column.toggle {
                return toggle(paint, table, row, column, &format!("{path}.{at}.{col}"), cx);
            }
            let value = row.cells.get(&column.key).map(shown).unwrap_or_default();
            cell(column)
                .when(column.mono, |cell| {
                    cell.font_family(theme.mono_family.clone())
                })
                .child(value)
        });
        let (entity, id, key, action) = (
            paint.entity.clone(),
            table.id.clone(),
            row.key.clone(),
            table.action.clone(),
        );
        // The checkbox's press is its own, so the row's does not flip it back.
        let marked = table.multi.then(|| {
            let check = Checkbox::new(paint.id(&format!("{path}.{at}.m")), lit).on_change(
                move |_, _, cx| {
                    entity.update(cx, |view, cx| {
                        view.press_row(&id, &key, action.as_deref(), cx)
                    })
                },
            );
            mark()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(check)
        });
        let (entity, id, key, action) = (
            paint.entity.clone(),
            table.id.clone(),
            row.key.clone(),
            table.action.clone(),
        );
        div()
            .id(paint.id(&format!("{path}.{at}")))
            .flex()
            .border_b_1()
            .border_color(colors.border)
            .text_color(colors.fg)
            .cursor_pointer()
            .hover(|row| row.bg(colors.hover))
            .when(lit && !table.multi, |row| row.bg(colors.selection))
            .on_click(move |_, _, cx| {
                entity.update(cx, |view, cx| {
                    view.press_row(&id, &key, action.as_deref(), cx)
                })
            })
            .children(marked)
            .children(cells)
    });
    let empty = table.rows.is_empty().then(|| {
        let words = table
            .empty
            .clone()
            .unwrap_or_else(|| text(cx, "et.ext.no_rows", &[]).into());
        div().px_2().py_2().child(said(&words, Style::Muted, cx))
    });
    let capped = (table.rows.len() > ROWS).then(|| {
        let words = text(
            cx,
            "et.ext.capped",
            &[
                ("shown", &ROWS.to_string()),
                ("total", &table.rows.len().to_string()),
            ],
        );
        div().px_2().py_1().child(said(&words, Style::Muted, cx))
    });
    div()
        .flex()
        .flex_col()
        .w_full()
        .text_size(theme.text_size(TextSize::Sm))
        .child(head)
        .children(rows)
        .children(empty)
        .children(capped)
        .into_any_element()
}

/// A toggle cell: a switch whose press stays its own, not the row's.
fn toggle(
    paint: &Paint,
    table: &Table,
    row: &crate::ext::tree::Row,
    column: &Column,
    path: &str,
    cx: &App,
) -> Div {
    let key = (table.id.clone(), row.key.clone(), column.key.clone());
    let sent = match row.cells.get(&column.key) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => {
            let why = format!("{}: not a boolean", column.key);
            return cell(column).child(said(&why, Style::Error, cx));
        }
    };
    let on = paint.view.held.cells.get(&key).copied().unwrap_or(sent);
    let entity = paint.entity.clone();
    let action = table.cell_action.clone().unwrap_or_default();
    let switch = Switch::new(paint.id(path), on).on_change(move |on, _, cx| {
        let (table, row, col) = &key;
        entity.update(cx, |view, cx| {
            view.toggle_cell(table, row, col, on, &action, cx)
        })
    });
    cell(column)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(switch)
}
