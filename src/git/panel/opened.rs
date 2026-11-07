//! A change's diff, read off the main thread and shown over the window.

use std::{path::PathBuf, rc::Rc};

use ely_gpui_component::git::ChangeSection;
use gpui::{AppContext, Context, Task};

use super::{Diff, GitPanel, view::is_folder};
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
                    },
                    cx,
                )
            };
            panel.update(cx, opened).ok();
        });
    }

    pub(super) fn shows(&mut self, diff: Diff, cx: &mut Context<Self>) {
        let (path, section) = (diff.change.path.display(), diff.section);
        log::info!("git panel: shows the diff of {path} in {section:?}");
        self.diff = Some(diff);
        cx.notify();
    }
}
