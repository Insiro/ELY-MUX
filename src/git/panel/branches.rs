//! The branch picker: branches read as it opens, a switch or a new branch, asked first over uncommitted changes.

use std::{path::Path, rc::Rc};

use ely_gpui_component::{
    git::{Branch, BranchSelector},
    i18n::text,
    overlays::ConfirmDialog,
};
use gpui::{App, AppContext, Context, SharedString, Window};

use super::GitPanel;
use crate::git;

/// What the picker asked for.
#[derive(Clone, Debug)]
pub(super) enum Pick {
    Local(String),
    Remote(String),
    Create(String),
}

impl Pick {
    fn name(&self) -> &str {
        match self {
            Self::Local(name) | Self::Remote(name) | Self::Create(name) => name,
        }
    }
}

impl GitPanel {
    /// Reads the branches off the main thread, then opens the picker: to switch, or to merge one.
    pub(super) fn list_branches(&mut self, merge: bool, cx: &mut Context<Self>) {
        let Some(repo) = self.current() else {
            return self.waits("Branches");
        };
        let top = repo.top.clone();
        self.error = None;
        let read = cx.background_spawn(async move { git::branches(&top) });
        self.listing = cx.spawn(async move |panel, cx| {
            let read = read.await;
            let listed = |panel: &mut Self, cx: &mut Context<Self>| {
                match read {
                    Ok(branches) => {
                        log::debug!("git panel: {} branches listed", branches.len());
                        panel.branches = Some((Rc::new(branches), merge));
                    }
                    Err(error) => {
                        log::error!("git panel: branches did not read: {error:#}");
                        panel.error = Some(("et.git.branches_failed", format!("{error:#}").into()));
                    }
                }
                cx.notify();
            };
            panel.update(cx, listed).ok();
        });
    }

    /// A pick from the picker: asked first while changes are uncommitted.
    fn picked(&mut self, pick: Pick, cx: &mut Context<Self>) {
        let Some(repo) = self.current() else {
            return self.waits(&format!("Switch to {}", pick.name()));
        };
        if matches!(&pick, Pick::Local(name) if repo.branch.as_deref() == Some(name.as_str())) {
            return log::debug!("git panel: {} is checked out already", pick.name());
        }
        let changed = [&repo.conflicted, &repo.staged, &repo.unstaged]
            .iter()
            .any(|changes| !changes.is_empty());
        if changed {
            log::info!(
                "git panel: switch to {} asks over uncommitted changes",
                pick.name()
            );
            self.switching = Some(pick);
            return cx.notify();
        }
        self.switch(pick, cx);
    }

    fn switch(&mut self, pick: Pick, cx: &mut Context<Self>) {
        let Some(repo) = self.current() else {
            return self.waits(&format!("Switch to {}", pick.name()));
        };
        log::info!("git panel: {pick:?} in {}", repo.top.display());
        let work = move |top: &Path| match &pick {
            Pick::Local(name) => git::switch(top, name),
            Pick::Remote(name) => git::track_remote(top, name),
            Pick::Create(name) => git::create(top, name),
        };
        self.act(
            "et.git.switch_failed",
            repo.top.clone(),
            work,
            |_, _| {},
            cx,
        );
    }

    /// The picker over the window while its branches are read.
    pub(super) fn picker(&self, cx: &Context<Self>) -> Option<BranchSelector> {
        let (branches, merge) = self.branches.clone()?;
        let (close, picker, create) = (cx.entity(), cx.entity(), cx.entity());
        let remote: Vec<SharedString> = (branches.iter())
            .filter(|branch| branch.remote)
            .map(|branch| branch.name.clone())
            .collect();
        let shown = (branches.iter()).filter(|branch| !(merge && branch.current));
        let shown: Vec<Branch> = shown.cloned().collect();
        let selector = BranchSelector::new("git-branches", shown, move |_, cx| {
            close.update(cx, |panel, cx| {
                panel.branches = None;
                cx.notify();
            })
        });
        Some(
            selector
                .on_pick(move |name, _, cx| {
                    if merge {
                        let name = name.to_string();
                        return picker.update(cx, |panel, cx| panel.merge(name, cx));
                    }
                    let pick = match remote.contains(name) {
                        true => Pick::Remote(name.to_string()),
                        false => Pick::Local(name.to_string()),
                    };
                    picker.update(cx, |panel, cx| panel.picked(pick, cx))
                })
                .on_create(move |name, _, cx| {
                    if merge {
                        return log::info!("git panel: {name} is no branch to merge");
                    }
                    let pick = Pick::Create(name.to_string());
                    create.update(cx, |panel, cx| panel.picked(pick, cx))
                }),
        )
    }

    /// The question before a switch over uncommitted changes.
    pub(super) fn switch_dialog(&self, cx: &Context<Self>) -> Option<ConfirmDialog> {
        let pick = self.switching.clone()?;
        let (close, confirm) = (cx.entity(), cx.entity());
        let named = [("branch", pick.name())];
        let title = text(cx, "et.git.switch_title", &named);
        let body = text(cx, "et.git.switch_body", &named);
        let dialog = ConfirmDialog::new("git-switch", title, body, move |_, cx| {
            close.update(cx, |panel, cx| {
                panel.switching = None;
                cx.notify();
            })
        });
        let confirmed = move |_: &mut Window, cx: &mut App| {
            let pick = pick.clone();
            confirm.update(cx, |panel, cx| panel.switch(pick, cx))
        };
        Some(
            dialog
                .confirm(text(cx, "et.git.switch", &[]))
                .on_confirm(confirmed),
        )
    }
}
