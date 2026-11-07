//! The last commit: its message, whether a remote holds it, and its undoing.

use std::path::Path;

use super::{git, run};

/// HEAD's whole message.
pub fn last_message(top: &Path) -> anyhow::Result<String> {
    let out = run(top, &["log", "-1", "--format=%B"], &[])?;
    Ok(String::from_utf8_lossy(&out).trim_end().to_string())
}

/// A message as the commit box's summary and description.
pub fn split_message(message: &str) -> (String, String) {
    let (subject, body) = message.split_once('\n').unwrap_or((message, ""));
    (subject.trim().to_string(), body.trim().to_string())
}

/// Whether HEAD has a parent, so an undo leaves a commit.
pub fn has_parent(top: &Path) -> anyhow::Result<bool> {
    let output = git(top, &["rev-parse", "--verify", "-q", "HEAD^"], &[])?;
    Ok(output.status.success())
}

/// Whether any remote branch, as last fetched, holds HEAD.
pub fn pushed(top: &Path) -> anyhow::Result<bool> {
    let args = [
        "for-each-ref",
        "--contains",
        "HEAD",
        "--count=1",
        "--format=x",
        "refs/remotes",
    ];
    Ok(!run(top, &args, &[])?.is_empty())
}

/// Undoes HEAD, its changes kept staged; gives its message.
pub fn undo(top: &Path) -> anyhow::Result<String> {
    let message = last_message(top)?;
    run(top, &["reset", "-q", "--soft", "HEAD~1"], &[])?;
    log::info!("git: undid the last commit in {}", top.display());
    Ok(message)
}
