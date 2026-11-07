//! Settings › Terminal's switch that puts the agents' SessionStart hook in and takes it out.

use ely_gpui_component::{forms::Switch, i18n::text, settings::SettingsRow};
use gpui::{App, BorrowAppContext, Entity};

use super::{SettingsWindow, set};
use crate::{
    agents::{
        Hooks,
        install::{Places, apply, trust},
    },
    settings::SettingsStore,
    usage::time,
};

/// The switch, the files it edits, and what the last change failed at.
pub(super) fn row(this: &Entity<SettingsWindow>, cx: &App) -> SettingsRow {
    let on = SettingsStore::get(cx).agent_hooks;
    let hooks = cx.try_global::<Hooks>();
    let busy = hooks.is_some_and(|hooks| hooks.busy);
    let this = this.clone();
    let switch = Switch::new("agent_hooks", on)
        .disabled(busy || hooks.is_none())
        .on_change(move |on, _, cx| {
            if set(&this, format!("agent_hooks is {on}"), cx, |s| {
                s.agent_hooks = on
            }) {
                change(on, cx);
            }
        });
    let mut hint = text(cx, "et.agents.hint", &[]).to_string();
    if let Some(trouble) = hooks.and_then(|hooks| hooks.trouble.as_ref()) {
        hint = format!("{hint}\n{trouble}");
    }
    SettingsRow::new(text(cx, "et.agents.title", &[]))
        .description(hint)
        .control(switch)
}

/// Installs the hook, or removes it, off the main thread; the row shows how it went.
fn change(on: bool, cx: &mut App) {
    let Some(script) = cx.try_global::<Hooks>().map(Hooks::script) else {
        return;
    };
    cx.update_global::<Hooks, _>(|hooks, _| (hooks.busy, hooks.trouble) = (true, None));
    log::info!("agents: the hook goes {}", if on { "in" } else { "out" });
    let done = cx.background_executor().spawn(async move {
        let now = u64::try_from(time::now()).unwrap_or_default();
        apply(&Places::found(), &script, on, now, trust)
    });
    cx.spawn(async move |cx| {
        let done = done.await;
        cx.update(|cx| {
            let trouble = done.err().map(|error| {
                log::error!("{error:#}");
                format!("{error:#}")
            });
            cx.update_global::<Hooks, _>(|hooks, _| (hooks.busy, hooks.trouble) = (false, trouble));
            cx.refresh_windows();
        });
    })
    .detach();
}
