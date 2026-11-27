//! A node dragged onto another in the tree moves there, once asked.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, bail};
use ely_gpui_component::lists::{DropAt, Tree};
use gpui::{Context, Entity, SharedString};

use super::Files;

/// A move the tree asks for: `from` becomes `to`, inside folder `into`.
#[derive(Clone, Debug, PartialEq)]
pub struct Moving {
    pub from: PathBuf,
    pub into: PathBuf,
    pub to: PathBuf,
}

/// Why a move is refused before it is asked.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// The tree's root stays where it is.
    Root,
    /// The node lies in that folder already.
    Same,
    /// A folder cannot hold itself.
    Inside,
    /// The folder lies outside the tree.
    Outside,
    /// A name of that name lies there already.
    Exists(PathBuf),
}

/// A move asked of the workspace, or why it is refused.
pub struct Move(pub Result<Moving, Refusal>);

impl gpui::EventEmitter<Move> for Files {}

/// The folder a drop `at` target lands in: a folder's inside, else the target's own folder.
pub fn landing(target: &Path, folder: bool, at: DropAt) -> Option<PathBuf> {
    match at {
        DropAt::Inside if folder => Some(target.to_path_buf()),
        _ => target.parent().map(Path::to_path_buf),
    }
}

/// Plans moving `from` into `into`, all within `root`.
pub fn plan(root: &Path, from: &Path, into: &Path) -> Result<Moving, Refusal> {
    let (Some(parent), Some(name)) = (from.parent(), from.file_name()) else {
        return Err(Refusal::Root);
    };
    if from == root {
        return Err(Refusal::Root);
    }
    if !into.starts_with(root) {
        return Err(Refusal::Outside);
    }
    if into.starts_with(from) {
        return Err(Refusal::Inside);
    }
    if into == parent {
        return Err(Refusal::Same);
    }
    let to = into.join(name);
    if taken(&to) {
        return Err(Refusal::Exists(to));
    }
    Ok(Moving {
        from: from.to_path_buf(),
        into: into.to_path_buf(),
        to,
    })
}

/// Whether anything, a dangling link too, lies at `path`.
fn taken(path: &Path) -> bool {
    !matches!(fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

/// Renames `moving.from` to `moving.to`, never over a name there.
pub fn perform(moving: &Moving) -> anyhow::Result<()> {
    if taken(&moving.to) {
        bail!("{} exists already", moving.to.display());
    }
    fs::rename(&moving.from, &moving.to).with_context(|| {
        format!(
            "renaming {} to {}",
            moving.from.display(),
            moving.to.display()
        )
    })
}

/// `tree` hands its drops between rows to `files` as moves.
pub(super) fn hook(tree: Tree, files: Entity<Files>) -> Tree {
    tree.on_move(move |dragged, target, at, _, cx| {
        files.update(cx, |files, cx| files.drop_moved(dragged, target, at, cx))
    })
}

impl Files {
    /// The tree dropped key `dragged` `at` key `target`: a move is asked, or refused.
    pub(super) fn drop_moved(
        &mut self,
        dragged: &str,
        target: &SharedString,
        at: DropAt,
        cx: &mut Context<Self>,
    ) {
        let (Some((from, _)), Some((target, folder))) = (self.named(dragged), self.named(target))
        else {
            log::warn!("files: a move of {dragged} onto {target} names what is gone");
            return;
        };
        let Some(into) = landing(&target, folder, at) else {
            log::warn!("files: {} has no folder to land in", target.display());
            return;
        };
        let planned = plan(&self.root, &from, &into);
        match &planned {
            Err(Refusal::Same) => {
                log::info!(
                    "files: {} lies in {} already",
                    from.display(),
                    into.display()
                );
                return;
            }
            Err(why) => log::info!(
                "files: moving {} into {} refused: {why:?}",
                from.display(),
                into.display()
            ),
            Ok(_) => log::info!(
                "files: moving {} into {} asked",
                from.display(),
                into.display()
            ),
        }
        cx.emit(Move(planned));
    }

    /// Reads the tree and its marks again at once, as after a move.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.read(cx);
        self.check(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh tree under the temp dir, named `name`.
    fn tree(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("elyterminal-move-{name}-{}", std::process::id()));
        if dir.exists() {
            fs::remove_dir_all(&dir).expect("a stale test folder goes");
        }
        let root = dir.join("root");
        fs::create_dir_all(root.join("a/deep")).unwrap();
        fs::create_dir_all(root.join("b")).unwrap();
        fs::write(root.join("a/f.txt"), "f").unwrap();
        fs::write(root.join("b/f.txt"), "other").unwrap();
        fs::write(root.join("g.txt"), "g").unwrap();
        root
    }

    #[test]
    fn a_drop_lands_inside_a_folder_else_beside_its_target() {
        let root = tree("landing");
        let a = root.join("a");
        assert_eq!(landing(&a, true, DropAt::Inside), Some(a.clone()));
        assert_eq!(landing(&a, true, DropAt::Before), Some(root.clone()));
        assert_eq!(landing(&a, true, DropAt::After), Some(root.clone()));
        let f = a.join("f.txt");
        assert_eq!(landing(&f, false, DropAt::Inside), Some(a.clone()));
        assert_eq!(landing(&f, false, DropAt::After), Some(a));
    }

    #[test]
    fn a_move_is_planned_and_done() {
        let root = tree("planned");
        let from = root.join("g.txt");
        let moving = plan(&root, &from, &root.join("a")).expect("a move");
        assert_eq!(moving.to, root.join("a/g.txt"));
        perform(&moving).expect("renamed");
        assert!(!from.exists());
        assert_eq!(fs::read_to_string(root.join("a/g.txt")).unwrap(), "g");
        let folder = plan(&root, &root.join("a"), &root.join("b")).expect("a folder moves");
        perform(&folder).expect("renamed");
        assert!(root.join("b/a/deep").is_dir());
    }

    #[test]
    fn moves_that_would_break_or_overwrite_are_refused() {
        let root = tree("refused");
        let a = root.join("a");
        assert_eq!(plan(&root, &root, &a), Err(Refusal::Root));
        assert_eq!(plan(&root, &a.join("f.txt"), &a), Err(Refusal::Same));
        assert_eq!(plan(&root, &a, &a), Err(Refusal::Inside));
        assert_eq!(plan(&root, &a, &a.join("deep")), Err(Refusal::Inside));
        let outside = root.parent().unwrap();
        assert_eq!(plan(&root, &a, outside), Err(Refusal::Outside));
        let to = root.join("b/f.txt");
        assert_eq!(
            plan(&root, &a.join("f.txt"), &root.join("b")),
            Err(Refusal::Exists(to))
        );
        assert_eq!(fs::read_to_string(root.join("b/f.txt")).unwrap(), "other");
    }

    #[test]
    fn a_name_taken_after_the_plan_is_not_overwritten() {
        let root = tree("raced");
        let moving = plan(&root, &root.join("g.txt"), &root.join("b")).expect("a move");
        fs::write(root.join("b/g.txt"), "came").unwrap();
        assert!(perform(&moving).is_err());
        assert_eq!(fs::read_to_string(root.join("b/g.txt")).unwrap(), "came");
        assert!(root.join("g.txt").exists());
    }
}
