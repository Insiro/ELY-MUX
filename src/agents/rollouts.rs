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

    /// The user turns written since the last scan, in the newest two days' folders and the sessions `held`, and every `WALK` scans in every day's.
    pub fn scan(&mut self, held: &[&str]) -> Vec<Turn> {
        let mut turns = Vec::new();
        self.scans += 1;
        let reach = if self.scans.is_multiple_of(WALK) {
            usize::MAX
        } else {
            2
        };
        let own: Vec<(PathBuf, u64)> = (self.files.keys())
            .filter(|path| names(path, held))
            .filter_map(|path| Some((path.clone(), fs::metadata(path).ok()?.len())))
            .collect();
        let listed = days(&self.home, reach);
        let listed = listed.iter().flat_map(|day| rollouts(day));
        for (path, len) in listed.chain(own) {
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

/// Whether rollout `path` is named after one of the sessions `held`: `rollout-TIME-ID.jsonl`.
fn names(path: &Path, held: &[&str]) -> bool {
    (path.file_stem().and_then(|stem| stem.to_str()))
        .is_some_and(|stem| held.iter().any(|id| stem.ends_with(id)))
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
    // Codex's daemon writes a tab's own session as an editor's.
    let tui = payload.get("originator").and_then(Value::as_str) == Some("codex-tui");
    // The desktop app, an editor and `codex exec` write here too; none sends a tab's Enter.
    let other = payload
        .get("source")
        .is_some_and(|source| match source.as_str() {
            Some("cli") => false,
            Some("vscode") => !tui,
            _ => true,
        });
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
mod tests;
