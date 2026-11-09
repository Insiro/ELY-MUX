//! File paths in the terminal's text: named under the pointer, known off the main thread, opened as documents.

use std::{
    collections::HashMap,
    ops::{Range, RangeInclusive},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use alacritty_terminal::{index::Point, term::Term};

use super::{links::path_at, tap::folder::file_uri};
use crate::docs::kind::Kind;

/// How long an answer stands before a hover asks again.
const FRESH: Duration = Duration::from_secs(3);
/// Answers kept; past this they all go.
const KEPT: usize = 256;
/// The longest name taken for a path.
const LONGEST: usize = 4096;

/// A path as the text names it, and the line it points at.
#[derive(Clone, Debug, PartialEq)]
pub struct Named {
    pub path: String,
    pub line: Option<u32>,
}

/// The name in `token` around byte `at`, without the punctuation around it, and its bytes, line suffix included.
pub fn parse(token: &str, at: usize) -> Option<(Range<usize>, Named)> {
    let start = token.len() - token.trim_start_matches(['(', '[', '{', '*']).len();
    let end = token
        .trim_end_matches([')', ']', '}', '*', ',', '.', ';', ':', '!', '?'])
        .len();
    if start >= end || !(start..end).contains(&at) {
        return None;
    }
    let whole = &token[start..end];
    let (path, line) = suffix(whole);
    let looks = path.contains('/')
        || (cfg!(windows) && path.contains('\\'))
        || path
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.chars().any(|ch| ch.is_alphabetic()));
    if path.is_empty() || path.len() > LONGEST || path.contains("://") || !looks {
        return None;
    }
    let named = Named {
        path: path.to_string(),
        line,
    };
    Some((start..end, named))
}

/// `name` less a `:LINE`, `:LINE:COLUMN` or `#LLINE` suffix, and the line.
fn suffix(name: &str) -> (&str, Option<u32>) {
    let number = |text: &str| {
        (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| text.parse().ok())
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

/// Where `name` lies: `~/` under `home`, a full path as it is, else under `folder`.
pub fn resolve(name: &str, folder: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(rest) = name.strip_prefix("~/") {
        return home.map(|home| home.join(rest));
    }
    if Path::new(name).is_absolute() {
        return Some(PathBuf::from(name));
    }
    folder.map(|folder| folder.join(name))
}

/// The local path a `file://` URL names.
pub fn local(url: &str) -> Option<PathBuf> {
    url.get(..7)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("file://"))
        .then(|| file_uri(format!("file://{}", &url[7..]).as_bytes()))
        .flatten()
}

/// The local file a link names, to check before it opens as a document; none opens in the system's app.
pub fn link_file(url: &str) -> Option<PathBuf> {
    // An HTML page would run in the app's own web view; a link's label may hide where it points.
    local(url).filter(|path| Kind::of(path) != Kind::Html)
}

fn is_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file())
}

/// What a check is for.
#[derive(Clone, Debug, PartialEq)]
pub enum Want {
    Hover,
    /// A press on a name, at its line.
    Open(Option<u32>),
    /// A press on a `file://` link.
    Link(String),
}

/// A check of whether `path` is a regular file.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub path: PathBuf,
    pub want: Want,
}

/// What a check's answer does.
#[derive(Debug, PartialEq)]
pub enum Act {
    Nothing,
    Redraw,
    Open(PathBuf, Option<u32>),
    System(String),
}

/// What a press on a name does.
#[derive(Debug, PartialEq)]
pub enum Press {
    /// No name, or none of a file: the press goes on as any other.
    Pass,
    Open(PathBuf, Option<u32>),
    /// It waits for a check, to start now when none is in flight.
    Wait(Option<Ask>),
}

/// A terminal's folder and what it learned of the names in its text, one check in flight at a time.
pub struct Paths {
    /// Where relative names start: the folder last reported, else the start.
    pub folder: Option<PathBuf>,
    home: Option<PathBuf>,
    known: HashMap<PathBuf, (bool, Instant)>,
    flight: Option<Ask>,
    /// The newest check asked while one was in flight.
    queued: Option<Ask>,
}

