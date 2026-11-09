//! The commit list paged by a button, and a picked commit's files, each opening its diff.

use std::rc::Rc;

use ely_gpui_component::{
    buttons::{Button, ButtonVariant},
    git::{ChangeSection, Commit, CommitList, GraphRow},
    i18n::text,
    lists::{GitStatus, ListItem},
    overlays::Dialog,
    theme::{ActiveTheme, ControlSize},
    typography::Caption,
};
use gpui::{AppContext, Context, Div, ParentElement, SharedString, Styled, div};

use super::{
    Diff, GitPanel,
    opened::work_file,
    view::{LISTED, shown},
};
use crate::git::{self, Change};

/// The commits a press on Load more adds.
const PAGE: usize = 50;

/// A commit picked in the list: its id, first parent, title, and files once read.
pub(super) struct Picked {
    id: SharedString,
    parent: Option<String>,
    title: SharedString,
    files: Option<Result<Rc<Vec<Change>>, SharedString>>,
}

/// The letter a change shows, as git's `--name-status` writes it.
fn letter(status: GitStatus) -> &'static str {
    match status {
        GitStatus::Added => "A",
        GitStatus::Deleted => "D",
        GitStatus::Renamed => "R",
        GitStatus::Conflicted => "U",
        _ => "M",
    }
}

impl GitPanel {
    /// Asks the log for a page more, once at a time.
    fn more(&mut self, cx: &mut Context<Self>) {
        if self.more {
            return log::debug!("git panel: more commits are being read already");
        }
        (self.more, self.count) = (true, self.count + PAGE);
        log::info!("git panel: reads {} commits", self.count);
        self.read(cx);
        cx.notify();
    }

    /// Picks `commit`, or drops it when picked already, and reads its files off the main thread.
    fn pick(&mut self, commit: &Commit, cx: &mut Context<Self>) {
        let Some(repo) = self.current() else {
            return self.waits("Show commit");
        };
        if self
            .picked
            .as_ref()
            .is_some_and(|picked| picked.id == commit.id)
        {
            self.picked = None;
            return cx.notify();
        }
        let (id, parent) = (
            commit.id.clone(),
            commit.parents.first().map(|p| p.to_string()),
        );
        let short: String = id.chars().take(7).collect();
        log::info!("git panel: shows commit {short}");
        let (top, asked, from) = (repo.top.clone(), id.to_string(), parent.clone());
        let read =
            cx.background_spawn(async move { git::commit_files(&top, &asked, from.as_deref()) });
        self.picked = Some(Picked {
            id,
            parent,
            title: format!("{short} {}", commit.subject).into(),
            files: None,
        });
        self.picking = cx.spawn(async move |panel, cx| {
            let read = read.await;
            let listed = |panel: &mut Self, cx: &mut Context<Self>| {
                let Some(picked) = panel.picked.as_mut() else {
                    return;
                };
                picked.files = Some(read.map(Rc::new).map_err(|error| {
                    log::error!("git panel: a commit's files did not read: {error:#}");
                    format!("{error:#}").into()
                }));
                cx.notify();
            };
            panel.update(cx, listed).ok();
        });
        cx.notify();
    }

