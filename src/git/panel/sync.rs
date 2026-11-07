//! The branch row's fetch, pull and push, run apart from the local actions' queue.

use std::path::{Path, PathBuf};

use ely_gpui_component::{
    buttons::{ButtonVariant, IconButton},
    editor::BranchIndicator,
    i18n::text,
    motion::Spinner,
    overlays::ConfirmDialog,
    primitives::IconName,
    theme::{ControlSize, IconSize},
};
use gpui::{
    App, AppContext, Context, Div, ParentElement, Styled, Window, div, prelude::FluentBuilder,
};

use super::{Acted, GitPanel, view::head};
use crate::git::{self, Repo};

/// A network call the row offers.
#[derive(Clone, Copy, Debug)]
pub(super) enum Remote {
    Fetch,
    Pull,
    Push,
}

impl GitPanel {
    /// Runs `work` at `top` off the main thread, one network call at a time; then a fresh read and word to other views.
    fn reach(
        &mut self,
        failed: &'static str,
        top: PathBuf,
        work: impl FnOnce(&Path) -> anyhow::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        (self.busy, self.error) = (true, None);
        self.syncing = cx.spawn(async move |panel, cx| {
            let done = cx.background_spawn(async move { work(&top) }).await;
            let reached = |panel: &mut Self, cx: &mut Context<Self>| {
                panel.busy = false;
                if let Err(error) = done {
                    let said = format!("{error:#}");
                    log::error!("git panel: {failed}: {said}");
                    panel.error = Some((git::failure(failed, &said), said.into()));
                }
                panel.read(cx);
                cx.emit(Acted);
                cx.notify();
            };
            panel.update(cx, reached).ok();
        });
        cx.notify();
    }

    /// What a row button asked; a push without upstream asks first to publish to origin.
    fn remote(&mut self, asked: Remote, cx: &mut Context<Self>) {
        let Some(repo) = self.current() else {
            return self.waits(&format!("{asked:?}"));
        };
        if self.busy {
            return log::info!(
                "git panel: {asked:?} waits for the last network call; nothing done"
            );
        }
        let (top, upstream, branch) =
            (repo.top.clone(), repo.upstream.clone(), repo.branch.clone());
        log::info!("git panel: {asked:?} in {}", top.display());
        match (asked, upstream, branch) {
            (Remote::Fetch, ..) => self.reach("et.git.fetch_failed", top, git::fetch, cx),
            (Remote::Pull, ..) => self.reach("et.git.pull_failed", top, git::pull, cx),
            (Remote::Push, Some(_), _) => self.reach("et.git.push_failed", top, git::push, cx),
            (Remote::Push, None, Some(branch)) => self.ask_publish(top, branch, cx),
            (Remote::Push, None, None) => log::warn!("git panel: a detached HEAD pushes nothing"),
        }
    }

    /// Asks to publish `branch` once origin is found; without it, says so.
    fn ask_publish(&mut self, top: PathBuf, branch: String, cx: &mut Context<Self>) {
        (self.busy, self.error) = (true, None);
        let found = cx.background_spawn({
            let top = top.clone();
            async move { git::has_origin(&top) }
        });
        self.syncing = cx.spawn(async move |panel, cx| {
            let found = found.await;
            let asked = |panel: &mut Self, cx: &mut Context<Self>| {
                panel.busy = false;
                match found {
                    Ok(true) => panel.publishing = Some(branch),
                    Ok(false) => {
                        let said = format!(
                            "git: {branch} has no upstream, and {} has no remote named origin",
                            top.display()
                        );
                        log::error!("git panel: {said}");
                        panel.error = Some(("et.git.no_origin", said.into()));
                    }
                    Err(error) => {
                        log::error!("git panel: remotes did not read: {error:#}");
                        panel.error = Some(("et.git.push_failed", format!("{error:#}").into()));
                    }
                }
                cx.notify();
            };
            panel.update(cx, asked).ok();
        });
        cx.notify();
    }

    fn publish(&mut self, branch: String, cx: &mut Context<Self>) {
        let Some(repo) = self.current() else {
            return self.waits(&format!("Push -u origin {branch}"));
        };
        log::info!("git panel: publishing {branch} to origin confirmed");
        let work = move |top: &Path| git::publish(top, &branch);
        self.reach("et.git.push_failed", repo.top.clone(), work, cx);
    }

    /// The branch, dirty and how far from its upstream, then the network buttons and the list's switch.
    pub(super) fn branch_row(&self, repo: &Repo, cx: &Context<Self>) -> Div {
        let (_, name) = head(repo);
        let dirty = [
            &repo.conflicted,
            &repo.staged,
            &repo.unstaged,
            &repo.untracked,
        ]
        .iter()
        .any(|changes| !changes.is_empty());
        let detached = repo.branch.is_none();
        let button = |asked: Remote, icon, words, off: bool| {
            let panel = cx.entity();
            IconButton::new(("git-remote", asked as usize), icon)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .disabled(self.busy || off)
                .tooltip(text(cx, words, &[]))
                .on_click(move |_, _, cx| panel.update(cx, |panel, cx| panel.remote(asked, cx)))
        };
        let (pick, tracked) = (cx.entity(), repo.upstream.is_some());
        let pull = if tracked {
            "et.git.pull"
        } else {
            "et.git.no_upstream"
        };
        let indicator = BranchIndicator::new("git-branch", name)
            .dirty(dirty)
            .sync(repo.ahead, repo.behind)
            .on_click(move |_, cx| pick.update(cx, |panel, cx| panel.list_branches(false, cx)));
        div()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .child(div().flex_1().min_w_0().overflow_hidden().child(indicator))
            .when(self.busy, |row| {
                row.child(Spinner::new("git-syncing").size(IconSize::Sm))
            })
            .child(button(
                Remote::Fetch,
                IconName::RefreshCw,
                "et.git.fetch",
                false,
            ))
            .child(button(Remote::Pull, IconName::ArrowDown, pull, !tracked))
            .child(button(
                Remote::Push,
                IconName::ArrowUp,
                "et.git.push",
                detached,
            ))
            .child(self.merge_button(repo, cx))
            .child(self.tree_button(cx))
    }

    /// The question before a branch without upstream goes to origin.
    pub(super) fn publish_dialog(&self, cx: &Context<Self>) -> Option<ConfirmDialog> {
        let branch = self.publishing.clone()?;
        let (close, confirm) = (cx.entity(), cx.entity());
        let named = [("branch", branch.as_str())];
        let title = text(cx, "et.git.publish_title", &named);
        let body = text(cx, "et.git.publish_body", &named);
        let dialog = ConfirmDialog::new("git-publish", title, body, move |_, cx| {
            close.update(cx, |panel, cx| {
                panel.publishing = None;
                cx.notify();
            })
        });
        let confirmed = move |_: &mut Window, cx: &mut App| {
            let branch = branch.clone();
            confirm.update(cx, |panel, cx| panel.publish(branch, cx))
        };
        Some(
            dialog
                .confirm(text(cx, "et.git.publish", &[]))
                .on_confirm(confirmed),
        )
    }
}
