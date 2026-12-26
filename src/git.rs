use std::{
    ffi::OsStr,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

use anyhow::{Context as _, bail, ensure};
use ely_gpui_component::{git::Commit, lists::GitStatus};

mod branch;
mod commits;
mod diff;
mod discard;
mod graph;
mod history;
mod merge;
pub mod panel;
mod place;
mod remote;
mod status;
mod worktree;
#[cfg(any(windows, test))]
pub(crate) mod wsl;

pub use branch::{Refused, branches, create, switch, track_remote};
pub use commits::{commit_diff, commit_files};
pub use diff::diff;
pub use discard::{discard, discard_all};
pub use graph::graph;
pub use history::{last_message, pushed, split_message, undo};
pub use merge::{Merging, abort_merge, conclude, head_state, merge, merging, with_markers};
pub use place::{Place, head, place, resolved};
pub use remote::{failure, fetch, has_origin, publish, pull, push};
#[cfg(test)]
use status::{Head, Record, kind};
use status::{mark, parse};
pub use worktree::{Loss, Worktree, remove_worktree, worktree_loss, worktrees};

/// Git's arguments on one line, for messages.
fn line<A: AsRef<OsStr>>(args: &[A]) -> String {
    let args: Vec<_> = args
        .iter()
        .map(|arg| arg.as_ref().to_string_lossy())
        .collect();
    args.join(" ")
}

/// Keeps Windows from opening a console window for git and curl.
#[cfg(windows)]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Runs git in `folder`: English messages, literal paths, no lock the user's own git could meet; `input` feeds stdin.
fn git<A: AsRef<OsStr>>(folder: &Path, args: &[A], input: &[u8]) -> anyhow::Result<Output> {
    git_with(folder, args, input, &[])
}

/// `git` with `env` added.
fn git_with<A: AsRef<OsStr>>(
    folder: &Path,
    args: &[A],
    input: &[u8],
    env: &[(&str, String)],
) -> anyhow::Result<Output> {
    let named = || format!("git: `git {}` in {}", line(args), folder.display());
    let keys: Vec<&str> = env.iter().map(|(key, _)| *key).collect();
    let mut command = command(folder, &keys);
    command.envs(env.iter().map(|(key, value)| (key, value)));
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
    let mut child = command
        .args(["--no-optional-locks", "--literal-pathspecs"])
        .args(args)
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(if input.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("{} did not start", named()))?;
    let wrote = child
        .stdin
        .take()
        .map_or(Ok(()), |mut stdin| stdin.write_all(input));
    let output = child
        .wait_with_output()
        .with_context(|| format!("{} did not end", named()))?;
    if output.status.success() {
        wrote.with_context(|| format!("{} took no input", named()))?;
    }
    Ok(output)
}

/// git in `folder`: inside its WSL distribution where it lies in one, since Windows' git refuses that share as another's; `keys`, set for it, cross there too.
fn command(folder: &Path, keys: &[&str]) -> Command {
    #[cfg(windows)]
    if let Some((share, inside)) = wsl::split(folder) {
        let crossing = ["LC_ALL", "GIT_TERMINAL_PROMPT"]
            .iter()
            .chain(keys)
            .copied();
        let crossing = crossing.collect::<Vec<_>>().join(":");
        let shared =
            std::env::var("WSLENV").map_or(crossing.clone(), |list| format!("{list}:{crossing}"));
        let mut command = Command::new("wsl.exe");
        command
            .args(["-d", wsl::distro(share), "--exec", "git", "-C", &inside])
            .env("WSLENV", shared)
            .env("WSL_UTF8", "1");
        return command;
    }
    #[cfg(not(windows))]
    let _ = keys;
    let mut command = Command::new("git");
    command.arg("-C").arg(folder);
    command
}

/// What git said about a failure: its errors, else its output, else its exit status.
fn said(output: &Output) -> String {
    [&output.stderr, &output.stdout]
        .into_iter()
        .map(|text| String::from_utf8_lossy(text).trim().to_string())
        .find(|text| !text.is_empty())
        .unwrap_or_else(|| output.status.to_string())
}

/// Logs what git warned of while it still did its work.
fn warnings<A: AsRef<OsStr>>(folder: &Path, args: &[A], output: &Output) {
    let warned = String::from_utf8_lossy(&output.stderr);
    if !warned.trim().is_empty() {
        let (command, place) = (line(args), folder.display());
        log::warn!("git: `git {command}` in {place} warned: {}", warned.trim());
    }
}

/// Runs git and gives what it printed; a failure is an error carrying what git said.
fn run<A: AsRef<OsStr>>(folder: &Path, args: &[A], input: &[u8]) -> anyhow::Result<Vec<u8>> {
    let output = git(folder, args, input)?;
    let (command, place) = (line(args), folder.display());
    ensure!(
        output.status.success(),
        "git: `git {command}` failed in {place}: {}",
        said(&output)
    );
    warnings(folder, args, &output);
    Ok(output.stdout)
}

/// A path from git's bytes: as they are on Unix; elsewhere UTF-8, as git writes them.
fn path_of(bytes: &[u8]) -> anyhow::Result<PathBuf> {
    #[cfg(unix)]
    let path = <OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(bytes);
    #[cfg(not(unix))]
    let path = std::str::from_utf8(bytes).with_context(|| {
        let shown = String::from_utf8_lossy(bytes);
        format!("git: path {shown:?} is not UTF-8")
    })?;
    Ok(PathBuf::from(path))
}

/// Each change at or under `folder`, by its full path; none outside a work tree.
pub fn changes(folder: &Path) -> anyhow::Result<Option<Vec<(PathBuf, GitStatus)>>> {
    let place = ["rev-parse", "--is-inside-work-tree", "--show-prefix"];
    let place = git(folder, &place, &[])?;
    if !place.status.success() {
        let error = said(&place);
        if error.contains("not a git repository") {
            return Ok(None);
        }
        bail!("git: rev-parse in {} failed: {error}", folder.display());
    }
    // The prefix may hold newlines of its own.
    let answer = place.stdout.strip_suffix(b"\n").and_then(|out| {
        let at = out.iter().position(|&byte| byte == b'\n')?;
        Some((&out[..at], &out[at + 1..]))
    });
    let prefix = match answer {
        Some((b"true", prefix)) => prefix,
        Some((b"false", _)) => return Ok(None),
        _ => {
            let printed = String::from_utf8_lossy(&place.stdout);
            bail!("git: rev-parse in {} printed {printed:?}", folder.display())
        }
    };
    let status = ["status", "--porcelain=v2", "-z", "--", "."];
    let (_, records) = parse(&run(folder, &status, &[])?)?;
    // WSL's git names files as Linux does; Files reads them through the share.
    #[cfg(windows)]
    let shared = wsl::split(folder).is_some();
    records
        .into_iter()
        .map(|record| {
            let status = mark(&record, record.x, record.y)?;
            let Some(rest) = record.path.strip_prefix(prefix) else {
                let path = String::from_utf8_lossy(&record.path);
                let prefix = String::from_utf8_lossy(prefix);
                bail!("git: {path} lies outside {prefix}");
            };
            let mut path = folder.to_path_buf();
            for part in rest.split(|&byte| byte == b'/') {
                if !part.is_empty() {
                    let part = path_of(part)?;
                    #[cfg(windows)]
                    let part = match shared {
                        true => PathBuf::from(wsl::to_windows(&part.display().to_string())),
                        false => part,
                    };
                    path.push(part);
                }
            }
            Ok((path, status))
        })
        .collect::<anyhow::Result<_>>()
        .map(Some)
}

/// A changed file, by its path from the work tree's top; a staged rename keeps its old path.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub path: PathBuf,
    pub from: Option<PathBuf>,
    pub status: GitStatus,
}

