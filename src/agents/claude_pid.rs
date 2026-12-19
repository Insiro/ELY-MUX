//! The session a running Claude names in `sessions/PID.json`, which it writes for every interactive process.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail, ensure};
use serde_json::Value;

use crate::projects::claude;

/// The session a Claude process runs, and its folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Live {
    pub id: String,
    pub cwd: Option<PathBuf>,
}

/// `text`, Claude's file for process `pid`: its session, while it is that interactive process's; `born`, the process's start in Windows' ticks, refuses a file an earlier process of that pid left.
pub fn parse(text: &str, pid: u32, born: Option<u64>) -> anyhow::Result<Live> {
    let Value::Object(file) =
        serde_json::from_str(text).context("claude: a session file is not JSON")?
    else {
        bail!("claude: a session file is not an object");
    };
    let named = file.get("pid").and_then(Value::as_u64);
    ensure!(
        named == Some(pid.into()),
        "claude: the file for {pid} names pid {named:?}"
    );
    let start = file
        .get("procStart")
        .and_then(Value::as_str)
        .and_then(|start| start.parse::<u64>().ok());
    if let Some((start, born)) = start.zip(born) {
        ensure!(
            start == born,
            "claude: the file for {pid} is an earlier process's, started at {start}, not {born}"
        );
    }
    let kind = file.get("kind").and_then(Value::as_str);
    ensure!(
        kind == Some("interactive"),
        "claude: process {pid} is {kind:?}, not interactive"
    );
    let id = file
        .get("sessionId")
        .and_then(Value::as_str)
        .with_context(|| format!("claude: process {pid}'s file names no session"))?;
    ensure!(
        claude::valid(id),
        "claude: process {pid} names session {id:?}"
    );
    let cwd = file
        .get("cwd")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .filter(|cwd| cwd.is_absolute());
    Ok(Live { id: id.into(), cwd })
}

/// The session process `pid`, started at `born`, names under Claude's folder `dir`; what does not read is logged.
pub fn find(dir: &Path, pid: u32, born: Option<u64>) -> Option<Live> {
    let path = dir.join("sessions").join(format!("{pid}.json"));
    let text = std::fs::read_to_string(&path).ok()?;
    parse(&text, pid, born)
        .inspect_err(|error| log::debug!("{error:#}"))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "73dabcea-5451-46b6-82fd-0fca607adbad";
    #[cfg(windows)]
    const CWD: &str = "D:\\\\Dev\\\\x";
    #[cfg(unix)]
    const CWD: &str = "/dev/x";

    fn session(pid: u32, id: &str, kind: &str) -> String {
        format!(
            r#"{{"pid":{pid},"sessionId":"{id}","cwd":"{CWD}","kind":"{kind}","version":"2.1.352"}}"#
        )
    }

    #[test]
    fn parses_an_interactive_session() {
        let live = parse(&session(3460, ID, "interactive"), 3460, None).unwrap();
        assert_eq!(live.id, ID);
        let cwd = CWD.replace("\\\\", "\\");
        assert_eq!(live.cwd, Some(PathBuf::from(cwd)));
    }

    #[test]
    fn refuses_another_pid_another_kind_a_bad_id_and_cut_json() {
        assert!(parse(&session(3460, ID, "interactive"), 3461, None).is_err());
        assert!(parse(&session(3460, ID, "print"), 3460, None).is_err());
        assert!(parse(&session(3460, "x", "interactive"), 3460, None).is_err());
        assert!(parse(r#"{"pid":3460,"sessio"#, 3460, None).is_err());
        assert!(parse("", 3460, None).is_err());
    }

    #[test]
    fn refuses_a_file_an_earlier_process_of_that_pid_left() {
        let text = session(3460, ID, "interactive")
            .replace(r#""kind""#, r#""procStart":"134421351293901741","kind""#);
        assert!(parse(&text, 3460, Some(134421351293901741)).is_ok());
        assert!(parse(&text, 3460, Some(134421351293901742)).is_err());
        assert!(
            parse(&text, 3460, None).is_ok(),
            "a start that does not read"
        );
    }

    #[test]
    fn find_reads_only_the_pid_it_is_given() {
        let dir = std::env::temp_dir().join(format!("ely-claude-pid-{}", std::process::id()));
        let sessions = dir.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(sessions.join("20.json"), session(20, ID, "interactive")).unwrap();
        std::fs::write(sessions.join("30.json"), "{").unwrap();
        assert_eq!(find(&dir, 20, None).map(|live| live.id), Some(ID.into()));
        assert_eq!(find(&dir, 30, None), None);
        assert_eq!(find(&dir, 10, None), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
