//! `git status --porcelain=v2`'s records and headers.

use anyhow::{Context as _, anyhow};
use ely_gpui_component::lists::GitStatus;

/// A record of `git status --porcelain=v2 -z` in git's bytes: index and work tree codes, its path from the top, a rename's or copy's old path.
#[derive(Debug, PartialEq)]
pub(super) struct Record {
    pub x: u8,
    pub y: u8,
    pub path: Vec<u8>,
    pub from: Option<Vec<u8>>,
}

/// HEAD as status reads it: its branch, none when detached; its commit, none before the first; its upstream and how far apart.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Head {
    pub branch: Option<String>,
    pub commit: Option<String>,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
}

/// `+A -B` of `# branch.ab`.
fn apart(ab: &str) -> Option<(usize, usize)> {
    let (ahead, behind) = ab.split_once(' ')?;
    let ahead = ahead.strip_prefix('+')?.parse().ok()?;
    Some((ahead, behind.strip_prefix('-')?.parse().ok()?))
}

/// Porcelain v2 records, each ended by NUL: headers name HEAD; a rename's or copy's old path follows it.
pub(super) fn parse(out: &[u8]) -> anyhow::Result<(Head, Vec<Record>)> {
    let mut fields = out
        .split(|&byte| byte == 0)
        .filter(|field| !field.is_empty());
    let (mut head, mut records) = (Head::default(), Vec::new());
    while let Some(field) = fields.next() {
        let malformed = || {
            let shown = String::from_utf8_lossy(field);
            anyhow!("git: status record {shown:?} is malformed")
        };
        let mut words = field.splitn(2, |&byte| byte == b' ');
        let (Some(kind), Some(rest)) = (words.next(), words.next()) else {
            return Err(malformed());
        };
        // Fields before the path, which may hold spaces.
        let count = match kind {
            b"#" => {
                let header = String::from_utf8_lossy(rest);
                match header.split_once(' ') {
                    Some(("branch.oid", oid)) => {
                        head.commit = (oid != "(initial)").then(|| oid.into())
                    }
                    Some(("branch.head", name)) => {
                        head.branch = (name != "(detached)").then(|| name.into())
                    }
                    Some(("branch.upstream", name)) => head.upstream = Some(name.into()),
                    Some(("branch.ab", ab)) => {
                        (head.ahead, head.behind) = apart(ab).ok_or_else(malformed)?
                    }
                    _ => {}
                }
                continue;
            }
            b"?" => 0,
            b"1" => 7,
            b"2" => 8,
            b"u" => 9,
            _ => return Err(malformed()),
        };
        let parts: Vec<&[u8]> = rest.splitn(count + 1, |&byte| byte == b' ').collect();
        let (codes, path) = match (kind, parts.as_slice()) {
            (b"?", [path]) => (b"??".as_slice(), *path),
            (_, [codes, .., path]) if parts.len() == count + 1 => (*codes, *path),
            _ => return Err(malformed()),
        };
        let (&[x, y], false) = (codes, path.is_empty()) else {
            return Err(malformed());
        };
        let from = match kind {
            b"2" => Some(fields.next().ok_or_else(malformed)?.to_vec()),
            _ => None,
        };
        let path = path.to_vec();
        records.push(Record { x, y, path, from });
    }
    Ok((head, records))
}

/// One mark for an index and a work tree code, `.` for none; a copy is a new file.
pub(super) fn kind(x: u8, y: u8) -> Option<GitStatus> {
    Some(match (x, y) {
        (b'?', b'?') => GitStatus::Untracked,
        (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => GitStatus::Conflicted,
        (b'D', _) | (_, b'D') => GitStatus::Deleted,
        (b'R', _) | (_, b'R') => GitStatus::Renamed,
        (b'A' | b'C', _) | (_, b'A' | b'C') => GitStatus::Added,
        (b'M' | b'T', _) | (_, b'M' | b'T') => GitStatus::Modified,
        _ => return None,
    })
}

/// A record's mark from `x` and `y`; codes git never writes are an error.
pub(super) fn mark(record: &Record, x: u8, y: u8) -> anyhow::Result<GitStatus> {
    let (codes, path) = (
        format!("{}{}", x as char, y as char),
        String::from_utf8_lossy(&record.path),
    );
    kind(x, y).with_context(|| format!("git: {path} has codes {codes}"))
}
