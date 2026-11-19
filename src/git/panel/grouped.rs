use std::path::{Path, PathBuf};

use ely_gpui_component::{
    buttons::{ButtonVariant, IconButton},
    git::{ChangeAction, ChangeSection, GitStatusBadge},
    i18n::text,
    lists::GitStatus,
    primitives::{Disclosure, FocusRing, Icon, IconName},
    theme::{ActiveTheme, ControlSize, IconSize, Radius, TextSize},
    typography::{Ellipsis, tabular},
};
use gpui::{
    AnyElement, Context, Div, ElementId, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Role, SharedString, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, rems,
};

use crate::settings::{GitSection, SettingsStore};

use super::{
    Change, Discarding, GitPanel, Repo, listed,
    tree::{Item, Row, flat, rows},
    view::{LISTED, compared, shown},
};

/// What a row's button acts on: a file by its shown path, or every change under a folder.
#[derive(Clone)]
enum Target {
    File(SharedString),
    Folder(PathBuf),
}

/// The settings' name of `section`, which the panel lists apart.
fn fold_of(section: ChangeSection) -> GitSection {
    match section {
        ChangeSection::Conflicted => GitSection::Conflicted,
        ChangeSection::Staged => GitSection::Staged,
        ChangeSection::Unstaged | ChangeSection::Ignored => GitSection::Changes,
        ChangeSection::Untracked => GitSection::Untracked,
    }
}

/// Folds `section` in `folded`, or opens it; true when it opens.
fn flip(folded: &mut Vec<GitSection>, section: GitSection) -> bool {
    let open = folded.contains(&section);
    match open {
        true => folded.retain(|kept| *kept != section),
        false => folded.push(section),
    }
    open
}

fn id_of(name: String) -> ElementId {
    (ElementId::from("git-tree"), name).into()
}

/// The actions a section's rows offer, Ely's list's own.
fn actions(section: ChangeSection) -> Vec<(ChangeAction, IconName, &'static str)> {
    let changed = matches!(section, ChangeSection::Unstaged | ChangeSection::Untracked);
    let mut out = Vec::new();
    if changed {
        out.push((
            ChangeAction::Discard,
            IconName::RotateCcw,
            "git.changes.discard",
        ));
    }
    if section == ChangeSection::Staged {
        out.push((
            ChangeAction::Unstage,
            IconName::Minus,
            "git.changes.unstage",
        ));
    }
    if changed || section == ChangeSection::Conflicted {
        out.push((ChangeAction::Stage, IconName::Plus, "git.changes.stage"));
    }
    out
}

impl GitPanel {
    /// Opens or shuts the folder `key` in `section`.
    fn fold(&mut self, section: ChangeSection, key: SharedString, cx: &mut Context<Self>) {
        let shut = (compared(section), key);
        if !self.shut.remove(&shut) {
            log::debug!("git panel: {} shut in {section:?}", shut.1);
            self.shut.insert(shut);
        }
        cx.notify();
    }

    /// What a folder's row asked for every change under `folder` in `section`.
    fn folder_action(
        &mut self,
        folder: PathBuf,
        section: ChangeSection,
        action: ChangeAction,
        cx: &mut Context<Self>,
    ) {
        let shown = shown(&folder);
        let Some(repo) = self.current() else {
            return self.waits(&format!("{action:?} {shown}/"));
        };
        let changes: Vec<Change> = listed(repo, section)
            .iter()
            .filter(|change| change.path.starts_with(&folder))
            .cloned()
            .collect();
        if changes.is_empty() {
            log::warn!("git panel: {shown}/ holds nothing in {section:?}");
            return;
        }
        let top = repo.top.clone();
        let files = changes.len();
        log::debug!("git panel: {action:?} {shown}/ in {section:?}, {files} files");
        match action {
            ChangeAction::Stage if section == ChangeSection::Conflicted => {
                self.resolve(changes, cx)
            }
            ChangeAction::Stage => {
                let work = move |top: &Path| crate::git::stage(top, &changes);
                self.act("et.git.stage_failed", top, work, |_, _| {}, cx)
            }
            ChangeAction::Unstage => {
                let work = move |top: &Path| crate::git::unstage(top, &changes);
                self.act("et.git.unstage_failed", top, work, |_, _| {}, cx)
            }
            ChangeAction::Discard => {
                let deleted = |change: &Change| {
                    matches!(change.status, GitStatus::Added | GitStatus::Renamed)
                };
                let cost = match section {
                    ChangeSection::Untracked => "et.git.loss_folder",
                    _ if changes.iter().any(deleted) => "et.git.loss_under_new",
                    _ => "et.git.loss_under",
                };
                let name = format!("{shown}/").into();
                self.discarding = Some(Discarding {
                    changes,
                    section,
                    name,
                    cost,
                });
                cx.notify();
            }
            ChangeAction::Open => log::warn!("git panel: a folder opens no diff"),
        }
    }

