//! Settings › Terminal's switch for the server Claude Code connects to as its IDE.

use ely_gpui_component::{forms::Switch, i18n::text, settings::SettingsRow};
use gpui::{App, Entity};

use super::{SettingsWindow, set};
use crate::settings::SettingsStore;

/// The switch, and the port while the server listens.
pub(super) fn row(this: &Entity<SettingsWindow>, cx: &App) -> SettingsRow {
    let on = SettingsStore::get(cx).ide_server;
    let this = this.clone();
    let switch = Switch::new("ide_server", on).on_change(move |on, _, cx| {
        set(&this, format!("ide_server is {on}"), cx, |s| {
            s.ide_server = on
        });
    });
    let mut hint = text(cx, "et.ide.hint", &[]).to_string();
    if let Some(port) = crate::ide::port(cx) {
        let port = port.to_string();
        hint = format!(
            "{hint}\n{}",
            text(cx, "et.ide.listening", &[("port", &port)])
        );
    }
    SettingsRow::new(text(cx, "et.ide.title", &[]))
        .description(hint)
        .control(switch)
}