    /// Opens `change`'s diff in the picked commit; Open file there is the current file's.
    fn open_in_commit(&mut self, change: Change, cx: &mut Context<Self>) {
        let (Some(repo), Some(picked)) = (self.current(), self.picked.as_ref()) else {
            return self.waits("Commit diff");
        };
        let (top, id, parent) = (
            repo.top.clone(),
            picked.id.to_string(),
            picked.parent.clone(),
        );
        let title = picked.title.clone();
        let asked = change.clone();
        let read = cx.background_spawn(async move {
            let open = work_file(&top, &asked.path);
            (git::commit_diff(&top, &id, parent.as_deref(), &asked), open)
        });
        self.opening = cx.spawn(async move |panel, cx| {
            let (read, open) = read.await;
            let opened = |panel: &mut Self, cx: &mut Context<Self>| {
                let lines = match read {
                    Ok(Some(lines)) if lines.is_empty() => Err("et.git.no_line"),
                    Ok(Some(lines)) => Ok(Rc::new(lines)),
                    Ok(None) => Err("et.git.binary"),
                    Err(error) => {
                        log::error!("git panel: a commit's diff failed: {error:#}");
                        panel.error = Some(("et.git.diff_failed", format!("{error:#}").into()));
                        return cx.notify();
                    }
                };
                let (section, commit) = (ChangeSection::Staged, Some(title));
                let diff = Diff {
                    change,
                    section,
                    commit,
                    lines,
                    open,
                };
                panel.shows(diff, cx)
            };
            panel.update(cx, opened).ok();
        });
    }

    /// The commits, the picked one marked, and Load more while the last read filled its count.
    pub(super) fn commit_list(
        &self,
        commits: Rc<Vec<Commit>>,
        graph: Rc<Vec<GraphRow>>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        if commits.is_empty() {
            return None;
        }
        let full = commits.len() >= self.count || self.more;
        // Ely's list scrolls itself and needs a definite height: one row each.
        let rows = commits.len() as f32;
        let (pick, more) = (cx.entity(), cx.entity());
        let listed = commits.clone();
        let mut list = CommitList::new("git-commits", commits)
            .graph(graph)
            .on_pick(move |id, _, cx| {
                let Some(commit) = listed.iter().find(|commit| &commit.id == id) else {
                    return log::warn!("git panel: commit {id} is no longer listed");
                };
                let commit = commit.clone();
                pick.update(cx, |panel, cx| panel.pick(&commit, cx))
            });
        if let Some(picked) = &self.picked {
            list = list.selected(picked.id.clone());
        }
        let more = full.then(|| {
            Button::new("git-commits-more", text(cx, "et.git.load_more", &[]))
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .loading(self.more)
                .disabled(self.more)
                .on_click(move |_, _, cx| more.update(cx, |panel, cx| panel.more(cx)))
        });
        let height = cx.theme().control_height(ControlSize::Lg) * rows;
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().h(height).child(list))
                .children(more.map(|more| div().px_2().child(more))),
        )
    }

    /// The picked commit's files; a press on one opens its diff over it.
    pub(super) fn commit_dialog(&self, cx: &Context<Self>) -> Option<Dialog> {
        let picked = self.picked.as_ref()?;
        let close = cx.entity();
        let words = text(cx, "dialog.close", &[]);
        let dialog = Dialog::new("git-commit-files", picked.title.clone(), move |_, cx| {
            close.update(cx, |panel, cx| {
                log::debug!("git panel: the commit closes");
                panel.picked = None;
                cx.notify();
            })
        })
        .action(move |close| {
            Button::new("git-commit-files-close", words)
                .variant(ButtonVariant::Ghost)
                .on_click(move |_, window, cx| close(window, cx))
        });
        let files = match &picked.files {
            None => return Some(dialog.child(Caption::new(text(cx, "et.git.reading", &[])))),
            Some(Err(error)) => return Some(dialog.child(Caption::new(error.clone()))),
            Some(Ok(files)) if files.is_empty() => {
                return Some(dialog.child(Caption::new(text(cx, "et.git.no_files", &[]))));
            }
            Some(Ok(files)) => files.clone(),
        };
        let rows = files.iter().take(LISTED).enumerate().map(|(at, change)| {
            let open = cx.entity();
            let change = change.clone();
            ListItem::new(("git-commit-file", at), shown(&change.path))
                .detail(letter(change.status))
                .on_click(move |_, _, cx| {
                    let change = change.clone();
                    open.update(cx, |panel, cx| panel.open_in_commit(change, cx))
                })
        });
        Some(dialog.child(div().flex().flex_col().children(rows)))
    }
}
