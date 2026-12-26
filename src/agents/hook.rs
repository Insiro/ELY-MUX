//! `elyterminal agent-hook AGENT`: the SessionStart hook both agents run, which writes one spool line naming its tab's session, answers with a hint of the notes, and always succeeds.

use std::{
    ffi::OsString,
    io::{self, Read as _, Write as _},
};

use super::{Agent, PANE, SPOOL, procs::agent_at};

/// The command's word after the program.
pub const WORD: &str = "agent-hook";
/// The most of the hook's input a line keeps: a payload cut there no longer parses.
const LIMIT: usize = 64 << 10;

/// Whether Codex's app server ran the hook under `above`, its programs' arguments, nearest first, and not a tab's own Codex; none when no Codex did.
pub fn served(above: &[Vec<String>]) -> Option<bool> {
    above.iter().find_map(|args| {
        let at = agent_at(args, Agent::Codex)?;
        Some(args[at..].iter().any(|arg| arg == "app-server"))
    })
}

/// The spool line for tab `pane` and agent `agent`, its hook's `input` the payload, `served` for Codex by its app server or not; none unless the tab and its spool are named, the agent is one of ours and the input holds something.
pub fn line(
    pane: &str,
    spool_set: bool,
    agent: &str,
    served: Option<bool>,
    input: &[u8],
) -> Option<String> {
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
    let served = served.map_or_else(String::new, |served| format!(",\"served\":{served}"));
    Some(format!(
        "{{\"payload\":{payload},\"pane\":\"{pane}\",\"agent\":\"{agent}\"{served}}}\n"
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
    let served = (agent == Agent::Codex.word())
        .then(|| served(&crate::term::lineage::above()))
        .flatten();
    let line = line(&pane, spool.is_some(), agent, served, &input);
    let (Some(spool), Some(line)) = (&spool, line) else {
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
            line(PANE, true, "claude", None, input),
            Some(format!(
                "{{\"payload\":{{\"session_id\":\"x\"}},\"pane\":\"{PANE}\",\"agent\":\"claude\"}}\n"
            ))
        );
        assert_eq!(line("0b5fX", true, "claude", None, input), None);
        assert_eq!(line("", true, "claude", None, input), None);
        assert_eq!(line(PANE, false, "claude", None, input), None);
        assert_eq!(line(PANE, true, "vim", None, input), None);
        assert_eq!(line(PANE, true, "codex", None, b""), None);
        assert_eq!(line(PANE, true, "codex", None, b"\r\n"), None);
        let cut = line(PANE, true, "codex", None, b"{\"a\":1}\r\n").unwrap();
        assert!(cut.starts_with("{\"payload\":{\"a\":1},"), "{cut}");
    }

    #[test]
    fn a_codex_start_says_whether_its_app_server_ran_it() {
        let words = |words: &[&str]| {
            words
                .iter()
                .map(|word| word.to_string())
                .collect::<Vec<_>>()
        };
        let (tab, shell) = (words(&["codex", "--no-daemon"]), words(&["-zsh", "-i"]));
        let sh = words(&["/bin/sh", "-c", "'/Applications/ELY Mux' agent-hook codex"]);
        assert_eq!(served(&[tab.clone(), shell.clone()]), Some(false));
        assert_eq!(served(&[sh, tab.clone()]), Some(false), "through a shell");
        // As 0.180.0's daemon runs it, under the first tab's own codex.
        let daemon = words(&["/x/bin/codex", "app-server", "--listen", "unix://"]);
        assert_eq!(served(&[daemon, tab, shell.clone()]), Some(true));
        let npm = words(&["node", "/x/@openai/codex/bin/codex.js", "app-server"]);
        assert_eq!(served(&[npm]), Some(true));
        assert_eq!(served(&[shell]), None);
        let line = line(PANE, true, "codex", Some(true), b"{}").unwrap();
        assert!(
            line.ends_with("\"agent\":\"codex\",\"served\":true}\n"),
            "{line}"
        );
    }

    #[test]
    fn line_cuts_input_at_64_kib() {
        let input = vec![b'x'; 70_000];
        let line = line(PANE, true, "claude", None, &input).unwrap();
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
