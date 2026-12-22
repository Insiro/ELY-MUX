//! The Claude or Codex a tab's shell runs, found among its processes.

use std::path::Path;

use super::Agent;

/// The runtimes an agent may run under.
const RUNTIMES: [&str; 2] = ["node", "bun"];

/// An agent a tab runs: it, and on Windows every process under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Running {
    pub agent: Agent,
    /// Its own process, whose file Claude names by pid; never one under it.
    pub pid: u32,
}

/// Whether `arg` names a program called `name`, or `name.exe`.
pub fn named(arg: &str, name: &str) -> bool {
    let Some(file) = Path::new(arg).file_name().and_then(|file| file.to_str()) else {
        return false;
    };
    let file = file.to_ascii_lowercase();
    let file = file.strip_suffix(".exe").unwrap_or(&file);
    file == name
        || file
            .strip_prefix(name)
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(triple)
}

/// Whether `text` is a target triple, as winget's and npm's Codex binaries carry in their names: `x86_64-pc-windows-msvc`.
fn triple(text: &str) -> bool {
    const SYSTEMS: [&str; 5] = [
        "pc-windows-msvc",
        "pc-windows-gnu",
        "apple-darwin",
        "unknown-linux-gnu",
        "unknown-linux-musl",
    ];
    ["x86_64", "aarch64"].iter().any(|arch| {
        text.strip_prefix(arch)
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(|system| SYSTEMS.contains(&system))
    })
}

/// Whether a runtime's script `arg` is `agent`'s: its own name, as a link names it, or its npm package's entry.
fn script_of(arg: &str, agent: Agent) -> bool {
    let path = Path::new(arg);
    let stem = path.file_stem().and_then(|stem| stem.to_str());
    if stem == Some(agent.word()) {
        return true;
    }
    let package = match agent {
        Agent::Claude => ["@anthropic-ai", "claude-code"],
        Agent::Codex => ["@openai", "codex"],
    };
    let parts: Vec<_> = path.components().map(|part| part.as_os_str()).collect();
    parts
        .windows(2)
        .any(|pair| pair[0] == package[0] && pair[1] == package[1])
}

/// Where `agent`'s own arguments start in a program's: past its program, run itself or by node or bun.
pub fn agent_at(args: &[String], agent: Agent) -> Option<usize> {
    match args {
        [first, ..] if named(first, agent.word()) => Some(1),
        [first, second, ..]
            if RUNTIMES.iter().any(|runtime| named(first, runtime)) && script_of(second, agent) =>
        {
            Some(2)
        }
        _ => None,
    }
}

/// The agent a program's `args` run, if any.
pub fn agent_in(args: &[String]) -> Option<Agent> {
    [Agent::Claude, Agent::Codex]
        .into_iter()
        .find(|agent| agent_at(args, *agent).is_some())
}

/// The agents under `shell`; none known when a runtime's arguments do not read. `args` reads a runtime's arguments and `born` when a process started: a child that started before its parent holds a parent id that passed on, so it is not followed.
#[cfg(windows)]
pub fn under(
    processes: &[(u32, u32, String)],
    args: &dyn Fn(u32) -> Option<Vec<String>>,
    born: &dyn Fn(u32) -> Option<u64>,
    shell: u32,
) -> Option<Vec<Running>> {
    let (mut under, mut found, mut at) = (vec![shell], Vec::new(), 0);
    while let Some(&pid) = under.get(at) {
        at += 1;
        let name = processes
            .iter()
            .find(|(id, ..)| *id == pid)
            .map(|(.., name)| name.as_str())
            .unwrap_or_default();
        let agent = if pid == shell {
            None
        } else if RUNTIMES.iter().any(|runtime| named(name, runtime)) {
            agent_in(&args(pid)?)
        } else {
            agent_in(&[name.to_string()])
        };
        if let Some(agent) = agent {
            found.push(Running { agent, pid });
            continue;
        }
        let parent = born(pid);
        for (child, ..) in processes.iter().filter(|(_, of, _)| *of == pid) {
            let older = parent
                .zip(born(*child))
                .is_some_and(|(parent, child)| child < parent);
            // A parent id outlives its process, so a stale one may lead back up.
            if !older && !under.contains(child) {
                under.push(*child);
            }
        }
    }
    Some(found)
}

