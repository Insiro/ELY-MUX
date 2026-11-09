//! File paths in the terminal's text: named under the pointer, known off the main thread, opened as documents.

use std::{
    collections::{HashMap, HashSet},
    ops::{Range, RangeInclusive},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use alacritty_terminal::{
    index::{Column, Line, Point},
    term::Term,
};
use gpui::Context;

use super::{
    links::{hit_at, path_at},
    tap::folder::file_uri,
    view::{TerminalEvent, TerminalView},
};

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

fn is_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file())
}

/// A terminal's folder and what it learned of the paths hovered.
#[derive(Default)]
pub struct Paths {
    /// Where relative names start: the folder last reported, else the start.
    pub folder: Option<PathBuf>,
    known: HashMap<PathBuf, (bool, Instant)>,
    asking: HashSet<PathBuf>,
}

impl Paths {
    fn resolve(&self, name: &str) -> Option<PathBuf> {
        resolve(name, self.folder.as_deref(), dirs::home_dir().as_deref())
    }

    /// The cells to underline at screen cell `(column, row)`: a link's, else a path's known to name a file.
    pub(super) fn hover<T>(
        &mut self,
        term: &Term<T>,
        (column, row): (usize, usize),
        cx: &mut Context<TerminalView>,
    ) -> Option<RangeInclusive<Point>> {
        let offset = term.grid().display_offset() as i32;
        let point = Point::new(Line(row as i32 - offset), Column(column));
        if let Some(link) = hit_at(term, point) {
            return Some(link);
        }
        let (named, cells) = path_at(term, point)?;
        let path = self.resolve(&named.path)?;
        let known = self.known.get(&path).copied();
        if known.is_none_or(|(_, at)| at.elapsed() >= FRESH) {
            self.ask(path, cx);
        }
        known.and_then(|(file, _)| file.then_some(cells))
    }

    /// Learns off the main thread whether `path` is a regular file.
    fn ask(&mut self, path: PathBuf, cx: &mut Context<TerminalView>) {
        if !self.asking.insert(path.clone()) {
            return;
        }
        cx.spawn(async move |view, cx| {
            let asked = path.clone();
            let file = cx
                .background_executor()
                .spawn(async move { is_file(&asked) })
                .await;
            view.update(cx, |view, cx| {
                let paths = &mut view.paths;
                paths.asking.remove(&path);
                if paths.known.len() >= KEPT {
                    paths.known.clear();
                }
                let was = paths.known.insert(path, (file, Instant::now()));
                if was.is_none_or(|(before, _)| before != file) {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The file a press at `point` names, as the hover found it.
    pub(super) fn pressed<T>(&self, term: &Term<T>, point: Point) -> Option<Named> {
        let (named, _) = path_at(term, point)?;
        let path = self.resolve(&named.path)?;
        self.known
            .get(&path)
            .is_some_and(|(file, _)| *file)
            .then_some(Named {
                path: path.to_str()?.to_string(),
                line: named.line,
            })
    }
}

impl TerminalView {
    /// Where relative paths in its text start until the program reports a folder.
    pub fn set_folder(&mut self, folder: PathBuf) {
        self.paths.folder = Some(folder);
    }

    /// Opens `named` as a document tab.
    pub(super) fn open_path(&self, named: Named, cx: &mut Context<Self>) {
        log::info!(
            "terminal {}: opens {} at line {:?} as a document",
            self.pty.pid,
            named.path,
            named.line
        );
        cx.emit(TerminalEvent::Open(PathBuf::from(named.path), named.line));
    }

    /// Opens a link: a `file://` one naming a regular file as a document, else in the system's app.
    pub(super) fn open_link(&self, link: String, cx: &mut Context<Self>) {
        let Some(path) = local(&link) else {
            log::info!("terminal {}: opens {link}", self.pty.pid);
            return cx.open_url(&link);
        };
        cx.spawn(async move |view, cx| {
            let asked = path.clone();
            let file = cx
                .background_executor()
                .spawn(async move { is_file(&asked) })
                .await;
            view.update(cx, |view, cx| match path.to_str().filter(|_| file) {
                Some(name) => {
                    let named = Named {
                        path: name.to_string(),
                        line: None,
                    };
                    view.open_path(named, cx);
                }
                None => {
                    log::info!(
                        "terminal {}: {link} is no local UTF-8 file; it opens in the system",
                        view.pty.pid
                    );
                    cx.open_url(&link);
                }
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests;
