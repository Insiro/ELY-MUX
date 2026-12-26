use std::path::Path;

use super::{args::codex_on, *};
use crate::agents::procs::agent_at;

const ID: &str = "6f1c2b3a-4d5e-4f60-8a7b-9c0d1e2f3a4b";

fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| word.to_string()).collect()
}

#[test]
fn a_job_s_agent_is_found_run_itself_or_by_node() {
    let native = strings(&["claude", "--model", "opus"]);
    assert_eq!(agent_at(&native, Agent::Claude), Some(1));
    let node = strings(&["node", "/opt/homebrew/bin/claude", "-c"]);
    assert_eq!(agent_at(&node, Agent::Claude), Some(2));
    let codex = strings(&["/usr/local/bin/codex", "resume"]);
    assert_eq!(agent_at(&codex, Agent::Codex), Some(1));
    assert_eq!(agent_at(&codex, Agent::Claude), None);
    let vim = strings(&["vim", "claude"]);
    assert_eq!(agent_at(&vim, Agent::Claude), None, "a file named claude");
    let deep = strings(&["sh", "-c", "claude"]);
    assert_eq!(agent_at(&deep, Agent::Claude), None);
    assert_eq!(agent_at(&[], Agent::Claude), None);
}

#[test]
fn a_shell_s_job_reads_as_idle_an_agent_another_or_hidden() {
    assert_eq!(job_of(false, None), Job::Idle);
    assert_eq!(job_of(true, None), Job::Hidden, "Windows shows no group");
    let claude = (7, strings(&["claude"]));
    assert_eq!(job_of(true, Some(&claude)), Job::Agent(Agent::Claude));
    let codex = (7, strings(&["node", "/x/codex", "resume"]));
    assert_eq!(job_of(true, Some(&codex)), Job::Agent(Agent::Codex));
    let tmux = (7, strings(&["tmux", "attach"]));
    assert_eq!(job_of(true, Some(&tmux)), Job::Other);
    assert_eq!(job_of(true, Some(&(7, Vec::new()))), Job::Other, "unread");
}

#[test]
fn claude_keeps_the_flags_its_help_lists_but_its_session_and_prompts() {
    let args = strings(&[
        "fix the bug",
        "--model",
        "claude-opus-4-5[1m]",
        "--verbose",
        "again",
        "--permission-mode=plan",
        "--add-dir",
        "/a",
        "/b",
        "--settings",
        "/x/s.json",
        "--dangerously-skip-permissions",
        "--debug",
        "api",
        "--resume",
        ID,
        "-c",
        "--session-id",
        "x",
        "-w",
        "tree",
        "-p",
        "last words",
    ]);
    let wanted = [
        "--model",
        "claude-opus-4-5[1m]",
        "--verbose",
        "--permission-mode=plan",
        "--add-dir",
        "/a",
        "/b",
        "--settings",
        "/x/s.json",
        "--dangerously-skip-permissions",
        "--debug",
        "api",
    ];
    let kept = kept(&args, &CLAUDE);
    assert_eq!(kept, strings(&wanted));
    let names = [
        "--model",
        "--verbose",
        "--permission-mode",
        "--add-dir",
        "--settings",
        "--dangerously-skip-permissions",
        "--debug",
    ];
    assert_eq!(flags(&kept), names, "no value reaches the log");
}

#[test]
fn codex_keeps_its_flags_but_its_resume() {
    let args = strings(&[
        "-c",
        "model=o3",
        "--yolo",
        "-i",
        "a.png",
        "b.png",
        "-s",
        "read-only",
        "resume",
        "--last",
        ID,
        "go on",
        "--env",
        "e1",
    ]);
    let wanted = [
        "-c",
        "model=o3",
        "--yolo",
        "-i",
        "a.png",
        "b.png",
        "-s",
        "read-only",
    ];
    assert_eq!(kept(&args, &CODEX), strings(&wanted));
}

