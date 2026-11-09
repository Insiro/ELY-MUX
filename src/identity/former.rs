//! At start, before anything reads it: the fork's folder under its former name moved to its own.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::Context as _;

use super::{FORMER, NAME, migrate::MARKER, migrate::tree};

/// What a start's move did.
#[derive(Debug, PartialEq)]
pub enum Move {
    /// The fork's folder holds settings of its own.
    Present,
    /// The former folder holds no settings to take.
    Nothing,
    /// The former folder was renamed whole.
    Renamed,
    /// The rename failed, so its files were copied; the former folder stays.
    Copied,
}

/// The former name's config folder: settings, `workspace.json`, usage.
pub fn config_dir() -> anyhow::Result<PathBuf> {
    Ok(dirs::config_dir()
        .context("former: the platform names no config folder")?
        .join(FORMER))
}

/// The former name's data folder: the shell integration and the agent hook.
pub fn data_dir() -> anyhow::Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .context("former: the platform names no data folder")?
        .join(FORMER))
}

/// Moves the former config folder; a failure stops the start, so no fresh settings hide the old.
pub fn run() -> anyhow::Result<()> {
    let base = dirs::config_dir().context("former: the platform names no config folder")?;
    take(&base.join(FORMER), &base.join(NAME))?;
    Ok(())
}

/// Moves `old` to `new` while `new` holds neither settings nor the marker and `old` holds settings; `old` is never deleted on failure and `new` never overwritten.
pub fn take(old: &Path, new: &Path) -> anyhow::Result<Move> {
    if new.join("settings.json").exists() || new.join(MARKER).exists() {
        log::debug!("former: {} holds its own settings; no move", new.display());
        return Ok(Move::Present);
    }
    if !old.join("settings.json").is_file() {
        log::debug!("former: {} holds no settings to take", old.display());
        return Ok(Move::Nothing);
    }
    if fs::symlink_metadata(new).is_err() {
        match fs::rename(old, new) {
            Ok(()) => {
                log::info!("former: moved {} to {}", old.display(), new.display());
                return Ok(Move::Renamed);
            }
            Err(error) => log::warn!(
                "former: cannot rename {} to {}: {error}; copying",
                old.display(),
                new.display()
            ),
        }
    }
    copy(old, new).with_context(|| {
        format!(
            "former: cannot move {} to {}; it stays as it was",
            old.display(),
            new.display()
        )
    })?;
    log::info!(
        "former: copied {} into {}; the former folder stays",
        old.display(),
        new.display()
    );
    Ok(Move::Copied)
}

/// Copies into `new` each entry it lacks through a temp name, settings last, which marks the copy whole.
fn copy(old: &Path, new: &Path) -> anyhow::Result<()> {
    let temp = |name: &str| new.join(format!("{name}.moving-{}", std::process::id()));
    let mut left = Vec::new();
    let copied = (|| {
        fs::create_dir_all(new).with_context(|| format!("cannot create {}", new.display()))?;
        let entries =
            fs::read_dir(old).with_context(|| format!("cannot read {}", old.display()))?;
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.with_context(|| format!("cannot read {}", old.display()))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name != "settings.json" && fs::symlink_metadata(new.join(&name)).is_err() {
                names.push((entry.path(), name, entry.file_type()?));
            }
        }
        let settings = (old.join("settings.json"), "settings.json".to_string());
        let kind = fs::metadata(&settings.0)?.file_type();
        names.push((settings.0, settings.1, kind));
        for (from, name, kind) in names {
            let to = temp(&name);
            left.push(to.clone());
            if kind.is_dir() {
                tree(&from, &to)?;
            } else if kind.is_file() {
                fs::copy(&from, &to).with_context(|| format!("cannot copy {}", from.display()))?;
            } else {
                log::warn!("former: {} is no file or folder; left out", from.display());
                continue;
            }
            fs::rename(&to, new.join(&name))
                .with_context(|| format!("cannot rename into {}", new.join(&name).display()))?;
        }
        anyhow::Ok(())
    })();
    if copied.is_err() {
        for path in left.iter().filter(|path| path.exists()) {
            let gone = match path.is_dir() {
                true => fs::remove_dir_all(path),
                false => fs::remove_file(path),
            };
            if let Err(error) = gone {
                log::warn!("former: {} stays behind: {error}", path.display());
            }
        }
    }
    copied
}
