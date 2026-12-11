//! `workspace.json`: the projects and tabs kept between runs.
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use super::{Home, Worktree, claude};
use crate::settings::PanelTab;

const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub version: u32,
    pub selected: Home,
    pub projects: Vec<SavedProject>,
    pub others: SavedSpace,
    /// Each home's right column, absent in files from before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<SavedPanel>,
    /// Tabs saved for later, absent in files from before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parked: Vec<Parked>,
    /// The left column's groups, which projects name by place; absent in files from before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<SavedGroup>,
    /// The extensions and sections shut in the left column, each an id or `id#place`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shut_sections: Vec<String>,
}

/// A group of projects in the left column: its name, and whether it shows its projects.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedGroup {
    pub name: String,
    pub open: bool,
}

/// A terminal tab closed to resume later: where it lived and ran, and what it last showed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Parked {
    pub home: Home,
    /// The user's name for it, else its program's title.
    pub name: String,
    /// The user gave it that name, which a resume keeps.
    #[serde(default)]
    pub renamed: bool,
    /// The folder it last reported; none for home.
    pub folder: Option<PathBuf>,
    pub shell: String,
    pub args: Vec<String>,
    #[serde(default)]
    pub claude: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex: Option<String>,
    /// When it was saved, in seconds since the Unix epoch.
    pub saved: u64,
    /// Its screen and last history lines as plain text.
    #[serde(default)]
    pub screen: String,
}

/// A home's right column: its tab, its preview, and the folders its tree showed open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPanel {
    pub home: Home,
    #[serde(default)]
    pub tab: Option<PanelTab>,
    #[serde(default)]
    pub preview: Option<PathBuf>,
    #[serde(default)]
    pub open: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedProject {
    pub folder: PathBuf,
    pub name: Option<String>,
    pub open: bool,
    pub worktrees: Vec<Worktree>,
    pub spaces: Vec<SavedTree>,
    /// The place in `groups` of the group it lies in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<usize>,
    /// The place in `projects` of the project it lies under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<usize>,
    /// Its linked worktrees have rows of their own.
    #[serde(default, skip_serializing_if = "is_false")]
    pub show_worktrees: bool,
}

