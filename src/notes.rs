//! Notes by project and branch in SQLite, written by the user in the right column and by agents through `note`.

use std::path::{Path, PathBuf};

use anyhow::Context as _;

pub mod agents;
pub mod cli;
mod desk;
pub mod note;
pub mod panel;
pub mod scope;
pub mod store;
#[cfg(test)]
mod tests;

pub use agents::instructions;
pub use note::{BODY, Draft, Edited, Filter, Id, Note, Reach, tidy};
pub use scope::Scope;
pub use store::Store;

/// What a tab hands `note`: this executable's path, the tab's home folder and the variant whose notes it shows.
pub const BIN: &str = "ELY_MUX_BIN";
pub const HOME: &str = "ELY_NOTE_HOME";
pub const VARIANT: &str = "ELY_NOTE_VARIANT";

/// Takes the variant of the tab `note` runs in, unless `ELY_MUX_VARIANT` names one.
fn identified() -> anyhow::Result<()> {
    let set = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    let named = set(crate::identity::OVERRIDE).or_else(|| set(VARIANT));
    crate::identity::init_named(named).map(drop)
}

/// Where the notes are kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Database {
    pub path: PathBuf,
    /// Named by the settings: its folder is the user's to make.
    pub named: bool,
}

/// The database in the variant's data folder, or the file `named` by the settings.
pub fn database(named: &str) -> anyhow::Result<Database> {
    if named.is_empty() {
        return Ok(Database {
            path: crate::identity::data_dir()?.join("notes.db"),
            named: false,
        });
    }
    let path = PathBuf::from(named);
    anyhow::ensure!(
        path.is_absolute(),
        "notes: notes_db is {named:?}, not a full path"
    );
    Ok(Database { path, named: true })
}

/// The database `settings.json` at `file` names, that key alone read.
pub fn database_in(file: &Path) -> anyhow::Result<Database> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return database(""),
        Err(error) => {
            return Err(error).with_context(|| format!("notes: cannot read {}", file.display()));
        }
    };
    let settings: serde_json::Value = serde_json::from_str(&text)
        .with_context(|| format!("notes: {} does not parse", file.display()))?;
    match settings.get("notes_db") {
        None => database(""),
        Some(serde_json::Value::String(named)) => database(named),
        Some(other) => anyhow::bail!("notes: notes_db is {other}, not text"),
    }
}

/// The database this variant's settings name now.
pub fn configured() -> anyhow::Result<Database> {
    database_in(&crate::identity::config_dir()?.join("settings.json"))
}

/// Whether a database at `path` has a folder to lie in; the data folder's own always does.
pub fn folder(path: &str) -> anyhow::Result<()> {
    let database = database(path)?;
    anyhow::ensure!(
        !database.named || database.path.parent().is_some_and(Path::is_dir),
        "notes: {path} lies in no folder that exists"
    );
    Ok(())
}
