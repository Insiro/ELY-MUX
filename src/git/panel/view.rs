use std::path::Path;

use ely_gpui_component::{
    buttons::{Button, ButtonVariant, IconButton},
    feedback::Alert,
    git::{ChangeSection, Changed, ChangesList, CommitInput, DiffViewer},
    i18n::text,
    layout::ScrollArea,
    lists::GitStatus,
    overlays::{ConfirmDialog, Dialog},
    primitives::{IconName, Severity},
    theme::{ActiveTheme, ControlSize, TextSize},
    typography::Caption,
};
use gpui::{
    App, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, Styled, Window, div, prelude::FluentBuilder,
};

use super::{GitPanel, State, split::area_header};
use crate::git::{Change, Repo};

/// The most files a section lists: Ely's list draws every row, and each row costs every frame.
pub(super) const LISTED: usize = 500;

/// `path` as the panel shows it, one string to a path, on one line: as it is, or quoted as git quotes a name with control characters, quotes, backslashes or bytes not in UTF-8.
pub(super) fn shown(path: &Path) -> SharedString {
    // Git ends a folder with a slash, and no file shares a folder's name.
    let bytes = path.as_os_str().as_encoded_bytes();
    let bytes = bytes.strip_suffix(b"/").unwrap_or(bytes);
    let plain = |c: char| !c.is_control() && c != '"' && c != '\\';
    if let Ok(text) = std::str::from_utf8(bytes)
        && text.chars().all(plain)
    {
        return text.to_string().into();
    }
    let mut out = String::from("\"");
    let octal = |out: &mut String, byte: u8| out.push_str(&format!("\\{byte:03o}"));
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            match c {
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '"' | '\\' => out.extend(['\\', c]),
                c if c.is_control() => {
                    let mut bytes = [0; 4];
                    for byte in c.encode_utf8(&mut bytes).bytes() {
                        octal(&mut out, byte);
                    }
                }
                c => out.push(c),
            }
        }
        for &byte in chunk.invalid() {
            octal(&mut out, byte);
        }
    }
    out.push('"');
    out.into()
}

pub(super) fn is_folder(path: &Path) -> bool {
    path.as_os_str().as_encoded_bytes().ends_with(b"/")
}

/// Changes as the rows of Ely's list.
fn rows(changes: &[Change]) -> Vec<Changed> {
    let row = |change: &Change| Changed {
        path: shown(&change.path),
        status: change.status,
        lines: None,
    };
    changes.iter().take(LISTED).map(row).collect()
}

/// Listed and total changes, when the list leaves some out.
fn cut(repo: &Repo) -> Option<(usize, usize)> {
    let sections = [
        &repo.conflicted,
        &repo.staged,
        &repo.unstaged,
        &repo.untracked,
    ];
    let total: usize = sections.iter().map(|changes| changes.len()).sum();
    let listed: usize = sections
        .iter()
        .map(|changes| changes.len().min(LISTED))
        .sum();
    (listed < total).then_some((listed, total))
}

/// The key of what discarding `change` costs.
pub(super) fn loss(change: &Change, section: ChangeSection) -> &'static str {
    match (section, change.status) {
        (ChangeSection::Untracked, _) if is_folder(&change.path) => "et.git.loss_folder",
        (ChangeSection::Untracked, _) | (_, GitStatus::Added | GitStatus::Renamed) => {
            "et.git.loss_file"
        }
        _ => "et.git.loss_changes",
    }
}

/// HEAD's name: its branch, or its commit's short id while detached.
pub(super) fn head(repo: &Repo) -> (IconName, String) {
    match (&repo.branch, &repo.commit) {
        (Some(branch), _) => (IconName::GitBranch, branch.clone()),
        (None, Some(commit)) => (
            IconName::GitCommitHorizontal,
            commit.chars().take(7).collect(),
        ),
        (None, None) => (IconName::GitCommitHorizontal, "HEAD".into()),
    }
}

