//! The names a token may hold for a path, in the order they are tried; the file system picks among them.

use std::ops::{Range, RangeInclusive};

use alacritty_terminal::{index::Point, term::Term};

use super::{LONGEST, Named};
use crate::term::links::{cells, quoted, text_at, text_of};

/// Opens a name: brackets, emphasis and a mention's `@`, ASCII and full-width.
const OPENS: &[char] = &['(', '[', '{', '*', '@', '（', '「', '『', '【'];
/// Ends a name: brackets, emphasis, a sentence's end, ASCII and full-width.
const CLOSES: &[char] = &[
    ')', ']', '}', '*', ',', '.', ';', ':', '!', '?', '）', '」', '』', '】', '。', '、', '，',
    '：', '；', '！', '？',
];
/// Splits a token into segments a name may fill alone: `Update(src/a.rs)`, `[a](b.rs)`, `path=x`.
const SPLITS: &[char] = &['(', ')', '[', ']', '{', '}', '=', ',', '，', '（', '）'];
/// Extension-less names that still name files.
const BARE: &[&str] = &[
    "Makefile",
    "Dockerfile",
    "Justfile",
    "Gemfile",
    "Rakefile",
    "Procfile",
    "LICENSE",
    "README",
    "CHANGELOG",
];

/// Every name in `token` around byte `at`, without the punctuation around it, and its bytes, line suffix included.
pub fn parse(token: &str, at: usize) -> Vec<(Range<usize>, Named)> {
    let mut found = Vec::new();
    let mut add = |bytes: Range<usize>, named: Named| {
        if !found
            .iter()
            .any(|(_, other): &(_, Named)| other.path == named.path)
        {
            found.push((bytes, named));
        }
    };
    let mut spans = Vec::from([(0, token.len())]);
    let left = token[..at].rfind(SPLITS).map_or(0, |split| {
        split + token[split..].chars().next().map_or(1, char::len_utf8)
    });
    let right = token[at..]
        .find(SPLITS)
        .map_or(token.len(), |split| at + split);
    if (left, right) != (0, token.len()) {
        spans.push((left, right));
    }
    for (left, right) in spans {
        let Some((bytes, named)) = trimmed(token, left..right, at) else {
            continue;
        };
        for stripped in variants(&named.path) {
            let shift = named.path.len() - stripped.len();
            let path = stripped.to_string();
            add(
                bytes.start + shift..bytes.end,
                Named {
                    path,
                    line: named.line,
                },
            );
        }
    }
    found
}

/// The name in `token[span]` around `at`, its punctuation dropped.
fn trimmed(token: &str, span: Range<usize>, at: usize) -> Option<(Range<usize>, Named)> {
    let text = &token[span.clone()];
    let start = span.start + text.len() - text.trim_start_matches(OPENS).len();
    let text = &token[start..span.end];
    let whole = without_tail(text.trim_end_matches(CLOSES));
    let end = start + whole.len();
    if start >= end || !(start..end).contains(&at) {
        return None;
    }
    let (path, line) = suffix(whole);
    if !looks(path) {
        return None;
    }
    Some((
        start..end,
        Named {
            path: path.to_string(),
            line,
        },
    ))
}

/// `name` less Hangul stuck to its end after an ASCII one, as `src/a.rs를` reads in Korean.
fn without_tail(name: &str) -> &str {
    let kept = name.trim_end_matches(|ch: char| ('\u{ac00}'..='\u{d7a3}').contains(&ch));
    let ascii_before = kept
        .chars()
        .next_back()
        .is_some_and(|ch| ch.is_ascii_alphanumeric());
    if kept.len() < name.len() && ascii_before {
        kept.trim_end_matches(CLOSES)
    } else {
        name
    }
}

/// `path` as written, then less a `a/` or `b/` git diff prefix.
fn variants(path: &str) -> Vec<&str> {
    let mut all = vec![path];
    if let Some(rest) = path.strip_prefix("a/").or_else(|| path.strip_prefix("b/"))
        && looks(rest)
    {
        all.push(rest);
    }
    all
}

/// Whether `path` reads as one: a folder in it, an extension with a letter, or a bare file's name.
fn looks(path: &str) -> bool {
    let shaped = path.contains('/')
        || (cfg!(windows) && path.contains('\\'))
        || path
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.chars().any(|ch| ch.is_alphabetic()))
        || BARE.contains(&path);
    shaped && !path.is_empty() && path.len() <= LONGEST && !path.contains("://")
}

/// `name` less a `:LINE`, `:LINE:COLUMN`, `:LINE-LINE` or `#LLINE` suffix, and the line.
pub(super) fn suffix(name: &str) -> (&str, Option<u32>) {
    let number = |text: &str| {
        let first = text.split_once('-').map_or(text, |(first, last)| {
            let last = last.strip_prefix('L').unwrap_or(last);
            if last.is_empty() || !last.bytes().all(|byte| byte.is_ascii_digit()) {
                ""
            } else {
                first
            }
        });
        (!first.is_empty() && first.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| first.parse().ok())
            .flatten()
    };
    if let Some((path, line)) = name.rsplit_once("#L")
        && let Some(line) = number(line)
    {
        return (path, Some(line));
    }
    let Some((rest, last)) = name.rsplit_once(':').filter(|(_, n)| number(n).is_some()) else {
        return (name, None);
    };
    match rest.rsplit_once(':').filter(|(_, n)| number(n).is_some()) {
        Some((path, line)) => (path, number(line)),
        None => (rest, number(last)),
    }
}

/// The names at `point`, each with its cells: a quoted name with spaces first, then the token's.
pub(in crate::term) fn names_at<T>(
    term: &Term<T>,
    point: Point,
) -> Vec<(Named, RangeInclusive<Point>)> {
    let mut found = Vec::new();
    let mut take = |text: String, at: usize, start: Point| {
        for (bytes, named) in parse(&text, at) {
            if let Some(cells) = cells(term, start, bytes) {
                found.push((named, cells));
            }
        }
    };
    if let Some(inside) = quoted(term, point)
        && let Some((text, at, start)) = text_of(term, inside, point)
    {
        take(text, at, start);
    }
    if let Some((text, at, start)) = text_at(term, point) {
        take(text, at, start);
    }
    found
}
