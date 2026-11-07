//! Branches listed, switched to and made.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, ensure};
use ely_gpui_component::git::Branch;

use super::{git, run, said, worktrees};

/// Why a switch is refused before git runs, so the panel names it.
#[derive(Debug)]
pub enum Refused {
    /// The branch is checked out in the worktree at this path.
    Held(String, PathBuf),
    /// Git refuses this as a branch name.
    Invalid(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Held(branch, path) => {
                write!(f, "git: {branch} is checked out in {}", path.display())
            }
            Self::Invalid(name) => write!(f, "git: {name:?} is no valid branch name"),
        }
    }
}

impl std::error::Error for Refused {}

impl Refused {
    /// The key that names it.
    pub fn key(&self) -> &'static str {
        match self {
            Self::Held(..) => "et.git.branch_in_worktree",
            Self::Invalid(_) => "et.git.bad_branch",
        }
    }
}

/// `ahead 1, behind 2` of `%(upstream:track,nobracket)`; `gone` and none are even.
fn track(text: &str) -> anyhow::Result<(usize, usize)> {
    let (mut ahead, mut behind) = (0, 0);
    for part in text
        .split(", ")
        .filter(|part| !part.is_empty() && *part != "gone")
    {
        let count = |count: &str| {
            count
                .parse()
                .with_context(|| format!("git: branch distance {text:?} is malformed"))
        };
        match part.split_once(' ') {
            Some(("ahead", n)) => ahead = count(n)?,
            Some(("behind", n)) => behind = count(n)?,
            _ => anyhow::bail!("git: branch distance {text:?} is malformed"),
        }
    }
    Ok((ahead, behind))
}

/// Lines of `for-each-ref`'s format into branches; a remote's HEAD is no branch.
fn parse(out: &str) -> anyhow::Result<Vec<Branch>> {
    let mut branches = Vec::new();
    for line in out.lines().filter(|line| !line.is_empty()) {
        let fields: Vec<&str> = line.split('\0').collect();
        let [refname, head, tracked, subject, when] = fields[..] else {
            anyhow::bail!("git: branch record {line:?} is malformed");
        };
        let (name, remote) = match refname.strip_prefix("refs/heads/") {
            Some(name) => (name, false),
            None => match refname.strip_prefix("refs/remotes/") {
                Some(name) if !name.ends_with("/HEAD") => (name, true),
                Some(_) => continue,
                None => anyhow::bail!("git: {refname} is no branch"),
            },
        };
        let (ahead, behind) = track(tracked)?;
        branches.push(Branch {
            name: name.to_string().into(),
            remote,
            current: head == "*",
            ahead,
            behind,
            subject: subject.to_string().into(),
            when: when.to_string().into(),
        });
    }
    Ok(branches)
}

/// The local and remote branches of the repository at `top`.
pub fn branches(top: &Path) -> anyhow::Result<Vec<Branch>> {
    let format = "--format=%(refname)%00%(HEAD)%00%(upstream:track,nobracket)%00%(contents:subject)%00%(committerdate:relative)";
    let args = ["for-each-ref", format, "refs/heads", "refs/remotes"];
    let out = run(top, &args, &[])?;
    parse(&String::from_utf8_lossy(&out))
}

/// The other worktree that has `branch` checked out, if any.
fn held(top: &Path, branch: &str) -> anyhow::Result<Option<PathBuf>> {
    let Some(trees) = worktrees(top)? else {
        return Ok(None);
    };
    let here = top
        .canonicalize()
        .with_context(|| format!("git: {} cannot be resolved", top.display()))?;
    let other = trees.into_iter().find(|tree| {
        tree.branch.as_deref() == Some(branch)
            && tree.path.canonicalize().map_or(true, |path| path != here)
    });
    Ok(other.map(|tree| tree.path))
}

/// Whether `branch` names a local branch; git's exit 1 alone means none.
fn local(top: &Path, branch: &str) -> anyhow::Result<bool> {
    let name = format!("refs/heads/{branch}");
    let output = git(top, &["show-ref", "--verify", "--quiet", &name], &[])?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => anyhow::bail!(
            "git: show-ref {name} failed in {}: {}",
            top.display(),
            said(&output)
        ),
    }
}

fn switched(top: &Path, args: &[&str], branch: &str) -> anyhow::Result<()> {
    if let Some(path) = held(top, branch)? {
        return Err(Refused::Held(branch.into(), path).into());
    }
    run(top, args, &[])?;
    log::info!("git: switched to {branch} in {}", top.display());
    Ok(())
}

/// Switches to the local branch `branch`.
pub fn switch(top: &Path, branch: &str) -> anyhow::Result<()> {
    switched(top, &["switch", branch], branch)
}

/// Switches to `remote`'s local branch, made to track it when there is none.
pub fn track_remote(top: &Path, remote: &str) -> anyhow::Result<()> {
    let (_, branch) = remote
        .split_once('/')
        .with_context(|| format!("git: {remote} names no remote's branch"))?;
    match local(top, branch)? {
        true => switch(top, branch),
        false => switched(top, &["switch", "--track", remote], branch),
    }
}

/// Makes the branch `name` at HEAD and switches to it.
pub fn create(top: &Path, name: &str) -> anyhow::Result<()> {
    let full = format!("refs/heads/{name}");
    let checked = git(top, &["check-ref-format", &full], &[])?;
    match checked.status.code() {
        Some(0) if !name.starts_with('-') && name != "HEAD" => {}
        Some(0 | 1) => {
            log::warn!("git: {name:?} refused as a branch name");
            return Err(Refused::Invalid(name.into()).into());
        }
        _ => anyhow::bail!(
            "git: check-ref-format failed in {}: {}",
            top.display(),
            said(&checked)
        ),
    }
    ensure!(!local(top, name)?, "git: a branch named {name} exists");
    switched(top, &["switch", "-c", name], name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_read_as_branches() {
        let out = "refs/heads/main\0*\0ahead 1, behind 2\0one\0yesterday\n\
            refs/heads/feat\0 \0gone\0two\0now\n\
            refs/remotes/origin/HEAD\0 \0\0one\0now\n\
            refs/remotes/origin/main\0 \0\0one\0now\n";
        let branches = parse(out).unwrap();
        let seen: Vec<_> = (branches.iter())
            .map(|b| (b.name.as_ref(), b.remote, b.current, b.ahead, b.behind))
            .collect();
        let expected = [
            ("main", false, true, 1, 2),
            ("feat", false, false, 0, 0),
            ("origin/main", true, false, 0, 0),
        ];
        assert_eq!(seen, expected);
        assert!(parse("refs/heads/x\0*\n").is_err());
        assert!(parse("refs/heads/x\0*\0ahead x\0s\0now\n").is_err());
    }
}
