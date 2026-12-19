//! Codex's rollouts, read as they grow: each user turn, with the session and folder its file names.

use std::{
    collections::HashMap,
    fs,
    io::{Read as _, Seek as _, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use serde_json::Value;

/// A line's head kept to tell a user's turn; a turn's lines run to megabytes.
const HEAD: usize = 1024;
/// The longest first line read for a rollout's session.
const META: u64 = 1 << 20;
/// The most read at once.
const CHUNK: usize = 1 << 20;
/// Every this many scans every day's folder is looked at, for a session resumed from an older day.
const WALK: usize = 5;

/// A user's turn in a top thread's rollout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turn {
    pub id: String,
    pub cwd: PathBuf,
    pub at: SystemTime,
}

/// A session's id, its folder, and whether it passes by: a subagent's, or one the CLI did not start.
type Meta = (String, PathBuf, bool);

/// How far a rollout is read, and the head of the line it ends in.
#[derive(Default)]
struct Tail {
    offset: u64,
    head: Vec<u8>,
    meta: Option<Option<Meta>>,
}

/// Codex's rollouts under `home`, each read from where the last scan stopped.
pub struct Rollouts {
    home: PathBuf,
    files: HashMap<PathBuf, Tail>,
    scans: usize,
}

impl Rollouts {
    /// Every rollout that stands now is read from its end, so nothing an earlier run wrote is heard.
    pub fn new(home: PathBuf) -> Self {
        let files = days(&home, usize::MAX)
            .iter()
            .flat_map(|day| rollouts(day))
            .map(|(path, offset)| {
                (
                    path,
                    Tail {
                        offset,
                        ..Tail::default()
                    },
                )
            })
            .collect();
        Self {
            home,
            files,
            scans: 0,
        }
    }

    /// The user turns written since the last scan, in the newest two days' folders, and every `WALK` scans in every day's.
    pub fn scan(&mut self) -> Vec<Turn> {
        let mut turns = Vec::new();
        self.scans += 1;
        let reach = if self.scans.is_multiple_of(WALK) {
            usize::MAX
        } else {
            2
        };
        for (path, len) in days(&self.home, reach).iter().flat_map(|day| rollouts(day)) {
            let tail = self.files.entry(path.clone()).or_default();
            if len == tail.offset {
                continue;
            }
            for at in read(&path, tail) {
                let meta = tail
                    .meta
                    .get_or_insert_with(|| first(&path).and_then(|line| meta(&line)));
                match meta {
                    Some((id, cwd, false)) => turns.push(Turn {
                        id: id.clone(),
                        cwd: cwd.clone(),
                        at,
                    }),
                    Some((_, _, true)) => {
                        log::debug!("agents: a Codex turn not of the CLI's own thread passes by")
                    }
                    None => log::debug!(
                        "agents: {} names no session; its turn passes by",
                        path.display()
                    ),
                }
            }
        }
        turns
    }
}

/// The newest `reach` day folders, `sessions/YYYY/MM/DD`, newest first.
fn days(home: &Path, reach: usize) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for year in newest(&home.join("sessions")) {
        for month in newest(&year) {
            for day in newest(&month) {
                found.push(day);
                if found.len() == reach {
                    return found;
                }
            }
        }
    }
    found
}

/// The folders in `dir`, newest name first.
fn newest(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect();
    dirs.sort_by(|a, b| b.cmp(a));
    dirs
}

/// The rollout files in a day's folder, with their lengths as the listing gives them.
fn rollouts(day: &Path) -> Vec<(PathBuf, u64)> {
    let Ok(entries) = fs::read_dir(day) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_str().unwrap_or_default();
            name.starts_with("rollout-") && name.ends_with(".jsonl")
        })
        .filter_map(|entry| Some((entry.path(), entry.metadata().ok()?.len())))
        .collect()
}

