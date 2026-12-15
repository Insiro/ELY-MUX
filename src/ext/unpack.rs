//! An extension installed from a zip or tar.gz archive: listed, unpacked inside the extensions folder through the system's tar or unzip, checked, then moved into place as a folder of its own.

use std::{
    fs,
    io::{self, ErrorKind, Read as _},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, bail, ensure};
use serde_json::Value;

use super::manifest::{self, Manifest, parse};

mod listing;

use listing::run;
pub use listing::{check_detail, check_names};

/// The file an archive's install leaves in its folder, which marks it as ELY's to replace or delete.
pub const MARK: &str = ".ely-archive";
/// The largest archive taken.
const MOST_BYTES: u64 = 200 << 20;
/// The most entries an archive may hold.
const MOST_ENTRIES: usize = 20_000;
/// The most its files may hold unpacked.
const MOST_UNPACKED: u64 = 1 << 30;
/// What macOS's Finder adds beside an archive's content.
const LITTER: [&str; 2] = ["__MACOSX", ".DS_Store"];

/// An archive's format, by its name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Zip,
    TarGz,
}

/// What stood at `<root>/<id>` when the archive was unpacked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Before {
    Nothing,
    /// An earlier install from an archive, which this one replaces.
    Archive,
}

/// A folder inside the extensions folder, removed when it goes.
struct Scratch(PathBuf);

impl Scratch {
    /// Keeps the folder, which holds what must not be lost, and names it.
    fn keep(self) -> PathBuf {
        let path = self.0.clone();
        std::mem::forget(self);
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        match fs::remove_dir_all(&self.0) {
            Ok(()) => log::debug!("ext: {} is cleaned up", self.0.display()),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => log::error!("ext: {} stays: {error}", self.0.display()),
        }
    }
}

/// An archive unpacked and checked, waiting to be placed; dropped, its folder goes.
pub struct Unpacked {
    scratch: Scratch,
    folder: PathBuf,
    pub manifest: Manifest,
    pub before: Before,
}

/// An archive's format by its name's ending, `.zip`, `.tar.gz` or `.tgz`.
pub fn kind(archive: &Path) -> anyhow::Result<Kind> {
    let name = (archive.file_name().and_then(|name| name.to_str()))
        .unwrap_or_default()
        .to_ascii_lowercase();
    if name.ends_with(".zip") {
        Ok(Kind::Zip)
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        Ok(Kind::TarGz)
    } else {
        bail!("ext: {} is no .zip, .tar.gz or .tgz", archive.display())
    }
}

/// Copies `archive` into a scratch folder in `root`, lists, unpacks and checks the copy, and says what it would replace.
pub fn unpack(root: &Path, archive: &Path) -> anyhow::Result<Unpacked> {
    let kind = kind(archive)?;
    fs::create_dir_all(root).with_context(|| format!("ext: cannot create {}", root.display()))?;
    let scratch = scratch(root, "unpack")?;
    let copy = scratch.0.join(match kind {
        Kind::Zip => "archive.zip",
        Kind::TarGz => "archive.tar.gz",
    });
    let size = copy_bounded(archive, &copy)?;
    log::info!(
        "ext: unpacking {} ({kind:?}, {size} bytes)",
        archive.display()
    );
    check_names(&run(kind.list(&copy))?)?;
    let bytes = check_detail(kind, &run(kind.detail(&copy))?)?;
    log::info!("ext: the archive lists {bytes} bytes of files, none a link");
    let into = scratch.0.join("x");
    fs::create_dir(&into).with_context(|| format!("ext: cannot create {}", into.display()))?;
    run(kind.extract(&copy, &into))?;
    log::info!(
        "ext: {} is unpacked into {}",
        archive.display(),
        into.display()
    );
    check_tree(&into)?;
    let folder = top(&into)?;
    let text = manifest::text(&folder)
        .with_context(|| format!("ext: {}'s manifest does not read", archive.display()))?;
    let id = (serde_json::from_str::<Value>(&text).ok())
        .and_then(|raw| raw.get("id").and_then(Value::as_str).map(str::to_string))
        .with_context(|| format!("ext: {}'s manifest names no id", archive.display()))?;
    ensure!(manifest::sound_id(&id), "ext: id {id:?} is no sound id");
    let mut manifest = parse(&text, &root.join(&id))
        .with_context(|| format!("ext: {}'s manifest is refused", archive.display()))?;
    manifest.archived = true;
    clash(root, &id)?;
    let before = before(&manifest.folder)?;
    fs::write(folder.join(MARK), &manifest.version)
        .with_context(|| format!("ext: cannot mark {}", folder.display()))?;
    log::info!(
        "ext: {} {} unpacked, {before:?} at {}",
        manifest.id,
        manifest.version,
        manifest.folder.display()
    );
    Ok(Unpacked {
        scratch,
        folder,
        manifest,
        before,
    })
}

