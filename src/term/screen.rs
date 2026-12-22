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
    pub fn saved_screen(&self, label: Option<&str>) -> String {
        let screen = text(&*self.pty.term.lock(), HISTORY, SAVED);
        last(&unlabeled(&screen, label), SAVED_LINES, SAVED)
    }

    /// Whether the screen still shows `shown`, as `replay` wrote it, and below it at most a prompt's few lines.
    pub fn quiet_since(&self, shown: &str) -> bool {
        quiet(&text(&*self.pty.term.lock(), HISTORY, CAP), shown)
    }

    /// Shows `saved` dimmed, then a line of `label`, unless the grid holds anything; the lines it wrote.
    pub fn replay(&self, saved: &str, label: &str) -> Option<String> {
        let shown = replay(&mut self.pty.term.lock(), saved, label);
        let pid = self.pty.pid;
        match shown {
            Some(_) => log::info!("terminal {pid}: its saved screen shows again"),
            None => log::info!(
                "terminal {pid}: its grid is not blank or nothing was saved; no screen shows again"
            ),
        }
        shown
    }

    /// Whether any command's start was marked, OSC 133 C.
    pub fn marked(&self) -> bool {
        self.started
    }

    /// How many commands' ends OSC 133 D marked.
    pub fn done(&self) -> u64 {
        self.done
    }

    /// The shell runs a command, as OSC 133 C without its D says; a shell without marks runs none; `runs` looks further.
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

/// The line `replay` writes under a restored screen.
fn label_line(label: &str) -> String {
    format!("── {} ──", clean(label))
}

/// `text` without the line `replay` wrote for `label`.
fn unlabeled(text: &str, label: Option<&str>) -> String {
    let Some(label) = label.map(label_line) else {
        return text.to_string();
    };
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| line.trim_end() != label)
        .collect();
    lines.join("\n")
}

/// The most lines a prompt drawn under a restored screen takes.
const PROMPT_LINES: usize = 2;

/// Whether `now` starts with `shown` and holds below it only blanks and a prompt's lines.
fn quiet(now: &str, shown: &str) -> bool {
    let (mut now, shown) = (now.lines(), shown.lines());
    for line in shown {
        if now.next().map(str::trim_end) != Some(line.trim_end()) {
            return false;
        }
    }
    now.filter(|line| !line.trim().is_empty()).count() <= PROMPT_LINES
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
pub fn replay<T: EventListener>(term: &mut Term<T>, saved: &str, label: &str) -> Option<String> {
    let saved = last(&clean(saved), SAVED_LINES, SAVED);
    let origin = term.grid().cursor.point == Point::new(Line(0), Column(0));
    let blank = origin && text(term, term.grid().history_size(), 1).is_empty();
    if saved.trim().is_empty() || !blank {
        return None;
    }
    let lines: Vec<&str> = saved.lines().map(str::trim_end).collect();
    let line = label_line(label);
    let bytes = format!(
        "\x1b[2m{}\r\n\x1b[0m\x1b[2m{line}\x1b[0m\r\n",
        lines.join("\r\n")
    );
    let mut parser: Processor = Processor::new();
    parser.advance(term, bytes.as_bytes());
    Some(format!("{}\n{line}", lines.join("\n")))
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
        let both = "a\n── Restored screen, now ──\nb\n── mine ──";
        assert_eq!(
            unlabeled(both, Some("Restored screen, now")),
            "a\nb\n── mine ──"
        );
        assert_eq!(unlabeled(both, None), both, "no replay strips nothing");
    }

    #[test]
    fn a_saved_screen_shows_dimmed_over_a_blank_grid_alone() {
        let mut term = fed(b"", 6);
        let shown = replay(&mut term, "one\n\x1b]2;x\x07two", "saved now").expect("shown");
        assert_eq!(shown, "one\n]2;xtwo\n── saved now ──");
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
        assert!(quiet(&text(&term, 200, CAP), &shown));
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, b"$ \r\n");
        assert!(
            quiet(&text(&term, 200, CAP), &shown),
            "a prompt alone is quiet"
        );
        parser.advance(&mut term, b"$ ls\r\na\r\n$ ");
        assert!(
            !quiet(&text(&term, 200, CAP), &shown),
            "a command's output is not"
        );
        assert!(
            !quiet("other\n$", &shown),
            "nor a screen that lost what was shown"
        );
        assert!(
            replay(&mut term, "again", "x").is_none(),
            "a grid holding text takes none"
        );
        assert!(
            replay(&mut fed(b"$ ", 3), "x", "x").is_none(),
            "nor one the shell drew on"
        );
        assert!(
            replay(&mut fed(b"", 3), " \n ", "x").is_none(),
            "nor a blank save"
        );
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
