//! An extension added as a link in the extensions folder to a folder of the user's, and removed by that link alone; an archive's folder is deleted whole.

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, bail, ensure};
use serde_json::Value;

use super::manifest::{self, Manifest, parse};

/// Links `<root>/<id>` to `chosen` once its manifest reads, it lies apart from the extensions folder, and no extension holds its id.
pub fn add(root: &Path, chosen: &Path) -> anyhow::Result<Manifest> {
    let chosen = fs::canonicalize(chosen)
        .with_context(|| format!("ext: {} does not resolve", chosen.display()))?;
    fs::create_dir_all(root).with_context(|| format!("ext: cannot create {}", root.display()))?;
    let home = fs::canonicalize(root)
        .with_context(|| format!("ext: {} does not resolve", root.display()))?;
    ensure!(
        !home.starts_with(&chosen) && !chosen.starts_with(&home),
        "ext: {} holds or lies in the extensions folder {}",
        chosen.display(),
        home.display()
    );
    let text = manifest::text(&chosen)
        .with_context(|| format!("ext: {} holds no readable manifest", chosen.display()))?;
    let id = (serde_json::from_str::<Value>(&text).ok())
        .and_then(|raw| raw.get("id").and_then(Value::as_str).map(str::to_string))
        .with_context(|| format!("ext: {}'s manifest names no id", chosen.display()))?;
    ensure!(manifest::sound_id(&id), "ext: id {id:?} is no sound id");
    let link = root.join(&id);
    let mut read = parse(&text, &link)
        .with_context(|| format!("ext: {}'s manifest is refused", chosen.display()))?;
    match fs::symlink_metadata(&link) {
        Ok(_) => bail!(
            "ext: an extension {id} is installed already, at {}",
            link.display()
        ),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error).with_context(|| format!("ext: {} does not read", link.display()));
        }
    }
    make_link(&chosen, &link).with_context(|| {
        format!(
            "ext: cannot link {} to {}",
            link.display(),
            chosen.display()
        )
    })?;
    log::info!("ext: {id} added, {} → {}", link.display(), chosen.display());
    read.link = Some(chosen);
    Ok(read)
}

/// Removes the link `<root>/<id>`, a junction on Windows too, or an archive's folder whole; any other real folder is the user's own and is refused, never deleted.
pub fn remove(root: &Path, id: &str) -> anyhow::Result<PathBuf> {
    ensure!(manifest::sound_id(id), "ext: id {id:?} is no sound id");
    let link = root.join(id);
    let meta =
        fs::symlink_metadata(&link).with_context(|| format!("ext: {} is gone", link.display()))?;
    if !meta.file_type().is_symlink() && super::unpack::archived(&link) {
        return super::unpack::delete(root, id);
    }
    if !meta.file_type().is_symlink() {
        bail!(
            "ext: {} is a folder of its own, not a link; remove it yourself",
            link.display()
        );
    }
    remove_link(&link).with_context(|| format!("ext: cannot remove {}", link.display()))?;
    log::info!("ext: {id} removed, its link {} gone", link.display());
    Ok(link)
}

#[cfg(unix)]
fn make_link(target: &Path, link: &Path) -> anyhow::Result<()> {
    Ok(std::os::unix::fs::symlink(target, link)?)
}

/// Windows makes a folder link only in Developer Mode or for an administrator; the refusal says so.
#[cfg(windows)]
fn make_link(target: &Path, link: &Path) -> anyhow::Result<()> {
    const PRIVILEGE_NOT_HELD: i32 = 1314;
    match std::os::windows::fs::symlink_dir(target, link) {
        Err(error) if error.raw_os_error() == Some(PRIVILEGE_NOT_HELD) => bail!(
            "Windows refused to make the link: turn on Developer Mode, or make the junction yourself with mklink /J"
        ),
        made => Ok(made?),
    }
}

#[cfg(unix)]
fn remove_link(link: &Path) -> std::io::Result<()> {
    fs::remove_file(link)
}

#[cfg(windows)]
fn remove_link(link: &Path) -> std::io::Result<()> {
    fs::remove_dir(link)
}