impl Paths {
    pub fn new(home: Option<PathBuf>) -> Self {
        Self {
            folder: None,
            home,
            known: HashMap::new(),
            flight: None,
            queued: None,
        }
    }

    /// The program reports `folder`; relative names start there from now on.
    pub fn report(&mut self, folder: PathBuf) -> PathBuf {
        self.folder = Some(folder.clone());
        folder
    }

    fn resolve(&self, name: &str) -> Option<PathBuf> {
        resolve(name, self.folder.as_deref(), self.home.as_deref())
    }

    /// The answer for `path` and whether it is fresh at `now`.
    fn answer(&self, path: &Path, now: Instant) -> Option<(bool, bool)> {
        let (file, at) = self.known.get(path)?;
        Some((*file, now.saturating_duration_since(*at) < FRESH))
    }

    /// Asks for `ask`: the check to start now, or none while one is in flight, the newest waiting.
    pub fn request(&mut self, ask: Ask) -> Option<Ask> {
        let Some(flight) = &mut self.flight else {
            self.flight = Some(ask.clone());
            return Some(ask);
        };
        if flight.path == ask.path {
            if flight.want == Want::Hover {
                flight.want = ask.want;
            }
            return None;
        }
        // A hover never displaces a press waiting.
        let press = self
            .queued
            .as_ref()
            .is_some_and(|queued| queued.want != Want::Hover);
        if ask.want == Want::Hover && press {
            return None;
        }
        if let Some(dropped) = self.queued.replace(ask) {
            log::debug!("paths: a newer check replaces {}'s", dropped.path.display());
        }
        None
    }

    /// The answer of the check in flight, at `now`: what it does, and the check to start next.
    pub fn settle(&mut self, file: bool, now: Instant) -> (Act, Option<Ask>) {
        let ask = self.flight.take().expect("a check in flight");
        if self.known.len() >= KEPT && !self.known.contains_key(&ask.path) {
            self.known.clear();
        }
        let was = self.known.insert(ask.path.clone(), (file, now));
        let changed = was.is_none_or(|(before, _)| before != file);
        let act = match ask.want {
            Want::Open(line) if file => Act::Open(ask.path, line),
            Want::Link(_) if file => Act::Open(ask.path, None),
            Want::Link(url) => Act::System(url),
            _ if changed => Act::Redraw,
            _ => Act::Nothing,
        };
        self.flight = self.queued.take();
        (act, self.flight.clone())
    }

    /// Whether the name at `path`, in `cells`, underlines at `now`, and the check to start; a stale answer stands until a new one comes.
    pub fn hover_at(
        &mut self,
        path: PathBuf,
        cells: RangeInclusive<Point>,
        now: Instant,
    ) -> (Option<RangeInclusive<Point>>, Option<Ask>) {
        let answer = self.answer(&path, now);
        let ask = match answer {
            Some((_, true)) => None,
            _ => self.request(Ask {
                path,
                want: Want::Hover,
            }),
        };
        (answer.and_then(|(file, _)| file.then_some(cells)), ask)
    }

    /// The name a press at `point` names, at `now`: opened when freshly known as a file, else checked first.
    pub fn pressed<T>(&mut self, term: &Term<T>, point: Point, now: Instant) -> Press {
        let Some((named, _)) = path_at(term, point) else {
            return Press::Pass;
        };
        let Some(path) = self.resolve(&named.path) else {
            return Press::Pass;
        };
        match self.answer(&path, now) {
            Some((true, true)) => Press::Open(path, named.line),
            Some((false, true)) => Press::Pass,
            _ => Press::Wait(self.request(Ask {
                path,
                want: Want::Open(named.line),
            })),
        }
    }
}

mod view;

#[cfg(test)]
mod tests;
