//! A terminal's last screen as plain text, and whether a command runs, for a tab saved for later; a saved screen shown again, dimmed.

use alacritty_terminal::{
    event::EventListener,
    grid::Dimensions,
    index::{Column, Line, Point},
    term::Term,
    vte::ansi::Processor,
};

use super::view::TerminalView;

/// The history lines kept above the screen.
const HISTORY: usize = 200;
/// The most bytes kept, the last ones.
pub const CAP: usize = 64 * 1024;
/// The most bytes and lines `workspace.json` keeps of a tab's screen.
pub const SAVED: usize = 16 * 1024;
const SAVED_LINES: usize = 200;

/// The screen and up to `history` lines above it, blank ends trimmed, cut to the last `cap` bytes.
fn text<T>(term: &Term<T>, history: usize, cap: usize) -> String {
    let above = history.min(term.grid().history_size()) as i32;
    let start = Point::new(Line(-above), Column(0));
    let end = Point::new(term.bottommost_line(), term.last_column());
    let all = term.bounds_to_string(start, end);
    let lines: Vec<&str> = all.lines().map(str::trim_end).collect();
    let text = lines.join("\n");
    let text = text.trim_matches('\n');
    if text.len() <= cap {
        return text.to_string();
    }
    let mut at = text.len() - cap;
    while !text.is_char_boundary(at) {
        at += 1;
    }
    text[at..].to_string()
}

impl TerminalView {
    /// What the screen and its last history lines show, as plain text.
    pub fn screen_text(&self) -> String {
        text(&*self.pty.term.lock(), HISTORY, CAP)
    }

    /// The screen `workspace.json` keeps: its last 200 lines and 16 KiB.
    pub fn saved_screen(&self) -> String {
        let screen = text(&*self.pty.term.lock(), HISTORY, SAVED);
        last(&unlabeled(&screen), SAVED_LINES, SAVED)
    }

    /// Shows `saved` dimmed, then a line of `label`, unless the grid holds anything; whether it did.
    pub fn replay(&self, saved: &str, label: &str) -> bool {
        let shown = replay(&mut self.pty.term.lock(), saved, label);
        let pid = self.pty.pid;
        match shown {
            true => log::info!("terminal {pid}: its saved screen shows again"),
            false => log::info!(
                "terminal {pid}: its grid is not blank or nothing was saved; no screen shows again"
            ),
        }
        shown
    }

    /// How many commands' ends OSC 133 D marked.
    pub fn done(&self) -> u64 {
        self.done
    }

    /// The shell runs a command, as OSC 133 C without its D says; a shell without marks runs none.
    pub fn busy(&self) -> bool {
        self.ran.is_some()
    }
}

/// The last `lines` lines of `text`, then its last `cap` bytes.
fn last(text: &str, lines: usize, cap: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    let kept = all[all.len().saturating_sub(lines)..].join("\n");
    let mut at = kept.len().saturating_sub(cap);
    while !kept.is_char_boundary(at) {
        at += 1;
    }
    kept[at..].to_string()
}

/// `text` without the lines `replay` labels a restored screen with.
fn unlabeled(text: &str) -> String {
    let label = |line: &str| line.starts_with("── ") && line.ends_with(" ──");
    let lines: Vec<&str> = text.lines().filter(|line| !label(line.trim())).collect();
    lines.join("\n")
}

/// `text` with no control but its newlines, a tab a space, so a file's escapes never reach the parser.
pub fn clean(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\n' => Some('\n'),
            '\t' => Some(' '),
            c if c.is_control() || (format(c) && c != '\u{200d}') => None,
            c => Some(c),
        })
        .collect()
}

/// Whether `c` is Unicode's invisible formatting, Cf, which can turn text around.
fn format(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}' | '\u{890}'..='\u{891}'
        | '\u{8e2}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}'
        | '\u{110bd}' | '\u{110cd}' | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}'
        | '\u{1d173}'..='\u{1d17a}' | '\u{e0001}' | '\u{e0020}'..='\u{e007f}')
}

