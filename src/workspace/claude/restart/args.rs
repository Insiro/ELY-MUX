//! An agent's arguments as a restart reads and carries them.

use std::path::Path;

use crate::{agents::Agent, sessions::Job};

/// The programs that run an agent's script.
const RUNTIMES: [&str; 2] = ["node", "bun"];

/// What a restart takes out of an agent's arguments.
pub(in crate::workspace) struct Cut {
    /// Flags that go alone.
    bare: &'static [&'static str],
    /// Flags that go with their value.
    valued: &'static [&'static str],
    /// Flags that go with a value when one follows.
    optional: &'static [&'static str],
    /// Flags that take no value, so a word after them is a prompt, which goes.
    boolean: &'static [&'static str],
    /// Flags that skip the agent's permission questions, logged when carried.
    pub dangerous: &'static [&'static str],
}

pub(in crate::workspace) const CLAUDE: Cut = Cut {
    bare: &["--continue", "-c", "--print", "-p"],
    valued: &["--session-id"],
    optional: &["--resume", "-r"],
    boolean: &[
        "--verbose",
        "--debug",
        "-d",
        "--ide",
        "--fork-session",
        "--strict-mcp-config",
        "--dangerously-skip-permissions",
        "--allow-dangerously-skip-permissions",
    ],
    dangerous: &["--dangerously-skip-permissions"],
};

pub(in crate::workspace) const CODEX: Cut = Cut {
    bare: &["--last", "--all"],
    valued: &[],
    optional: &[],
    boolean: &[
        "--full-auto",
        "--search",
        "--oss",
        "--dangerously-bypass-approvals-and-sandbox",
        "--yolo",
    ],
    dangerous: &["--dangerously-bypass-approvals-and-sandbox", "--yolo"],
};

/// Whether `arg` names a program called `name`.
pub(super) fn named(arg: &str, name: &str) -> bool {
    Path::new(arg).file_name().is_some_and(|file| file == name)
}

/// Where `agent`'s own arguments start in a job's: past its program, run itself or by node or bun.
pub(in crate::workspace) fn agent_at(args: &[String], agent: Agent) -> Option<usize> {
    match args {
        [first, ..] if named(first, agent.word()) => Some(1),
        [first, second, ..]
            if RUNTIMES.iter().any(|runtime| named(first, runtime))
                && named(second, agent.word()) =>
        {
            Some(2)
        }
        _ => None,
    }
}

/// What a shell runs: idle while it reads, else its job's agent, another program, or none a group shows.
pub(in crate::workspace) fn job_of(busy: bool, job: Option<&(i32, Vec<String>)>) -> Job {
    match job {
        None if busy => Job::Hidden,
        None => Job::Idle,
        Some((_, args)) => [Agent::Claude, Agent::Codex]
            .into_iter()
            .find(|agent| agent_at(args, *agent).is_some())
            .map_or(Job::Other, Job::Agent),
    }
}

/// An agent's `args` without those `cut` names or the prompts a session already holds.
pub(in crate::workspace) fn kept(args: &[String], cut: &Cut) -> Vec<String> {
    let mut kept = Vec::new();
    // Whether the last flag kept takes the next word as its value.
    let mut valued = false;
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        let flag = arg.split('=').next().unwrap_or_default();
        if cut.bare.contains(&arg.as_str()) {
            valued = false;
        } else if cut.valued.contains(&flag) {
            if !arg.contains('=') {
                args.next();
            }
            valued = false;
        } else if cut.optional.contains(&flag) {
            if !arg.contains('=') {
                args.next_if(|next| !next.starts_with('-'));
            }
            valued = false;
        } else if arg.starts_with('-') {
            valued = !arg.contains('=') && !cut.boolean.contains(&arg.as_str());
            kept.push(arg.clone());
        } else if std::mem::take(&mut valued) {
            kept.push(arg.clone());
        }
    }
    kept
}

/// The flags among `kept`, without their values, for the log.
pub(in crate::workspace) fn flags(kept: &[String]) -> Vec<&str> {
    (kept.iter())
        .filter(|arg| arg.starts_with('-'))
        .map(|arg| arg.split('=').next().unwrap_or_default())
        .collect()
}

/// What a restart runs: Claude resuming `id`, else the folder's last session, or Codex likewise.
pub(in crate::workspace) fn line(agent: Agent, id: Option<&str>, kept: Vec<String>) -> Vec<String> {
    let mut line = vec![agent.word().to_string()];
    line.extend(kept);
    let tail: &[&str] = match (agent, id) {
        (Agent::Claude, Some(id)) => &["--resume", id],
        (Agent::Claude, None) => &["--continue"],
        (Agent::Codex, Some(id)) => &["-c", "tui.resume_cwd=current", "resume", id],
        (Agent::Codex, None) => &["-c", "tui.resume_cwd=current", "resume", "--last"],
    };
    line.extend(tail.iter().map(|word| word.to_string()));
    line
}

/// A tab's own `claude` arguments again, resuming `id`, else continuing.
pub(in crate::workspace) fn respawned(args: &[String], id: Option<&str>) -> Vec<String> {
    let mut line = line(Agent::Claude, id, kept(args, &CLAUDE));
    line.remove(0);
    line
}
