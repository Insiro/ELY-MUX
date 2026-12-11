//! Extensions' entries in the left column: kept in step with the extensions read, shown while live or holding tabs, and dropped with their extension.

use std::path::PathBuf;

use gpui::{App, Context, Window};

use super::{
    Asking, Workspace,
    projects::{Ext, Listing, Project, Trees},
    tabs::Tab,
};
use crate::projects::Home;

/// What the entries last followed: the extensions' generation, and the home restored to select once they are read.
#[derive(Default)]
pub(super) struct Synced {
    pub seen: Option<u64>,
    pub pending: Option<Home>,
}

impl Workspace {
    /// `home` holds a tab, awake or asleep.
    fn holds_tabs(&self, home: &Home) -> bool {
        self.tabs.iter().any(|tab| tab.home == *home)
            || self.dormant.get(home).is_some_and(|d| !d.tabs.is_empty())
    }

    /// `project`'s row shows: a project's always, an extension's while found and enabled, or, once the extensions are read, while its home holds a tab.
    pub(super) fn row_shown(&self, project: &Project) -> bool {
        let Some(ext) = &project.ext else {
            return true;
        };
        ext.live || (self.synced.seen.is_some() && self.holds_tabs(&project.home()))
    }

    /// `home` may be selected: an extension's only while its row shows.
    pub(super) fn reachable(&self, home: &Home) -> bool {
        let Home::Ext(_) = home else {
            return true;
        };
        (self.projects.iter()).any(|p| p.home() == *home && self.row_shown(p))
    }

    /// Follows a change of the extensions read: each found gets an entry, last, live while enabled; a selected home that lost its row turns to Others, and the home restored is selected once it may be.
    pub(super) fn sync_exts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(generation) = crate::ext::generation(cx) else {
            return;
        };
        if self.synced.seen == Some(generation) {
            return;
        }
        self.synced.seen = Some(generation);
        let found: Vec<(String, String, PathBuf, bool)> = (crate::ext::list(cx).iter())
            .map(|m| {
                let on = crate::ext::control::enabled(&m.id, cx);
                (m.id.clone(), m.name.clone(), m.folder.clone(), on)
            })
            .collect();
        let mut added = false;
        for (id, name, folder, _) in &found {
            let known = (self.projects.iter()).any(|p| p.ext.as_ref().is_some_and(|e| e.id == *id));
            if known {
                continue;
            }
            log::info!("app: extension {id} gets an entry in the left column");
            self.projects.push(Project {
                id: self.next_project,
                folder: folder.clone(),
                name: None,
                open: true,
                trees: Trees::Plain,
                listing: Listing::default(),
                group: None,
                parent: None,
                show_trees: false,
                ext: Some(Ext {
                    id: id.clone(),
                    name: name.clone(),
                    live: false,
                }),
            });
            self.next_project += 1;
            added = true;
        }
        for ext in self.projects.iter_mut().filter_map(|p| p.ext.as_mut()) {
            let now = found.iter().find(|(id, ..)| *id == ext.id);
            if let Some((_, name, ..)) = now {
                ext.name.clone_from(name);
            }
            let live = now.is_some_and(|(.., on)| *on);
            if ext.live != live {
                log::info!("app: extension {}'s entry is live: {live}", ext.id);
                ext.live = live;
            }
        }
        if let Some(home) = self.synced.pending.take().filter(|h| self.reachable(h)) {
            log::info!("app: {home:?} restored as selected, now its extension is read");
            self.select_home(home, window, cx);
        } else if !self.reachable(&self.selected) {
            log::info!(
                "app: the selected {:?} has no row; Others is selected",
                self.selected
            );
            self.select_home(Home::Others, window, cx);
        }
        if added {
            self.dirty(cx);
        }
        cx.notify();
    }

    /// The panels show extension `id`'s folder, where no Git runs; the home folder while it is missing.
    pub(super) fn follow_ext(&mut self, id: &str, cx: &mut Context<Self>) {
        let root = match crate::ext::folder(id) {
            Ok(folder) if folder.is_dir() => Some(folder),
            Ok(folder) => {
                log::warn!(
                    "app: extension {id}'s folder {} is missing",
                    folder.display()
                );
                dirs::home_dir()
            }
            Err(error) => {
                log::error!("app: extension {id} has no folder: {error:#}");
                dirs::home_dir()
            }
        };
        let Some(root) = root else {
            return log::error!("app: no home folder for the panels");
        };
        self.files.update(cx, |files, cx| {
            files.no_git(root.clone(), cx);
            files.show(&root, cx);
        });
        self.keep_preview(&root, cx);
    }

    /// Drops extension `id`'s entry and closes its tabs; a busy terminal or an agent among them asks first.
    fn drop_ext(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let home = Home::Ext(id.to_string());
        let Some(entry) = self
            .projects
            .iter()
            .find(|p| p.home() == home)
            .map(|p| p.id)
        else {
            return;
        };
        let terms = self.tabs.iter().filter(|tab| tab.home == home);
        let busy = (terms.filter_map(Tab::term)).any(|s| s.agent() || s.terminal.read(cx).busy());
        match busy {
            true => {
                log::info!("app: extension {id} went; its busy tabs ask before its entry goes");
                self.asking = Some(Asking::RemoveProject { id: entry });
                cx.notify();
            }
            false => {
                log::info!("app: extension {id} went; its entry goes");
                self.remove_project(entry, window, cx);
            }
        }
    }
}

/// Extension `id` went: every window drops its entry.
pub fn drop_entry(id: &str, cx: &mut App) {
    for window in cx.windows() {
        if let Some(workspace) = window.downcast::<Workspace>() {
            let _ = workspace.update(cx, |this, window, cx| this.drop_ext(id, window, cx));
        }
    }
}

/// The entries hidden from their extension yet holding tabs, each id and name, which Settings › Extensions offers to remove.
pub fn lingering(cx: &App) -> Vec<(String, String)> {
    let main = (cx.windows().into_iter()).find_map(|window| window.downcast::<Workspace>());
    let Some(Ok(this)) = main.map(|main| main.read(cx)) else {
        return Vec::new();
    };
    (this.projects.iter())
        .filter(|p| p.ext.as_ref().is_some_and(|e| !e.live) && this.holds_tabs(&p.home()))
        .filter_map(|p| Some((p.ext.as_ref()?.id.clone(), p.label())))
        .collect()
}
