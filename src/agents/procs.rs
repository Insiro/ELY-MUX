//! The Claude or Codex a tab's shell runs, found among its processes.

use std::path::Path;

use super::Agent;

/// The runtimes an agent may run under.
const RUNTIMES: [&str; 2] = ["node", "bun"];

/// An agent a tab runs: it, and on Windows every process under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Running {
    pub agent: Agent,
    pub pids: Vec<u32>,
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

/// The agents at or under `shell`, each with every process under it; `args` reads a runtime's arguments.
#[cfg(windows)]
pub fn under(
    processes: &[(u32, u32, String)],
    args: &dyn Fn(u32) -> Vec<String>,
    shell: u32,
) -> Vec<Running> {
    let agent_of = |pid: u32, name: &str| {
        agent_in(&[name.to_string()]).or_else(|| {
            let runtime = RUNTIMES.iter().any(|runtime| named(name, runtime));
            runtime.then(|| agent_in(&args(pid))).flatten()
        })
    };
    let (mut under, mut found, mut at) = (vec![shell], Vec::new(), 0);
    while let Some(&pid) = under.get(at) {
        at += 1;
        let name = processes
            .iter()
            .find(|(id, ..)| *id == pid)
            .map(|(.., name)| name);
        if let Some(agent) = name
            .and_then(|name| agent_of(pid, name))
            .filter(|_| pid != shell)
        {
            found.push(Running {
                agent,
                pids: subtree(processes, pid),
            });
            continue;
        }
        for (child, ..) in processes.iter().filter(|(_, of, _)| *of == pid) {
            // A parent id outlives its process, so a stale one may lead back up.
            if !under.contains(child) {
                under.push(*child);
            }
        }
    }
    found
}

/// `root` and every process under it.
#[cfg(windows)]
fn subtree(processes: &[(u32, u32, String)], root: u32) -> Vec<u32> {
    let (mut pids, mut at) = (vec![root], 0);
    while let Some(&pid) = pids.get(at) {
        at += 1;
        for (child, ..) in processes.iter().filter(|(_, of, _)| *of == pid) {
            if !pids.contains(child) {
                pids.push(*child);
            }
        }
    }
    pids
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
        .map(|agent| Running {
            agent,
            pids: vec![pid],
        })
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
        assert_eq!(
            agent_in(&words(&["C:\\x\\claude.exe"])),
            Some(Agent::Claude)
        );
        assert_eq!(agent_in(&words(&["CLAUDE.EXE"])), Some(Agent::Claude));
        assert_eq!(
            agent_in(&words(&["/u/bin/claude", "-r"])),
            Some(Agent::Claude)
        );
        assert_eq!(
            agent_in(&words(&["node", "/u/lib/codex"])),
            Some(Agent::Codex)
        );
        let npm = [
            "C:\\nodejs\\node.exe",
            "C:\\npm\\node_modules\\@openai\\codex\\bin\\codex.js",
        ];
        assert_eq!(agent_in(&words(&npm)), Some(Agent::Codex));
        let cli = ["node", "/n/node_modules/@anthropic-ai/claude-code/cli.js"];
        assert_eq!(agent_in(&words(&cli)), Some(Agent::Claude));
        assert_eq!(agent_in(&words(&["vim", "claude"])), None);
        assert_eq!(agent_in(&words(&["node", "server.js"])), None);
        assert_eq!(agent_in(&[]), None);
        let winget = ["C:\\WinGet\\Packages\\OpenAI.Codex\\codex-x86_64-pc-windows-msvc.exe"];
        assert_eq!(agent_in(&words(&winget)), Some(Agent::Codex));
        let vendored = ["/n/@openai/codex/vendor/codex-aarch64-apple-darwin", "exec"];
        assert_eq!(agent_in(&words(&vendored)), Some(Agent::Codex));
        assert_eq!(agent_in(&words(&["codex-command-runner.exe"])), None);
        assert_eq!(agent_in(&words(&["codex-code-mode-host.exe"])), None);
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
    #[test]
    fn under_finds_an_agent_two_levels_down_with_its_children() {
        let args = |pid: u32| match pid {
            20 => words(&[
                "node",
                "C:\\npm\\node_modules\\@openai\\codex\\bin\\codex.js",
            ]),
            _ => Vec::new(),
        };
        let found = under(&tree(), &args, 10);
        assert_eq!(
            found,
            vec![Running {
                agent: Agent::Codex,
                pids: vec![20, 30, 40]
            }]
        );
    }

    #[cfg(windows)]
    #[test]
    fn under_survives_a_parent_id_loop() {
        let looped = vec![(10, 11, "a.exe".to_string()), (11, 10, "b.exe".to_string())];
        assert!(under(&looped, &|_| Vec::new(), 10).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn of_job_reads_the_foreground_leader() {
        let job = (42, words(&["/u/bin/claude"]));
        assert_eq!(
            of_job(Some(&job)),
            vec![Running {
                agent: Agent::Claude,
                pids: vec![42]
            }]
        );
        assert!(of_job(Some(&(7, words(&["vim"])))).is_empty());
        assert!(of_job(None).is_empty());
    }
}
