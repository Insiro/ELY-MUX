//! A merge picked, waited on through its conflicts, aborted or committed; and the commit itself.

use std::path::Path;

use ely_gpui_component::{
    buttons::{Button, ButtonVariant, IconButton},
    feedback::Alert,
    i18n::text,
    overlays::ConfirmDialog,
    primitives::{IconName, Severity},
    theme::ControlSize,
};
use gpui::{App, AppContext, Context, Div, ParentElement, Styled, Window, div};

use super::GitPanel;
use crate::git::{self, Change, Repo};

impl GitPanel {
    /// Commits what is staged with the typed message; on success the fields that still hold it empty.
    pub(super) fn commit(&mut self, cx: &mut Context<Self>) {
        let Some(repo) = self.current() else {
            return self.waits("Commit");
        };
        // A commit behind a pull would land on what the pull brought.
        if self.busy_here() {
            let said = format!(
                "git: no commit in {} while a network call runs",
                repo.top.display()
            );
            log::info!("git panel: {said}");
            self.error = Some(("et.git.busy", said.into()));
            return cx.notify();
        }
        let top = repo.top.clone();
        let subject = self.subject.read(cx).text().to_string();
        let body = self.body.read(cx).text().to_string();
        let message = match body.trim() {
            "" => subject.trim().to_string(),
            body => format!("{}\n\n{body}", subject.trim()),
        };
        let amend = self.amend;
        // A merge whose fields still hold what was put there commits git's own message.
        let untouched = self.prefilled.as_ref() == Some(&(subject.clone(), body.clone()));
        let conclude = repo.merging.is_some() && untouched && !amend;
        let work = move |top: &Path| match conclude {
            true => git::conclude(top),
            false => git::commit(top, &message, amend),
        };
        let committed = top.clone();
        // A draft typed, or a box ticked, while it ran stays, as does all while a folder reads or in another repository.
        let then = move |panel: &mut Self, cx: &mut Context<Self>| {
            if panel.current().is_none_or(|repo| repo.top != committed) {
                return;
            }
            for (input, text) in [(&panel.subject, subject), (&panel.body, body)] {
                if input.read(cx).text() == text {
                    input.update(cx, |input, cx| input.set_text("", cx));
                }
            }
            if panel.amend == amend {
                panel.amend = false;
            }
            panel.prefilled = None;
        };
        self.act("et.git.commit_failed", top, work, then, cx);
    }

    /// Puts the merge's own subject in empty fields once, so a commit untouched takes git's message.
    pub(super) fn merge_prefill(&mut self, cx: &mut Context<Self>) {
        let Some(merging) = self.current().and_then(|repo| repo.merging.clone()) else {
            return;
        };
        if self.prefilled.is_none() && self.fill(&merging.subject, "", cx) {
            log::debug!(
                "git panel: the commit box holds {}'s merge message",
                merging.name
            );
            self.prefilled = Some((merging.subject, String::new()));
        }
    }

    /// Merges `branch` through the queue; changes not committed refuse it first.
    pub(super) fn merge(&mut self, branch: String, cx: &mut Context<Self>) {
        let Some(repo) = self.current() else {
            return self.waits(&format!("Merge {branch}"));
        };
        let dirty = [&repo.conflicted, &repo.staged, &repo.unstaged]
            .iter()
            .any(|changes| !changes.is_empty());
        if dirty {
            let said = format!("git: {branch} is not merged: commit or stash the changes first");
            log::warn!("git panel: {said}");
            self.error = Some(("et.git.merge_dirty", said.into()));
            return cx.notify();
        }
        log::info!("git panel: merging {branch} in {}", repo.top.display());
        let work = move |top: &Path| git::merge(top, &branch).map(|_| ());
        self.act("et.git.merge_failed", repo.top.clone(), work, |_, _| {}, cx);
    }

    fn abort(&mut self, cx: &mut Context<Self>) {
        let Some(repo) = self.current() else {
            return self.waits("Abort merge");
        };
        log::info!("git panel: aborting the merge confirmed");
        // The merge's message leaves the fields unless edited.
        let then = |panel: &mut Self, cx: &mut Context<Self>| panel.unfill(cx);
        self.act(
            "et.git.abort_failed",
            repo.top.clone(),
            git::abort_merge,
            then,
            cx,
        );
    }

