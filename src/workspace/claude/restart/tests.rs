use super::*;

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
    let line_by_id = line(Agent::Claude, Some(ID), flags.clone());
    let wanted = ["claude", "--model", "opus", "--resume", ID];
    assert_eq!(line_by_id, strings(&wanted));
    let last = line(Agent::Claude, None, flags);
    assert_eq!(last, strings(&["claude", "--model", "opus", "--continue"]));
    let codex = line(Agent::Codex, Some(ID), strings(&["--yolo"]));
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
    assert_eq!(respawned(&args, Some(ID)), strings(&wanted));
    let bare = respawned(&[], None);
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
