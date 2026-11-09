//! A change's diff, read off the main thread and shown over the window.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use ely_gpui_component::git::ChangeSection;
use gpui::{AppContext, Context, Task};

use super::{Diff, GitPanel, OpenFile, State, view::is_folder};
use crate::git::{self, Change};

impl GitPanel {
    /// Opens `change`'s diff as `section` holds it, once git gives it.
    pub(super) fn open(
        &mut self,
        top: PathBuf,
        change: Change,
        section: ChangeSection,
        cx: &mut Context<Self>,
    ) {
        self.error = None;
        // Git keeps an untracked folder whole, so it has no lines.
        if section == ChangeSection::Untracked && is_folder(&change.path) {
            self.opening = Task::ready(());
            let lines = Err("et.git.untracked_folder");
            return self.shows(
                Diff {
                    change,
                    section,
                    commit: None,
                    lines,
                    open: None,
                },
                cx,
            );
        }
        let asked = change.clone();
        let read = cx.background_spawn(async move { git::diff(&top, &asked, section) });
        self.opening = cx.spawn(async move |panel, cx| {
            let read = read.await;
            let opened = |panel: &mut Self, cx: &mut Context<Self>| {
                let lines = match read {
                    Ok(Some(lines)) if lines.is_empty() => Err("et.git.no_line"),
                    Ok(Some(lines)) => Ok(Rc::new(lines)),
                    Ok(None) => Err("et.git.binary"),
                    Err(error) => {
                        log::error!("git panel: the diff failed: {error:#}");
                        panel.error = Some(("et.git.diff_failed", format!("{error:#}").into()));
                        return cx.notify();
                    }
                };
                panel.shows(
                    Diff {
                        change,
                        section,
                        commit: None,
                        lines,
                        open: None,
                    },
                    cx,
                )
            };
            panel.update(cx, opened).ok();
        });
    }

    pub(super) fn shows(&mut self, mut diff: Diff, cx: &mut Context<Self>) {
        if let State::Read(repo, ..) = &self.state {
            diff.open = work_file(&repo.top, &diff.change.path);
        }
        let (path, section) = (diff.change.path.display(), diff.section);
        log::info!("git panel: shows the diff of {path} in {section:?}");
        self.diff = Some(diff);
        cx.notify();
    }

    /// Closes the diff and asks for its file as a tab.
    pub(super) fn open_file(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.diff.take().and_then(|diff| diff.open) else {
            return;
        };
        log::info!("git panel: opens {} as a tab", path.display());
        cx.emit(OpenFile(path));
        cx.notify();
    }
}

/// The work tree's own copy of git's `path`, when it is a file there.
fn work_file(top: &Path, path: &Path) -> Option<PathBuf> {
    let file = top.join(path);
    file.is_file().then_some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_file_in_the_work_tree_opens() {
        let top = std::env::temp_dir().join(format!("ely-open-file-{}", std::process::id()));
        std::fs::create_dir_all(top.join("dir")).expect("a folder");
        std::fs::write(top.join("a.txt"), "x").expect("a file");
        assert_eq!(work_file(&top, Path::new("a.txt")), Some(top.join("a.txt")));
        assert_eq!(work_file(&top, Path::new("dir/")), None);
        assert_eq!(work_file(&top, Path::new("gone.txt")), None);
        std::fs::remove_dir_all(&top).expect("cleanup");
    }
}
