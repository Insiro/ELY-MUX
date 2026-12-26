//! Where a folder stands: its repository's main checkout, its origin and its branch.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};

use super::{git, path_of, said};

/// What a folder's repository goes by, the same from each of its worktrees but the branch.
#[derive(Debug, PartialEq)]
pub struct Place {
    /// The main checkout's top, or a bare repository's or a submodule's own git folder.
    pub main: PathBuf,
    /// Origin's URL as git reads it, which may hold a password.
    pub origin: Option<String>,
    /// The branch checked out, before its first commit too; none when HEAD is detached.
    pub branch: Option<String>,
}

/// `path` with its links followed, without Windows' `\\?\` before it.
pub fn resolved(path: &Path) -> anyhow::Result<PathBuf> {
    let path = path
        .canonicalize()
        .with_context(|| format!("git: {} cannot be resolved", path.display()))?;
    #[cfg(windows)]
    if let Some(text) = path.to_str() {
        if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
            return Ok(format!(r"\\{share}").into());
        }
        if let Some(plain) = text.strip_prefix(r"\\?\") {
            return Ok(plain.into());
        }
    }
    Ok(path)
}

/// What HEAD's file says in the work tree `folder` lies in, read without git; none outside one.
pub fn head(folder: &Path) -> Option<String> {
    let mut each = folder.ancestors().map(|folder| folder.join(".git"));
    let git = each.find(|git| git.exists())?;
    // A linked worktree's .git is a file that names its folder.
    let git = match std::fs::read_to_string(&git) {
        Ok(text) => git.parent()?.join(text.strip_prefix("gitdir:")?.trim()),
        Err(_) => git,
    };
    std::fs::read_to_string(git.join("HEAD")).ok()
}

/// The place of `folder`; none outside any repository.
pub fn place(folder: &Path) -> anyhow::Result<Option<Place>> {
    let answer = git(folder, &["rev-parse", "--git-common-dir"], &[])?;
    if !answer.status.success() {
        let error = said(&answer);
        if error.contains("not a git repository") {
            return Ok(None);
        }
        bail!("git: rev-parse in {} failed: {error}", folder.display());
    }
    let common = path_of(answer.stdout.trim_ascii_end())?;
    // WSL's git names a full path inside its distribution.
    #[cfg(windows)]
    let common = match super::wsl::split(folder) {
        Some((share, _)) if common.has_root() => super::wsl::join(share, &common),
        _ => common,
    };
    let common = resolved(&folder.join(common))?;
    let main = match (common.file_name(), common.parent()) {
        (Some(name), Some(top)) if name == ".git" => top.to_path_buf(),
        _ => common,
    };
    let head = git(folder, &["symbolic-ref", "-q", "HEAD"], &[])?;
    let branch = match head.status.code() {
        Some(0) => {
            let name = String::from_utf8_lossy(&head.stdout).trim().to_string();
            Some(name.strip_prefix("refs/heads/").unwrap_or(&name).into())
        }
        Some(1) => None,
        _ => bail!(
            "git: symbolic-ref in {} failed: {}",
            folder.display(),
            said(&head)
        ),
    };
    let url = git(folder, &["remote", "get-url", "origin"], &[])?;
    let origin = match url.status.success() {
        true => Some(String::from_utf8_lossy(&url.stdout).trim().to_string()),
        false if said(&url).contains("No such remote") => None,
        false => bail!(
            "git: origin did not read in {}: {}",
            folder.display(),
            said(&url)
        ),
    };
    Ok(Some(Place {
        main,
        origin,
        branch,
    }))
}