    /// One action's button on a row.
    fn button(
        &self,
        id: String,
        (action, icon, words): (ChangeAction, IconName, &'static str),
        target: Target,
        section: ChangeSection,
        cx: &Context<Self>,
    ) -> IconButton {
        let panel = cx.entity();
        IconButton::new(id_of(id), icon)
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .tooltip(text(cx, words, &[]))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                panel.update(cx, |panel, cx| match &target {
                    Target::File(row) => panel.row_action(row, section, action, cx),
                    Target::Folder(folder) => {
                        panel.folder_action(folder.clone(), section, action, cx)
                    }
                })
            })
    }

    /// A row of the tree, in the look of Ely's changes list.
    fn tree_row(
        &self,
        row: Row,
        changes: &[Change],
        section: ChangeSection,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let colors = theme.colors.clone();
        let base = |id: String| {
            div()
                .id(id_of(id))
                .role(Role::ListItem)
                .tab_index(0)
                .border_1()
                .border_color(gpui::transparent_black())
                .focus_ring(cx)
                .flex()
                .items_center()
                .gap_2()
                .pl(rems(0.5 + 0.75 * row.depth as f32))
                .pr_2()
                .py_1()
                .rounded(theme.radius(Radius::Sm))
                .cursor_pointer()
                .hover(|row| row.bg(colors.hover))
        };
        let buttons = |target: Target, cx: &Context<Self>| {
            let at = |action: ChangeAction| match &target {
                Target::File(path) => format!("{action:?}-{section:?}-file-{path}"),
                Target::Folder(path) => format!("{action:?}-{section:?}-dir-{}", shown(path)),
            };
            let open = (ChangeAction::Open, IconName::FileText, "git.changes.open");
            let open = matches!(target, Target::File(_)).then_some(open);
            let made = open
                .into_iter()
                .chain(actions(section))
                .map(|act| self.button(at(act.0), act, target.clone(), section, cx));
            div().flex_none().flex().children(made.collect::<Vec<_>>())
        };
        match row.item {
            Item::Folder {
                path,
                key,
                name,
                open,
                count,
            } => {
                let fold = cx.entity();
                let shut = key.clone();
                base(format!("dir-{section:?}-{key}"))
                    .aria_label(name.clone())
                    .aria_expanded(open)
                    .on_click(move |_, _, cx| {
                        fold.update(cx, |panel, cx| panel.fold(section, shut.clone(), cx))
                    })
                    .child(Disclosure::new(
                        id_of(format!("fold-{section:?}-{key}")),
                        open,
                    ))
                    .child(
                        Icon::new(if open {
                            IconName::FolderOpen
                        } else {
                            IconName::Folder
                        })
                        .size(IconSize::Sm)
                        .color(colors.fg_muted),
                    )
                    .child(div().flex_1().min_w_0().child(Ellipsis::new(name)))
                    .child(
                        tabular(div().flex_none().text_color(colors.fg_subtle))
                            .child(count.to_string()),
                    )
                    .child(buttons(Target::Folder(path), cx))
                    .into_any_element()
            }
            Item::File { at, name, folder } => {
                let change = &changes[at];
                let path = shown(&change.path);
                let picked = (self.diff.as_ref()).is_some_and(|diff| {
                    diff.commit.is_none()
                        && diff.section == section
                        && shown(&diff.change.path) == path
                });
                let (open, row) = (cx.entity(), path.clone());
                base(format!("file-{section:?}-{path}"))
                    .aria_label(path.clone())
                    .aria_selected(picked)
                    .when(picked, |row| row.bg(colors.selection))
                    .on_click(move |_, _, cx| {
                        open.update(cx, |panel, cx| {
                            panel.row_action(&row, section, ChangeAction::Open, cx)
                        })
                    })
                    .child(GitStatusBadge::new(
                        id_of(format!("status-{section:?}-{path}")),
                        change.status,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .text_color(colors.fg)
                                    .when(change.status == GitStatus::Deleted, |name| {
                                        name.line_through()
                                    })
                                    .child(Ellipsis::new(name)),
                            )
                            .when(!folder.is_empty(), |line| {
                                line.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(colors.fg_subtle)
                                        .child(Ellipsis::new(folder)),
                                )
                            }),
                    )
                    .child(buttons(Target::File(path), cx))
                    .into_any_element()
            }
        }
    }

    /// A section's heading, its count and its all-at-once button, then its tree.
    fn tree_section(
        &self,
        section: ChangeSection,
        changes: &[Change],
        cx: &Context<Self>,
    ) -> Option<Div> {
        let changes = &changes[..changes.len().min(LISTED)];
        if changes.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let all = match section {
            ChangeSection::Staged => Some((IconName::Minus, "git.changes.unstage_all", false)),
            ChangeSection::Unstaged => Some((IconName::Plus, "git.changes.stage_all", true)),
            _ => None,
        };
        let button = all.map(|(icon, words, stage)| {
            let panel = cx.entity();
            IconButton::new(id_of(format!("all-{section:?}")), icon)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .tooltip(text(cx, words, &[]))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    panel.update(cx, |panel, cx| panel.all(stage, cx))
                })
        });
        let folded = fold_of(section);
        let open = !SettingsStore::get(cx).git_folded.contains(&folded);
        let fold = cx.entity();
        let heading = div()
            .id(id_of(format!("head-{section:?}")))
            .role(Role::Button)
            .aria_expanded(open)
            .tab_index(0)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_ring(cx)
            .rounded(theme.radius(Radius::Sm))
            .cursor_pointer()
            .hover(|row| row.bg(theme.colors.hover))
            .on_click(move |_, _, cx| fold.update(cx, |panel, cx| panel.fold_section(folded, cx)))
            .child(Disclosure::new(
                id_of(format!("head-fold-{section:?}")),
                open,
            ))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .text_size(theme.text_size(TextSize::Xs))
            .text_color(theme.colors.fg_muted)
            .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(text(
                cx,
                compared(section),
                &[],
            )))
            .child(tabular(div()).child(changes.len().to_string()))
            .children(button);
        let shut = |key: &SharedString| self.shut.contains(&(compared(section), key.clone()));
        let rows = match (open, self.tree) {
            (false, _) => Vec::new(),
            (true, true) => rows(changes, shut),
            (true, false) => flat(changes),
        };
        let rows: Vec<AnyElement> = (rows.into_iter())
            .map(|row| self.tree_row(row, changes, section, cx))
            .collect();
        Some(div().flex().flex_col().child(heading).children(rows))
    }

    /// Folds or opens `section` to its heading, and keeps the choice.
    fn fold_section(&mut self, section: GitSection, cx: &mut Context<Self>) {
        let mut open = false;
        let kept = SettingsStore::update(cx, |settings| {
            open = flip(&mut settings.git_folded, section)
        });
        match kept {
            Ok(()) => log::info!(
                "git panel: {section:?} {}",
                if open { "opens" } else { "folds" }
            ),
            Err(error) => log::error!("git panel: git_folded did not save: {error:#}"),
        }
        cx.notify();
    }

    /// Each section's changes, flat or grouped by folder.
    pub(super) fn grouped(&self, repo: &Repo, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let sections = [
            (ChangeSection::Conflicted, &repo.conflicted),
            (ChangeSection::Staged, &repo.staged),
            (ChangeSection::Unstaged, &repo.unstaged),
            (ChangeSection::Untracked, &repo.untracked),
        ];
        let drawn = sections
            .into_iter()
            .filter_map(|(section, changes)| self.tree_section(section, changes, cx));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(theme.text_size(TextSize::Sm))
            .children(drawn.collect::<Vec<_>>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_section_folds_and_opens_again() {
        let mut folded = vec![GitSection::Staged];
        assert!(!flip(&mut folded, GitSection::Untracked), "it folds");
        assert_eq!(folded, [GitSection::Staged, GitSection::Untracked]);
        assert!(flip(&mut folded, GitSection::Staged), "it opens");
        assert_eq!(folded, [GitSection::Untracked]);
        let mut twice = vec![GitSection::Changes, GitSection::Changes];
        assert!(flip(&mut twice, GitSection::Changes));
        assert!(twice.is_empty(), "a name written twice opens at once");
    }

    #[test]
    fn each_listed_section_folds_by_its_own_name() {
        let names = [
            ChangeSection::Conflicted,
            ChangeSection::Staged,
            ChangeSection::Unstaged,
            ChangeSection::Untracked,
        ]
        .map(fold_of);
        let all = [
            GitSection::Conflicted,
            GitSection::Staged,
            GitSection::Changes,
            GitSection::Untracked,
        ];
        assert_eq!(names, all);
    }
}