/// The user turns in what `path` gained past `tail`'s offset; a line still being written waits.
fn read(path: &Path, tail: &mut Tail) -> Vec<SystemTime> {
    let mut turns = Vec::new();
    let Ok(mut file) = fs::File::open(path) else {
        return turns;
    };
    let len = file.metadata().map_or(0, |meta| meta.len());
    if len < tail.offset {
        log::warn!(
            "agents: {} shrank; it is read from its start",
            path.display()
        );
        (tail.offset, tail.head) = (0, Vec::new());
    }
    if file.seek(SeekFrom::Start(tail.offset)).is_err() {
        return turns;
    }
    let mut chunk = vec![0; CHUNK];
    loop {
        let count = match file.read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) => {
                log::debug!("agents: {} does not read: {error}", path.display());
                break;
            }
        };
        tail.offset += count as u64;
        let mut rest = &chunk[..count];
        while let Some(end) = rest.iter().position(|byte| *byte == b'\n') {
            keep(&mut tail.head, &rest[..end]);
            turns.extend(user_turn(&String::from_utf8_lossy(&tail.head)));
            tail.head.clear();
            rest = &rest[end + 1..];
        }
        keep(&mut tail.head, rest);
    }
    turns
}

/// Adds `bytes` to a line's head, up to `HEAD`.
fn keep(head: &mut Vec<u8>, bytes: &[u8]) {
    let room = HEAD.saturating_sub(head.len());
    head.extend_from_slice(&bytes[..bytes.len().min(room)]);
}

/// A rollout's first line, which names its session.
fn first(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(META)
        .read_to_end(&mut bytes)
        .ok()?;
    let end = bytes.iter().position(|byte| *byte == b'\n')?;
    String::from_utf8(bytes[..end].to_vec()).ok()
}

/// A rollout's first line: its session, folder and whether it is a subagent's.
fn meta(line: &str) -> Option<Meta> {
    let line: Value = serde_json::from_str(line).ok()?;
    (line.get("type")?.as_str()? == "session_meta").then_some(())?;
    let payload = line.get("payload")?;
    let id = payload.get("id")?.as_str()?;
    let cwd = PathBuf::from(payload.get("cwd")?.as_str()?);
    let child = payload
        .get("parent_thread_id")
        .is_some_and(|parent| !parent.is_null());
    // The desktop app, an editor and `codex exec` write here too; none sends a tab's Enter.
    let other = payload
        .get("source")
        .is_some_and(|source| source.as_str() != Some("cli"));
    cwd.is_absolute()
        .then(|| (id.to_string(), cwd, child || other))
}

