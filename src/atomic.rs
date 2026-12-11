use std::{
    fs,
    io::Write,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use anyhow::Context as _;

/// Writes a temp file beside `path`, then renames it over `path`; `owner` names the caller in errors.
pub fn write(path: &Path, text: &str, owner: &str) -> anyhow::Result<()> {
    write_if(path, text, owner, |_| Ok(()))
}

/// As `write`, the file readable by its owner alone, from its first byte on Unix.
pub fn write_private(path: &Path, text: &str, owner: &str) -> anyhow::Result<()> {
    write_with(path, text, owner, |_| Ok(()), true)
}

/// As `write`, but `ready` sees the temp file first and may stop the rename.
pub fn write_if(
    path: &Path,
    text: &str,
    owner: &str,
    ready: impl FnOnce(&Path) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    write_with(path, text, owner, ready, false)
}

fn write_with(
    path: &Path,
    text: &str,
    owner: &str,
    ready: impl FnOnce(&Path) -> anyhow::Result<()>,
    private: bool,
) -> anyhow::Result<()> {
    let folder = path
        .parent()
        .with_context(|| format!("{owner}: {} has no folder", path.display()))?;
    fs::create_dir_all(folder)
        .with_context(|| format!("{owner}: cannot create {}", folder.display()))?;
    let count = SAVES.fetch_add(1, Ordering::Relaxed);
    let name = path
        .file_name()
        .with_context(|| format!("{owner}: {} has no file name", path.display()))?
        .to_string_lossy();
    let temp = path.with_file_name(format!("{name}.{}-{count}.tmp", std::process::id()));
    let written = write_new(&temp, text, owner, private)
        .and_then(|()| ready(&temp))
        .and_then(|()| {
            fs::rename(&temp, path).with_context(|| {
                format!(
                    "{owner}: cannot rename {} over {}",
                    temp.display(),
                    path.display()
                )
            })
        });
    if let Err(error) = written {
        if temp.exists()
            && let Err(left) = fs::remove_file(&temp)
        {
            log::error!("{owner}: {} stays behind: {left}", temp.display());
        }
        return Err(error);
    }
    Ok(())
}

/// Creates new `temp`, its owner's alone when `private`, and writes `text` to the disk.
fn write_new(temp: &Path, text: &str, owner: &str, private: bool) -> anyhow::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if private {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    #[cfg(not(unix))]
    let _ = private;
    let mut file = options
        .open(temp)
        .with_context(|| format!("{owner}: cannot create {}", temp.display()))?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .with_context(|| format!("{owner}: cannot write {}", temp.display()))
}

/// Saves made by this process, so each temp file has its own name.
static SAVES: AtomicU64 = AtomicU64::new(0);