/// A work tree as the Git panel shows it.
#[derive(Debug, Default, PartialEq)]
pub struct Repo {
    /// The work tree's top folder.
    pub top: PathBuf,
    /// The branch checked out; none when HEAD is detached.
    pub branch: Option<String>,
    /// HEAD's commit; none before the first.
    pub commit: Option<String>,
    /// The branch's upstream, as `origin/main`, and the commits ahead of and behind it.
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    /// HEAD has a parent, and a remote branch holds it; the panel reads both.
    pub parent: bool,
    pub pushed: bool,
    /// A merge waiting on conflicts or its commit; the panel reads it.
    pub merging: Option<Merging>,
    pub conflicted: Vec<Change>,
    pub staged: Vec<Change>,
    pub unstaged: Vec<Change>,
    pub untracked: Vec<Change>,
}

/// The work tree holding `folder`, read whole; none outside one.
pub fn repo(folder: &Path) -> anyhow::Result<Option<Repo>> {
    let answer = git(folder, &["rev-parse", "--show-toplevel"], &[])?;
    if !answer.status.success() {
        let error = said(&answer);
        if error.contains("not a git repository") || error.contains("must be run in a work tree") {
            return Ok(None);
        }
        bail!("git: rev-parse in {} failed: {error}", folder.display());
    }
    let top = answer.stdout.strip_suffix(b"\n").with_context(|| {
        let printed = String::from_utf8_lossy(&answer.stdout);
        format!("git: rev-parse in {} printed {printed:?}", folder.display())
    })?;
    let top = path_of(top)?;
    // WSL's git names the top inside its distribution.
    #[cfg(windows)]
    let top = match wsl::split(folder) {
        Some((share, _)) => wsl::join(share, &top),
        None => top,
    };
    let status = ["status", "--porcelain=v2", "--branch", "-z"];
    let (head, records) = parse(&run(&top, &status, &[])?)?;
    let mut repo = Repo {
        top,
        branch: head.branch,
        commit: head.commit,
        upstream: head.upstream,
        ahead: head.ahead,
        behind: head.behind,
        ..Repo::default()
    };
    for record in records {
        let path = path_of(&record.path)?;
        let change = |status, from| Change {
            path: path.clone(),
            from,
            status,
        };
        match mark(&record, record.x, record.y)? {
            GitStatus::Untracked => repo.untracked.push(change(GitStatus::Untracked, None)),
            GitStatus::Conflicted => repo.conflicted.push(change(GitStatus::Conflicted, None)),
            _ => {
                if record.x != b'.' {
                    // A copy's source is no part of it.
                    let from = match (record.x, &record.from) {
                        (b'R', Some(from)) => Some(path_of(from)?),
                        _ => None,
                    };
                    repo.staged
                        .push(change(mark(&record, record.x, b'.')?, from));
                }
                if record.y != b'.' {
                    repo.unstaged
                        .push(change(mark(&record, b'.', record.y)?, None));
                }
            }
        }
    }
    Ok(Some(repo))
}

