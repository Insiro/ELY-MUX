//! Each project's worktrees, listed off the main thread, one project at a time; a listing that lands late is dropped.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui::Context;

use super::{
    Workspace,
    projects::{Tree, Trees},
};
use crate::{git, projects::normal};

/// The least time between listings an activation of the window starts.
const QUIET: Duration = Duration::from_secs(2);

/// The projects whose worktrees wait to be listed, and the one being listed.
#[derive(Default)]
pub(super) struct Queue {
    running: Option<u64>,
    waiting: VecDeque<u64>,
}

impl Queue {
    /// Asks for `id` after those that wait, once.
    fn last(&mut self, id: u64) {
        if !self.waiting.contains(&id) {
            self.waiting.push_back(id);
        }
    }

    /// Asks for `id` before those that wait.
    fn first(&mut self, id: u64) {
        self.waiting.retain(|waiting| *waiting != id);
        self.waiting.push_front(id);
    }

    /// The project to list now and its folder, none while one is listed; one without a folder is dropped.
    fn start(&mut self, folder: impl Fn(u64) -> Option<PathBuf>) -> Option<(u64, PathBuf)> {
        while self.running.is_none() {
            let id = self.waiting.pop_front()?;
            if let Some(folder) = folder(id) {
                self.running = Some(id);
                return Some((id, folder));
            }
        }
        None
    }

    /// The listing under way ended, well or not.
    fn end(&mut self) {
        self.running = None;
    }

    pub(super) fn idle(&self) -> bool {
        self.running.is_none() && self.waiting.is_empty()
    }
}

/// What git says of `folder`'s worktrees, each folder made normal and checked.
fn list(folder: &Path) -> anyhow::Result<Trees> {
    Ok(match git::worktrees(folder)? {
        None => Trees::Plain,
        Some(found) => Trees::Git(
            found
                .into_iter()
                .map(|worktree| Tree {
                    missing: worktree.prunable || !worktree.path.is_dir(),
                    label: worktree.label(),
                    path: normal(&worktree.path),
                    branch: worktree.branch,
                    head: worktree.head,
                })
                .collect(),
        ),
    })
}

impl Workspace {
    /// Lists project `id`'s worktrees next, again if they are being listed.
    pub(super) fn refresh(&mut self, id: u64, cx: &mut Context<Self>) {
        self.listings.first(id);
        self.list_next(cx);
    }

    /// Starts the next listing unless one runs; an extension's entry lists nothing of git.
    fn list_next(&mut self, cx: &mut Context<Self>) {
        let projects = &self.projects;
        let Some((id, folder)) = self.listings.start(|id| {
            (projects.iter())
                .find(|project| project.id == id && project.ext.is_none())
                .map(|project| project.folder.clone())
        }) else {
            return;
        };
        log::debug!("app: listing the worktrees of {}", folder.display());
        cx.spawn(async move |this, cx| {
            let trees = cx
                .background_executor()
                .spawn(async move { list(&folder) })
                .await;
            let landed = this.update(cx, |this, cx| {
                this.listings.end();
                this.listed(id, trees, cx);
                this.list_next(cx);
                this.rehome(cx);
            });
            if let Err(error) = landed {
                log::debug!("app: worktrees listed for a closed window: {error:#}");
            }
        })
        .detach();
    }

    /// Lists the worktrees of the project whose folder is `folder`.
    pub(super) fn refresh_folder(&mut self, folder: &Path, cx: &mut Context<Self>) {
        let found = self
            .projects
            .iter()
            .find(|project| project.ext.is_none() && project.folder == folder);
        if let Some(id) = found.map(|project| project.id) {
            self.refresh(id, cx);
        }
    }

    /// Lists every project's worktrees, at most once in `QUIET`, as the window turns active.
    pub(super) fn refresh_all(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if self
            .refreshed
            .is_some_and(|last| now.duration_since(last) < QUIET)
        {
            return;
        }
        self.refreshed = Some(now);
        for project in &self.projects {
            self.listings.last(project.id);
        }
        self.list_next(cx);
    }

    /// A listing landed; a removed project's is dropped, and a failure keeps the trees listed before.
    fn listed(&mut self, id: u64, trees: anyhow::Result<Trees>, cx: &mut Context<Self>) {
        let Some(project) = self.projects.iter_mut().find(|project| project.id == id) else {
            log::debug!("app: worktrees listed for a project removed");
            return;
        };
        let mut changed = false;
        let folder = project.folder.display().to_string();
        match trees {
            Err(error) => {
                if project.listing.error.is_none() {
                    log::warn!("app: cannot list the worktrees of {folder}: {error:#}");
                }
                project.listing.error = Some(format!("{error:#}"));
            }
            Ok(trees) => {
                if project.listing.error.take().is_some() {
                    log::info!("app: the worktrees of {folder} list again");
                }
                match (&project.trees, &trees) {
                    (Trees::Plain, Trees::Plain) => {}
                    (_, Trees::Plain) => log::info!("app: {folder} is a plain folder"),
                    (Trees::Git(before), Trees::Git(after)) if before.len() == after.len() => {}
                    (_, Trees::Git(after)) => {
                        log::info!("app: {folder} holds {} worktrees", after.len())
                    }
                    (_, Trees::Pending) => {}
                }
                if project.trees != trees {
                    project.trees = trees;
                    changed = true;
                }
            }
        }
        if changed {
            self.dirty(cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Starts the next listing of projects that are all there but `gone`.
    fn start(queue: &mut Queue, gone: u64) -> Option<u64> {
        let folder = |id| (id != gone).then(|| PathBuf::from("/p"));
        queue.start(folder).map(|(id, _)| id)
    }

    #[test]
    fn one_project_lists_at_a_time_and_each_once() {
        let mut queue = Queue::default();
        assert!(queue.idle());
        for id in [1, 2, 3, 2] {
            queue.last(id);
        }
        assert_eq!(start(&mut queue, 0), Some(1));
        assert_eq!(start(&mut queue, 0), None, "one runs");
        queue.end();
        assert!(!queue.idle(), "two wait");
        assert_eq!(start(&mut queue, 0), Some(2));
        queue.end();
        assert_eq!(start(&mut queue, 0), Some(3));
        assert!(!queue.idle(), "one runs");
        queue.end();
        assert_eq!(start(&mut queue, 0), None);
        assert!(queue.idle());
    }

    #[test]
    fn a_project_asked_for_alone_goes_first_and_one_listed_lists_again() {
        let mut queue = Queue::default();
        for id in [1, 2, 3] {
            queue.last(id);
        }
        assert_eq!(start(&mut queue, 0), Some(1));
        queue.first(3);
        queue.last(1);
        let mut order = Vec::new();
        queue.end();
        while let Some(id) = start(&mut queue, 0) {
            order.push(id);
            queue.end();
        }
        assert_eq!(order, [3, 2, 1]);
    }

    #[test]
    fn a_project_removed_as_it_waits_is_passed_by() {
        let mut queue = Queue::default();
        for id in [1, 2] {
            queue.last(id);
        }
        assert_eq!(start(&mut queue, 1), Some(2));
        queue.end();
        queue.last(1);
        assert_eq!(start(&mut queue, 1), None);
        assert!(queue.idle());
    }
}
