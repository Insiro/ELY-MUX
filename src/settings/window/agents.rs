//! Settings › Agents: how Claude and Codex start, their usage, the IDE server, and the notes they share; the hook's switch in a dev run only hands tabs the spool.

use ely_gpui_component::{
    feedback::InlineMessage,
    forms::{Input, Switch},
    i18n::text,
    primitives::Severity,
    settings::{SettingsRow, SettingsSection},
    theme::ActiveTheme,
};
use gpui::{App, BorrowAppContext, Context, Div, Entity, ParentElement, Styled, div};

use super::{SettingsWindow, set};
use crate::{
    agents::{
        Hooks, codex,
        install::{Places, apply},
    },
    settings::SettingsStore,
    usage::time,
};

impl SettingsWindow {
    /// Launch, usage, the IDE, then the notes, each under its heading.
    pub(super) fn agents_page(&self, cx: &Context<Self>) -> Div {
        let this = cx.entity();
        let word = |key: &str| text(cx, key, &[]);
        let launch = SettingsSection::new(word("et.settings.agents_launch"))
            .row(
                SettingsRow::new(word("et.terminal.claude_prelude"))
                    .description(word("et.terminal.claude_prelude_hint"))
                    .control(self.prelude_field(cx)),
            )
            .row(row(&this, cx));
        let ide =
            SettingsSection::new(word("et.settings.agents_ide")).row(super::ide::row(&this, cx));
        div()
            .flex()
            .flex_col()
            .gap_6()
            .child(launch)
            .child(self.usage_page(cx))
            .child(ide)
            .child(self.notes_section(cx))
    }

    /// Claude's prelude, with why its text is not saved.
    fn prelude_field(&self, cx: &App) -> Div {
        let refused = self.refused_prelude.clone();
        let refused = refused.map(|why| InlineMessage::new(Severity::Danger, why));
        let field = div().w(cx.theme().prose_width()).flex().flex_col().gap_1();
        field.child(Input::new(&self.prelude)).children(refused)
    }
}

/// The switch, the files it edits, and what the last change failed at.
fn row(this: &Entity<SettingsWindow>, cx: &App) -> SettingsRow {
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
                match crate::identity::variant() {
                    crate::identity::Variant::Main => change(on, cx),
                    crate::identity::Variant::Dev => {
                        log::info!("agents: a dev run hands its tabs the spool alone")
                    }
                }
            }
        });
    let mut hint = text(cx, "et.agents.hint", &[]).to_string();
    if crate::identity::variant() == crate::identity::Variant::Dev {
        hint = format!("{hint}\n{}", text(cx, "et.dev.managed", &[]));
    }
    if let Some(trouble) = hooks.and_then(|hooks| hooks.trouble.as_ref()) {
        hint = format!("{hint}\n{trouble}");
    }
    SettingsRow::new(text(cx, "et.agents.title", &[]))
        .description(hint)
        .control(switch)
}

/// Installs the hook, or removes it, off the main thread; the row shows how it went.
fn change(on: bool, cx: &mut App) {
    if !cx.has_global::<Hooks>() {
        return;
    }
    let exe = match Hooks::exe() {
        Ok(exe) => exe,
        Err(error) => {
            log::error!("{error:#}");
            let trouble = Some(format!("{error:#}"));
            cx.update_global::<Hooks, _>(|hooks, _| hooks.trouble = trouble);
            return;
        }
    };
    cx.update_global::<Hooks, _>(|hooks, _| (hooks.busy, hooks.trouble) = (true, None));
    log::info!("agents: the hook goes {}", if on { "in" } else { "out" });
    let done = cx.background_executor().spawn(async move {
        let now = u64::try_from(time::now()).unwrap_or_default();
        let places = Places::found();
        let mut call = codex::server(places.codex_home.clone());
        let done = apply(&places, &exe, on, now, &mut call);
        // A part that went in comes out again, so a failed install leaves no file holding the hook.
        match done {
            Err(error) if on => match apply(&places, &exe, false, now, &mut call) {
                Ok(()) => Err(error.context("agents: the hook is taken out again")),
                Err(undo) => Err(error.context(format!("{undo:#}"))),
            },
            done => done,
        }
    });
    cx.spawn(async move |cx| {
        let done = done.await;
        cx.update(|cx| {
            let trouble = done.err().map(|error| {
                log::error!("{error:#}");
                format!("{error:#}")
            });
            // A failed install turns the switch back off.
            if on && trouble.is_some() {
                match SettingsStore::update(cx, |settings| settings.agent_hooks = false) {
                    Ok(()) => log::info!("settings: agent_hooks is false, as its install failed"),
                    Err(error) => log::error!("settings: agent_hooks stays on: {error:#}"),
                }
            }
            cx.update_global::<Hooks, _>(|hooks, _| (hooks.busy, hooks.trouble) = (false, trouble));
            cx.refresh_windows();
        });
    })
    .detach();
}