/// The agent leading a tab's foreground: its group's leader, as a restart reads it.
#[cfg(unix)]
pub fn of_job(job: Option<&(i32, Vec<String>)>) -> Vec<Running> {
    let Some((group, args)) = job else {
        return Vec::new();
    };
    let Ok(pid) = u32::try_from(*group) else {
        return Vec::new();
    };
    agent_in(args)
        .map(|agent| Running { agent, pid })
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| arg.to_string()).collect()
    }

    #[test]
    fn agent_in_reads_a_bare_exe_and_a_runtime() {
        assert_eq!(agent_in(&words(&["CLAUDE.EXE"])), Some(Agent::Claude));
        assert_eq!(
            agent_in(&words(&["/u/bin/claude", "-r"])),
            Some(Agent::Claude)
        );
        assert_eq!(
            agent_in(&words(&["node", "/u/lib/codex"])),
            Some(Agent::Codex)
        );
        let cli = ["node", "/n/node_modules/@anthropic-ai/claude-code/cli.js"];
        assert_eq!(agent_in(&words(&cli)), Some(Agent::Claude));
        assert_eq!(agent_in(&words(&["vim", "claude"])), None);
        assert_eq!(agent_in(&words(&["node", "server.js"])), None);
        assert_eq!(agent_in(&[]), None);
        let vendored = ["/n/@openai/codex/vendor/codex-aarch64-apple-darwin", "exec"];
        assert_eq!(agent_in(&words(&vendored)), Some(Agent::Codex));
        assert_eq!(agent_in(&words(&["codex-command-runner.exe"])), None);
        assert_eq!(agent_in(&words(&["codex-code-mode-host.exe"])), None);
    }

    #[cfg(windows)]
    #[test]
    fn agent_in_reads_windows_paths() {
        assert_eq!(
            agent_in(&words(&["C:\\x\\claude.exe"])),
            Some(Agent::Claude)
        );
        let npm = [
            "C:\\nodejs\\node.exe",
            "C:\\npm\\node_modules\\@openai\\codex\\bin\\codex.js",
        ];
        assert_eq!(agent_in(&words(&npm)), Some(Agent::Codex));
        let winget = ["C:\\WinGet\\Packages\\OpenAI.Codex\\codex-x86_64-pc-windows-msvc.exe"];
        assert_eq!(agent_in(&words(&winget)), Some(Agent::Codex));
    }

    #[cfg(windows)]
    fn tree() -> Vec<(u32, u32, String)> {
        [
            (10, 1, "pwsh.exe"),
            (20, 10, "node.exe"),
            (30, 20, "codex.exe"),
            (40, 30, "rg.exe"),
            (50, 1, "codex.exe"),
        ]
        .into_iter()
        .map(|(pid, of, name)| (pid, of, name.to_string()))
        .collect()
    }

    #[cfg(windows)]
    fn npm(pid: u32) -> Option<Vec<String>> {
        Some(match pid {
            20 => words(&[
                "node",
                "C:\\npm\\node_modules\\@openai\\codex\\bin\\codex.js",
            ]),
            _ => Vec::new(),
        })
    }

    #[cfg(windows)]
    #[test]
    fn under_finds_an_agent_two_levels_down() {
        let found = under(&tree(), &npm, &|pid| Some(pid.into()), 10);
        let codex = Running {
            agent: Agent::Codex,
            pid: 20,
        };
        assert_eq!(found, Some(vec![codex]));
    }

    #[cfg(windows)]
    #[test]
    fn under_survives_a_parent_id_loop() {
        let looped = vec![(10, 11, "a.exe".to_string()), (11, 10, "b.exe".to_string())];
        assert_eq!(
            under(&looped, &|_| Some(Vec::new()), &|_| None, 10),
            Some(Vec::new())
        );
    }

    #[cfg(windows)]
    #[test]
    fn under_does_not_follow_a_child_older_than_its_parent() {
        let tree = vec![
            (10, 1, "pwsh.exe".to_string()),
            (30, 10, "claude.exe".to_string()),
        ];
        let born = |pid: u32| Some(if pid == 30 { 5 } else { 9 });
        assert_eq!(
            under(&tree, &|_| Some(Vec::new()), &born, 10),
            Some(Vec::new())
        );
        assert_eq!(
            under(&tree, &|_| Some(Vec::new()), &|_| None, 10).map(|found| found.len()),
            Some(1)
        );
    }

    #[cfg(windows)]
    #[test]
    fn under_is_unknown_when_a_runtime_s_arguments_do_not_read() {
        let unread = |pid: u32| if pid == 20 { None } else { npm(pid) };
        assert_eq!(under(&tree(), &unread, &|_| None, 10), None);
    }

    #[cfg(unix)]
    #[test]
    fn of_job_reads_the_foreground_leader() {
        let job = (42, words(&["/u/bin/claude"]));
        assert_eq!(
            of_job(Some(&job)),
            vec![Running {
                agent: Agent::Claude,
                pid: 42
            }]
        );
        assert!(of_job(Some(&(7, words(&["vim"])))).is_empty());
        assert!(of_job(None).is_empty());
    }
}
