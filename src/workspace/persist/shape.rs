//! How the workspace's projects and tabs map to `workspace.json`'s state and back.

use std::{collections::HashMap, path::Path};

use gpui::App;

use crate::sessions::Restored;

use crate::{
    projects::{
        Home, Worktree,
        store::{SavedProject, SavedSpace, SavedTab, SavedTerm, SavedTree, State},
    },
    workspace::{
        projects::{Ext, Listing, Project, Tree, Trees, folder_name},
        tabs::Body,
    },
};

/// The saved tabs of a home not woken yet, and the one it showed.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::workspace) struct Dormant {
    pub shown: usize,
    pub tabs: Vec<SavedTab>,
    /// Put to sleep with no tab opened since.
    pub slept: bool,
}

/// The order homes save in: projects' by path, extensions' by id, Others last.
fn order(home: &Home) -> (u8, Option<(&Path, &Path)>, Option<&str>) {
    match home {
        Home::Tree { project, path } => (0, Some((project.as_path(), path.as_path())), None),
        Home::Ext(id) => (1, None, Some(id.as_str())),
        Home::Others => (2, None, None),
    }
}

/// What the file caches of a project's worktrees.
fn cache(trees: &Trees) -> Vec<Worktree> {
    match trees {
        Trees::Git(trees) => trees
            .iter()
            .map(|tree| Worktree {
                path: tree.path.clone(),
                branch: tree.branch.clone(),
                head: tree.head.clone(),
            })
            .collect(),
        Trees::Pending | Trees::Plain => Vec::new(),
    }
}

/// The worktrees a cache gives until git lists them, none missing, since the listing at start checks the disk; none cached is not listed yet.
fn cached(worktrees: Vec<Worktree>) -> Trees {
    if worktrees.is_empty() {
        return Trees::Pending;
    }
    Trees::Git(
        worktrees
            .into_iter()
            .map(|tree| Tree {
                missing: false,
                label: tree
                    .branch
                    .clone()
                    .or_else(|| {
                        tree.head
                            .as_ref()
                            .map(|head| head.chars().take(7).collect())
                    })
                    .unwrap_or_else(|| folder_name(&tree.path)),
                path: tree.path,
                branch: tree.branch,
                head: tree.head,
            })
            .collect(),
    )
}

/// The state to save: `live` tabs in order, each with its home and whether it shows, their homes `slept` or not, then the dormant ones.
pub(in crate::workspace) fn state(
    projects: &[Project],
    live: Vec<(Home, SavedTab, bool)>,
    dormant: &HashMap<Home, Dormant>,
    selected: &Home,
    slept: impl Fn(&Home) -> bool,
) -> State {
    let mut spaces: Vec<(Home, Dormant)> = Vec::new();
    for (home, tab, shown) in live {
        let at = match spaces.iter().position(|(of, _)| *of == home) {
            Some(at) => at,
            None => {
                let empty = Dormant {
                    shown: 0,
                    tabs: Vec::new(),
                    slept: slept(&home),
                };
                spaces.push((home, empty));
                spaces.len() - 1
            }
        };
        let space = &mut spaces[at].1;
        if shown {
            space.shown = space.tabs.len();
        }
        space.tabs.push(tab);
    }
    for (home, asleep) in dormant.iter().filter(|(_, asleep)| !asleep.tabs.is_empty()) {
        match spaces.iter_mut().find(|(of, _)| of == home) {
            Some((_, space)) => space.tabs.extend(asleep.tabs.iter().cloned()),
            None => spaces.push((home.clone(), asleep.clone())),
        }
    }
    spaces.sort_by(|(left, _), (right, _)| order(left).cmp(&order(right)));
    let mut state = State::empty();
    state.selected = selected.clone();
    state.projects = projects
        .iter()
        .map(|project| SavedProject {
            folder: project.folder.clone(),
            name: project.name.clone(),
            open: project.open,
            worktrees: cache(&project.trees),
            spaces: Vec::new(),
            group: None,
            parent: None,
            show_worktrees: project.show_trees,
            extension: project.ext.as_ref().map(|ext| ext.id.clone()),
        })
        .collect();
    for (home, space) in spaces {
        let Dormant { shown, tabs, slept } = space;
        match home {
            Home::Others => state.others = SavedSpace { shown, tabs, slept },
            Home::Ext(id) => {
                match (state.projects.iter_mut())
                    .find(|saved| saved.extension.as_ref() == Some(&id))
                {
                    Some(saved) => {
                        let path = saved.folder.clone();
                        saved.spaces.push(SavedTree {
                            path,
                            shown,
                            tabs,
                            slept,
                        });
                    }
                    None => log::warn!(
                        "workspace: {} tabs of extension {id} have no entry and are not saved",
                        tabs.len()
                    ),
                }
            }
            Home::Tree { project, path } => {
                match (state.projects.iter_mut())
                    .find(|saved| saved.extension.is_none() && saved.folder == project)
                {
                    Some(saved) => saved.spaces.push(SavedTree {
                        path,
                        shown,
                        tabs,
                        slept,
                    }),
                    None => log::warn!(
                        "workspace: {} tabs of {} have no project and are not saved",
                        tabs.len(),
                        path.display()
                    ),
                }
            }
        }
    }
    state
}

