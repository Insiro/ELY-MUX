//! `elyterminal agent-hook` writes the spool line as the hook, and nothing without its tab.

use std::{
    fs,
    io::Write as _,
    path::Path,
    process::{Command, Stdio},
};

const PANE: &str = "0b5f8c4e-6b7a-4d2e-9f1a-2c3d4e5f6a7b";
const INPUT: &str = r#"{"hook_event_name":"SessionStart","session_id":"6f1c2b3a-4d5e-4f60-8a7b-9c0d1e2f3a4b","source":"startup"}"#;

fn hook(spool: &Path, pane: Option<&str>) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_elyterminal"));
    command
        .args(["agent-hook", "claude"])
        .env("ELY_AGENT_SPOOL", spool)
        .env_remove("ELY_PANE")
        .env_remove("ELY_MUX_BIN")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(pane) = pane {
        command.env("ELY_PANE", pane);
    }
    let mut child = command.spawn().expect("the hook starts");
    child
        .stdin
        .take()
        .expect("its input")
        .write_all(format!("{INPUT}\n").as_bytes())
        .expect("its input takes the payload");
    assert!(child.wait().expect("the hook ends").success());
}

#[test]
fn agent_hook_appends_one_line_and_none_without_its_tab() {
    let dir = std::env::temp_dir().join(format!("ely-agent-hook-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("a folder");
    let spool = dir.join("spool.ndjson");
    hook(&spool, Some(PANE));
    let text = fs::read_to_string(&spool).expect("the spool");
    assert_eq!(
        text,
        format!("{{\"payload\":{INPUT},\"pane\":\"{PANE}\",\"agent\":\"claude\"}}\n")
    );
    hook(&spool, None);
    assert_eq!(fs::read_to_string(&spool).expect("the spool"), text);
    fs::remove_dir_all(&dir).expect("the folder goes");
}
