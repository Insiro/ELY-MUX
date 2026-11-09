//! The fork's own name, app id and folders, apart from upstream's ELYTerminal.

use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

use anyhow::Context as _;

pub mod dev;
pub mod former;
pub mod migrate;
#[cfg(test)]
mod tests;

/// The name the fork shows and its folders take.
pub const NAME: &str = "ELY Mux";
/// The name and folder of a build run outside its app bundle.
pub const DEV: &str = "ELY Mux Dev";
/// The name the fork took before, whose folder moves to `NAME`'s at start.
pub const FORMER: &str = "ELYTerminal Insiro";
/// The folder name upstream's ELYTerminal keeps, which the fork once shared.
pub const UPSTREAM: &str = "ELYTerminal";
/// The id the macOS bundle, the Linux desktop entry and Windows' notifications share.
pub const APP_ID: &str = "com.insiro.elymux";

/// Which copy runs: the installed app, or a build run as it lies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Variant {
    Main,
    Dev,
}

impl Variant {
    /// The name shown and the folder taken.
    pub fn name(self) -> &'static str {
        match self {
            Self::Main => NAME,
            Self::Dev => DEV,
        }
    }
}

/// This run's variant, read once from where the executable lies.
pub fn variant() -> Variant {
    static VARIANT: OnceLock<Variant> = OnceLock::new();
    *VARIANT.get_or_init(|| {
        if !cfg!(target_os = "macos") {
            return Variant::Main;
        }
        let exe = std::env::current_exe().and_then(|exe| exe.canonicalize());
        match exe {
            Ok(exe) if bundled(&exe) => Variant::Main,
            Ok(_) => Variant::Dev,
            Err(error) => {
                log::warn!("identity: cannot read this executable's path: {error}; runs as dev");
                Variant::Dev
            }
        }
    })
}

/// Whether `exe` lies in a `*.app/Contents/MacOS/` folder.
pub fn bundled(exe: &Path) -> bool {
    let named = |path: Option<&Path>, name: &str| {
        path.and_then(Path::file_name)
            .is_some_and(|file| file == name)
    };
    let macos = exe.parent();
    let contents = macos.and_then(Path::parent);
    let app = contents.and_then(Path::parent);
    named(macos, "MacOS")
        && named(contents, "Contents")
        && app
            .and_then(Path::extension)
            .is_some_and(|extension| extension == "app")
}

/// The name this run shows.
pub fn name() -> &'static str {
    variant().name()
}

/// This run's folder in the platform's config folder: settings, `workspace.json`.
pub fn config_dir() -> anyhow::Result<PathBuf> {
    Ok(base(dirs::config_dir(), "config")?.join(name()))
}

/// This run's folder in the platform's local data folder: the shell integration, the agent spool.
pub fn data_dir() -> anyhow::Result<PathBuf> {
    Ok(base(dirs::data_local_dir(), "data")?.join(name()))
}

/// The installed app's config folder, which every variant shares for usage.
pub fn main_config_dir() -> anyhow::Result<PathBuf> {
    Ok(base(dirs::config_dir(), "config")?.join(NAME))
}

/// The installed app's data folder, which every variant shares for the agent hook.
pub fn main_data_dir() -> anyhow::Result<PathBuf> {
    Ok(base(dirs::data_local_dir(), "data")?.join(NAME))
}

fn base(dir: Option<PathBuf>, kind: &str) -> anyhow::Result<PathBuf> {
    dir.with_context(|| format!("identity: the platform names no {kind} folder"))
}