/// The projects, dormant tabs and selected home `state` holds, ids counted from `next`; a selected home whose project is gone is Others.
pub(in crate::workspace) fn parts(
    state: State,
    next: &mut u64,
) -> (Vec<Project>, HashMap<Home, Dormant>, Home) {
    let mut dormant = HashMap::new();
    let mut projects = Vec::new();
    for saved in state.projects {
        for tree in saved
            .spaces
            .into_iter()
            .filter(|tree| !tree.tabs.is_empty())
        {
            let home = match &saved.extension {
                Some(id) => Home::Ext(id.clone()),
                None => Home::Tree {
                    project: saved.folder.clone(),
                    path: tree.path,
                },
            };
            let asleep = Dormant {
                shown: tree.shown,
                tabs: tree.tabs,
                slept: tree.slept,
            };
            dormant.insert(home, asleep);
        }
        projects.push(Project {
            id: *next,
            folder: saved.folder,
            name: saved.name,
            open: saved.open,
            trees: match saved.extension {
                Some(_) => Trees::Plain,
                None => cached(saved.worktrees),
            },
            listing: Listing::default(),
            group: None,
            parent: None,
            show_trees: saved.show_worktrees,
            // Hidden until the extensions are read.
            ext: saved.extension.map(|id| Ext {
                name: id.clone(),
                id,
                live: false,
            }),
        });
        *next += 1;
    }
    if !state.others.tabs.is_empty() {
        let asleep = Dormant {
            shown: state.others.shown,
            tabs: state.others.tabs,
            slept: state.others.slept,
        };
        dormant.insert(Home::Others, asleep);
    }
    let selected = match state.selected {
        Home::Tree { project, .. } if !projects.iter().any(|kept| kept.folder == project) => {
            log::info!(
                "workspace: the selected project {} is gone; Others is selected",
                project.display()
            );
            Home::Others
        }
        Home::Ext(id)
            if !projects
                .iter()
                .any(|kept| kept.home() == Home::Ext(id.clone())) =>
        {
            log::info!("workspace: the selected extension {id} has no entry; Others is selected");
            Home::Others
        }
        home => home,
    };
    (projects, dormant, selected)
}

/// A tab as `workspace.json` keeps it: a session where it started, not where it is; one asleep as it was; a document by its path; a diff never.
pub(in crate::workspace) fn saved(body: &Body, cx: &App) -> Option<SavedTab> {
    Some(match body {
        Body::Term(session) => {
            let on = crate::settings::SettingsStore::get(cx).restore_screen;
            let view = session.terminal.read(cx);
            let restored = session.restored.as_ref();
            let read = || view.saved_screen(restored.map(|r| r.label.as_str()));
            let now = crate::usage::time::now().max(0) as u64;
            // A woken tab that shows only a prompt under its screen keeps what it woke with.
            let quiet =
                |r: &&Restored| r.done == view.done() && !view.busy() && view.quiet_since(&r.shown);
            let restored = restored.filter(quiet).map(|r| (r.screen.as_str(), r.at));
            let (screen, screen_at) = kept_screen(on, session.agent(), restored, read, now);
            SavedTab::Terminal(SavedTerm {
                name: session.name.clone(),
                title: session.title.clone(),
                shell: session.shell.clone(),
                args: session.args.clone(),
                // An agent resumes where it reported, since its session belongs to that folder.
                folder: (session.agent_folder.clone()).or_else(|| session.start.clone()),
                claude: session.claude.clone(),
                codex: session.codex.clone(),
                screen,
                screen_at,
                viewed: session.viewed.clone(),
            })
        }
        Body::Asleep(saved) => asleep_as(saved),
        Body::Doc(doc) => SavedTab::Doc {
            path: doc.read(cx).path().to_path_buf(),
        },
        Body::Ext(view) => {
            let view = view.read(cx);
            SavedTab::Ext {
                extension: view.ext.clone(),
                view: view.view.clone(),
                label: view.label.clone(),
            }
        }
        Body::Diff(_) => return None,
    })
}

/// A tab asleep saves as it was, whatever the settings say now.
pub(in crate::workspace) fn asleep_as(saved: &SavedTerm) -> SavedTab {
    SavedTab::Terminal(saved.clone())
}

/// The screen a tab keeps and when: none while the setting is off or an agent runs in it, which resumes its own.
pub(in crate::workspace) fn kept_screen(
    on: bool,
    agent: bool,
    restored: Option<(&str, u64)>,
    read: impl FnOnce() -> String,
    now: u64,
) -> (String, u64) {
    if !on || agent {
        return (String::new(), 0);
    }
    if let Some((screen, at)) = restored {
        return (screen.to_string(), at);
    }
    let screen = read();
    let at = if screen.is_empty() { 0 } else { now };
    (screen, at)
}
