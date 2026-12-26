//! `elyterminal agent-hook AGENT`: the SessionStart hook both agents run, which writes one spool line naming its tab's session, answers with a hint of the notes, and always succeeds.

use std::{
    ffi::OsString,
    io::{self, Read as _, Write as _},
};

use super::{PANE, SPOOL};

/// The command's word after the program.
pub const WORD: &str = "agent-hook";
/// The most of the hook's input a line keeps: a payload cut there no longer parses.
const LIMIT: usize = 64 << 10;

/// The spool line for tab `pane` and agent `agent`, its hook's `input` the payload; none unless the tab and its spool are named, the agent is one of ours and the input holds something.
pub fn line(pane: &str, spool_set: bool, agent: &str, input: &[u8]) -> Option<String> {
    let tab = !pane.is_empty()
        && pane
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f' | b'-'));
    if !(tab && spool_set && matches!(agent, "claude" | "codex")) {
        return None;
    }
    // JSON strings hold no raw newline, so the payload stays on one line.
    let payload: Vec<u8> = input[..input.len().min(LIMIT)]
        .iter()
        .copied()
        .filter(|byte| !matches!(byte, b'\r' | b'\n'))
        .collect();
    if payload.is_empty() {
        return None;
    }
    let payload = String::from_utf8_lossy(&payload);
    Some(format!(
        "{{\"payload\":{payload},\"pane\":\"{pane}\",\"agent\":\"{agent}\"}}\n"
    ))
}

/// Runs the hook when `args` name it, before any window or log; whether they did. It always succeeds.
pub fn run(args: &[OsString]) -> bool {
    if args.get(1).is_none_or(|word| word != WORD) {
        return false;
    }
    let agent = args
        .get(2)
        .and_then(|agent| agent.to_str())
        .unwrap_or_default();
    let pane = std::env::var(PANE).unwrap_or_default();
    let spool = std::env::var_os(SPOOL).filter(|spool| !spool.is_empty());
    let mut input = Vec::new();
    let stdin = io::stdin();
    let _ = stdin.lock().take(LIMIT as u64).read_to_end(&mut input);
    // The agent waits on a full pipe, so the rest is read and dropped.
    let _ = io::copy(&mut stdin.lock(), &mut io::sink());
    let (Some(spool), Some(line)) = (&spool, line(&pane, spool.is_some(), agent, &input)) else {
        return true;
    };
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    if let Ok(mut file) = options.open(spool) {
        let _ = file.write_all(line.as_bytes());
    }
    crate::notes::agents::hint();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANE: &str = "0b5f8c4e-6b7a-4d2e-9f1a-2c3d4e5f6a7b";

    #[test]
    fn line_keeps_the_script_s_rules() {
        let input = br#"{"session_id":"x"}"#;
        assert_eq!(
            line(PANE, true, "claude", input),
            Some(format!(
                "{{\"payload\":{{\"session_id\":\"x\"}},\"pane\":\"{PANE}\",\"agent\":\"claude\"}}\n"
            ))
        );
        assert_eq!(line("0b5fX", true, "claude", input), None);
        assert_eq!(line("", true, "claude", input), None);
        assert_eq!(line(PANE, false, "claude", input), None);
        assert_eq!(line(PANE, true, "vim", input), None);
        assert_eq!(line(PANE, true, "codex", b""), None);
        assert_eq!(line(PANE, true, "codex", b"\r\n"), None);
        let cut = line(PANE, true, "codex", b"{\"a\":1}\r\n").unwrap();
        assert!(cut.starts_with("{\"payload\":{\"a\":1},"), "{cut}");
    }

    #[test]
    fn line_cuts_input_at_64_kib() {
        let input = vec![b'x'; 70_000];
        let line = line(PANE, true, "claude", &input).unwrap();
        let payload = line.strip_prefix("{\"payload\":").unwrap();
        let payload = &payload[..payload.find(",\"pane\"").unwrap()];
        assert_eq!(payload.len(), 65_536);
    }

    #[test]
    fn run_answers_only_its_word() {
        let args = |words: &[&str]| words.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(!run(&args(&["elyterminal"])));
        assert!(!run(&args(&["elyterminal", "D:\\Dev"])));
    }
}
