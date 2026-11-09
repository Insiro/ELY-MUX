//! The lock file Claude Code reads to find the server: `<claude config>/ide/<port>.lock`.

use std::{
    fs,
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    sync::Mutex,
};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

/// The most a lock the sweep reads may hold.
const MOST: u64 = 64 << 10;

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

/// Writes the lock, readable by the user alone, through a fresh temp file renamed over it.
pub fn write(claude: &Path, port: u16, lock: &Lock) -> anyhow::Result<PathBuf> {
    let folder = folder(claude);
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
        .create(&folder)
        .with_context(|| format!("ide: cannot create {}", folder.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&folder).map_or(0, |meta| meta.permissions().mode() & 0o777);
        if mode & 0o077 != 0 {
            log::warn!("ide: {} is open to others, mode {mode:o}", folder.display());
        }
    }
    let path = path(claude, port);
    let mut nonce = [0u8; 8];
    getrandom::fill(&mut nonce).context("ide: the system gave no random bytes")?;
    let nonce: String = nonce.iter().map(|byte| format!("{byte:02x}")).collect();
    let temp = folder.join(format!(".{port}.lock.{nonce}.tmp"));
    let text = serde_json::to_string(lock).context("ide: the lock does not encode")?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let written = options
        .open(&temp)
        .and_then(|mut file| file.write_all(text.as_bytes()));
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(error).with_context(|| format!("ide: cannot write {}", temp.display()));
    }
    if let Err(error) = fs::rename(&temp, &path) {
        let _ = fs::remove_file(&temp);
        let (from, to) = (temp.display(), path.display());
        return Err(error).with_context(|| format!("ide: cannot rename {from} to {to}"));
    }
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

/// Removes the locks named by one of `names` whose process is gone; the paths removed.
pub fn sweep(claude: &Path, names: &[&str], alive: impl Fn(u32) -> bool) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(folder(claude)) else {
        return Vec::new();
    };
    let mut removed = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let lock = path
            .extension()
            .is_some_and(|extension| extension == "lock");
        if !lock || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let mut bytes = Vec::new();
        let read = fs::File::open(&path).and_then(|file| file.take(MOST).read_to_end(&mut bytes));
        let Some(seen) = read
            .ok()
            .and_then(|_| serde_json::from_slice::<Seen>(&bytes).ok())
        else {
            continue;
        };
        if !names.contains(&seen.ide_name.as_str()) || alive(seen.pid) {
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

/// Windows is checked later, as FORK.md says: every lock's process counts as alive, so none is swept.
#[cfg(not(unix))]
pub fn alive(_: u32) -> bool {
    true
}

/// The one lock of a running server: written as the folders change or the file goes, removed once.
pub struct Keeper {
    claude: PathBuf,
    port: u16,
    token: String,
    /// The folders last written; none once removed.
    written: Mutex<Option<Vec<String>>>,
}

impl Keeper {
    pub fn new(claude: PathBuf, port: u16, token: String) -> Self {
        Self {
            claude,
            port,
            token,
            written: Mutex::new(Some(Vec::new())),
        }
    }

    pub fn path(&self) -> PathBuf {
        path(&self.claude, self.port)
    }

    /// Writes the lock when `folders` changed or the file is gone; nothing once removed.
    pub fn keep(&self, folders: &[String], always: bool) -> anyhow::Result<bool> {
        let mut written = self.written.lock().unwrap_or_else(|p| p.into_inner());
        let Some(last) = written.as_mut() else {
            return Ok(false);
        };
        if !always && last == folders && self.path().is_file() {
            return Ok(false);
        }
        let lock = Lock {
            pid: std::process::id(),
            workspace_folders: folders,
            ide_name: crate::identity::name(),
            transport: "ws",
            auth_token: &self.token,
        };
        write(&self.claude, self.port, &lock)?;
        *last = folders.to_vec();
        Ok(true)
    }

    /// Removes the lock for good; a write under way finishes first.
    pub fn remove(&self) -> anyhow::Result<()> {
        let mut written = self.written.lock().unwrap_or_else(|p| p.into_inner());
        *written = None;
        remove(&self.path())
    }
}
