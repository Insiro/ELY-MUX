//! Scratch folders left by an earlier run: deleted once their run is gone or an hour old, and an old folder a failed swap stranded put back.

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::ext::manifest::sound_id;

/// How old a scratch folder of a live run must be before it counts as left.
const STALE: Duration = Duration::from_secs(3600);

/// Nanoseconds since the epoch, which names a scratch folder and dates it.
pub(super) fn nanos() -> u128 {
    (SystemTime::now().duration_since(UNIX_EPOCH)).map_or(0, |d| d.as_nanos())
}

/// The file naming the extension whose old folder a scratch folder keeps, when it could not be renamed.
pub const STRANDED: &str = ".stranded";

/// Renames a scratch folder holding an old folder a swap could not put back to `.stranded-<id>-<ns>`, which no sweep deletes; where it lies.
pub(super) fn strand(scratch: PathBuf, root: &Path, id: &str) -> PathBuf {
    let stranded = root.join(format!(".stranded-{id}-{}", nanos()));
    match fs::rename(&scratch, &stranded) {
        Ok(()) => stranded,
        Err(error) => {
            log::error!("ext: {} is not renamed: {error}", scratch.display());
            if let Err(error) = fs::write(scratch.join(STRANDED), id) {
                log::error!("ext: {} is not marked stranded: {error}", scratch.display());
            }
            scratch
        }
    }
}

/// Deletes the scratch folders a run left behind, and puts a stranded old folder back where nothing took its place.
pub fn sweep(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(rest) = name.strip_prefix(".stranded-") {
            let id = rest.rsplit_once('-').map_or("", |(id, _)| id);
            restore(root, &entry.path(), id);
            continue;
        }
        let Some(rest) = (name.strip_prefix(".unpack-")).or_else(|| name.strip_prefix(".remove-"))
        else {
            continue;
        };
        if let Ok(id) = fs::read_to_string(entry.path().join(STRANDED)) {
            restore(root, &entry.path(), id.trim());
            continue;
        }
        if !stale(rest) {
            log::info!("ext: {name} may be another run's; it stays");
            continue;
        }
        match fs::remove_dir_all(entry.path()) {
            Ok(()) => log::info!("ext: a stale {name} is deleted"),
            Err(error) => log::error!("ext: a stale {name} stays: {error}"),
        }
    }
}

/// Whether a scratch folder named `<pid>-<ns>` is left: an hour old, or on Unix its run gone.
pub fn stale(rest: &str) -> bool {
    let Some((pid, made)) = rest.split_once('-') else {
        return false;
    };
    let (Ok(pid), Ok(made)) = (pid.parse::<u32>(), made.parse::<u128>()) else {
        return false;
    };
    nanos().saturating_sub(made) > STALE.as_nanos() || !runs(pid)
}

#[cfg(unix)]
fn runs(pid: u32) -> bool {
    if pid == std::process::id() {
        return true;
    }
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only asks whether the process exists.
    let asked = unsafe { libc::kill(pid, 0) };
    asked == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Windows reuses ids quickly, so only age tells there.
#[cfg(windows)]
fn runs(_: u32) -> bool {
    true
}

/// Moves `<stranded>/old` back to `<root>/<id>` while nothing stands there, then deletes the stranded folder; otherwise it stays.
fn restore(root: &Path, stranded: &Path, id: &str) {
    if !sound_id(id) {
        return log::warn!("ext: {} names no extension; it stays", stranded.display());
    }
    let (old, target) = (stranded.join("old"), root.join(id));
    let empty = matches!(fs::symlink_metadata(&target), Err(e) if e.kind() == ErrorKind::NotFound);
    if !empty || !old.is_dir() {
        return log::warn!(
            "ext: {} stays; {id} is taken or it holds nothing",
            stranded.display()
        );
    }
    match fs::rename(&old, &target) {
        Ok(()) => {
            log::info!(
                "ext: {id}'s stranded old folder is back at {}",
                target.display()
            );
            if let Err(error) = fs::remove_dir_all(stranded) {
                log::error!("ext: {} stays: {error}", stranded.display());
            }
        }
        Err(error) => log::error!("ext: {id}'s old folder stays at {}: {error}", old.display()),
    }
}
