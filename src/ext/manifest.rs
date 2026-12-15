//! `extension.json`: what an extension is called, how it starts, and the views the sidebar lists.

use std::{
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

use anyhow::{Context as _, bail, ensure};
use ely_gpui_component::primitives::IconName;
use serde::Deserialize;

use super::fields::{self, Field, RawField};

/// The protocol this host speaks.
pub const PROTOCOL: u64 = 1;
/// The most a manifest file may hold.
const MOST: u64 = 1 << 20;
/// The most extension folders read.
const FOLDERS: usize = 64;
/// The file each extension folder holds.
pub const FILE: &str = "extension.json";

/// An extension as its manifest describes it, with the folder it lies in.
#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    /// The sidebar row's icon above its sections.
    pub icon: IconName,
    pub version: String,
    pub command: Vec<String>,
    /// The folder it runs in, inside or beside its own.
    pub cwd: PathBuf,
    pub folder: PathBuf,
    /// Where the folder points when it is a link, as Add extension makes it.
    pub link: Option<PathBuf>,
    /// Whether an archive's install put it there, so an update may replace it and Remove may delete it.
    pub archived: bool,
    pub sections: Vec<Section>,
    pub settings: Vec<Field>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub title: String,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub view: String,
    pub label: String,
    pub icon: IconName,
}

/// The file as written; unknown keys pass by, so later versions may add some.
#[derive(Deserialize)]
struct Raw {
    id: String,
    name: String,
    #[serde(default)]
    icon: Option<String>,
    version: String,
    protocol: u64,
    command: Vec<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    sections: Vec<RawSection>,
    #[serde(default)]
    settings: Vec<RawField>,
}

#[derive(Deserialize)]
struct RawSection {
    title: String,
    items: Vec<RawItem>,
}

#[derive(Deserialize)]
struct RawItem {
    view: String,
    label: String,
    #[serde(default)]
    icon: Option<String>,
}

/// Whether `id` is a sound extension or view id: 1 to 64 of ASCII letters, digits, `-`, `_` and `.`, not starting with `.`, and no name Windows keeps for a device.
pub fn sound_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !reserved(id)
}

/// Whether `name`, before its first dot, is CON, PRN, AUX, NUL, COM1 to COM9 or LPT1 to LPT9, in any case.
pub fn reserved(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    match stem.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" => true,
        _ => {
            let (head, tail) = stem.split_at(stem.len().min(3));
            matches!(head, "COM" | "LPT")
                && tail.len() == 1
                && matches!(tail.as_bytes()[0], b'1'..=b'9')
        }
    }
}

/// The Lucide icon `name` names among Ely's, else a puzzle piece, logged.
pub fn icon(name: Option<&str>) -> IconName {
    let Some(name) = name else {
        return IconName::Puzzle;
    };
    match IconName::ALL.iter().find(|icon| icon.name() == name) {
        Some(icon) => *icon,
        None => {
            log::warn!("ext: no icon is named {name:?}; a puzzle piece stands in");
            IconName::Puzzle
        }
    }
}

/// Reads `text`, the manifest in `folder`, whose name must be its id.
pub fn parse(text: &str, folder: &Path) -> anyhow::Result<Manifest> {
    let raw: Raw = serde_json::from_str(text).context("it is no manifest JSON")?;
    ensure!(sound_id(&raw.id), "id {:?} is no sound id", raw.id);
    let named = folder.file_name().and_then(|name| name.to_str());
    ensure!(
        named == Some(raw.id.as_str()),
        "id {:?} is not its folder's name {:?}",
        raw.id,
        named.unwrap_or_default()
    );
    ensure!(!raw.name.trim().is_empty(), "its name is empty");
    ensure!(
        raw.protocol == PROTOCOL,
        "it speaks protocol {}; this host speaks {PROTOCOL}",
        raw.protocol
    );
    ensure!(
        raw.command
            .first()
            .is_some_and(|program| !program.is_empty()),
        "its command names no program"
    );
    let cwd = folder.join(raw.cwd.as_deref().unwrap_or("."));
    let mut sections = Vec::new();
    for (at, section) in raw.sections.into_iter().enumerate() {
        ensure!(
            !section.title.trim().is_empty(),
            "section {at} has no title"
        );
        ensure!(!section.items.is_empty(), "section {at} lists no item");
        let mut items = Vec::new();
        for item in section.items {
            ensure!(sound_id(&item.view), "view {:?} is no sound id", item.view);
            let twice = (sections.iter().flat_map(|s: &Section| &s.items))
                .chain(&items)
                .any(|kept: &Item| kept.view == item.view);
            ensure!(!twice, "view {} is listed twice", item.view);
            ensure!(
                !item.label.trim().is_empty(),
                "view {} has no label",
                item.view
            );
            items.push(Item {
                icon: icon(item.icon.as_deref()),
                view: item.view,
                label: item.label,
            });
        }
        sections.push(Section {
            title: section.title,
            items,
        });
    }
    let settings = fields::parse(raw.settings)?;
    Ok(Manifest {
        id: raw.id,
        name: raw.name,
        icon: icon(raw.icon.as_deref()),
        version: raw.version,
        command: raw.command,
        cwd,
        folder: folder.to_path_buf(),
        link: None,
        archived: false,
        sections,
        settings,
    })
}

/// One folder's manifest text, bounded.
pub fn text(folder: &Path) -> anyhow::Result<String> {
    let file = fs::File::open(folder.join(FILE)).context("it does not open")?;
    let mut text = String::new();
    file.take(MOST + 1)
        .read_to_string(&mut text)
        .context("it does not read as UTF-8")?;
    if text.len() as u64 > MOST {
        bail!("it holds more than {MOST} bytes");
    }
    Ok(text)
}

/// Reads one folder's manifest, and where it points when it is a link.
fn read(folder: &Path) -> anyhow::Result<Manifest> {
    let mut manifest = parse(&text(folder)?, folder)?;
    manifest.link = fs::read_link(folder).ok();
    manifest.archived = super::unpack::archived(folder);
    Ok(manifest)
}

/// Every extension under `root`, by folder name, hidden folders passed by, and a line for each manifest skipped; no folder means none.
pub fn discover(root: &Path) -> (Vec<Manifest>, Vec<String>) {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            log::info!("ext: no extensions folder at {}", root.display());
            return (Vec::new(), Vec::new());
        }
        Err(error) => {
            let problem = format!("{}: {error}", root.display());
            log::error!("ext: the extensions folder does not read: {problem}");
            return (Vec::new(), vec![problem]);
        }
    };
    let mut folders: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    folders.sort();
    if folders.len() > FOLDERS {
        log::warn!(
            "ext: {} folders lie in {}; the first {FOLDERS} are read",
            folders.len(),
            root.display()
        );
        folders.truncate(FOLDERS);
    }
    let (mut found, mut problems) = (Vec::new(), Vec::new());
    for folder in folders {
        let path = folder.join(FILE);
        if !path.is_file() {
            log::debug!("ext: {} holds no manifest", folder.display());
            continue;
        }
        match read(&folder) {
            Ok(manifest) => {
                log::info!(
                    "ext: {} {} loaded from {}",
                    manifest.id,
                    manifest.version,
                    path.display()
                );
                found.push(manifest);
            }
            Err(error) => {
                log::error!("ext: {} is skipped: {error:#}", path.display());
                problems.push(format!("{}: {error:#}", path.display()));
            }
        }
    }
    (found, problems)
}
