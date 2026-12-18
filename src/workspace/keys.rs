//! The workspace's keys.

use gpui::{App, KeyBinding};

use super::{
    CONTEXT, CloseSession, LastSession, NewSession, NextSession, PreviousSession, SelectSession,
    TogglePanel, ToggleSessions,
};

/// Ghostty's keys: Cmd on macOS; off it, Ctrl-Shift for keys a terminal takes, Alt for digits.
pub fn bind_keys(cx: &mut App) {
    let (sessions, panel, new, close, digits) = if cfg!(target_os = "macos") {
        (
            "cmd-b",
            "cmd-alt-b",
            "cmd-t",
            "cmd-w",
            [
                "cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9",
            ],
        )
    } else {
        (
            "ctrl-shift-b",
            "ctrl-shift-alt-b",
            "ctrl-shift-t",
            "ctrl-shift-w",
            [
                "alt-1", "alt-2", "alt-3", "alt-4", "alt-5", "alt-6", "alt-7", "alt-8", "alt-9",
            ],
        )
    };
    let context = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new(sessions, ToggleSessions, context),
        KeyBinding::new(panel, TogglePanel, context),
        KeyBinding::new(new, NewSession, context),
        KeyBinding::new(close, CloseSession, context),
        KeyBinding::new("ctrl-tab", NextSession, context),
        KeyBinding::new("ctrl-shift-tab", PreviousSession, context),
        KeyBinding::new(digits[8], LastSession, context),
    ]);
    cx.bind_keys((0..8).map(|n| KeyBinding::new(digits[n], SelectSession(n), context)));
}