/// Ely's key for what a diff from `section` shows.
pub(super) fn compared(section: ChangeSection) -> &'static str {
    match section {
        ChangeSection::Conflicted => "git.changes.conflicted",
        ChangeSection::Staged => "git.changes.staged",
        ChangeSection::Unstaged => "git.changes.unstaged",
        ChangeSection::Untracked => "git.changes.untracked",
        ChangeSection::Ignored => "git.changes.ignored",
    }
}

/// A small heading, as the changes list draws its own.
pub(super) fn heading(words: SharedString, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .px_2()
        .py_1()
        .text_size(theme.text_size(TextSize::Xs))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.colors.fg_muted)
        .child(words)
}

impl GitPanel {
    /// The header's switch between a flat list and a folder tree.
    pub(super) fn tree_button(&self, cx: &Context<Self>) -> IconButton {
        let (icon, words) = match self.tree {
            true => (IconName::List, "et.git.as_list"),
            false => (IconName::Folder, "et.git.as_tree"),
        };
        let flip = cx.entity();
        IconButton::new("git-tree-toggle", icon)
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .tooltip(text(cx, words, &[]))
            .on_click(move |_, _, cx| flip.update(cx, |panel, cx| panel.flip_tree(cx)))
    }

    /// The open diff over the window, below the title bar.
    fn diff_dialog(&self, cx: &Context<Self>) -> Option<Dialog> {
        let diff = self.diff.as_ref()?;
        let path = shown(&diff.change.path);
        let (close, pick, open) = (cx.entity(), cx.entity(), cx.entity());
        let label = text(cx, "et.git.open_file", &[]);
        let title = (diff.commit.clone()).unwrap_or_else(|| text(cx, compared(diff.section), &[]));
        let dialog = Dialog::new("git-diff", title, move |_, cx| {
            close.update(cx, |panel, cx| {
                log::debug!("git panel: the diff closes");
                panel.diff = None;
                cx.notify();
            })
        })
        .fullscreen();
        let dialog = match diff.open.is_some() {
            true => dialog.action(move |_| {
                Button::new("git-diff-open", label)
                    .icon(IconName::FileText)
                    .on_click(move |_, _, cx| open.update(cx, |panel, cx| panel.open_file(cx)))
            }),
            false => dialog,
        };
        Some(match &diff.lines {
            Ok(lines) => dialog.child(
                DiffViewer::from_stretches("git-diff-lines", path, lines.clone())
                    .layout(self.layout)
                    .on_layout(move |layout, _, cx| {
                        pick.update(cx, |panel, cx| {
                            log::debug!("git panel: the diff lays out {layout:?}");
                            panel.layout = layout;
                            cx.notify();
                        })
                    }),
            ),
            Err(note) => dialog
                .child(div().font_weight(FontWeight::MEDIUM).child(path))
                .child(Caption::new(text(cx, note, &[]))),
        })
    }

    /// The question before a discard, which cannot be taken back.
    fn discard_dialog(&self, cx: &Context<Self>) -> Option<ConfirmDialog> {
        let discarding = self.discarding.clone()?;
        let (close, confirm) = (cx.entity(), cx.entity());
        let title = text(cx, "et.git.discard_title", &[("path", &discarding.name)]);
        let count = discarding.changes.len().to_string();
        let new = (discarding.changes.iter())
            .filter(|change| matches!(change.status, GitStatus::Added | GitStatus::Renamed))
            .count()
            .to_string();
        let cost = text(cx, discarding.cost, &[("count", &count), ("new", &new)]);
        let dialog = ConfirmDialog::new("git-discard", title, cost, {
            move |_, cx| {
                close.update(cx, |panel, cx| {
                    panel.discarding = None;
                    cx.notify();
                })
            }
        });
        let confirmed = move |_: &mut Window, cx: &mut App| {
            let discarding = discarding.clone();
            confirm.update(cx, |panel, cx| panel.discard(discarding, cx))
        };
        Some(
            dialog
                .confirm(text(cx, "et.git.discard", &[]))
                .destructive()
                .on_confirm(confirmed),
        )
    }
}

