//! A merge: started, read while it waits on conflicts, aborted or concluded.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};

use super::{git, path_of, run, said};

/// One `rev-parse` for MERGE_HEAD's and MERGE_MSG's paths, worktree-safe, and whether HEAD has a parent.
fn state_files(top: &Path) -> anyhow::Result<(PathBuf, PathBuf, bool)> {
    // `--revs-only` drops a parent that does not exist, a root's or an unborn HEAD's.
    let args = [
        "rev-parse",
        "--git-path",
        "MERGE_HEAD",
        "--git-path",
        "MERGE_MSG",
        "--revs-only",
        "HEAD^",
    ];
    let out = run(top, &args, &[])?;
    let mut lines = out
        .split(|&byte| byte == b'\n')
        .filter(|line| !line.is_empty());
    let mut next = || -> anyhow::Result<PathBuf> {
        let line = lines.next();
        let line = line.context("git: rev-parse --git-path printed too little")?;
        Ok(top.join(path_of(line)?))
    };
    let (head, message) = (next()?, next()?);
    Ok((head, message, lines.next().is_some()))
}

/// What `MERGE_MSG`'s first line names, as git writes `Merge branch 'feat'`.
fn named(message: &str) -> Option<String> {
    let first = message.lines().next()?;
    let (_, rest) = first.split_once('\'')?;
    let (name, _) = rest.split_once('\'')?;
    (!name.is_empty()).then(|| name.to_string())
}

/// A merge in progress: what it merges, its branch or else its commit's short id, and its message's first line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Merging {
    pub name: String,
    pub subject: String,
}

/// The merge in progress at `top`; none while no merge waits.
pub fn merging(top: &Path) -> anyhow::Result<Option<Merging>> {
    Ok(head_state(top)?.1)
}

/// Whether HEAD has a parent, so an undo leaves a commit, and the merge in progress.
pub fn head_state(top: &Path) -> anyhow::Result<(bool, Option<Merging>)> {
    let (head, message, parent) = state_files(top)?;
    let head = match std::fs::read_to_string(&head) {
        Ok(head) => head,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((parent, None)),
        Err(error) => bail!("git: {} did not read: {error}", head.display()),
    };
    let message = match std::fs::read_to_string(&message) {
        Ok(message) => message,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => bail!("git: {} did not read: {error}", message.display()),
    };
    let name = named(&message).unwrap_or_else(|| head.trim().chars().take(7).collect());
    let subject = message.lines().next().unwrap_or_default().to_string();
    Ok((parent, Some(Merging { name, subject })))
}

/// Merges `branch` into HEAD; gives whether it stopped on conflicts, which is no failure.
pub fn merge(top: &Path, branch: &str) -> anyhow::Result<bool> {
    let output = git(top, &["merge", "--no-edit", branch], &[])?;
    if output.status.success() {
        log::info!("git: merged {branch} in {}", top.display());
        return Ok(false);
    }
    if merging(top)?.is_some() {
        log::info!(
            "git: merging {branch} in {} stopped on conflicts",
            top.display()
        );
        return Ok(true);
    }
    bail!(
        "git: `git merge {branch}` failed in {}: {}",
        top.display(),
        said(&output)
    )
}

pub fn abort_merge(top: &Path) -> anyhow::Result<()> {
    run(top, &["merge", "--abort"], &[])?;
    log::info!("git: aborted the merge in {}", top.display());
    Ok(())
}

/// Commits a merge with the message git prepared.
pub fn conclude(top: &Path) -> anyhow::Result<()> {
    run(top, &["commit", "-q", "--no-edit"], &[])?;
    log::info!("git: concluded the merge in {}", top.display());
    Ok(())
}

/// Whether `text` holds a conflict marker at a line's start.
fn marked(text: &[u8]) -> bool {
    text.split(|&byte| byte == b'\n')
        .any(|line| line.starts_with(b"<<<<<<< ") || line.starts_with(b">>>>>>> "))
}

/// The files of `paths`, from `top`, that still hold conflict markers; a gone file holds none.
pub fn with_markers(top: &Path, paths: &[PathBuf]) -> anyhow::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for path in paths {
        let full = top.join(path);
        match std::fs::read(&full) {
            Ok(text) if marked(&text) => found.push(path.clone()),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => bail!("git: {} did not read: {error}", full.display()),
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_merge_message_names_its_branch_and_markers_start_lines() {
        assert_eq!(
            named("Merge branch 'feat'\n\n# Conflicts:"),
            Some("feat".into())
        );
        let remote = "Merge remote-tracking branch 'origin/x' into main";
        assert_eq!(named(remote), Some("origin/x".into()));
        assert_eq!(named("Merged"), None);
        assert!(marked(b"a\n<<<<<<< HEAD\nb\n=======\nc\n>>>>>>> feat\n"));
        assert!(!marked(b"say <<<<<<< here\n"));
    }
}