/// The tabs of one worktree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedTree {
    pub path: PathBuf,
    pub shown: usize,
    pub tabs: Vec<SavedTab>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedSpace {
    pub shown: usize,
    pub tabs: Vec<SavedTab>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SavedTab {
    Terminal {
        name: String,
        shell: String,
        args: Vec<String>,
        /// The folder it started in; none for home, which `wsl` takes as its distribution's.
        folder: Option<PathBuf>,
        claude: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        codex: Option<String>,
        /// Its screen as plain text when it was saved, shown again as it wakes.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        screen: String,
        /// When that screen was saved, in seconds since the Unix epoch.
        #[serde(default, skip_serializing_if = "is_zero")]
        screen_at: u64,
        /// The worktree the user picked for it in the sidebar, which its panels show.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        viewed: Option<PathBuf>,
    },
    /// A document tab of the file at `path`.
    Doc { path: PathBuf },
    /// View `view` of extension `extension`, under the label its item had.
    Ext {
        extension: String,
        view: String,
        label: String,
    },
}

/// What the file gave.
#[derive(Debug, PartialEq)]
pub enum Loaded {
    /// There is no file.
    Fresh(State),
    Ok(State),
    /// The file was unusable and moved to `backup`.
    Corrupt {
        backup: PathBuf,
    },
}

/// `workspace.json` in the platform config folder, beside `settings.json`.
pub fn default_path() -> anyhow::Result<PathBuf> {
    Ok(crate::identity::config_dir()?.join("workspace.json"))
}

impl State {
    pub fn empty() -> Self {
        Self {
            version: VERSION,
            selected: Home::Others,
            projects: Vec::new(),
            others: SavedSpace::default(),
            panels: Vec::new(),
            parked: Vec::new(),
            groups: Vec::new(),
            shut_sections: Vec::new(),
        }
    }

    /// The first thing wrong with the state, if any.
    fn check(&self) -> Result<(), String> {
        if self.version != VERSION {
            return Err(format!("version {} is not {VERSION}", self.version));
        }
        if let Home::Tree { project, path } = &self.selected {
            absolute(project)?;
            absolute(path)?;
        }
        for (at, project) in self.projects.iter().enumerate() {
            absolute(&project.folder)?;
            if let Some(group) = project.group.filter(|at| *at >= self.groups.len()) {
                return Err(format!("group {group} is not among {}", self.groups.len()));
            }
            self.check_parent(at, project)?;
            for tree in &project.worktrees {
                absolute(&tree.path)?;
            }
            for tree in &project.spaces {
                absolute(&tree.path)?;
                check_tabs(&tree.tabs)?;
            }
        }
        for panel in &self.panels {
            if let Home::Tree { project, path } = &panel.home {
                absolute(project)?;
                absolute(path)?;
            }
            for path in panel.preview.iter().chain(&panel.open) {
                absolute(path)?;
            }
        }
        for parked in &self.parked {
            if let Home::Tree { project, path } = &parked.home {
                absolute(project)?;
                absolute(path)?;
            }
            let tab = SavedTab::Terminal {
                name: String::new(),
                shell: String::new(),
                args: Vec::new(),
                folder: parked.folder.clone(),
                claude: parked.claude.clone(),
                codex: parked.codex.clone(),
                screen: String::new(),
                screen_at: 0,
                viewed: None,
            };
            check_tabs(&[tab])?;
        }
        check_tabs(&self.others.tabs)
    }

    /// Project `at` lies under another project of no group and no parent, and then in no group itself.
    fn check_parent(&self, at: usize, project: &SavedProject) -> Result<(), String> {
        let Some(parent) = project.parent else {
            return Ok(());
        };
        let Some(held) = self.projects.get(parent).filter(|_| parent != at) else {
            return Err(format!(
                "project {at}'s parent {parent} is no other project"
            ));
        };
        if held.parent.is_some() || held.group.is_some() || project.group.is_some() {
            return Err(format!("project {at} lies too deep under project {parent}"));
        }
        Ok(())
    }
}

fn check_tabs(tabs: &[SavedTab]) -> Result<(), String> {
    for tab in tabs {
        match tab {
            SavedTab::Terminal {
                folder,
                claude,
                codex,
                viewed,
                ..
            } => {
                for folder in [folder, viewed].into_iter().flatten() {
                    absolute(folder)?;
                }
                for (agent, id) in [("claude", claude), ("codex", codex)] {
                    if let Some(id) = id
                        && !claude::valid(id)
                    {
                        return Err(format!("{agent} id `{id}` is not a UUID"));
                    }
                }
            }
            SavedTab::Doc { path } => absolute(path)?,
            SavedTab::Ext {
                extension, view, ..
            } => {
                for id in [extension, view] {
                    if !crate::ext::manifest::sound_id(id) {
                        return Err(format!("extension tab id `{id}` is no sound id"));
                    }
                }
            }
        }
    }
    Ok(())
}

fn is_false(on: &bool) -> bool {
    !*on
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

fn absolute(path: &Path) -> Result<(), String> {
    if path.is_absolute() {
        Ok(())
    } else {
        Err(format!("path {} is not absolute", path.display()))
    }
}

/// Reads the file; an unusable one is moved aside and reported, a file that cannot be read is an error.
pub fn load(path: &Path) -> anyhow::Result<Loaded> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            log::info!("workspace: no file at {}, fresh", path.display());
            return Ok(Loaded::Fresh(State::empty()));
        }
        Err(error) => {
            return Err(error)
                .with_context(|| format!("workspace: cannot read {}", path.display()));
        }
    };
    let state = serde_json::from_str::<State>(&text)
        .map_err(|error| error.to_string())
        .and_then(|state| state.check().map(|()| state));
    match state {
        Ok(state) => {
            log::info!("workspace: loaded {}", path.display());
            Ok(Loaded::Ok(state))
        }
        Err(reason) => {
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |time| time.as_secs());
            let backup = path.with_file_name(format!("workspace.json.broken-{secs}"));
            log::error!(
                "workspace: {} is unusable ({reason}), moved to {}",
                path.display(),
                backup.display()
            );
            fs::rename(path, &backup).with_context(|| {
                format!(
                    "workspace: cannot move {} to {}",
                    path.display(),
                    backup.display()
                )
            })?;
            Ok(Loaded::Corrupt { backup })
        }
    }
}

/// Saves the state through a temp file renamed over `path`.
pub fn save(path: &Path, state: &State) -> anyhow::Result<()> {
    let mut text = serde_json::to_string_pretty(state).context("workspace: cannot encode")?;
    text.push('\n');
    crate::atomic::write(path, &text, "workspace")?;
    log::info!("workspace: saved {}", path.display());
    Ok(())
}
