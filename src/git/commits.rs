//! A commit's changed files and their diffs, against its first parent, or nothing for a root.

use std::{ffi::OsStr, path::Path};

use anyhow::{Context as _, anyhow};
use ely_gpui_component::{git::Stretch, lists::GitStatus};

use super::{Change, diff::hunks, path_of, run};

/// `diff-tree`'s trees: the parent's and the commit's, or the commit alone from nothing.
fn trees<'a>(id: &'a str, parent: Option<&'a str>) -> Vec<&'a str> {
    match parent {
        Some(parent) => vec![parent, id],
        None => vec!["--root", id],
    }
}

/// What `--name-status` names a change.
fn status(code: &[u8]) -> Option<GitStatus> {
    Some(match code.first()? {
        b'A' | b'C' => GitStatus::Added,
        b'M' | b'T' => GitStatus::Modified,
        b'D' => GitStatus::Deleted,
        b'R' => GitStatus::Renamed,
        b'U' => GitStatus::Conflicted,
        _ => return None,
    })
}

/// `--name-status -z` records: a code, a path, and a rename's or copy's new path after its old.
fn parse(out: &[u8]) -> anyhow::Result<Vec<Change>> {
    let mut fields = out
        .split(|&byte| byte == 0)
        .filter(|field| !field.is_empty());
    let mut changes = Vec::new();
    while let Some(code) = fields.next() {
        let shown = String::from_utf8_lossy(code);
        let status = status(code).with_context(|| format!("git: change code {shown:?}"))?;
        let short = || anyhow!("git: change {shown:?} names too few paths");
        let first = path_of(fields.next().ok_or_else(short)?)?;
        let (path, from) = match code.first() {
            Some(b'R' | b'C') => (path_of(fields.next().ok_or_else(short)?)?, Some(first)),
            _ => (first, None),
        };
        // A copy's source is no part of it.
        let from = from.filter(|_| status == GitStatus::Renamed);
        changes.push(Change { path, from, status });
    }
    Ok(changes)
}

/// The files commit `id` changed against `parent`, its first, or all it holds as a root.
pub fn commit_files(top: &Path, id: &str, parent: Option<&str>) -> anyhow::Result<Vec<Change>> {
    let mut args = vec![
        "diff-tree",
        "-r",
        "-z",
        "-M",
        "--name-status",
        "--no-commit-id",
    ];
    args.extend(trees(id, parent));
    let changes = parse(&run(top, &args, &[])?)?;
    log::debug!("git: {id} changed {} files", changes.len());
    Ok(changes)
}

/// `change`'s diff in commit `id`, in Ely's stretches; none for a binary file.
pub fn commit_diff(
    top: &Path,
    id: &str,
    parent: Option<&str>,
    change: &Change,
) -> anyhow::Result<Option<Vec<Stretch>>> {
    let flags = ["diff-tree", "-p", "-M", "--no-commit-id", "--no-color"];
    let mut args: Vec<&OsStr> = flags.into_iter().map(OsStr::new).collect();
    args.extend(["--no-ext-diff", "--no-textconv"].map(OsStr::new));
    args.extend(trees(id, parent).into_iter().map(OsStr::new));
    args.push(OsStr::new("--"));
    args.extend(change.from.as_deref().map(Path::as_os_str));
    args.push(change.path.as_os_str());
    hunks(&String::from_utf8_lossy(&run(top, &args, &[])?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_status_records_read_as_changes() {
        let out = b"M\0a b.rs\0R087\0old.rs\0new.rs\0C100\0x\0y\0D\0gone\0";
        let changes = parse(out).unwrap();
        let read: Vec<_> = (changes.iter())
            .map(|c| (c.path.to_str().unwrap(), c.from.as_deref(), c.status))
            .collect();
        let expected = [
            ("a b.rs", None, GitStatus::Modified),
            ("new.rs", Some(Path::new("old.rs")), GitStatus::Renamed),
            ("y", None, GitStatus::Added),
            ("gone", None, GitStatus::Deleted),
        ];
        assert_eq!(read, expected);
        assert!(parse(b"R100\0only\0").is_err());
        assert!(parse(b"X\0a\0").is_err());
    }
}
