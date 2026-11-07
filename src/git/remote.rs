//! Fetch, pull and push, which reach a remote and must never wait on a prompt.

use std::path::Path;

use anyhow::ensure;

use super::{git, git_with, line, said, warnings};

/// What a network call adds to git's environment: ssh that never asks, and an end to a stalled transfer, unless the user set their own.
fn network(top: &Path) -> Vec<(&'static str, String)> {
    let mut env = Vec::new();
    let unset = |key: &str| std::env::var_os(key).is_none();
    let configured = git(top, &["config", "--get", "core.sshCommand"], &[])
        .is_ok_and(|output| output.status.success() && !output.stdout.trim_ascii().is_empty());
    if unset("GIT_SSH_COMMAND") && unset("GIT_SSH") && !configured {
        let ssh = "ssh -o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=15 -o ServerAliveCountMax=2";
        env.push(("GIT_SSH_COMMAND", ssh.to_string()));
    }
    if unset("SSH_ASKPASS_REQUIRE") {
        env.push(("SSH_ASKPASS_REQUIRE", "never".into()));
    }
    if unset("GIT_HTTP_LOW_SPEED_LIMIT") && unset("GIT_HTTP_LOW_SPEED_TIME") {
        env.push(("GIT_HTTP_LOW_SPEED_LIMIT", "1".into()));
        env.push(("GIT_HTTP_LOW_SPEED_TIME", "30".into()));
    }
    env
}

/// Runs a network call of git at `top`; a failure carries what git said.
fn reach(top: &Path, args: &[&str]) -> anyhow::Result<()> {
    let (command, place) = (line(args), top.display());
    log::info!("git: `git {command}` in {place} starts");
    let output = git_with(top, args, &[], &network(top))?;
    ensure!(
        output.status.success(),
        "git: `git {command}` failed in {place}: {}",
        said(&output)
    );
    warnings(top, args, &output);
    log::info!("git: `git {command}` in {place} done");
    Ok(())
}

pub fn fetch(top: &Path) -> anyhow::Result<()> {
    reach(top, &["fetch", "--prune"])
}

/// Pulls only what fast-forwards, so nothing merges unasked.
pub fn pull(top: &Path) -> anyhow::Result<()> {
    reach(top, &["pull", "--ff-only", "--no-rebase"])
}

pub fn push(top: &Path) -> anyhow::Result<()> {
    reach(top, &["push"])
}

/// Pushes `branch` to origin and makes origin's its upstream.
pub fn publish(top: &Path, branch: &str) -> anyhow::Result<()> {
    reach(top, &["push", "-u", "origin", branch])
}

/// Whether the repository at `top` has a remote named origin.
pub fn has_origin(top: &Path) -> anyhow::Result<bool> {
    let output = git(top, &["remote"], &[])?;
    ensure!(
        output.status.success(),
        "git: `git remote` failed in {}: {}",
        top.display(),
        said(&output)
    );
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .any(|name| name == "origin"))
}

/// The key that names a network failure from git's words: a sign-in, a pull that cannot fast-forward, else `otherwise`.
pub fn failure(otherwise: &'static str, said: &str) -> &'static str {
    let said = said.to_ascii_lowercase();
    let signs = [
        "authentication failed",
        "could not read username",
        "could not read password",
        "permission denied (publickey",
        "terminal prompts disabled",
        "host key verification failed",
    ];
    if signs.iter().any(|sign| said.contains(sign)) {
        "et.git.auth_failed"
    } else if said.contains("not possible to fast-forward") || said.contains("diverging") {
        "et.git.pull_diverged"
    } else {
        otherwise
    }
}