/// Copies at most 200 MB of `archive` to `copy`, so every tool reads the same bytes; the bytes copied.
fn copy_bounded(archive: &Path, copy: &Path) -> anyhow::Result<u64> {
    let from = fs::File::open(archive)
        .with_context(|| format!("ext: {} does not open", archive.display()))?;
    let mut to =
        fs::File::create(copy).with_context(|| format!("ext: cannot create {}", copy.display()))?;
    let size = io::copy(&mut from.take(MOST_BYTES + 1), &mut to)
        .with_context(|| format!("ext: {} does not copy", archive.display()))?;
    ensure!(
        size <= MOST_BYTES,
        "ext: {} holds more than {MOST_BYTES} bytes",
        archive.display()
    );
    Ok(size)
}

/// Moves an unpacked archive to `<root>/<id>`, an earlier archive's folder swapped out and deleted; what stands there must not have changed.
pub fn place(unpacked: Unpacked) -> anyhow::Result<Manifest> {
    let Unpacked {
        scratch,
        folder,
        manifest,
        before: was,
    } = unpacked;
    let target = manifest.folder.clone();
    let root = target.parent().context("ext: the target has no folder")?;
    clash(root, &manifest.id)?;
    let now = before(&target)?;
    ensure!(
        now == was,
        "ext: {} changed while the install waited",
        target.display()
    );
    let id = &manifest.id;
    match now {
        Before::Nothing => fs::rename(&folder, &target)
            .with_context(|| format!("ext: cannot move {id} to {}", target.display()))?,
        Before::Archive => {
            let old = scratch.0.join("old");
            if let Err(error) = swap(&target, &folder, &old, |from, to| fs::rename(from, to)) {
                if let Swap::Stranded(_) = &error {
                    let kept = scratch.keep();
                    log::error!("ext: {id}'s old folder stays in {}", kept.display());
                }
                return Err(error.into());
            }
        }
    }
    log::info!(
        "ext: {id} {} installed at {}",
        manifest.version,
        target.display()
    );
    Ok(manifest)
}

/// How a swap failed: undone, the old folder back, or stranded where it was moved.
#[derive(Debug)]
pub enum Swap {
    Undone(anyhow::Error),
    Stranded(anyhow::Error),
}

impl From<Swap> for anyhow::Error {
    fn from(swap: Swap) -> Self {
        match swap {
            Swap::Undone(error) | Swap::Stranded(error) => error,
        }
    }
}

/// Moves `target` to `old` and `new` to `target`; a failed move in puts the old one back, and if that fails too says where it lies.
pub fn swap(
    target: &Path,
    new: &Path,
    old: &Path,
    rename: impl Fn(&Path, &Path) -> io::Result<()>,
) -> Result<(), Swap> {
    rename(target, old).map_err(|error| {
        Swap::Undone(
            anyhow::Error::new(error)
                .context(format!("ext: cannot move the old {}", target.display())),
        )
    })?;
    let Err(error) = rename(new, target) else {
        return Ok(());
    };
    let failed = format!("ext: cannot move the new folder to {}", target.display());
    match rename(old, target) {
        Ok(()) => Err(Swap::Undone(anyhow::Error::new(error).context(failed))),
        Err(back) => Err(Swap::Stranded(anyhow::Error::new(error).context(format!(
            "{failed}; the old one stays at {}, not moved back: {back}",
            old.display()
        )))),
    }
}

/// Deletes `<root>/<id>`, an archive's folder, after moving it into a scratch folder, so no half of it is read as an extension.
pub fn delete(root: &Path, id: &str) -> anyhow::Result<PathBuf> {
    let folder = root.join(id);
    ensure!(
        before(&folder)? == Before::Archive,
        "ext: {} is not installed from an archive",
        folder.display()
    );
    let scratch = scratch(root, "remove")?;
    fs::rename(&folder, scratch.0.join(id))
        .with_context(|| format!("ext: cannot remove {}", folder.display()))?;
    log::info!("ext: {id} removed, its folder {} deleted", folder.display());
    Ok(folder)
}