/// When a line's head says a user's message was recorded.
fn user_turn(head: &str) -> Option<SystemTime> {
    let rest = head.strip_prefix(r#"{"timestamp":""#)?;
    let at = stamp(&rest[..rest.find('"')?])?;
    let item = head.contains(r#""type":"response_item","payload":{"type":"message""#);
    let role = head.find(r#""role":""#).map(|at| &head[at + 8..]);
    (item && role.is_some_and(|role| role.starts_with(r#"user""#))).then_some(at)
}

/// `YYYY-MM-DDTHH:MM:SS[.fff]Z` as a time.
fn stamp(text: &str) -> Option<SystemTime> {
    let text = text.strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let mut date = date.splitn(3, '-').map(str::parse::<i64>);
    let (year, month, day) = (date.next()?.ok()?, date.next()?.ok()?, date.next()?.ok()?);
    let (clock, fraction) = time.split_once('.').unwrap_or((time, ""));
    let mut clock = clock.splitn(3, ':').map(str::parse::<u64>);
    let (hour, minute, second) = (
        clock.next()?.ok()?,
        clock.next()?.ok()?,
        clock.next()?.ok()?,
    );
    if !(1..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let nanos = match fraction {
        "" => 0,
        digits if digits.len() <= 9 && digits.bytes().all(|b| b.is_ascii_digit()) => {
            digits.parse::<u32>().ok()? * 10u32.pow(9 - digits.len() as u32)
        }
        _ => return None,
    };
    // Days from the civil date, Howard Hinnant's algorithm.
    let (y, m) = if month <= 2 {
        (year - 1, month + 9)
    } else {
        (year, month - 3)
    };
    let era = y.div_euclid(400);
    let of_era = y - era * 400;
    let of_year = (153 * m + 2) / 5 + day - 1;
    let of_cycle = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    let days = u64::try_from(era * 146_097 + of_cycle - 719_468).ok()?;
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second;
    Some(SystemTime::UNIX_EPOCH + Duration::new(seconds, nanos))
}

#[cfg(test)]
mod tests {
    use std::{fs, io::Write as _, time::Duration};

    use super::*;

    const META: &str = r#"{"timestamp":"2026-12-18T08:46:23.522Z","ordinal":0,"type":"session_meta","payload":{"session_id":"01a28467-40f9-7b63-a059-918e321324e8","id":"01a28854-b91e-7891-ac2b-1568eb28d6a9","parent_thread_id":null,"timestamp":"2026-12-18T08:46:23.520Z","cwd":"CWD","originator":"codex_cli_rs"}}"#;
    const USER: &str = r#"{"timestamp":"2026-12-18T08:46:24.022Z","ordinal":9,"type":"response_item","payload":{"type":"message","id":"msg_01","role":"user","content":[{"type":"input_text","text":"hi"}]}}"#;
    #[cfg(windows)]
    const CWD: &str = r"D:\\Dev\\x";
    #[cfg(unix)]
    const CWD: &str = "/dev/x";

    fn meta(parent: &str) -> String {
        META.replace("CWD", CWD).replace(
            r#""parent_thread_id":null"#,
            &format!(r#""parent_thread_id":{parent}"#),
        )
    }

    #[test]
    fn meta_reads_a_top_thread_and_marks_a_child() {
        let (id, cwd, child) = super::meta(&meta("null")).unwrap();
        assert_eq!(id, "01a28854-b91e-7891-ac2b-1568eb28d6a9");
        assert_eq!(cwd, PathBuf::from(CWD.replace(r"\\", r"\")));
        assert!(!child);
        assert!(
            super::meta(&meta(r#""01a28467-40f9-7b63-a059-918e321324e8""#))
                .unwrap()
                .2
        );
        assert_eq!(super::meta(USER), None);
        assert_eq!(super::meta("{"), None);
    }

    #[test]
    fn meta_passes_by_a_rollout_the_cli_did_not_start() {
        let source = |source: &str| {
            meta("null").replace(
                r#""originator""#,
                &format!(r#""source":{source},"originator""#),
            )
        };
        assert!(!super::meta(&source(r#""cli""#)).unwrap().2);
        assert!(
            !super::meta(&meta("null")).unwrap().2,
            "no source, as older ones"
        );
        for other in [
            r#""exec""#,
            r#""vscode""#,
            r#"{"subagent":{"other":"guardian"}}"#,
        ] {
            assert!(super::meta(&source(other)).unwrap().2, "{other}");
        }
    }

    #[test]
    fn an_absurd_year_reads_as_no_stamp() {
        assert_eq!(stamp("999999999999-12-18T08:46:24.022Z"), None);
    }

    #[test]
    fn user_turn_counts_only_a_user_message() {
        let at = SystemTime::UNIX_EPOCH + Duration::from_millis(1_797_583_584_022);
        assert_eq!(user_turn(USER), Some(at));
        assert_eq!(
            user_turn(&USER.replace(r#""role":"user""#, r#""role":"assistant""#)),
            None
        );
        assert_eq!(user_turn(&USER.replace("response_item", "event_msg")), None);
        assert_eq!(
            user_turn(
                r#"{"timestamp":"2026-12-18T08:46:24.022Z","type":"turn_context","payload":{}}"#
            ),
            None
        );
        assert_eq!(user_turn(&meta("null")), None);
    }

    #[test]
    fn stamps_read_as_utc() {
        let at = |text| stamp(text).map(|at| at.duration_since(SystemTime::UNIX_EPOCH).unwrap());
        assert_eq!(at("1970-01-01T00:00:00Z"), Some(Duration::ZERO));
        assert_eq!(
            at("2000-03-01T00:00:01.5Z"),
            Some(Duration::from_millis(951_868_801_500))
        );
        assert_eq!(
            at("2026-12-18T08:46:24.022Z"),
            Some(Duration::from_millis(1_797_583_584_022))
        );
        assert_eq!(at("2026-13-18T08:46:24Z"), None);
        assert_eq!(at("yesterday"), None);
    }

    fn home(name: &str) -> (PathBuf, PathBuf) {
        let home = std::env::temp_dir().join(format!("ely-rollouts-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let day = home.join("sessions/2026/12/19");
        fs::create_dir_all(&day).unwrap();
        (home, day)
    }

    fn append(path: &Path, text: &str) {
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }

    #[test]
    fn scan_reads_only_what_was_appended_and_waits_for_a_whole_line() {
        let (home, day) = home("append");
        let path = day.join("rollout-2026-12-19T10-00-00-a.jsonl");
        append(&path, &format!("{}\n{USER}\n", meta("null")));
        let mut rollouts = Rollouts::new(home.clone());
        assert!(
            rollouts.scan().is_empty(),
            "what an earlier run wrote is passed by"
        );
        append(&path, &format!("{USER}\n"));
        let turns = rollouts.scan();
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].id, "01a28854-b91e-7891-ac2b-1568eb28d6a9");
        let (head, tail) = USER.split_at(40);
        append(&path, head);
        assert!(rollouts.scan().is_empty());
        append(&path, &format!("{tail}\n"));
        assert_eq!(rollouts.scan().len(), 1);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn scan_passes_a_child_thread_by() {
        let (home, day) = home("child");
        let mut rollouts = Rollouts::new(home.clone());
        let parent = r#""01a28467-40f9-7b63-a059-918e321324e8""#;
        append(
            &day.join("rollout-b.jsonl"),
            &format!("{}\n{USER}\n", meta(parent)),
        );
        assert!(rollouts.scan().is_empty());
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn scan_reads_a_file_made_after_new_from_its_start() {
        let (home, day) = home("fresh");
        let mut rollouts = Rollouts::new(home.clone());
        append(
            &day.join("rollout-c.jsonl"),
            &format!("{}\n{USER}\n", meta("null")),
        );
        assert_eq!(rollouts.scan().len(), 1);
        assert!(rollouts.scan().is_empty());
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn scan_hears_a_resumed_rollout_in_an_older_day() {
        let (home, _) = home("resumed");
        let old = home.join("sessions/2026/11/02");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(home.join("sessions/2026/12/18")).unwrap();
        let path = old.join("rollout-e.jsonl");
        append(&path, &format!("{}\n{USER}\n", meta("null")));
        let mut rollouts = Rollouts::new(home.clone());
        append(&path, &format!("{USER}\n"));
        let heard: usize = (0..super::WALK).map(|_| rollouts.scan().len()).sum();
        assert_eq!(heard, 1);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn scan_reads_a_user_turn_after_a_line_too_long_to_keep() {
        let (home, day) = home("long");
        let path = day.join("rollout-d.jsonl");
        let mut rollouts = Rollouts::new(home.clone());
        let long = format!(
            r#"{{"timestamp":"2026-12-18T08:46:24.022Z","type":"event_msg","payload":{{"x":"{}"}}}}"#,
            "y".repeat(2 << 20)
        );
        append(&path, &format!("{}\n{long}\n{USER}\n", meta("null")));
        assert_eq!(rollouts.scan().len(), 1);
        fs::remove_dir_all(&home).unwrap();
    }
}
