//! An extension installed from a zip or tar.gz archive: listed, unpacked inside the extensions folder through the system's tar or unzip, checked, then moved into place as a folder of its own.

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, bail, ensure};
use serde_json::Value;

use super::manifest::{self, Manifest, parse};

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

/// Unpacks `archive` into a scratch folder in `root`, checks every entry and the manifest, and says what it would replace.
pub fn unpack(root: &Path, archive: &Path) -> anyhow::Result<Unpacked> {
    let kind = kind(archive)?;
    let size = fs::metadata(archive)
        .with_context(|| format!("ext: {} does not read", archive.display()))?
        .len();
    ensure!(
        size <= MOST_BYTES,
        "ext: {} holds {size} bytes, more than {MOST_BYTES}",
        archive.display()
    );
    log::info!(
        "ext: unpacking {} ({kind:?}, {size} bytes)",
        archive.display()
    );
    let names = run(kind.list(archive))?;
    check_names(&names)?;
    let detail = run(kind.detail(archive))?;
    check_detail(kind, &detail)?;
    fs::create_dir_all(root).with_context(|| format!("ext: cannot create {}", root.display()))?;
    let scratch = scratch(root, "unpack")?;
    let into = scratch.0.join("x");
    fs::create_dir(&into).with_context(|| format!("ext: cannot create {}", into.display()))?;
    run(kind.extract(archive, &into))?;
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
    let before = before(&manifest.folder)?;
    fs::write(folder.join(MARK), archive.display().to_string())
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

/// Moves an unpacked archive to `<root>/<id>`, an earlier archive's folder swapped out and deleted; what stands there must not have changed.
pub fn place(unpacked: Unpacked) -> anyhow::Result<Manifest> {
    let target = unpacked.manifest.folder.clone();
    let now = before(&target)?;
    ensure!(
        now == unpacked.before,
        "ext: {} changed while the install waited",
        target.display()
    );
    let id = &unpacked.manifest.id;
    match now {
        Before::Nothing => fs::rename(&unpacked.folder, &target)
            .with_context(|| format!("ext: cannot move {id} to {}", target.display()))?,
        Before::Archive => {
            let old = unpacked.scratch.0.join("old");
            fs::rename(&target, &old)
                .with_context(|| format!("ext: cannot move the old {}", target.display()))?;
            if let Err(error) = fs::rename(&unpacked.folder, &target) {
                let back = fs::rename(&old, &target);
                log::error!("ext: {id} did not replace; the old one back: {back:?}");
                return Err(error)
                    .with_context(|| format!("ext: cannot move {id} to {}", target.display()));
            }
        }
    }
    log::info!(
        "ext: {id} {} installed at {}",
        unpacked.manifest.version,
        target.display()
    );
    Ok(unpacked.manifest.clone())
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

/// Whether `folder` was installed from an archive: a real folder holding the mark.
pub fn archived(folder: &Path) -> bool {
    let real = fs::symlink_metadata(folder).is_ok_and(|meta| meta.is_dir());
    real && fs::symlink_metadata(folder.join(MARK)).is_ok_and(|meta| meta.is_file())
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

impl Kind {
    /// The system's tool: bsdtar reads zip on macOS and Windows; Linux's GNU tar does not, so unzip.
    fn zip_by_unzip(self) -> bool {
        self == Kind::Zip && cfg!(target_os = "linux")
    }

    fn list(self, archive: &Path) -> Command {
        match self.zip_by_unzip() {
            true => tool("unzip", &["-Z1"], archive),
            false => tool("tar", &["-tf"], archive),
        }
    }

    fn detail(self, archive: &Path) -> Command {
        match self.zip_by_unzip() {
            true => tool("unzip", &["-Z"], archive),
            false => tool("tar", &["-tvf"], archive),
        }
    }

    fn extract(self, archive: &Path, into: &Path) -> Command {
        let mut command = match self.zip_by_unzip() {
            true => tool("unzip", &["-qq"], archive),
            false => tool("tar", &["-xf"], archive),
        };
        command.arg(if self.zip_by_unzip() { "-d" } else { "-C" });
        command.arg(into);
        command
    }
}

fn tool(program: &str, args: &[&str], archive: &Path) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(
        &mut command,
        crate::git::CREATE_NO_WINDOW,
    );
    command.args(args).arg(archive);
    command
}

/// Runs a listing or an extraction; a failure names the tool and what it said.
fn run(mut command: Command) -> anyhow::Result<String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let output = command
        .output()
        .with_context(|| format!("ext: {program} did not start"))?;
    ensure!(
        output.status.success(),
        "ext: {program} failed, {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Every entry's name stays inside: none absolute, on a drive or climbing with `..`, and 20,000 at most.
pub fn check_names(listing: &str) -> anyhow::Result<()> {
    let names: Vec<&str> = listing.lines().filter(|line| !line.is_empty()).collect();
    ensure!(
        names.len() <= MOST_ENTRIES,
        "ext: the archive holds {} entries, more than {MOST_ENTRIES}",
        names.len()
    );
    ensure!(!names.is_empty(), "ext: the archive is empty");
    for name in names {
        let rooted = name.starts_with(['/', '\\']) || name.as_bytes().get(1) == Some(&b':');
        let climbs = name.split(['/', '\\']).any(|part| part == "..");
        ensure!(
            !rooted && !climbs,
            "ext: the archive's entry {name:?} lies outside it"
        );
    }
    Ok(())
}

/// No entry is a link or a special file, by the type its verbose listing starts with.
pub fn check_detail(kind: Kind, listing: &str) -> anyhow::Result<()> {
    for line in listing.lines().filter(|line| !line.is_empty()) {
        let first = line.chars().next().unwrap_or_default();
        let refused = match kind.zip_by_unzip() {
            true => first == 'l',
            false => !matches!(first, '-' | 'd'),
        };
        ensure!(
            !refused,
            "ext: the archive holds a link or a special file: {line}"
        );
    }
    Ok(())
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