/// Writes `saved`, cleaned and dimmed, and a dim line of `label` into a blank `term`; whether it did.
pub fn replay<T: EventListener>(term: &mut Term<T>, saved: &str, label: &str) -> bool {
    let saved = last(&clean(saved), SAVED_LINES, SAVED);
    let origin = term.grid().cursor.point == Point::new(Line(0), Column(0));
    let blank = origin && text(term, term.grid().history_size(), 1).is_empty();
    if saved.trim().is_empty() || !blank {
        return false;
    }
    let lines = saved.lines().collect::<Vec<_>>().join("\r\n");
    let bytes = format!(
        "\x1b[2m{lines}\r\n\x1b[0m\x1b[2m── {} ──\x1b[0m\r\n",
        clean(label)
    );
    let mut parser: Processor = Processor::new();
    parser.advance(term, bytes.as_bytes());
    true
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::{
        event::VoidListener,
        term::{Config, test::TermSize},
        vte::ansi::Processor,
    };

    use super::*;

    fn fed(bytes: &[u8], lines: usize) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &TermSize::new(10, lines), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, bytes);
        term
    }

    #[test]
    fn the_screen_and_its_history_read_as_lines() {
        let term = fed(b"one\r\ntwo  \r\nthree\r\nfour\r\n", 2);
        assert_eq!(text(&term, 200, CAP), "one\ntwo\nthree\nfour");
        assert_eq!(text(&term, 1, CAP), "three\nfour", "one history line above");
        assert_eq!(text(&fed(b"", 3), 200, CAP), "");
    }

    #[test]
    fn a_saved_screen_loses_every_control_but_its_newlines() {
        let dirty = "a\x1b]0;evil\x07b\x1b[31mc\u{9b}2Jd\te\r\nf\u{85}";
        assert_eq!(clean(dirty), "a]0;evilb[31mc2Jd e\nf");
        let turned = "x\u{202e}y\u{200b}z\u{2066}w 👨\u{200d}👩";
        assert_eq!(
            clean(turned),
            "xyzw 👨\u{200d}👩",
            "Cf goes, a joiner stays"
        );
        assert_eq!(unlabeled("a\n── Restored screen, now ──\nb"), "a\nb");
    }

    #[test]
    fn a_saved_screen_shows_dimmed_over_a_blank_grid_alone() {
        let mut term = fed(b"", 6);
        assert!(replay(&mut term, "one\n\x1b]2;x\x07two", "saved now"));
        assert_eq!(text(&term, 200, CAP), "one\n]2;xtwo\n── saved now ──");
        let cell = &term.grid()[Point::new(Line(0), Column(0))];
        assert!(
            cell.flags
                .contains(alacritty_terminal::term::cell::Flags::DIM)
        );
        assert_eq!(
            term.grid().cursor.point,
            Point::new(Line(4), Column(0)),
            "the label wraps at 10 columns"
        );
        assert!(
            !replay(&mut term, "again", "x"),
            "a grid holding text takes none"
        );
        assert!(
            !replay(&mut fed(b"$ ", 3), "x", "x"),
            "nor one the shell drew on"
        );
        assert!(!replay(&mut fed(b"", 3), " \n ", "x"), "nor a blank save");
    }

    #[test]
    fn a_saved_screen_keeps_its_last_lines_and_bytes() {
        let long: Vec<String> = (0..300).map(|n| n.to_string()).collect();
        let kept = last(&long.join("\n"), 200, SAVED);
        assert_eq!(kept.lines().count(), 200);
        assert!(kept.starts_with("100\n"));
        assert_eq!(last(&"x".repeat(SAVED * 2), 200, SAVED).len(), SAVED);
    }

    #[test]
    fn a_long_text_keeps_its_last_bytes_whole() {
        let term = fed("가나다라\r\n".repeat(10).as_bytes(), 20);
        let cut = text(&term, 200, 10);
        assert_eq!(cut, "나다라", "cut at a character's start");
    }
}
