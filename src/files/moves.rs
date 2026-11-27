//! A node dragged onto another in the tree moves there, once asked.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, bail};
use ely_gpui_component::lists::{DropAt, Tree};
use gpui::{Context, Entity, SharedString};

use super::Files;

mod rename;

/// A move the tree asks for: `from` becomes `to`, inside folder `into`, all within `root`.
#[derive(Clone, Debug, PartialEq)]
pub struct Moving {
    pub root: PathBuf,
    pub from: PathBuf,
    pub into: PathBuf,
    pub to: PathBuf,
}

/// Why a move is refused.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// A folder cannot hold itself.
    Inside,
    /// The folder lies outside the tree, through a link too.
    Outside,
    /// Something of that name lies there already.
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

/// Plans moving `from` into `into` by their names alone; none when it stays: the root, or its own folder.
pub fn plan(root: &Path, from: &Path, into: &Path) -> Result<Option<Moving>, Refusal> {
    let (Some(parent), Some(name)) = (from.parent(), from.file_name()) else {
        return Ok(None);
    };
    if from == root || into == parent {
        return Ok(None);
    }
    if !into.starts_with(root) {
        return Err(Refusal::Outside);
    }
    if into.starts_with(from) {
        return Err(Refusal::Inside);
    }
    Ok(Some(Moving {
        root: root.to_path_buf(),
        from: from.to_path_buf(),
        into: into.to_path_buf(),
        to: into.join(name),
    }))
}

/// Checks `moving` on disk, off the main thread: real folders, and the name free.
pub fn check(moving: &Moving) -> anyhow::Result<Option<Refusal>> {
    let real = |path: &Path| {
        fs::canonicalize(path).with_context(|| format!("resolving {}", path.display()))
    };
    let (root, into, from) = (
        real(&moving.root)?,
        real(&moving.into)?,
        real(&moving.from)?,
    );
    if !into.starts_with(&root) {
        return Ok(Some(Refusal::Outside));
    }
    if into.starts_with(&from) {
        return Ok(Some(Refusal::Inside));
    }
    match fs::symlink_metadata(&moving.to) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("reading {}", moving.to.display())),
        Ok(_) => Ok(Some(Refusal::Exists(moving.to.clone()))),
    }
}

/// Checks `moving` again, then renames it, never over a name there.
pub fn perform(moving: &Moving) -> anyhow::Result<()> {
    if let Some(refusal) = check(moving)? {
        bail!("{} cannot move: {refusal:?}", moving.from.display());
    }
    rename::fresh(&moving.from, &moving.to).with_context(|| {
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
        // Beside the root lies outside the tree.
        if target == self.root && at != DropAt::Inside {
            log::debug!("files: {} dropped beside the root stays", from.display());
            return;
        }
        let Some(into) = landing(&target, folder, at) else {
            log::warn!("files: {} has no folder to land in", target.display());
            return;
        };
        let planned = match plan(&self.root, &from, &into) {
            Ok(None) => {
                log::debug!("files: {} stays in {}", from.display(), into.display());
                return;
            }
            Ok(Some(moving)) => {
                log::info!(
                    "files: moving {} into {} asked",
                    from.display(),
                    into.display()
                );
                Ok(moving)
            }
            Err(why) => {
                log::info!(
                    "files: moving {} into {} refused: {why:?}",
                    from.display(),
                    into.display()
                );
                Err(why)
            }
        };
        cx.emit(Move(planned));
    }

    /// A tree key this tree lists, within its root, and whether a folder.
    pub fn known(&self, of: &str) -> Option<(PathBuf, bool)> {
        self.named(of)
            .filter(|(path, _)| path.starts_with(&self.root))
    }

    /// Reads the tree and its marks again at once, as after a move.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.read(cx);
        self.check(cx);
    }
}

#[cfg(test)]
mod tests;
