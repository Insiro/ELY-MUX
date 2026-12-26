//! A Claude tab's shell runs `claude` once at its first prompt, as a command line of its own on the terminal.

use std::sync::atomic::AtomicUsize;

use crate::{
    agents::ended::{BACK, Next, Sees, Stuck, Wait, sees},
    projects::claude::{self as session, End, Heard, Watch},
};

use super::*;

/// A fake `claude` and `codex`, which log their arguments and whether they hold the terminal, and a prelude, each logging to the folder's `log`.
fn fakes(name: &str) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    static FAKES: AtomicUsize = AtomicUsize::new(0);
    let at = FAKES.fetch_add(1, Ordering::Relaxed);
    let bin = folder(&format!("claude-bin-{name}-{at}"));
    let log = bin.join("log");
    let claude = concat!(
        "t0=no t1=no\n[ -t 0 ] && t0=yes\n[ -t 1 ] && t1=yes\n",
        "printf '%s %s tty %s %s\\n' \"${0##*/}\" \"$*\" $t0 $t1 >> \"$ELY_TEST_LOG\"\n",
        "printf 'env %s|%s|%s\\n' \"${ELY_CLAUDE-unset}\" \"${ELY_CLAUDE_PRELUDE-unset}\" \"${ELY_MUX_AGENT-unset}\" >> \"$ELY_TEST_LOG\"\n",
        "[ $t0 = yes ] && [ $t1 = yes ] || exit 9\nexit 3\n",
    );
    let scripts = [
        ("claude", claude),
        ("codex", claude),
        ("claude-pre", "echo pre >> \"$ELY_TEST_LOG\"\n"),
    ];
    for (name, body) in scripts {
        let path = bin.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}")).expect("a fake");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("755");
    }
    (bin, log)
}

