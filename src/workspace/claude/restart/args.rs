//! An agent's arguments as a restart reads and carries them.

use std::path::Path;

use crate::{agents::Agent, sessions::Job};

/// The programs that run an agent's script.
const RUNTIMES: [&str; 2] = ["node", "bun"];

/// How a restart reads an agent's arguments, as its `--help` lists them: a word no flag owns is a prompt, which goes.
pub(in crate::workspace) struct Cut {
    /// Flags that name a session or start another, which go alone.
    drop: &'static [&'static str],
    /// Flags that go with their value.
    drop_one: &'static [&'static str],
    /// Flags that go with a value when one follows.
    drop_maybe: &'static [&'static str],
    /// Flags kept with their value.
    one: &'static [&'static str],
    /// Flags kept with every word up to the next flag.
    many: &'static [&'static str],
    /// Flags kept with a value when one follows.
    maybe: &'static [&'static str],
    /// Flags kept alone, so a word after them is a prompt.
    switch: &'static [&'static str],
    /// Flags that skip the agent's permission questions, logged when carried.
    pub dangerous: &'static [&'static str],
}

pub(in crate::workspace) const CLAUDE: Cut = Cut {
    drop: &[
        "--continue",
        "-c",
        "--print",
        "-p",
        "--fork-session",
        "--bg",
        "--background",
        "--desktop",
    ],
    drop_one: &["--session-id", "--environment"],
    drop_maybe: &[
        "--resume",
        "-r",
        "--cloud",
        "--teleport",
        "--from-pr",
        "--worktree",
        "-w",
        "--tmux",
    ],
    one: &[
        "--agent",
        "--agents",
        "--append-system-prompt",
        "--autocompact",
        "--debug-file",
        "--effort",
        "--fallback-model",
        "--input-format",
        "--json-schema",
        "--max-budget-usd",
        "--model",
        "--name",
        "-n",
        "--output-format",
        "--permission-mode",
        "--permission-prompts",
        "--plugin-dir",
        "--plugin-url",
        "--remote-control-session-name-prefix",
        "--setting-sources",
        "--settings",
        "--system-prompt",
        "--system-prompt-snapshot",
    ],
    many: &[
        "--add-dir",
        "--allowedTools",
        "--allowed-tools",
        "--disallowedTools",
        "--disallowed-tools",
        "--betas",
        "--file",
        "--mcp-config",
        "--tools",
    ],
    maybe: &["--debug", "-d", "--prompt-suggestions", "--remote-control"],
    switch: &[
        "--verbose",
        "--dangerously-skip-permissions",
        "--allow-dangerously-skip-permissions",
        "--allow-account-switch",
        "--ax-screen-reader",
        "--bare",
        "--brief",
        "--chrome",
        "--no-chrome",
        "--disable-slash-commands",
        "--exclude-dynamic-system-prompt-sections",
        "--forward-subagent-text",
        "--ide",
        "--include-hook-events",
        "--include-partial-messages",
        "--no-session-persistence",
        "--replay-user-messages",
        "--restricted",
        "--safe-mode",
        "--strict-mcp-config",
    ],
    dangerous: &["--dangerously-skip-permissions"],
};

pub(in crate::workspace) const CODEX: Cut = Cut {
    drop: &["--last", "--all", "--cloud", "--worktree"],
    drop_one: &["--env"],
    drop_maybe: &[],
    one: &[
        "-c",
        "--config",
        "--enable",
        "--disable",
        "--remote",
        "--remote-auth-token-env",
        "--local-provider",
        "-m",
        "--model",
        "-p",
        "--profile",
        "-s",
        "--sandbox",
        "-C",
        "--cd",
        "--add-dir",
        "-a",
        "--ask-for-approval",
    ],
    many: &["-i", "--image"],
    maybe: &[],
    switch: &[
        "--oss",
        "--search",
        "--yolo",
        "--full-auto",
        "--dangerously-bypass-approvals-and-sandbox",
        "--dangerously-bypass-hook-trust",
        "--approve-for-me",
        "--strict-config",
        "--no-alt-screen",
        "--no-daemon",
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

/// An agent's `args` without the session flags `cut` names or the prompts no flag owns; a flag's `=` form keeps its value.
pub(in crate::workspace) fn kept(args: &[String], cut: &Cut) -> Vec<String> {
    let mut kept = Vec::new();
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        // What follows `--` is the program's, a prompt among it.
        if arg == "--" {
            break;
        }
        if !arg.starts_with('-') {
            continue;
        }
        let (flag, joined) = match arg.split_once('=') {
            Some((flag, _)) => (flag, true),
            None => (arg.as_str(), false),
        };
        let has = |list: &[&str]| list.contains(&flag);
        let lists = [
            cut.drop,
            cut.drop_one,
            cut.drop_maybe,
            cut.one,
            cut.many,
            cut.maybe,
            cut.switch,
        ];
        // A flag no list names may own the word after it, so both go.
        let unknown = !joined && !lists.iter().any(|list| has(list));
        if unknown && args.peek().is_some_and(|next| !next.starts_with('-')) {
            args.next();
            log::info!("app: a restart drops {flag} and the word after it");
            continue;
        }
        let dropped = has(cut.drop) || has(cut.drop_one) || has(cut.drop_maybe);
        if !dropped {
            kept.push(arg.clone());
        }
        if joined {
            continue;
        }
        let value = |next: &&String| !next.starts_with('-');
        if has(cut.one) || has(cut.drop_one) {
            if let Some(next) = args.next().filter(|_| !dropped) {
                kept.push(next.clone());
            }
        } else if has(cut.maybe) || has(cut.drop_maybe) {
            if let Some(next) = args.next_if(value).filter(|_| !dropped) {
                kept.push(next.clone());
            }
        } else if has(cut.many) {
            while let Some(next) = args.next_if(value) {
                kept.push(next.clone());
            }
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
