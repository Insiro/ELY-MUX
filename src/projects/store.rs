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
    /// The extension rows and sections a build before 2026-12-11 kept shut; read so its file loads, never written.
    #[serde(default, skip_serializing)]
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
    /// The extension it stands for, its folder the extension's; such an entry holds no project and lies under none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension: Option<String>,
}

impl SavedProject {
    /// Extension `id`'s entry, open, in no group, holding no tab.
    pub fn ext(id: &str, folder: PathBuf) -> Self {
        Self {
            folder,
            name: None,
            open: true,
            worktrees: Vec::new(),
            spaces: Vec::new(),
            group: None,
            parent: None,
            show_worktrees: false,
            extension: Some(id.to_string()),
        }
    }
}

/// The tabs of one worktree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedTree {
    pub path: PathBuf,
    pub shown: usize,
    pub tabs: Vec<SavedTab>,
    /// Put to sleep with no tab opened since, so it opens with its start screen.
    #[serde(default, skip_serializing_if = "is_false")]
    pub slept: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedSpace {
    pub shown: usize,
    pub tabs: Vec<SavedTab>,
    /// As a `SavedTree`'s.
    #[serde(default, skip_serializing_if = "is_false")]
    pub slept: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SavedTab {
    Terminal(SavedTerm),
    /// A document tab of the file at `path`.
    Doc {
        path: PathBuf,
    },
    /// View `view` of extension `extension`, under the label its item had.
    Ext {
        extension: String,
        view: String,
        label: String,
    },
}

/// A terminal tab: what it runs and where, and what it last showed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedTerm {
    pub name: String,
    /// The title its program last gave it, which it shows until it starts.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub shell: String,
    pub args: Vec<String>,
    /// The folder it started in; none for home, which `wsl` takes as its distribution's.
    pub folder: Option<PathBuf>,
    pub claude: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex: Option<String>,
    /// Its screen as plain text when it was saved, shown again as it wakes.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub screen: String,
    /// When that screen was saved, in seconds since the Unix epoch.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub screen_at: u64,
    /// The worktree the user picked for it in the sidebar, which its panels show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewed: Option<PathBuf>,
}

impl SavedTerm {
    /// Whether it resumes a Claude or Codex session.
    pub fn agent(&self) -> bool {
        self.claude.is_some() || self.codex.is_some()
    }
}

impl SavedTab {
    /// Whether the file could keep it, or why not.
    pub fn keeps(&self) -> Result<(), String> {
        check_tabs(std::slice::from_ref(self))?;
        serde_json::to_string(self).map_or_else(|why| Err(why.to_string()), |_| Ok(()))
    }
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
        check_home(&self.selected)?;
        for (at, project) in self.projects.iter().enumerate() {
            absolute(&project.folder)?;
            self.check_ext(at, project)?;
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
            check_home(&panel.home)?;
            for path in panel.preview.iter().chain(&panel.open) {
                absolute(path)?;
            }
        }
        for parked in &self.parked {
            check_home(&parked.home)?;
            let tab = SavedTab::Terminal(SavedTerm {
                folder: parked.folder.clone(),
                claude: parked.claude.clone(),
                codex: parked.codex.clone(),
                ..SavedTerm::default()
            });
            check_tabs(&[tab])?;
        }
        check_tabs(&self.others.tabs)
    }

    /// An extension's entry has a sound id no other entry holds, and neither holds a project nor lies under one.
    fn check_ext(&self, at: usize, project: &SavedProject) -> Result<(), String> {
        let Some(id) = &project.extension else {
            return Ok(());
        };
        if !crate::ext::manifest::sound_id(id) {
            return Err(format!("project {at}'s extension `{id}` is no sound id"));
        }
        let twin =
            |(other, p): (usize, &SavedProject)| other != at && p.extension == project.extension;
        if self.projects.iter().enumerate().any(twin) {
            return Err(format!("extension `{id}` has two entries"));
        }
        let holds = self.projects.iter().any(|p| p.parent == Some(at));
        if project.parent.is_some() || holds {
            return Err(format!("extension `{id}` nests with a project"));
        }
        if project.spaces.len() > 1 {
            return Err(format!(
                "extension `{id}` keeps {} tab lists",
                project.spaces.len()
            ));
        }
        Ok(())
    }

    /// Moves extension tabs from older homes into their entries, made last as needed; how many.
    pub fn migrate_ext(&mut self, folder: impl Fn(&str) -> PathBuf) -> usize {
        let mut moved: Vec<SavedTab> = Vec::new();
        let plain = self.projects.iter_mut().filter(|p| p.extension.is_none());
        let spaces = plain.flat_map(|p| p.spaces.iter_mut().map(|t| (&mut t.shown, &mut t.tabs)));
        let others = std::iter::once((&mut self.others.shown, &mut self.others.tabs));
        for (shown, tabs) in spaces.chain(others) {
            let kept = tabs
                .get(*shown)
                .filter(|tab| !matches!(tab, SavedTab::Ext { .. }));
            let kept = kept.cloned();
            let (ext, rest): (Vec<_>, Vec<_>) = std::mem::take(tabs)
                .into_iter()
                .partition(|tab| matches!(tab, SavedTab::Ext { .. }));
            *shown = kept
                .and_then(|tab| rest.iter().position(|t| *t == tab))
                .unwrap_or(0);
            *tabs = rest;
            moved.extend(ext);
        }
        let count = moved.len();
        for tab in moved {
            let SavedTab::Ext {
                extension, view, ..
            } = &tab
            else {
                continue;
            };
            let at = match self
                .projects
                .iter()
                .position(|p| p.extension.as_ref() == Some(extension))
            {
                Some(at) => at,
                None => {
                    self.projects
                        .push(SavedProject::ext(extension, folder(extension)));
                    self.projects.len() - 1
                }
            };
            let entry = &mut self.projects[at];
            if entry.spaces.is_empty() {
                let path = entry.folder.clone();
                entry.spaces.push(SavedTree {
                    path,
                    shown: 0,
                    tabs: Vec::new(),
                    slept: false,
                });
            }
            let tabs = &mut entry.spaces[0].tabs;
            let twin = |t: &SavedTab| matches!(t, SavedTab::Ext { extension: e, view: v, .. } if e == extension && v == view);
            match tabs.iter().any(twin) {
                true => log::info!("workspace: a second tab of view {view} of {extension} dropped"),
                false => tabs.push(tab),
            }
        }
        for project in &mut self.projects {
            project.spaces.retain(|tree| !tree.tabs.is_empty());
        }
        count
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

fn check_home(home: &Home) -> Result<(), String> {
    match home {
        Home::Others => Ok(()),
        Home::Tree { project, path } => absolute(project).and_then(|()| absolute(path)),
        Home::Ext(id) if crate::ext::manifest::sound_id(id) => Ok(()),
        Home::Ext(id) => Err(format!("extension home `{id}` is no sound id")),
    }
}

fn check_tabs(tabs: &[SavedTab]) -> Result<(), String> {
    for tab in tabs {
        match tab {
            SavedTab::Terminal(SavedTerm {
                folder,
                claude,
                codex,
                viewed,
                ..
            }) => {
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