/// Starts `shell` asked for `ask`, with the prelude and `files` under HOME, and its log.
fn start(shell: &str, ask: &str, files: &[(&str, &str)]) -> (Run, PathBuf, PathBuf) {
    let (bin, log) = fakes(shell.rsplit('/').next().expect("a name"));
    let path = format!("{}:{}", bin.display(), env::var("PATH").unwrap_or_default());
    let env = vec![
        ("PATH".into(), path),
        ("ELY_TEST_LOG".into(), log.display().to_string()),
        ("ELY_CLAUDE".into(), ask.into()),
        ("ELY_CLAUDE_PRELUDE".into(), "claude-pre".into()),
        ("ELY_MUX_AGENT".into(), "codex".into()),
    ];
    // macOS's /etc/profile runs path_helper, which puts the system's folders, Homebrew's among them, ahead of PATH: a bash login sets the fakes first again.
    let mut files: Vec<(String, String)> = files
        .iter()
        .map(|(name, text)| (name.to_string(), text.to_string()))
        .collect();
    let fix = format!("\nPATH='{}':$PATH\n", bin.display());
    match files.iter_mut().find(|(name, _)| name == ".bash_profile") {
        Some((_, text)) => text.push_str(&fix),
        None => files.push((".bash_profile".into(), fix)),
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    (Run::with(shell, &files, env), bin, log)
}

/// What the watch makes of `marks`, and the mark that ended it.
fn watched(marks: &[Mark]) -> Vec<(End, Heard)> {
    let mut watch = Watch::default();
    let heard = marks.iter().map(|mark| match mark {
        Mark::Prompt(_) => Heard::Prompt,
        Mark::Input => Heard::Input,
        Mark::Output => Heard::Output,
        Mark::Done(status) => Heard::Done(*status),
        Mark::Unstarted => Heard::Unstarted,
    });
    heard
        .filter_map(|mark| watch.hear(mark).map(|end| (end, mark)))
        .collect()
}

/// Runs Claude in `shell` once, on the terminal, its exit heard, then a command of the user's; `files` slow the start, and with `ahead` a line is typed before it.
fn runs_once(shell: &str, mode: session::Mode, files: &[(&str, &str)], ahead: bool) {
    let word = match mode {
        session::Mode::New => "claude --session-id",
        session::Mode::Resume => "claude --resume",
        session::Mode::Codex => "codex -c tui.resume_cwd=current resume",
        session::Mode::CodexNew => "codex",
    };
    // A fresh Codex names its own id.
    let id = match mode {
        session::Mode::CodexNew => String::new(),
        _ => session::new_id(),
    };
    let (mut run, bin, log) = start(shell, &session::env(&id, mode), files);
    if ahead {
        run.pty.write(b"echo AHE''AD\r".to_vec());
    }
    // fish runs Claude's line at the key the app sends once its first prompt reads.
    if shell.ends_with("fish") {
        run.until("the first prompt's input", |run| {
            run.marks.contains(&Mark::Input)
        });
        run.pty.write(session::KEY.as_bytes().to_vec());
    }
    let read = |log: &Path| fs::read_to_string(log).unwrap_or_default();
    run.until("claude's end", |run| {
        run.marks.contains(&Mark::Done(Some(3))) || run.marks.contains(&Mark::Done(Some(9)))
    });
    if ahead {
        // The fake reads no keys, so the line runs after it, a real claude takes them; PowerShell reads its Enter as a newline in the line.
        run.until("the line typed ahead", |run| run.shows("AHE''AD"));
        if !run.shows("\nAHEAD") {
            run.send("");
        }
        run.until("the line typed ahead run", |run| run.shows("\nAHEAD"));
    }
    run.send("echo AF''TER");
    run.until("the next command", |run| run.shows("\nAFTER"));
    assert_eq!(
        read(&log),
        format!("pre\n{word} {id} tty yes yes\nenv unset|unset|codex\n"),
        "{shell}:\n{}",
        run.screen()
    );
    let claude = (End::Exited, Heard::Done(Some(3)));
    assert_eq!(watched(&run.marks), [claude], "{shell}: {:?}", run.marks);
    run.finish();
    fs::remove_dir_all(bin).expect("cleanup");
}

/// A malformed ask starts nothing, says so, and tells the terminal.
fn refuses(shell: &str) {
    let uuid = format!("codex-new:{}", session::new_id());
    for ask in ["new:$(touch /tmp/x)", "codex-new:x", &uuid, "new:"] {
        refuses_ask(shell, ask);
    }
}

fn refuses_ask(shell: &str, ask: &str) {
    let (mut run, bin, log) = start(shell, ask, &[]);
    run.until("the refusal", |run| run.shows("names no Claude session"));
    run.send("echo AF''TER");
    run.until("the next command", |run| run.shows("\nAFTER"));
    run.until("the word that claude does not start", |run| {
        !watched(&run.marks).is_empty()
    });
    assert!(!log.exists(), "{shell} ran something for {ask}");
    let skipped = (End::Skipped, Heard::Unstarted);
    assert_eq!(watched(&run.marks), [skipped], "{shell}: {:?}", run.marks);
    run.finish();
    fs::remove_dir_all(bin).expect("cleanup");
}

#[test]
fn zsh_runs_claude_once() {
    let zsh = installed("zsh");
    runs_once(&zsh, session::Mode::New, &[], false);
    runs_once(&zsh, session::Mode::Resume, &[(".zshrc", "sleep 1")], true);
    runs_once(&zsh, session::Mode::Codex, &[], false);
    runs_once(&zsh, session::Mode::CodexNew, &[], false);
    refuses(&zsh);
}

#[test]
fn bash_runs_claude_once() {
    let bash = installed("bash");
    runs_once(&bash, session::Mode::New, &[], false);
    let slow = [(".bashrc", "sleep 1"), (".bash_profile", "sleep 1")];
    runs_once(&bash, session::Mode::Resume, &slow, true);
    runs_once(&bash, session::Mode::Codex, &[], false);
    runs_once(&bash, session::Mode::CodexNew, &[], false);
    refuses(&bash);
}

#[test]
fn fish_runs_claude_once() {
    let fish = installed("fish");
    runs_once(&fish, session::Mode::New, &[], false);
    let slow = [(".config/fish/config.fish", "sleep 1")];
    runs_once(&fish, session::Mode::Resume, &slow, true);
    runs_once(&fish, session::Mode::Codex, &[], false);
    runs_once(&fish, session::Mode::CodexNew, &[], false);
    refuses(&fish);
}

#[test]
fn pwsh_runs_claude_once() {
    let pwsh = installed("pwsh");
    runs_once(&pwsh, session::Mode::New, &[], false);
    let slow = [(
        ".config/powershell/Microsoft.PowerShell_profile.ps1",
        "Start-Sleep 1",
    )];
    runs_once(&pwsh, session::Mode::Resume, &slow, true);
    runs_once(&pwsh, session::Mode::Codex, &[], false);
    runs_once(&pwsh, session::Mode::CodexNew, &[], false);
    refuses(&pwsh);
}

#[test]
fn bash_runs_claude_after_an_array_prompt_command() {
    let bash = installed("bash");
    let rc = "ua() { echo ua >> \"$ELY_TEST_LOG\"; }\nub() { echo ub >> \"$ELY_TEST_LOG\"; }\nPROMPT_COMMAND=(ua ub)\n";
    let id = session::new_id();
    let ask = session::env(&id, session::Mode::New);
    let (mut run, bin, log) = start(&bash, &ask, &[(".bashrc", rc), (".bash_profile", rc)]);
    run.until("claude's end", |run| {
        run.marks.contains(&Mark::Done(Some(3)))
    });
    run.send("echo AF''TER");
    run.until("the next command", |run| run.shows("\nAFTER"));
    // bash 5.1 runs every element, ours last; older ones run the first alone.
    let version = std::process::Command::new(&bash)
        .args(["-c", "echo $((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1]))"])
        .output()
        .expect("bash runs");
    let arrays = String::from_utf8_lossy(&version.stdout)
        .trim()
        .parse::<u32>()
        .expect("a version")
        >= 501;
    let before = if arrays { "ua\nub\n" } else { "ua\n" };
    let text = fs::read_to_string(&log).expect("the log");
    let first = format!(
        "{before}pre\nclaude --session-id {id} tty yes yes\nenv unset|unset|codex\n{before}"
    );
    assert!(text.starts_with(&first), "{text}");
    assert_eq!(text.matches("claude ").count(), 1, "{text}");
    run.finish();
    fs::remove_dir_all(bin).expect("cleanup");
}

/// The rc files and the shell itself see `ELY_MUX_AGENT` once the integration has loaded.
fn keeps_the_agent(shell: &str, rc: &[&str]) {
    let line = "printf 'rc %s\\n' \"${ELY_MUX_AGENT-unset}\" >> \"$ELY_TEST_LOG\"\n";
    let files: Vec<(&str, &str)> = rc.iter().map(|name| (*name, line)).collect();
    let ask = session::env("", session::Mode::CodexNew);
    let (mut run, bin, log) = start(shell, &ask, &files);
    run.until("codex's end", |run| {
        run.marks.contains(&Mark::Done(Some(3)))
    });
    run.send("echo AGENT=$ELY_MUX_AGENT");
    run.until("the shell's own", |run| run.shows("\nAGENT=codex"));
    let text = fs::read_to_string(&log).expect("the log");
    assert!(text.starts_with("rc codex\n"), "{shell}: {text}");
    run.finish();
    fs::remove_dir_all(bin).expect("cleanup");
}

#[test]
fn zsh_and_bash_keep_the_agent_s_name() {
    keeps_the_agent(&installed("zsh"), &[".zshrc"]);
    keeps_the_agent(&installed("bash"), &[".bashrc", ".bash_profile"]);
}

/// zsh with a fake `claude` and `codex` that run until SIGTERM and end at once as they resume, `rc` its `.zshrc`; each logs.
fn agents(rc: &str) -> (Run, PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    static AGENTS: AtomicUsize = AtomicUsize::new(0);
    let zsh = installed("zsh");
    let at = AGENTS.fetch_add(1, Ordering::Relaxed);
    let bin = folder(&format!("claude-restart-bin-{at}"));
    let log = bin.join("log");
    let fake = concat!(
        "#!/bin/sh\ntrap 'echo term >> \"$ELY_TEST_LOG\"; exit 143' TERM\n",
        "printf '%s %s\\n' \"${0##*/}\" \"$*\" >> \"$ELY_TEST_LOG\"\n",
        "case \"$*\" in *resume*) exit 0;; esac\nwhile :; do sleep 0.1; done\n",
    );
    for name in ["claude", "codex"] {
        fs::write(bin.join(name), fake).expect("a fake");
        fs::set_permissions(bin.join(name), fs::Permissions::from_mode(0o755)).expect("755");
    }
    let path = format!("{}:{}", bin.display(), env::var("PATH").unwrap_or_default());
    let env = vec![
        ("PATH".into(), path),
        ("ELY_TEST_LOG".into(), log.display().to_string()),
    ];
    (Run::with(&zsh, &[(".zshrc", rc)], env), bin, log)
}

/// The group of the job leading `run`'s terminal once its log holds `line`, asked to end.
fn ended(run: &mut Run, log: &Path, line: &str) -> i32 {
    run.until("the agent", |_| {
        fs::read_to_string(log).unwrap_or_default().contains(line)
    });
    let (group, _) = run.pty.job().expect("the foreground").expect("a job");
    crate::term::pty::terminate(group).expect("the group is signalled");
    group
}

/// What `run`'s terminal shows now, as a restart that ended `group` reads it.
fn shown(run: &mut Run, group: i32) -> Sees {
    let at = Instant::now();
    run.until("a look", |_| at.elapsed() >= Duration::from_millis(20));
    let busy = run.marks.iter().rev().find_map(|mark| match mark {
        Mark::Output => Some(true),
        Mark::Done(_) => Some(false),
        _ => None,
    });
    let job = run.pty.job().expect("the foreground");
    let reads = run.pty.reads_keys();
    sees(Some(group), job.as_ref(), busy == Some(true), reads)
}

/// A restart waits out a job the prompt runs in a group of its own, then types.
#[test]
fn a_prompt_s_own_job_does_not_stop_a_restart() {
    let rc = "slow() { sleep 0.4 }\nprecmd_functions+=(slow)\n";
    for (agent, resume) in [("claude", "claude --resume x"), ("codex", "codex resume x")] {
        let (mut run, bin, log) = agents(rc);
        run.send(agent);
        let group = ended(&mut run, &log, agent);
        let (mut wait, mut held) = (Wait::new(Instant::now()), Vec::new());
        loop {
            let sees = shown(&mut run, group);
            if let Sees::Held(program) = &sees {
                held.push(program.clone());
            }
            match wait.next(sees, Instant::now()) {
                Next::Wait => {}
                Next::Type => break,
                Next::Stop(stuck) => panic!("{agent}: {stuck:?}, held by {held:?}"),
            }
        }
        assert!(held.contains(&"sleep".into()), "{agent}: {held:?}");
        run.pty.write(format!("{resume}\r").into_bytes());
        run.until("the resume's end", |run| {
            run.marks.contains(&Mark::Done(Some(0)))
        });
        let text = fs::read_to_string(&log).expect("the log");
        assert_eq!(text, format!("{agent} \nterm\n{resume}\n"));
        run.finish();
        fs::remove_dir_all(bin).expect("cleanup");
    }
}

/// An agent run in a shell inside the tab's leaves that shell, which gets no line.
#[test]
fn a_nested_shell_stops_a_restart_by_its_name() {
    let (mut run, bin, log) = agents("");
    run.send("zsh -f");
    run.until("the nested shell", |run| {
        run.pty.job().ok().flatten().is_some()
    });
    run.send("claude");
    let group = ended(&mut run, &log, "claude");
    let mut wait = Wait::new(Instant::now());
    let zsh = Sees::Held("zsh".into());
    loop {
        let sees = shown(&mut run, group);
        assert_eq!(wait.next(sees.clone(), Instant::now()), Next::Wait);
        if sees == zsh {
            break;
        }
    }
    let stop = Next::Stop(Stuck::Held("zsh".into()));
    assert_eq!(wait.next(zsh, Instant::now() + BACK), stop);
    run.send("exit");
    run.until("the tab's own shell", |run| {
        run.pty.job().ok() == Some(None)
    });
    run.finish();
    fs::remove_dir_all(bin).expect("cleanup");
}

/// A restart's way: the shell's `claude` job read, asked to end by group, then a resume typed at the prompt again.
#[test]
fn a_claude_job_ends_by_its_group_and_resumes_at_the_prompt() {
    let (mut run, bin, log) = agents("");
    run.until("the first prompt", |run| run.marks.contains(&Mark::Input));
    assert_eq!(
        run.pty.job().expect("the foreground"),
        None,
        "the shell reads"
    );
    run.send("claude --model opus --verbose");
    let read = |log: &Path| fs::read_to_string(log).unwrap_or_default();
    run.until("claude's trap", |_| read(&log).contains("--verbose"));
    run.until("claude's job", |run| {
        run.pty
            .job()
            .ok()
            .flatten()
            .is_some_and(|(_, args)| args.len() > 2)
    });
    let (group, args) = run.pty.job().expect("the foreground").expect("a job");
    assert!(
        args.ends_with(&["--model".into(), "opus".into(), "--verbose".into()]),
        "{args:?}"
    );
    crate::term::pty::terminate(group).expect("the group is signalled");
    run.until("claude's end", |run| {
        run.marks.contains(&Mark::Done(Some(143))) && run.pty.job().ok() == Some(None)
    });
    let id = session::new_id();
    run.send(&format!("claude --resume {id}"));
    run.until("the resume's end", |run| {
        run.marks.contains(&Mark::Done(Some(0)))
    });
    let text = fs::read_to_string(&log).expect("the log");
    let wanted = format!("claude --model opus --verbose\nterm\nclaude --resume {id}\n");
    assert_eq!(text, wanted, "{args:?}\n{}", run.screen());
    assert!(
        crate::term::pty::terminate(1).is_err(),
        "init is never signalled"
    );
    run.finish();
    fs::remove_dir_all(bin).expect("cleanup");
}
