//! The projects column's last line: each source's icon and its live windows as small bars, and the Usage popup it opens.

use ely_gpui_component::{
    i18n::text,
    overlays::Popover,
    primitives::{Icon, IconName, Tooltip},
    theme::{ActiveTheme, IconSize, TextSize},
};
use gpui::{
    AnyElement, App, Entity, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, relative, rems,
};

use super::{Limits, Usage, time, view::UsageView};
use crate::settings::SettingsStore;

/// Where a window's fill stands, as Ely's `Meter` colors it: plain, amber from 80%, red from 95%.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Calm,
    Warn,
    Danger,
}

pub fn level(percent: f64) -> Level {
    match percent {
        p if p >= 95.0 => Level::Danger,
        p if p >= 80.0 => Level::Warn,
        _ => Level::Calm,
    }
}

/// One window's small bar: its key, its length's name, and its percent while its reset is ahead.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub key: &'static str,
    pub span: String,
    /// None once its reset passed: the bar shows empty and dim.
    pub percent: Option<f64>,
    pub resets_at: i64,
}

/// The 5h and 7d bars a source reports, a missing window left out, as `meters` shows them.
pub fn bars(limits: &Limits, now: i64) -> Vec<Bar> {
    [("5h", limits.five_hour), ("7d", limits.seven_day)]
        .into_iter()
        .filter_map(|(key, window)| {
            let window = window?;
            Some(Bar {
                key,
                span: window.minutes.map_or_else(|| key.to_string(), time::span),
                percent: (window.resets_at > now).then_some(window.percent),
                resets_at: window.resets_at,
            })
        })
        .collect()
}

/// Whether any source has a window whose reset is ahead.
pub fn any_live(sources: &[Option<&Limits>], now: i64) -> bool {
    sources
        .iter()
        .flatten()
        .flat_map(|limits| bars(limits, now))
        .any(|bar| bar.percent.is_some())
}

/// The bars, pressed to open `view` in a popup rising above them; `Usage` while no source has a live window.
pub fn element(view: Entity<UsageView>, cx: &App) -> impl IntoElement {
    let usage = Usage::entity(cx).read(cx);
    let file_on = SettingsStore::get(cx).codex_usage;
    let claude = usage.claude_shown().map(|shown| shown.limits.clone());
    let codex = usage.codex_shown(file_on).map(|shown| shown.limits.clone());
    let now = time::now();
    let content: AnyElement = if any_live(&[claude.as_ref(), codex.as_ref()], now) {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_3()
            .gap_y_1()
            .child(agent(
                "claude",
                IconName::Sun,
                "et.usage.claude_title",
                claude.as_ref(),
                now,
                cx,
            ))
            .child(agent(
                "codex",
                IconName::Hexagon,
                "et.usage.codex_title",
                codex.as_ref(),
                now,
                cx,
            ))
            .into_any_element()
    } else {
        div()
            .id("usage-summary-empty")
            .tooltip(Tooltip::text(text(cx, "et.usage.summary_tip", &[])))
            .child(text(cx, "et.usage.summary_empty", &[]))
            .into_any_element()
    };
    let theme = cx.theme();
    let (border, muted, fg) = (theme.colors.border, theme.colors.fg_muted, theme.colors.fg);
    let size = theme.text_size(TextSize::Sm);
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
                .child(content)
                .on_click(move |_, window, cx| toggle(window, cx))
        },
        move |close, _, cx| {
            view.update(cx, |view, _| view.close = Some(close));
            div().w(rems(20.)).child(view)
        },
    )
}

/// A source's icon, named for assistive tools, then its bars; the icon alone and dim while it has none.
fn agent(
    id: &'static str,
    icon: IconName,
    title: &str,
    limits: Option<&Limits>,
    now: i64,
    cx: &App,
) -> AnyElement {
    let name = text(cx, title, &[]);
    let bars = limits.map(|limits| bars(limits, now)).unwrap_or_default();
    let theme = cx.theme();
    let mark = div()
        .id(SharedString::from(format!("usage-mark-{id}")))
        .flex_none()
        .role(Role::Image)
        .aria_label(name.clone())
        .when(bars.is_empty(), |mark| mark.opacity(0.5))
        .child(
            Icon::new(icon)
                .size(IconSize::Xs)
                .color(theme.colors.fg_muted),
        );
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(mark)
        .children(bars.into_iter().map(|bar| mini(id, &name, bar, now, cx)))
        .into_any_element()
}

/// A thin bar in its level's color, then its percent, with the window's reset on hover.
fn mini(id: &str, name: &str, bar: Bar, now: i64, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let colors = &theme.colors;
    let reset = time::reset(now, bar.resets_at, time::local);
    let when = super::view::resets(reset, cx);
    let (share, label, tip) = match bar.percent {
        Some(percent) => {
            let figure = format!("{percent:.0}%");
            let detail = text(
                cx,
                "et.usage.detail",
                &[("percent", &figure), ("when", &when)],
            );
            let share = (percent / 100.0).clamp(0.0, 1.0) as f32;
            (share, figure, format!("{name} · {} · {detail}", bar.span))
        }
        None => (
            0.0,
            "–".to_string(),
            format!("{name} · {} · {when}", bar.span),
        ),
    };
    let tone = match bar.percent.map(level) {
        Some(Level::Danger) => colors.danger,
        Some(Level::Warn) => colors.warning,
        _ => colors.fg,
    };
    let track = theme.meter_track();
    div()
        .id(SharedString::from(format!("usage-mini-{id}-{}", bar.key)))
        .flex()
        .items_center()
        .gap_1()
        .when(bar.percent.is_none(), |row| row.opacity(0.5))
        .tooltip(Tooltip::text(tip))
        .child(
            div()
                .relative()
                .w(rems(2.75))
                .h(track)
                .rounded_full()
                .bg(colors.fg_muted.opacity(0.25))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .h_full()
                        .w(relative(share))
                        .rounded_full()
                        .bg(tone),
                ),
        )
        .child(label)
        .into_any_element()
}
