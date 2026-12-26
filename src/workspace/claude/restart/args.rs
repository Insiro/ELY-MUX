//! An agent's arguments as a restart reads and carries them.

use crate::{
    agents::{Agent, ended::On, procs::agent_in},
    projects::claude::{Mode, valid},
    sessions::Job,
};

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
        "--append-system-prompt-file",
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
        "--system-prompt-file",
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
    drop: &[
        "--last",
        "--all",
        "--include-non-interactive",
        "--cloud",
        "--worktree",
    ],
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

/// What a shell runs: idle while it reads, else its job's agent, another program, or none a group shows.
pub(in crate::workspace) fn job_of(busy: bool, job: Option<&(i32, Vec<String>)>) -> Job {
    match job {
        None if busy => Job::Hidden,
        None => Job::Idle,
        Some((_, args)) => agent_in(args).map_or(Job::Other, Job::Agent),
    }
}

/// An agent's `args` without the session flags `cut` names or the prompts no flag owns; a flag's `=` form keeps its value.
pub(in crate::workspace) fn kept(args: &[String], cut: &Cut) -> Vec<String> {
    split(args, cut).0
}

/// The flag `arg` names, and whether its value is joined to it: `--flag=value`, `-f=value` or `-fvalue`.
fn flag_of(arg: &str) -> (&str, bool) {
    match arg.get(..2) {
        Some(short) if short != "--" && arg.len() > 2 => (short, true),
        _ => (arg.split('=').next().unwrap_or_default(), arg.contains('=')),
    }
}

/// An agent's `args` as `cut` reads them: the flags kept, and the words no flag owns.
fn split<'a>(args: &'a [String], cut: &Cut) -> (Vec<String>, Vec<&'a str>) {
    let (mut kept, mut words) = (Vec::new(), Vec::new());
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        // What follows `--` is the program's, a prompt among it.
        if arg == "--" {
            words.extend(args.map(String::as_str));
            break;
        }
        if !arg.starts_with('-') {
            words.push(arg.as_str());
            continue;
        }
        let (flag, joined) = flag_of(arg);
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
    (kept, words)
}

/// The session a Codex of `args` no turn named is on: the one its `resume` names, or none yet; None when it took a prompt, picked its session or forked one, as its arguments do not say which.
pub(in crate::workspace) fn codex_on(args: &[String]) -> Option<On> {
    let (_, words) = split(args, &CODEX);
    let last = (args.iter())
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--last");
    match words.as_slice() {
        [] => Some(On::New),
        ["resume", ..] if last => Some(On::Last),
        ["resume", id, ..] if valid(id) => Some(On::Id(id.to_string())),
        _ => None,
    }
}

/// The flag of `kept` a value of which the shell cannot take typed, as `takes` says of each word.
pub(in crate::workspace) fn untyped(
    kept: &[String],
    takes: impl Fn(&str) -> bool,
) -> Option<String> {
    let at = kept.iter().position(|word| !takes(word))?;
    let flag = kept[..=at].iter().rev().find(|word| word.starts_with('-'));
    // A name that would act as typed is not shown as it is.
    flag.map(|flag| {
        let (name, _) = flag_of(flag);
        name.chars().filter(|ch| !ch.is_control()).collect()
    })
}

/// The flags among `kept`, without their values, for the log.
pub(in crate::workspace) fn flags(kept: &[String]) -> Vec<&str> {
    (kept.iter())
        .filter(|arg| arg.starts_with('-'))
        .map(|arg| flag_of(arg).0)
        .collect()
}

/// Codex's setting that resumes a session in the tab's folder.
const HERE: &str = "tui.resume_cwd=current";

/// Codex's `kept` without `HERE`, which its resume adds, however an earlier line wrote it.
fn without_here(kept: Vec<String>) -> Vec<String> {
    let mut left: Vec<String> = Vec::new();
    for arg in kept {
        let after = matches!(left.last().map(String::as_str), Some("-c" | "--config"));
        let joined = (arg.strip_prefix("--config=").or(arg.strip_prefix("-c")))
            .is_some_and(|value| value.strip_prefix('=').unwrap_or(value) == HERE);
        if after && arg == HERE {
            left.pop();
        } else if !joined {
            left.push(arg);
        }
    }
    left
}

/// What a restart runs: Claude resuming the session `on`, or starting it as `mode` says no turn was kept; Codex likewise, `mode` aside.
pub(in crate::workspace) fn line(
    agent: Agent,
    on: &On,
    mode: Mode,
    kept: Vec<String>,
) -> Vec<String> {
    let mut line = vec![agent.word().to_string()];
    line.extend(match (agent, on) {
        (Agent::Codex, On::Id(_) | On::Last) => without_here(kept),
        _ => kept,
    });
    let tail: &[&str] = match (agent, on) {
        (Agent::Claude, On::Id(id)) if mode == Mode::New => &["--session-id", id],
        (Agent::Claude, On::Id(id)) => &["--resume", id],
        (Agent::Claude, On::Last) => &["--continue"],
        (Agent::Codex, On::Id(id)) => &["-c", HERE, "resume", id],
        (Agent::Codex, On::Last) => &["-c", HERE, "resume", "--last"],
        (_, On::New) => &[],
    };
    line.extend(tail.iter().map(|word| word.to_string()));
    line
}

/// A tab's own `claude` arguments again, resuming `id`, or starting it as `mode` says, else continuing.
pub(in crate::workspace) fn respawned(
    args: &[String],
    id: Option<&str>,
    mode: Mode,
) -> Vec<String> {
    let on = id.map_or(On::Last, |id| On::Id(id.to_string()));
    let mut line = line(Agent::Claude, &on, mode, kept(args, &CLAUDE));
    line.remove(0);
    line
}
