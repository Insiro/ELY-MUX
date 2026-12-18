//! Prompts as the grid's cells carry them: their links' parts, starts and jumps.

use alacritty_terminal::{
    grid::{Dimensions, Row, Scroll},
    index::Line,
    term::{Term, cell::Cell},
};
use gpui::Context;

use super::{NUMBERED, Part, REDRAW, TYPED};
use crate::term::view::TerminalView;

/// The prompt or input `cell` belongs to, as its link's id says.
pub(in crate::term) fn part(cell: &Cell) -> Option<Part> {
    let link = cell.hyperlink()?;
    let number = link.id().strip_prefix(NUMBERED)?;
    let number = number.split_once(REDRAW).map_or(number, |(part, _)| part);
    match number.strip_suffix(TYPED) {
        Some(typed) => typed.parse().ok().map(Part::Input),
        None => number.parse().ok().map(Part::Prompt),
    }
}

/// The redraw id of the prompt `cell` belongs to, when its shell draws it again.
pub(super) fn redraw(cell: &Cell) -> Option<u32> {
    part(cell)?;
    cell.hyperlink()?.id().split_once(REDRAW)?.1.parse().ok()
}

/// Whether `cell` belongs to a prompt.
pub(in crate::term) fn prompted(cell: &Cell) -> bool {
    matches!(part(cell), Some(Part::Prompt(_)))
}

/// The number of the prompt `row` shows.
pub(super) fn prompt(row: &Row<Cell>) -> Option<u32> {
    row.into_iter().find_map(|cell| match part(cell) {
        Some(Part::Prompt(number)) => Some(number),
        _ => None,
    })
}

/// The first row of the nearest prompt at or above `line`, blank rows within it passed.
pub(in crate::term) fn start<T>(term: &Term<T>, line: i32) -> Option<i32> {
    let first = term.topmost_line().0;
    let number = |line: i32| prompt(&term.grid()[Line(line)]);
    // ponytail: a scan of the rows on the way; index prompt rows if long histories lag.
    let (found, own) = (first..=line)
        .rev()
        .find_map(|line| number(line).map(|own| (line, own)))?;
    let mut start = found;
    for above in (first..found).rev() {
        match number(above) {
            Some(other) if other != own => break,
            Some(_) => start = above,
            None => {}
        }
    }
    Some(start)
}

/// The display offset that puts the prompt before or after the view's top at the top, as Ghostty jumps.
pub(super) fn jump<T>(term: &Term<T>, up: bool) -> Option<usize> {
    let top = -(term.grid().display_offset() as i32);
    let (first, last) = (term.topmost_line().0, term.bottommost_line().0);
    let number = |line: i32| prompt(&term.grid()[Line(line)]);
    let found = if up {
        start(term, top - 1)?
    } else {
        // The prompt at or above the view's top may go on below it; the next one starts.
        let here = (first..=top).rev().find_map(number);
        (top + 1..=last).find(|&line| number(line).is_some_and(|other| Some(other) != here))?
    };
    // A prompt on the screen means the bottom, which the view cannot pass.
    Some((-found).max(0) as usize)
}

impl TerminalView {
    /// Scrolls to the prompt before or after the view's top; with none there, nothing moves.
    pub(in crate::term) fn scroll_to_prompt(&mut self, up: bool, cx: &mut Context<Self>) {
        let mut term = self.pty.term.lock();
        let Some(offset) = jump(&term, up) else {
            log::debug!(
                "terminal {}: no prompt {}",
                self.pty.pid,
                if up { "above" } else { "below" }
            );
            return;
        };
        let delta = offset as i32 - term.grid().display_offset() as i32;
        term.scroll_display(Scroll::Delta(delta));
        drop(term);
        log::debug!("terminal {}: to the prompt {offset} lines up", self.pty.pid);
        cx.notify();
    }
}
