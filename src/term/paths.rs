//! File paths in the terminal's text: named under the pointer, known off the main thread, opened as documents.

use std::{
    collections::HashMap,
    ops::{Range, RangeInclusive},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use alacritty_terminal::{index::Point, term::Term};

use super::{links::path_at, tap::folder::file_uri};
use crate::docs::kind::Kind;

/// How long an answer stands before a hover asks again.
const FRESH: Duration = Duration::from_secs(3);
/// How long a check may take before it is given up.
const DEADLINE: Duration = Duration::from_secs(1);
/// How long a path whose check was given up goes unasked.
const BACKOFF: Duration = Duration::from_secs(60);
/// Checks given up but still running past which none starts.
const STUCK: usize = 4;
/// Checks given up and still running, across every terminal.
static STUCK_CHECKS: LazyLock<Arc<AtomicUsize>> = LazyLock::new(Arc::default);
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

/// What a check found.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Answer {
    File(bool),
    /// Given up past the deadline.
    Late,
}

/// A check to start: its path and its number.
#[derive(Clone, Debug, PartialEq)]
pub struct Start {
    pub path: PathBuf,
    pub serial: u64,
}

/// What a press on a name does; either way a check may start.
#[derive(Debug, PartialEq)]
pub enum Press {
    /// Not known as a file: the press goes on as any other.
    Pass(Option<Start>),
    Open(PathBuf, Option<u32>),
}

/// A terminal's folder and what it learned of the names in its text, one check in flight at a time.
pub struct Paths {
    /// Where relative names start: the folder last reported, else the start.
    pub folder: Option<PathBuf>,
    home: Option<PathBuf>,
    known: HashMap<PathBuf, (Answer, Instant)>,
    flight: Option<Start>,
    /// The newest path asked while a check was in flight.
    queued: Option<PathBuf>,
    serial: u64,
    /// Checks given up whose call has not yet returned, the app's.
    pub stuck: Arc<AtomicUsize>,
    /// The stuck checks' hold was logged.
    held: bool,
}

impl Paths {
    pub fn new(home: Option<PathBuf>) -> Self {
        Self::counted(home, STUCK_CHECKS.clone())
    }

    /// As `new`, its stuck checks counted in `stuck`.
    fn counted(home: Option<PathBuf>, stuck: Arc<AtomicUsize>) -> Self {
        Self {
            folder: None,
            home,
            known: HashMap::new(),
            flight: None,
            queued: None,
            serial: 0,
            stuck,
            held: false,
        }
    }

    /// The program reports `folder`; relative names start there from now on.
    pub fn report(&mut self, folder: PathBuf) -> PathBuf {
        self.queued = None;
        self.folder = Some(folder.clone());
        folder
    }

    fn resolve(&self, name: &str) -> Option<PathBuf> {
        resolve(name, self.folder.as_deref(), self.home.as_deref())
    }

    /// The answer for `path`, and whether it stands at `now`.
    fn answer(&self, path: &Path, now: Instant) -> Option<(Answer, bool)> {
        let (answer, at) = self.known.get(path)?;
        let lasts = if *answer == Answer::Late {
            BACKOFF
        } else {
            FRESH
        };
        Some((*answer, now.saturating_duration_since(*at) < lasts))
    }

    fn file(&self, path: &Path) -> bool {
        self.known
            .get(path)
            .is_some_and(|(answer, _)| *answer == Answer::File(true))
    }

    /// Asks about `path` unless its answer stands: the check to start now, else none, the newest waiting.
    pub fn request(&mut self, path: PathBuf, now: Instant) -> Option<Start> {
        if self.answer(&path, now).is_some_and(|(_, stands)| stands) {
            return None;
        }
        match &self.flight {
            Some(flight) if flight.path == path => None,
            Some(_) => {
                self.queued = Some(path);
                None
            }
            None => self.launch(path),
        }
    }

    /// Starts a check of `path`, unless too many given up still run.
    fn launch(&mut self, path: PathBuf) -> Option<Start> {
        let stuck = self.stuck.load(Ordering::Acquire);
        if stuck >= STUCK {
            if !std::mem::replace(&mut self.held, true) {
                log::warn!("paths: {stuck} checks given up still run; none starts");
            }
            return None;
        }
        self.held = false;
        self.serial += 1;
        let start = Start {
            path,
            serial: self.serial,
        };
        self.flight = Some(start.clone());
        Some(start)
    }

    /// Check `serial` ended in `answer` at `now`: whether to draw again, and the check to start next.
    fn end(&mut self, serial: u64, answer: Answer, now: Instant) -> (bool, Option<Start>) {
        if self
            .flight
            .as_ref()
            .is_none_or(|flight| flight.serial != serial)
        {
            return (false, None);
        }
        let path = self.flight.take().expect("a check in flight").path;
        if self.known.len() >= KEPT && !self.known.contains_key(&path) {
            self.known.clear();
        }
        let was = self.known.insert(path, (answer, now));
        let changed = was.is_none_or(|(before, _)| before != answer);
        let next = self.queued.take().and_then(|path| self.launch(path));
        (changed, next)
    }

    /// Check `serial` found `file`.
    pub fn settle(&mut self, serial: u64, file: bool, now: Instant) -> (bool, Option<Start>) {
        self.end(serial, Answer::File(file), now)
    }

    /// Check `serial` passed its deadline; its path goes unasked for a while.
    pub fn expire(&mut self, serial: u64, now: Instant) -> (bool, Option<Start>) {
        self.end(serial, Answer::Late, now)
    }

    /// Whether the name at `path`, in `cells`, underlines, and the check to start.
    pub fn hover_at(
        &mut self,
        path: PathBuf,
        cells: RangeInclusive<Point>,
        now: Instant,
    ) -> (Option<RangeInclusive<Point>>, Option<Start>) {
        let shown = self.file(&path).then_some(cells);
        (shown, self.request(path, now))
    }

    /// A press at `point`: a name known as a file opens, however old the answer; else the press goes on and the name is checked.
    pub fn pressed<T>(&mut self, term: &Term<T>, point: Point, now: Instant) -> Press {
        let Some((named, _)) = path_at(term, point) else {
            return Press::Pass(None);
        };
        let Some(path) = self.resolve(&named.path) else {
            return Press::Pass(None);
        };
        if self.file(&path) {
            return Press::Open(path, named.line);
        }
        Press::Pass(self.request(path, now))
    }

    /// The file a press on `url` opens as a document: a local one, not a page, known as a file.
    pub fn linked(&self, url: &str) -> Option<PathBuf> {
        link_file(url).filter(|path| self.file(path))
    }
}

mod view;

#[cfg(test)]
mod tests;