/// Paths for git's `--pathspec-from-file`: each change's and a rename's old one, NUL-ended, as git's bytes.
fn pathspecs(changes: &[Change]) -> anyhow::Result<Vec<u8>> {
    // No path would take the whole tree.
    ensure!(!changes.is_empty(), "git: no file named");
    let mut out = Vec::new();
    for change in changes {
        for path in std::iter::once(&change.path).chain(&change.from) {
            out.extend_from_slice(path.as_os_str().as_encoded_bytes());
            out.push(0);
        }
    }
    Ok(out)
}

/// The first few changes by name, for a log line, and how many more.
fn names(changes: &[Change]) -> String {
    let mut names: Vec<String> = changes
        .iter()
        .take(5)
        .map(|change| change.path.display().to_string())
        .collect();
    if changes.len() > names.len() {
        names.push(format!("{} more", changes.len() - names.len()));
    }
    names.join(", ")
}

/// Stages `changes`: new, changed and gone files alike.
pub fn stage(top: &Path, changes: &[Change]) -> anyhow::Result<()> {
    let args = ["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"];
    run(top, &args, &pathspecs(changes)?)?;
    log::info!("git: staged {} in {}", names(changes), top.display());
    Ok(())
}

/// Unstages `changes`, before the first commit too.
pub fn unstage(top: &Path, changes: &[Change]) -> anyhow::Result<()> {
    let args = [
        "reset",
        "-q",
        "--pathspec-from-file=-",
        "--pathspec-file-nul",
    ];
    run(top, &args, &pathspecs(changes)?)?;
    log::info!("git: unstaged {} in {}", names(changes), top.display());
    Ok(())
}

/// Commits what is staged with `message`.
pub fn commit(top: &Path, message: &str, amend: bool) -> anyhow::Result<()> {
    let args: &[&str] = match amend {
        true => &["commit", "-q", "--amend", "-F", "-"],
        false => &["commit", "-q", "-F", "-"],
    };
    run(top, args, message.as_bytes())?;
    let amended = if amend { ", amending HEAD" } else { "" };
    log::info!("git: committed in {}{amended}", top.display());
    Ok(())
}

/// The newest `count` commits from HEAD, which must have one, each before its parents, as the graph needs.
pub fn log(top: &Path, count: usize) -> anyhow::Result<Vec<Commit>> {
    let count = format!("-n{count}");
    let format = "--format=%H%x00%P%x00%s%x00%an%x00%ar%x00%D";
    let args = [
        "log",
        &count,
        "-z",
        "--topo-order",
        "--no-show-signature",
        format,
    ];
    let out = run(top, &args, &[])?;
    let out = String::from_utf8_lossy(&out);
    let fields: Vec<&str> = out.split_terminator('\0').collect();
    ensure!(
        fields.len().is_multiple_of(6),
        "git: log in {} printed {} fields, not six for each commit",
        top.display(),
        fields.len()
    );
    let listed = |text: &str, by: &str| -> Vec<_> {
        let parts = text.split(by).filter(|part| !part.is_empty());
        parts.map(|part| part.to_string().into()).collect()
    };
    let commits = fields.chunks(6).map(|commit| Commit {
        id: commit[0].to_string().into(),
        parents: listed(commit[1], " "),
        subject: commit[2].to_string().into(),
        author: commit[3].to_string().into(),
        when: commit[4].to_string().into(),
        refs: listed(commit[5], ", "),
    });
    Ok(commits.collect())
}

#[cfg(test)]
mod tests;