    /// Stages conflicted files as resolved, asking first for any that still hold markers.
    pub(super) fn resolve(&mut self, changes: Vec<Change>, cx: &mut Context<Self>) {
        let Some(repo) = self.current() else {
            return self.waits("Stage resolved");
        };
        let (top, paths) = (repo.top.clone(), changes.iter().map(|c| c.path.clone()));
        let paths: Vec<_> = paths.collect();
        let found = cx.background_spawn({
            let top = top.clone();
            async move { git::with_markers(&top, &paths) }
        });
        log::debug!(
            "git panel: checking {} files for conflict markers",
            changes.len()
        );
        self.checking = cx.spawn(async move |panel, cx| {
            let found = found.await;
            let checked = |panel: &mut Self, cx: &mut Context<Self>| match found {
                _ if !panel.shows_top(&top) => {
                    log::info!(
                        "git panel: {} is no longer shown; nothing staged",
                        top.display()
                    )
                }
                Ok(marked) if marked.is_empty() => panel.stage_resolved(changes, cx),
                Ok(marked) => {
                    log::info!(
                        "git panel: {} files still hold conflict markers",
                        marked.len()
                    );
                    panel.resolving = Some((changes, marked.len()));
                    cx.notify();
                }
                Err(error) => {
                    log::error!("git panel: conflict markers did not read: {error:#}");
                    panel.error = Some(("et.git.stage_failed", format!("{error:#}").into()));
                    cx.notify();
                }
            };
            panel.update(cx, checked).ok();
        });
    }

    fn stage_resolved(&mut self, changes: Vec<Change>, cx: &mut Context<Self>) {
        let Some(repo) = self.current() else {
            return self.waits("Stage resolved");
        };
        let work = move |top: &Path| git::stage(top, &changes);
        self.act("et.git.stage_failed", repo.top.clone(), work, |_, _| {}, cx);
    }

    /// The branch row's button that picks a branch to merge.
    pub(super) fn merge_button(&self, repo: &Repo, cx: &Context<Self>) -> IconButton {
        let pick = cx.entity();
        IconButton::new("git-merge", IconName::GitMerge)
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .disabled(repo.merging.is_some())
            .tooltip(text(cx, "et.git.merge", &[]))
            .on_click(move |_, _, cx| pick.update(cx, |panel, cx| panel.list_branches(true, cx)))
    }

    /// The merge waiting: its conflicts or that it is ready, then Abort, and Stage resolved while conflicts remain, on a row of their own.
    pub(super) fn merge_banner(&self, repo: &Repo, cx: &Context<Self>) -> Option<Div> {
        let merging = repo.merging.as_ref()?;
        let title = text(cx, "et.git.merging", &[("branch", &merging.name)]);
        let count = repo.conflicted.len().to_string();
        let body = match repo.conflicted.len() {
            0 => text(cx, "et.git.merge_ready", &[]),
            1 => text(cx, "et.git.merge_conflict", &[]),
            _ => text(cx, "et.git.merge_conflicts", &[("count", &count)]),
        };
        let ask = cx.entity();
        let abort = Button::new("git-merge-abort", text(cx, "et.git.abort", &[]))
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .on_click(move |_, _, cx| {
                ask.update(cx, |panel, cx| {
                    panel.aborting = true;
                    cx.notify();
                })
            });
        let (stage, conflicted) = (cx.entity(), repo.conflicted.clone());
        let resolved = (!conflicted.is_empty()).then(|| {
            Button::new("git-merge-resolved", text(cx, "et.git.stage_resolved", &[]))
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .on_click(move |_, _, cx| {
                    let changes = conflicted.clone();
                    stage.update(cx, |panel, cx| panel.resolve(changes, cx))
                })
        });
        let alert = Alert::new("git-merging", Severity::Warning, title).body(body);
        let buttons = div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_1()
            .px_2()
            .child(abort)
            .children(resolved);
        Some(div().flex().flex_col().gap_1().child(alert).child(buttons))
    }

    /// The questions before an abort, and before staging files that still hold markers.
    pub(super) fn merge_dialogs(&self, cx: &Context<Self>) -> Vec<ConfirmDialog> {
        let mut dialogs = Vec::new();
        if self.aborting {
            let (close, confirm) = (cx.entity(), cx.entity());
            let title = text(cx, "et.git.abort_title", &[]);
            let body = text(cx, "et.git.abort_body", &[]);
            let dialog = ConfirmDialog::new("git-abort", title, body, move |_, cx| {
                close.update(cx, |panel, cx| {
                    panel.aborting = false;
                    cx.notify();
                })
            });
            let confirmed =
                move |_: &mut Window, cx: &mut App| confirm.update(cx, |panel, cx| panel.abort(cx));
            let confirm = text(cx, "et.git.abort", &[]);
            dialogs.push(dialog.confirm(confirm).destructive().on_confirm(confirmed));
        }
        if let Some((changes, marked)) = self.resolving.clone() {
            let (close, confirm) = (cx.entity(), cx.entity());
            let count = marked.to_string();
            let title = text(cx, "et.git.markers_title", &[("count", &count)]);
            let body = text(cx, "et.git.markers_body", &[]);
            let dialog = ConfirmDialog::new("git-markers", title, body, move |_, cx| {
                close.update(cx, |panel, cx| {
                    panel.resolving = None;
                    cx.notify();
                })
            });
            let confirmed = move |_: &mut Window, cx: &mut App| {
                let changes = changes.clone();
                confirm.update(cx, |panel, cx| panel.stage_resolved(changes, cx))
            };
            let confirm = text(cx, "et.git.stage_anyway", &[]);
            dialogs.push(dialog.confirm(confirm).destructive().on_confirm(confirmed));
        }
        dialogs
    }
}