impl Render for GitPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().size_full().flex().flex_col().gap_2();
        let (repo, commits, graph) = match &self.state {
            State::Reading => return root,
            State::Outside => {
                return root.child(Caption::new(text(cx, "et.git.outside", &[])).px_2());
            }
            State::Failed(error) => {
                let failed = text(cx, "et.git.status_failed", &[]);
                let failed = Alert::new("git-failed", Severity::Danger, failed);
                return root.child(failed.body(error.clone()));
            }
            State::Read(repo, commits, graph) => (repo, commits.clone(), graph.clone()),
        };
        let (_, name) = head(repo);
        let branch = self.branch_row(repo, cx);
        let error = self.error.as_ref().map(|(what, said)| {
            let dismiss = cx.entity();
            Alert::new("git-error", Severity::Danger, text(cx, what, &[]))
                .body(said.clone())
                .on_dismiss(move |_, cx| {
                    dismiss.update(cx, |panel, cx| {
                        panel.error = None;
                        cx.notify();
                    })
                })
        });
        let (act, all, flip, commit) = (cx.entity(), cx.entity(), cx.entity(), cx.entity());
        let selected = (self.diff.as_ref())
            .filter(|diff| diff.commit.is_none())
            .map(|diff| (diff.section, shown(&diff.change.path)));
        let changes = match self.tree {
            true => self.grouped(repo, cx).into_any_element(),
            false => ChangesList::new("git-changes", rows(&repo.staged), rows(&repo.unstaged))
                .conflicted(rows(&repo.conflicted))
                .untracked(rows(&repo.untracked))
                .when_some(selected, |list, (section, path)| {
                    list.selected(section, path)
                })
                .on_action(move |row, section, action, _, cx| {
                    act.update(cx, |panel, cx| panel.row_action(row, section, action, cx))
                })
                .on_all(move |stage, _, cx| all.update(cx, |panel, cx| panel.all(stage, cx)))
                .into_any_element(),
        };
        let staged = repo.staged.len();
        let message = CommitInput::new("git-commit", &self.subject, &self.body, name, staged)
            .amend(self.amend)
            .on_amend(move |on, _, cx| flip.update(cx, |panel, cx| panel.set_amend(on, cx)))
            .on_commit(move |_, cx| commit.update(cx, |panel, cx| panel.commit(cx)));
        let recent = self.commit_list(commits, graph, cx);
        // Changes and commits share the height as the divider sets it.
        let share = self.share(cx);
        let listed = ScrollArea::new("git-changes-scroll")
            .vertical()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(cut(repo).map(|(listed, total)| {
                        let (listed, total) = (listed.to_string(), total.to_string());
                        let counts = [("listed", listed.as_str()), ("total", total.as_str())];
                        Caption::new(text(cx, "et.git.listed", &counts)).px_2()
                    }))
                    .child(changes),
            );
        let history = recent.map(|recent| {
            let list = ScrollArea::new("git-commits-scroll")
                .vertical()
                .flex_1()
                .min_h_0()
                .child(recent);
            self.split_area(true, 1.0 - share, self.commits_heading(repo, cx), list)
        });
        let grow = if history.is_some() { share } else { 1.0 };
        let total = repo.conflicted.len() + staged + repo.unstaged.len() + repo.untracked.len();
        let header = area_header(text(cx, "et.git.changes", &[]), Some(total), cx);
        let changes_area = self.split_area(false, grow, header, listed);
        let divider = history.is_some().then(|| self.divider(cx));
        root.on_drag_move(cx.listener(Self::on_split_move))
            .child(branch)
            .children(error)
            .children(self.merge_banner(repo, cx))
            .child(changes_area)
            .children(divider)
            .children(self.amend_warning(repo, cx))
            .child(message)
            .children(history)
            .children(self.commit_dialog(cx))
            .children(self.diff_dialog(cx))
            .children(self.discard_dialog(cx))
            .children(self.publish_dialog(cx))
            .children(self.picker(cx))
            .children(self.switch_dialog(cx))
            .children(self.undo_dialog(cx))
            .children(self.merge_dialogs(cx))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::{i18n, settings::Language};

    #[test]
    fn a_shown_path_is_one_line_and_one_to_a_path() {
        let show = |path: &str| shown(Path::new(path)).to_string();
        assert_eq!(show("src/main.rs"), "src/main.rs");
        assert_eq!(
            show("notes/"),
            "notes",
            "the list names a folder by its name"
        );
        assert_eq!(show("café/ü.txt"), "café/ü.txt");
        assert_eq!(show("line\nbreak"), "\"line\\nbreak\"");
        assert_eq!(show("a\"b\\c\td"), "\"a\\\"b\\\\c\\td\"");
        assert_eq!(show("bell\u{7}"), "\"bell\\007\"");
        assert_ne!(
            show("\"line\\nbreak\""),
            show("line\nbreak"),
            "a name that spells a quoting reads apart from the name quoted"
        );
        #[cfg(unix)]
        {
            use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
            let raw = Path::new(OsStr::from_bytes(b"bad\xff.txt"));
            assert_eq!(shown(raw).as_ref(), "\"bad\\377.txt\"");
            assert_ne!(shown(raw), shown(Path::new("bad\u{FFFD}.txt")));
        }
    }

    #[test]
    fn a_discard_says_what_it_costs() {
        let change = |path: &str, status| Change {
            path: path.into(),
            from: None,
            status,
        };
        let english = i18n::catalogs(Language::English);
        let loss = |change: &Change, section| english.text(loss(change, section), &[]).to_string();
        let untracked = ChangeSection::Untracked;
        let folder = change("notes/", GitStatus::Untracked);
        assert_eq!(loss(&folder, untracked), "Its untracked files are deleted.");
        assert_eq!(
            loss(&change("a.txt", GitStatus::Untracked), untracked),
            "It is deleted."
        );
        let intended = change("a.txt", GitStatus::Added);
        assert_eq!(loss(&intended, ChangeSection::Unstaged), "It is deleted.");
        let edited = change("a.txt", GitStatus::Modified);
        let lost = "Its unstaged changes are lost.";
        assert_eq!(loss(&edited, ChangeSection::Unstaged), lost);
    }

    #[test]
    fn a_long_section_lists_its_first_files_and_says_so() {
        let changes = |count: usize| -> Vec<Change> {
            let change = |n| Change {
                path: format!("f{n}.txt").into(),
                from: None,
                status: GitStatus::Modified,
            };
            (0..count).map(change).collect()
        };
        let mut repo = Repo {
            top: PathBuf::from("/r"),
            staged: changes(2),
            unstaged: changes(LISTED),
            ..Repo::default()
        };
        assert_eq!(cut(&repo), None);
        repo.unstaged = changes(LISTED + 100);
        assert_eq!(rows(&repo.unstaged).len(), LISTED);
        assert_eq!(cut(&repo), Some((LISTED + 2, LISTED + 102)));
    }

    #[test]
    fn head_reads_as_its_branch_or_its_commit() {
        let repo = |branch: Option<&str>| Repo {
            top: PathBuf::from("/r"),
            branch: branch.map(Into::into),
            commit: Some("1a2b3c4d5e6f".into()),
            ..Repo::default()
        };
        assert_eq!(
            head(&repo(Some("main"))),
            (IconName::GitBranch, "main".into())
        );
        let detached = (IconName::GitCommitHorizontal, "1a2b3c4".into());
        assert_eq!(head(&repo(None)), detached);
    }
}
