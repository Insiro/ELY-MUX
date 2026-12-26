mod boxes;
mod clear;
mod click;
mod clipboard;
mod drop;
#[cfg(windows)]
pub(crate) mod env;
mod find;
mod fonts;
pub mod frame;
mod graphics;
mod herdr;
pub mod ink;
pub mod input;
pub mod keys;
pub(crate) mod lineage;
mod links;
#[cfg(target_os = "macos")]
pub mod mac;
mod marks;
pub mod mouse;
mod notify;
mod paint;
mod paths;
mod pointer;
#[cfg(windows)]
pub(crate) mod procs;
mod prompts;
mod pty;
mod reports;
mod reset;
mod screen;
mod scrollbar;
pub mod shell;
mod status;
pub(crate) mod submit;
mod tap;
mod titles;
#[cfg(unix)]
mod unix;
mod view;
mod wheel;
#[cfg(windows)]
mod win32;
pub mod zoom;

pub use drop::Quote;
pub use fonts::{ICONS, MONO, load_font};
pub use pty::{Events, Launch, Listener, Pty, PtyEvent, config, fit, spawn};
pub use status::{Kind, Record, Records, State};
pub use view::{BLINK, TerminalEvent, TerminalView};
#[cfg(windows)]
pub use wheel::keep as keep_wheel;

/// Drops what belongs to this app's own start from a child's variables: an activation token, and the variant named.
pub fn scrub_env(command: &mut std::process::Command) {
    command.env_remove("XDG_ACTIVATION_TOKEN");
    command.env_remove("DESKTOP_STARTUP_ID");
    command.env_remove(crate::identity::OVERRIDE);
}
