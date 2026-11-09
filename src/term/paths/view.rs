//! A terminal's side of the names in its text: underlines, checks off the main thread, opens.

use std::{ops::RangeInclusive, path::PathBuf, time::Instant};

use alacritty_terminal::{
    index::{Column, Line, Point},
    term::Term,
};
use gpui::Context;

use super::{Act, Ask, Paths, Press, Want, is_file, link_file};
use crate::term::{
    links::{hit_at, path_at},
    mouse::Tracking,
    view::{TerminalEvent, TerminalView},
};

impl Paths {
    /// The cells to underline at screen cell `(column, row)`: a link's, else, unless herdr takes presses, a name's known as a file.
    pub(in crate::term) fn hover<T>(
        &mut self,
        term: &Term<T>,
        (column, row): (usize, usize),
        herdr: bool,
        cx: &mut Context<TerminalView>,
    ) -> Option<RangeInclusive<Point>> {
        let offset = term.grid().display_offset() as i32;
        let point = Point::new(Line(row as i32 - offset), Column(column));
        if let Some(link) = hit_at(term, point) {
            return Some(link);
        }
        if herdr {
            return None;
        }
        let (named, cells) = path_at(term, point)?;
        let path = self.resolve(&named.path)?;
        let (cells, ask) = self.hover_at(path, cells, Instant::now());
        if let Some(ask) = ask {
            check(ask, cx);
        }
        cells
    }
}

/// Learns off the main thread whether `ask`'s path is a regular file, then does what it was for and starts the next.
fn check(ask: Ask, cx: &mut Context<TerminalView>) {
    cx.spawn(async move |view, cx| {
        let file = cx
            .background_executor()
            .spawn(async move { is_file(&ask.path) })
            .await;
        view.update(cx, |view, cx| {
            let (act, next) = view.paths.settle(file, Instant::now());
            view.act(act, cx);
            if let Some(next) = next {
                check(next, cx);
            }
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

    /// What a press on a name does: false lets the press go on.
    pub(in crate::term) fn press_path(&mut self, press: Press, cx: &mut Context<Self>) -> bool {
        match press {
            Press::Pass => return false,
            Press::Open(path, line) => self.open_path(path, line, cx),
            Press::Wait(Some(ask)) => check(ask, cx),
            Press::Wait(None) => log::debug!(
                "terminal {}: a press waits for the check in flight",
                self.pty.pid
            ),
        }
        true
    }

    fn act(&mut self, act: Act, cx: &mut Context<Self>) {
        match act {
            Act::Nothing => {}
            Act::Redraw => cx.notify(),
            Act::Open(path, line) => self.open_path(path, line, cx),
            Act::System(url) => {
                log::info!("terminal {}: {url} names no file; it opens", self.pty.pid);
                cx.open_url(&url);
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

    /// Opens a link: a `file://` one naming a regular file, not a page, as a document; else in the system's app.
    pub(in crate::term) fn open_link(&mut self, link: String, cx: &mut Context<Self>) {
        let Some(path) = link_file(&link) else {
            log::info!("terminal {}: opens {link}", self.pty.pid);
            return cx.open_url(&link);
        };
        let ask = Ask {
            path,
            want: Want::Link(link),
        };
        if let Some(ask) = self.paths.request(ask) {
            check(ask, cx);
        }
    }
}
