//! PSReadLine 2.0's white on black in the line read, drawn in default colors.

use super::{ESC, Prompts, State};

/// PSReadLine 2.0.0 to 2.0.2's return to plain text: the console's white on black, two sequences.
pub(super) const LEGACY: &[u8] = b"\x1b[37m\x1b[40m";

/// What 2.0.3 writes there, which takes the second sequence's place: the first passes, and this undoes it.
pub(super) const PLAIN: &[u8] = b"\x1b[39m\x1b[49m";

/// The bytes of `LEGACY`'s first sequence, passed on whole once read.
pub(super) const FIRST: usize = 5;

impl Prompts {
    /// The bytes held after the ESC of the sequence `colors` is in.
    pub(super) fn aside(&self) -> usize {
        match self.colors {
            0 | FIRST => 0,
            colors if colors < FIRST => colors - 1,
            colors => colors - FIRST - 1,
        }
    }

    /// On Windows, while the shell reads a line, the ten bytes of `LEGACY` in a row, whatever came before, end in default colors.
    pub(super) fn take(&mut self, byte: u8) {
        if matches!(self.colors, 0 | FIRST) {
            if self.colors == FIRST && byte != ESC {
                self.colors = 0;
            }
            let second = self.colors == FIRST;
            self.step(byte);
            // vte starts an escape at every ESC; `reading` stands as the OSC it ended left it.
            if byte == ESC && cfg!(windows) && self.reading {
                self.colors = if second { FIRST + 1 } else { 1 };
            } else {
                self.colors = 0;
            }
            return;
        }
        if LEGACY[self.colors] == byte {
            self.colors += 1;
            if self.colors == FIRST {
                // The first sequence goes on whole, so the parser and the tap stand in ground.
                self.release();
                self.out.extend_from_slice(&LEGACY[1..FIRST]);
                self.state = State::Ground;
            } else if self.colors == LEGACY.len() {
                self.colors = 0;
                self.held.clear();
                self.out.extend_from_slice(PLAIN);
                self.state = State::Ground;
                self.first_recolor = !std::mem::replace(&mut self.recolored, true);
            }
            return;
        }
        // Not the pair: what was held goes on as it came; a second sequence's ESC may start the pair again.
        let (start, from) = if self.colors > FIRST {
            (1, FIRST + 1)
        } else {
            (0, 1)
        };
        let held = std::mem::replace(&mut self.colors, start);
        for &again in &LEGACY[from..held] {
            self.take(again);
        }
        self.take(byte);
    }
}
