//! The projects column's last line: each source's live windows, as percents, and the Usage popup it opens.

use ely_gpui_component::{
    i18n::text,
    overlays::Popover,
    primitives::Tooltip,
    theme::{ActiveTheme, TextSize},
};
use gpui::{
    App, Entity, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, rems,
};

use super::{Limits, Usage, time, view::UsageView};
use crate::settings::SettingsStore;

/// `Claude 5h 23% · 7d 41%`, a part for each source with a window whose reset is ahead.
pub fn line(sources: &[(&str, Option<&Limits>)], now: i64) -> Option<String> {
    let parts: Vec<String> = sources
        .iter()
        .filter_map(|(name, limits)| {
            let limits = (*limits)?;
            let windows: Vec<String> = [limits.five_hour, limits.seven_day]
                .into_iter()
                .flatten()
                .filter(|window| window.resets_at > now)
                .map(|window| {
                    let span = window.minutes.map_or_else(String::new, time::span);
                    format!("{span} {:.0}%", window.percent)
                })
                .collect();
            (!windows.is_empty()).then(|| format!("{name} {}", windows.join(" · ")))
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The line, pressed to open `view` in a popup rising above it; `Usage` while no source has a live window.
pub fn element(view: Entity<UsageView>, cx: &App) -> impl IntoElement {
    let usage = Usage::entity(cx).read(cx);
    let file_on = SettingsStore::get(cx).codex_usage;
    let sources = [
        ("Claude", usage.claude_shown().map(|shown| shown.limits)),
        (
            "Codex",
            usage.codex_shown(file_on).map(|shown| shown.limits),
        ),
    ];
    let line: SharedString = match line(&sources, time::now()) {
        Some(line) => line.into(),
        None => text(cx, "et.usage.summary_empty", &[]),
    };
    let theme = cx.theme();
    let (border, muted, fg) = (theme.colors.border, theme.colors.fg_muted, theme.colors.fg);
    let size = theme.text_size(TextSize::Sm);
    let tip: SharedString = text(cx, "et.usage.summary_tip", &[]);
    Popover::with_opener(
        "usage-popup",
        move |toggle| {
            div()
                .id("usage-summary")
                .px_3()
                .py_2()
                .border_t_1()
                .border_color(border)
                .text_size(size)
                .text_color(muted)
                .cursor_pointer()
                .hover(move |style| style.text_color(fg))
                .tooltip(Tooltip::text(tip))
                .child(line)
                .on_click(move |_, window, cx| toggle(window, cx))
        },
        move |close, _, cx| {
            view.update(cx, |view, _| view.close = Some(close));
            div().w(rems(20.)).child(view)
        },
    )
}
