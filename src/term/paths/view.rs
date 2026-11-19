//! A terminal's side of the names in its text: underlines, checks off the main thread, opens.

use std::{
    ops::RangeInclusive,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU8, AtomicUsize, Ordering},
    },
    time::Instant,
};

use alacritty_terminal::{
    index::{Column, Line, Point},
    term::Term,
};
use gpui::Context;

use super::{DEADLINE, Paths, Press, Start, is_file, link_file};
use crate::term::{
    links::{hit_at, link_at, may_name_file},
    mouse::Tracking,
    view::{TerminalEvent, TerminalView},
};

const RUNNING: u8 = 0;
const DONE: u8 = 1;
const GIVEN_UP: u8 = 2;

impl Paths {
    /// The cells to underline at screen cell `(column, row)`: a link's, its local file checked, else, unless herdr takes presses, a name's known as a file.
    pub(in crate::term) fn hover<T>(
        &mut self,
        term: &Term<T>,
        (column, row): (usize, usize),
        herdr: bool,
        cx: &mut Context<TerminalView>,
    ) -> Option<RangeInclusive<Point>> {
        let offset = term.grid().display_offset() as i32;
        let point = Point::new(Line(row as i32 - offset), Column(column));
        let now = Instant::now();
        if let Some(link) = hit_at(term, point) {
            let file = may_name_file(term, point, &link)
                .then(|| link_at(term, point))
                .flatten()
                .and_then(|url| link_file(&url));
            if let Some(start) = file.and_then(|path| self.request(path, now)) {
                check(start, self, cx);
            }
            return Some(link);
        }
        if herdr {
            return None;
        }
        let names = self.resolved(term, point);
        let names = names
            .into_iter()
            .map(|(path, _, cells)| (path, cells))
            .collect();
        let (cells, start) = self.hover_at(names, now);
        if let Some(start) = start {
            check(start, self, cx);
        }
        cells
    }
}

/// Marks a check's call returned as it drops, panicking or not, and counts a given-up one down.
struct Returned(Arc<AtomicU8>, Arc<AtomicUsize>);

impl Drop for Returned {
    fn drop(&mut self) {
        if self.0.swap(DONE, Ordering::AcqRel) == GIVEN_UP {
            self.1.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

/// Learns off the main thread whether `start`'s path is a regular file, giving up past the deadline.
fn check(start: Start, paths: &Paths, cx: &mut Context<TerminalView>) {
    let Start { path, serial } = start;
    let state = Arc::new(AtomicU8::new(RUNNING));
    let stuck = paths.stuck.clone();
    let call = cx.background_executor().spawn({
        let returned = Returned(state.clone(), stuck.clone());
        async move {
            let _returned = returned;
            is_file(&path)
        }
    });
    cx.spawn(async move |view, cx| {
        let file = call.await;
        view.update(cx, |view, cx| {
            let ended = view.paths.settle(serial, file, Instant::now());
            view.checked(ended, cx);
        })
        .ok();
    })
    .detach();
    cx.spawn(async move |view, cx| {
        cx.background_executor().timer(DEADLINE).await;
        // Counted before it shows given up, so the call's return never counts down first.
        stuck.fetch_add(1, Ordering::AcqRel);
        if state
            .compare_exchange(RUNNING, GIVEN_UP, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            stuck.fetch_sub(1, Ordering::AcqRel);
            return;
        }
        view.update(cx, |view, cx| {
            log::warn!(
                "terminal {}: a path check passed {DEADLINE:?}; given up",
                view.pty.pid
            );
            let ended = view.paths.expire(serial, Instant::now());
            view.checked(ended, cx);
        })
        .ok();
    })
    .detach();
}

impl TerminalView {
    /// Where relative names in its text start until the program reports a folder.
    pub fn set_folder(&mut self, folder: PathBuf) {
        self.paths.folder = Some(folder);
    }

    /// The program reports `folder`, through OSC 7 or herdr's focused pane.
    pub(in crate::term) fn moved(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        let folder = self.paths.report(folder);
        cx.emit(TerminalEvent::Folder(folder));
    }

    /// herdr leads and tracks the mouse, so its presses are herdr's.
    pub(in crate::term) fn herdr_leads(&self) -> bool {
        self.herdr && self.mouse.tracking != Tracking::Off
    }

    /// A check ended: draws again when its answer changed, and starts the next.
    fn checked(&mut self, (changed, next): (bool, Option<Start>), cx: &mut Context<Self>) {
        if changed {
            cx.notify();
        }
        if let Some(next) = next {
            check(next, &self.paths, cx);
        }
    }

    /// What a press on a name does: false lets the press go on.
    pub(in crate::term) fn press_path(&mut self, press: Press, cx: &mut Context<Self>) -> bool {
        match press {
            Press::Pass(start) => {
                if let Some(start) = start {
                    check(start, &self.paths, cx);
                }
                false
            }
            Press::Open(path, line) => {
                self.open_path(path, line, cx);
                true
            }
        }
    }

    /// Opens `path` as a document tab; its owner refuses a name not in UTF-8 and says so.
    fn open_path(&self, path: PathBuf, line: Option<u32>, cx: &mut Context<Self>) {
        log::info!(
            "terminal {}: opens {} at line {line:?} as a document",
            self.pty.pid,
            path.display()
        );
        cx.emit(TerminalEvent::Open(path, line));
    }

    /// Opens a link: a `file://` one known to name a regular file, not a page, as a document; else in the system's app.
    pub(in crate::term) fn open_link(&mut self, link: String, cx: &mut Context<Self>) {
        match self.paths.linked(&link) {
            Some(path) => self.open_path(path, None, cx),
            None => {
                log::info!("terminal {}: opens {link}", self.pty.pid);
                cx.open_url(&link);
            }
        }
    }
}
