//! The lock file Claude Code reads to find the server: `<claude config>/ide/<port>.lock`.

use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

/// What the lock file says, the token among it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Lock<'a> {
    pub pid: u32,
    pub workspace_folders: &'a [String],
    pub ide_name: &'a str,
    pub transport: &'a str,
    pub auth_token: &'a str,
}

/// The fields a stale check reads; the token is never read.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Seen {
    pid: u32,
    ide_name: String,
}

/// The folder the locks live in.
pub fn folder(claude: &Path) -> PathBuf {
    claude.join("ide")
}

pub fn path(claude: &Path, port: u16) -> PathBuf {
    folder(claude).join(format!("{port}.lock"))
}

/// Writes the lock, readable by the user alone, through a temp file renamed over it.
pub fn write(claude: &Path, port: u16, lock: &Lock) -> anyhow::Result<PathBuf> {
    let folder = folder(claude);
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
        .create(&folder)
        .with_context(|| format!("ide: cannot create {}", folder.display()))?;
    let path = path(claude, port);
    let temp = folder.join(format!(".{port}.lock.{}.tmp", std::process::id()));
    let text = serde_json::to_string(lock).context("ide: the lock does not encode")?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = (|| {
        let mut file = options.open(&temp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(text.as_bytes())
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(error).with_context(|| format!("ide: cannot write {}", temp.display()));
    }
    fs::rename(&temp, &path).with_context(|| {
        let _ = fs::remove_file(&temp);
        format!(
            "ide: cannot rename {} to {}",
            temp.display(),
            path.display()
        )
    })?;
    Ok(path)
}

/// Removes `path`, which a missing file already is.
pub fn remove(path: &Path) -> anyhow::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("ide: cannot remove {}", path.display())),
    }
}

/// Removes the locks named `name` whose process is gone; the paths removed.
pub fn sweep(claude: &Path, name: &str, alive: impl Fn(u32) -> bool) -> Vec<PathBuf> {
    let folder = folder(claude);
    let Ok(entries) = fs::read_dir(&folder) else {
        return Vec::new();
    };
    let mut removed = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|extension| extension != "lock") {
            continue;
        }
        let Some(seen) = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Seen>(&bytes).ok())
        else {
            continue;
        };
        if seen.ide_name != name || alive(seen.pid) {
            continue;
        }
        match remove(&path) {
            Ok(()) => removed.push(path),
            Err(error) => log::warn!("{error:#}"),
        }
    }
    removed
}

/// Whether process `pid` runs.
#[cfg(unix)]
pub fn alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only checks that the process exists.
    let sent = unsafe { libc::kill(pid, 0) };
    sent == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(unix))]
pub fn alive(_: u32) -> bool {
    true
}
