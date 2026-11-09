//! At start, before anything reads it: the fork's folder under its former name moved to its own.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context as _, bail};

use super::{FORMER, NAME, migrate::MARKER};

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
    take(&base.join(FORMER), &base.join(NAME), &others)?;
    Ok(())
}

/// Moves `old` to `new` while `new` holds no settings and `old` does, unless `running` names another copy of this program; `old` is never deleted on failure and `new` never overwritten.
pub fn take(
    old: &Path,
    new: &Path,
    running: &dyn Fn() -> anyhow::Result<Vec<u32>>,
) -> anyhow::Result<Move> {
    if new.join("settings.json").exists() {
        log::debug!("former: {} holds its own settings; no move", new.display());
        return Ok(Move::Present);
    }
    if !old.join("settings.json").is_file() {
        log::debug!("former: {} holds no settings to take", old.display());
        return Ok(Move::Nothing);
    }
    // A running former copy would write its folder again after the move.
    let pids = running().context("former: cannot tell whether another elyterminal runs")?;
    if !pids.is_empty() {
        bail!(
            "former: quit every running elyterminal (pid {pids:?}) first; {} moves to {} once no other copy runs",
            old.display(),
            new.display()
        );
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

/// Other running processes of this program's executable name, this one left out.
fn others() -> anyhow::Result<Vec<u32>> {
    let me = std::process::id();
    #[cfg(unix)]
    let output = Command::new("pgrep").args(["-x", "elyterminal"]).output();
    #[cfg(windows)]
    let output = Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq elyterminal.exe", "/FO", "CSV", "/NH"])
        .output();
    let output = output.context("former: cannot run the process list")?;
    let text = String::from_utf8_lossy(&output.stdout);
    #[cfg(unix)]
    let pids = text.lines().filter_map(|line| line.trim().parse().ok());
    #[cfg(windows)]
    let pids = (text.lines())
        .filter_map(|line| line.split(',').nth(1))
        .filter_map(|pid| pid.trim_matches('"').parse().ok());
    let pids: Vec<u32> = pids.filter(|pid| *pid != me).collect();
    // pgrep exits 1 for no match, other codes for a failure.
    #[cfg(unix)]
    if pids.is_empty() && output.status.code() != Some(1) && !output.status.success() {
        bail!("former: pgrep failed: {}", output.status);
    }
    Ok(pids)
}

/// Copies into `new` each entry it lacks through a temp name, settings next to last and the marker last.
fn copy(old: &Path, new: &Path) -> anyhow::Result<()> {
    let temp = |name: &str| new.join(format!("{name}.moving-{}", std::process::id()));
    let mut left = Vec::new();
    let copied = (|| {
        fs::create_dir_all(new).with_context(|| format!("cannot create {}", new.display()))?;
        stale(new)?;
        let entries =
            fs::read_dir(old).with_context(|| format!("cannot read {}", old.display()))?;
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.with_context(|| format!("cannot read {}", old.display()))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let last = name == "settings.json" || name == MARKER;
            if !last && fs::symlink_metadata(new.join(&name)).is_err() {
                names.push(name);
            }
        }
        names.push("settings.json".into());
        if old.join(MARKER).exists() && !new.join(MARKER).exists() {
            names.push(MARKER.into());
        }
        for name in names {
            let to = temp(&name);
            left.push(to.clone());
            follow(&old.join(&name), &to)?;
            fs::rename(&to, new.join(&name))
                .with_context(|| format!("cannot rename into {}", new.join(&name).display()))?;
        }
        anyhow::Ok(())
    })();
    if copied.is_err() {
        for path in left.iter().filter(|path| path.exists()) {
            gone(path);
        }
    }
    copied
}

/// Removes temp names a copy cut short left in `new`.
fn stale(new: &Path) -> anyhow::Result<()> {
    for entry in fs::read_dir(new).with_context(|| format!("cannot read {}", new.display()))? {
        let path = entry
            .with_context(|| format!("cannot read {}", new.display()))?
            .path();
        if path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().contains(".moving-"))
        {
            log::info!(
                "former: {} was left by a copy cut short; removed",
                path.display()
            );
            gone(&path);
        }
    }
    Ok(())
}

fn gone(path: &Path) {
    let gone = match path.is_dir() {
        true => fs::remove_dir_all(path),
        false => fs::remove_file(path),
    };
    if let Err(error) = gone {
        log::warn!("former: {} stays behind: {error}", path.display());
    }
}

/// Copies `from` to `to`, links followed, each file and folder with its permissions; anything else fails.
fn follow(from: &Path, to: &Path) -> anyhow::Result<()> {
    let meta = fs::metadata(from).with_context(|| format!("cannot read {}", from.display()))?;
    if meta.is_file() {
        // fs::copy keeps the file's permissions.
        fs::copy(from, to).with_context(|| format!("cannot copy {}", from.display()))?;
        return Ok(());
    }
    if !meta.is_dir() {
        bail!("{} is no file or folder", from.display());
    }
    fs::create_dir(to).with_context(|| format!("cannot create {}", to.display()))?;
    for entry in fs::read_dir(from).with_context(|| format!("cannot read {}", from.display()))? {
        let entry = entry.with_context(|| format!("cannot read {}", from.display()))?;
        follow(&entry.path(), &to.join(entry.file_name()))?;
    }
    fs::set_permissions(to, meta.permissions())
        .with_context(|| format!("cannot set {}'s mode", to.display()))
}
