//! An extension added as a link in the extensions folder to a folder of the user's, and removed by that link alone.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, bail, ensure};
use serde_json::Value;

use super::manifest::{self, Manifest, parse};

/// Links `<root>/<id>` to `chosen` once its manifest reads and no extension holds its id.
pub fn add(root: &Path, chosen: &Path) -> anyhow::Result<Manifest> {
    let chosen = fs::canonicalize(chosen)
        .with_context(|| format!("ext: {} does not resolve", chosen.display()))?;
    let text = manifest::text(&chosen)
        .with_context(|| format!("ext: {} holds no readable manifest", chosen.display()))?;
    let id = (serde_json::from_str::<Value>(&text).ok())
        .and_then(|raw| raw.get("id").and_then(Value::as_str).map(str::to_string))
        .with_context(|| format!("ext: {}'s manifest names no id", chosen.display()))?;
    ensure!(manifest::sound_id(&id), "ext: id {id:?} is no sound id");
    let link = root.join(&id);
    let mut read = parse(&text, &link)
        .with_context(|| format!("ext: {}'s manifest is refused", chosen.display()))?;
    ensure!(
        fs::symlink_metadata(&link).is_err(),
        "ext: an extension {id} is installed already, at {}",
        link.display()
    );
    fs::create_dir_all(root).with_context(|| format!("ext: cannot create {}", root.display()))?;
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

/// Whether `<root>/<id>` is a link, which Remove may take away.
pub fn linked(root: &Path, id: &str) -> bool {
    fs::symlink_metadata(root.join(id)).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// Removes the link `<root>/<id>`; a real folder is the user's own and is refused, never deleted.
pub fn remove(root: &Path, id: &str) -> anyhow::Result<PathBuf> {
    ensure!(manifest::sound_id(id), "ext: id {id:?} is no sound id");
    let link = root.join(id);
    let meta =
        fs::symlink_metadata(&link).with_context(|| format!("ext: {} is gone", link.display()))?;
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
fn make_link(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn make_link(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_dir(target, link)
}

#[cfg(unix)]
fn remove_link(link: &Path) -> std::io::Result<()> {
    fs::remove_file(link)
}

#[cfg(windows)]
fn remove_link(link: &Path) -> std::io::Result<()> {
    fs::remove_dir(link)
}