/// Deletes the scratch folders a run left behind; only at start, when none is in use.
pub fn sweep(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.starts_with(".unpack-") || name.starts_with(".remove-")) {
            continue;
        }
        match fs::remove_dir_all(entry.path()) {
            Ok(()) => log::info!("ext: a stale {name} is deleted"),
            Err(error) => log::error!("ext: a stale {name} stays: {error}"),
        }
    }
}

/// Whether `folder` was installed from an archive: a real folder holding the mark.
pub fn archived(folder: &Path) -> bool {
    let real = fs::symlink_metadata(folder).is_ok_and(|meta| meta.is_dir());
    real && fs::symlink_metadata(folder.join(MARK)).is_ok_and(|meta| meta.is_file())
}

/// Refuses an id that differs only in case from a name in `root`, which a case-blind disk would take for it.
fn clash(root: &Path, id: &str) -> anyhow::Result<()> {
    let Ok(entries) = fs::read_dir(root) else {
        return Ok(());
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        ensure!(
            name == id || !name.eq_ignore_ascii_case(id),
            "ext: {name} in the extensions folder differs from {id} only in case"
        );
    }
    Ok(())
}

/// Nothing, an archive's folder, or a refusal: a link is a development folder, a folder without the mark the user's own.
fn before(target: &Path) -> anyhow::Result<Before> {
    let meta = match fs::symlink_metadata(target) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Before::Nothing),
        meta => meta.with_context(|| format!("ext: {} does not read", target.display()))?,
    };
    if meta.file_type().is_symlink() || fs::read_link(target).is_ok() {
        bail!(
            "ext: {} is a link to a development folder; remove it before installing an archive",
            target.display()
        );
    }
    ensure!(
        archived(target),
        "ext: {} is a folder of its own, not installed from an archive; it stays",
        target.display()
    );
    Ok(Before::Archive)
}

/// A fresh hidden folder in `root`, which no discovery reads as an extension.
fn scratch(root: &Path, what: &str) -> anyhow::Result<Scratch> {
    let nanos = (SystemTime::now().duration_since(UNIX_EPOCH)).map_or(0, |d| d.as_nanos());
    let path = root.join(format!(".{what}-{}-{nanos}", std::process::id()));
    fs::create_dir(&path).with_context(|| format!("ext: cannot create {}", path.display()))?;
    Ok(Scratch(path))
}

/// The unpacked tree holds plain folders and files alone, none linked twice, within the bounds.
fn check_tree(into: &Path) -> anyhow::Result<()> {
    let (mut count, mut bytes) = (0usize, 0u64);
    let mut stack = vec![into.to_path_buf()];
    while let Some(folder) = stack.pop() {
        let entries = fs::read_dir(&folder)
            .with_context(|| format!("ext: {} does not read", folder.display()))?;
        for entry in entries {
            let path = entry?.path();
            let meta = fs::symlink_metadata(&path)?;
            count += 1;
            ensure!(
                count <= MOST_ENTRIES,
                "ext: the archive unpacks to more than {MOST_ENTRIES} entries"
            );
            if meta.is_dir() {
                stack.push(path);
                continue;
            }
            ensure!(
                meta.is_file(),
                "ext: the archive holds a link or a special file: {}",
                path.display()
            );
            // Windows' metadata keeps no link count stable; its listing's `h` refuses hard links there.
            #[cfg(unix)]
            ensure!(
                std::os::unix::fs::MetadataExt::nlink(&meta) == 1,
                "ext: the archive holds a hard link: {}",
                path.display()
            );
            bytes += meta.len();
            ensure!(
                bytes <= MOST_UNPACKED,
                "ext: the archive unpacks to more than {MOST_UNPACKED} bytes"
            );
        }
    }
    log::info!("ext: {count} entries, {bytes} bytes unpacked, none a link");
    Ok(())
}

/// The folder holding `extension.json`: the archive's top, or the one folder there, Finder's litter passed by.
fn top(into: &Path) -> anyhow::Result<PathBuf> {
    if into.join(manifest::FILE).is_file() {
        return Ok(into.to_path_buf());
    }
    let entries: Vec<PathBuf> = fs::read_dir(into)?
        .filter_map(Result::ok)
        .filter(|entry| !LITTER.iter().any(|litter| entry.file_name() == *litter))
        .map(|entry| entry.path())
        .collect();
    match entries.as_slice() {
        [only] if only.is_dir() && only.join(manifest::FILE).is_file() => Ok(only.clone()),
        _ => bail!(
            "ext: the archive holds no {} at its top or in its one folder",
            manifest::FILE
        ),
    }
}