#[test]
fn the_line_resumes_by_id_else_continues() {
    let flags = strings(&["--model", "opus"]);
    let line_by_id = line(
        Agent::Claude,
        &On::Id(ID.into()),
        Mode::Resume,
        flags.clone(),
    );
    let wanted = ["claude", "--model", "opus", "--resume", ID];
    assert_eq!(line_by_id, strings(&wanted));
    let last = line(Agent::Claude, &On::Last, Mode::Resume, flags);
    assert_eq!(last, strings(&["claude", "--model", "opus", "--continue"]));
    let codex = line(
        Agent::Codex,
        &On::Id(ID.into()),
        Mode::Resume,
        strings(&["--yolo"]),
    );
    let wanted = [
        "codex",
        "--yolo",
        "-c",
        "tui.resume_cwd=current",
        "resume",
        ID,
    ];
    assert_eq!(codex, strings(&wanted));
}

#[test]
fn a_tab_s_own_claude_resumes_without_its_old_session_flags() {
    let args = strings(&[
        "--model",
        "opus",
        "--resume",
        "--verbose",
        "-r",
        "picked",
        "--session-id",
        "x",
        "--continue",
        "-c",
        "--resume=y",
        "--session-id=z",
    ]);
    let wanted = ["--model", "opus", "--verbose", "--resume", ID];
    assert_eq!(respawned(&args, Some(ID), Mode::Resume), strings(&wanted));
    let bare = respawned(&[], None, Mode::Resume);
    assert_eq!(bare, strings(&["--continue"]));
}

#[test]
fn an_unlisted_flag_stays_a_switch_only_before_a_flag_or_the_end() {
    let args = strings(&[
        "--brand-new",
        "value",
        "--chrome",
        "--model",
        "opus",
        "--other",
    ]);
    let wanted = ["--chrome", "--model", "opus", "--other"];
    assert_eq!(kept(&args, &CLAUDE), strings(&wanted));
}

#[test]
fn everything_after_a_double_dash_goes() {
    let args = strings(&["--verbose", "--", "--model", "opus", "a prompt"]);
    assert_eq!(kept(&args, &CLAUDE), strings(&["--verbose"]));
}

#[test]
fn a_session_without_a_turn_starts_under_its_id_again() {
    let flags = strings(&["--model", "opus"]);
    let wanted = ["claude", "--model", "opus", "--session-id", ID];
    assert_eq!(
        line(Agent::Claude, &On::Id(ID.into()), Mode::New, flags.clone()),
        strings(&wanted),
        "claude finds no conversation to resume"
    );
    assert_eq!(
        respawned(&flags, Some(ID), Mode::New),
        strings(&wanted[1..])
    );
}

#[test]
fn prompt_files_stay_and_a_picker_s_flag_goes() {
    let args = strings(&["--append-system-prompt-file", "/x/p.md", "fix it"]);
    assert_eq!(kept(&args, &CLAUDE), args[..2]);
    let args = strings(&["--yolo", "resume", "--include-non-interactive", ID]);
    assert_eq!(kept(&args, &CODEX), strings(&["--yolo"]));
}

#[test]
fn a_codex_without_a_turn_is_on_the_session_its_line_names_or_on_none() {
    let on = |args: &[&str]| codex_on(&strings(args));
    assert_eq!(on(&[]), Some(On::New));
    assert_eq!(on(&["-m", "o3", "--yolo"]), Some(On::New));
    let id = Some(On::Id(ID.into()));
    assert_eq!(on(&["-c", "tui.resume_cwd=current", "resume", ID]), id);
    assert_eq!(on(&["resume", "--cd", "/x", ID, "go on"]), id);
    assert_eq!(on(&["resume", "--last"]), Some(On::Last));
    assert_eq!(on(&["resume", "--last", "go on"]), Some(On::Last));
    for unsaid in [
        &["resume"][..],
        &["resume", "a name"],
        &["fork", ID],
        &["fix the bug"],
        &["--", "--last"],
    ] {
        assert_eq!(on(unsaid), None, "{unsaid:?}");
    }
    let new = line(Agent::Codex, &On::New, Mode::Resume, strings(&["--yolo"]));
    assert_eq!(new, strings(&["codex", "--yolo"]), "no other's last");
}

