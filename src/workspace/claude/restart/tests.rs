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
fn a_restart_keeps_the_model_and_permission_flags_alone() {
    let args = strings(&[
        "--model",
        "claude-opus-4-5[1m]",
        "--verbose",
        "--permission-mode=plan",
        "--dangerously-skip-permissions",
        "--resume",
        ID,
        "--model",
    ]);
    let wanted = [
        "--model",
        "claude-opus-4-5[1m]",
        "--permission-mode=plan",
        "--dangerously-skip-permissions",
    ];
    assert_eq!(kept(&args), strings(&wanted), "a flag with no value goes");
}

#[test]
fn the_line_resumes_by_id_else_continues() {
    let flags = strings(&["--model", "opus"]);
    let line_by_id = line(Agent::Claude, Some(ID), flags.clone());
    assert_eq!(
        line_by_id,
        strings(&["claude", "--model", "opus", "--resume", ID])
    );
    let last = line(Agent::Claude, None, flags);
    assert_eq!(last, strings(&["claude", "--model", "opus", "--continue"]));
    let codex = line(Agent::Codex, Some(ID), Vec::new());
    let wanted = ["codex", "-c", "tui.resume_cwd=current", "resume", ID];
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