#[test]
fn a_value_no_shell_takes_typed_is_told_by_its_flag_alone() {
    let posix = |word: &str| !word.contains('\n');
    let cmd = |word: &str| !word.contains(['\n', '%', '!', '"']);
    let args = strings(&["--model", "opus", "--append-system-prompt", "a\nsecret"]);
    let flag = Some("--append-system-prompt".to_string());
    assert_eq!(untyped(&args, posix), flag);
    let args = strings(&["--verbose", "--settings={\"a\":\"100%\"}"]);
    assert_eq!(untyped(&args, posix), None);
    assert_eq!(untyped(&args, cmd), Some("--settings".to_string()));
}

#[test]
fn a_short_flag_s_joined_value_is_its_own() {
    let args = strings(&["-mo3", "-C../x", "-cmodel_x=1", "resume", ID]);
    assert_eq!(kept(&args, &CODEX), args[..3]);
    assert_eq!(codex_on(&args), Some(On::Id(ID.into())));
    assert_eq!(flags(&args[..3]), ["-m", "-C", "-c"], "no value is logged");
    let args = strings(&["-rpicked", "--verbose"]);
    assert_eq!(kept(&args, &CLAUDE), args[1..]);
}

#[test]
fn a_codex_restarted_again_runs_the_same_line() {
    let again = |line_was: &[String], on: &On| {
        line(Agent::Codex, on, Mode::Resume, kept(&line_was[1..], &CODEX))
    };
    for on in [On::Id(ID.into()), On::Last] {
        let own = strings(&["codex", "-c", "x=y", "--yolo"]);
        let first = again(&own, &on);
        let here = ["-c", "tui.resume_cwd=current"];
        assert_eq!(first[..6], [&own[..], &strings(&here)].concat());
        assert_eq!(again(&first, &on), first);
        for joined in [
            "-ctui.resume_cwd=current",
            "-c=tui.resume_cwd=current",
            "--config=tui.resume_cwd=current",
        ] {
            let joined = strings(&["codex", "-c", "x=y", joined, "--yolo"]);
            assert_eq!(again(&joined, &on), first);
        }
        let other = strings(&["codex", "-c", "tui.resume_cwd=session"]);
        assert_eq!(again(&other, &on)[..3], other, "the user's own stays");
    }
}

#[test]
fn a_next_try_types_the_first_one_s_flags_and_session() {
    for (agent, args, flags) in [
        (
            Agent::Claude,
            &["claude", "--model", "opus", "--permission-mode", "plan"][..],
            "--model opus --permission-mode plan",
        ),
        (
            Agent::Codex,
            &["codex", "--yolo", "resume", ID],
            "--yolo -c tui.resume_cwd=current",
        ),
    ] {
        let on = Some(On::Id(ID.into()));
        let folder = Path::new("/dev/x");
        let again = first(agent, on, folder, Some(&(7, strings(args))));
        assert_eq!(again.group, Some(7));
        // The agent ended meanwhile, so its arguments read no more.
        assert_eq!(again.next(None, folder), Some(Try::Look));
        let line = line(agent, &again.on.unwrap(), Mode::Resume, again.kept);
        let word = agent.word();
        let resume = if agent == Agent::Claude {
            "--resume"
        } else {
            "resume"
        };
        assert_eq!(line.join(" "), format!("{word} {flags} {resume} {ID}"));
    }
}

#[test]
fn a_first_try_at_the_prompt_carries_its_session_alone() {
    let on = Some(On::Id(ID.into()));
    let again = first(Agent::Claude, on.clone(), Path::new("/dev/x"), None);
    assert_eq!((again.group, again.kept.len()), (None, 0));
    assert_eq!(again.on, on);
}
