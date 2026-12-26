//! The job a terminal's shell runs, ended and followed by a line typed for it.

use alacritty_terminal::{
    event::EventListener,
    term::{Term, TermMode},
    vte::ansi::Processor,
};

use super::*;
use crate::term::Quote;

/// What empties the line a shell's editor holds: Ctrl-U in a POSIX shell; in PowerShell Escape on Windows, Ctrl-A then Ctrl-K elsewhere, where its Emacs keys read Escape as Meta; Escape in cmd.
pub fn clearing(quote: Quote) -> &'static [u8] {
    match quote {
        Quote::Posix => b"\x15",
        Quote::PowerShell if cfg!(windows) => b"\x1b",
        Quote::PowerShell => b"\x01\x0b",
        Quote::Cmd => b"\x1b",
    }
}

/// `words` as one line `quote`'s shell runs, each kept literal; PowerShell calls a quoted program through `&`.
pub fn line_text(words: &[String], quote: Quote) -> anyhow::Result<String> {
    let paths: Vec<PathBuf> = words.iter().map(PathBuf::from).collect();
    let line = super::super::drop::typed(&paths, quote)?;
    let line = line.trim_end();
    Ok(match quote {
        Quote::PowerShell => format!("& {line}"),
        Quote::Posix | Quote::Cmd => line.to_string(),
    })
}

/// Puts `term` back on its main screen, no kitty flag left there; whether a killed program had left it on the other.
fn leave<T: EventListener>(term: &mut Term<T>) -> bool {
    let left = term.mode().contains(TermMode::ALT_SCREEN);
    if left {
        let mut parser: Processor = Processor::new();
        parser.advance(term, b"\x1b[?1049l\x1b[<65535u");
    }
    left
}

impl TerminalView {
    /// The job leading the terminal, other than its own program: its process group and its leader's arguments.
    #[cfg(unix)]
    pub fn job(&self) -> Option<(i32, Vec<String>)> {
        self.pty.job().unwrap_or_else(|error| {
            log::debug!(
                "terminal {}: its foreground does not read: {error}",
                self.pty.pid
            );
            None
        })
    }

    /// Whether a program its shell runs would end with it, though the shell marks no commands: one leads the terminal.
    #[cfg(unix)]
    pub fn runs(&self) -> bool {
        self.busy()
            || self.job().is_some_and(|(group, _)| {
                super::super::tap::holder::works(group, self.marked(), self.pty.pid)
            })
    }

    /// Whether a program its shell runs would end with it; one that marks no commands' starts, as cmd, is read from its processes.
    #[cfg(windows)]
    pub fn runs(&self) -> bool {
        let marks = self.integrated() && self.pty.quote != Quote::Cmd;
        self.busy() || !marks && super::super::tap::holder::works(self.pty.pid)
    }

    /// The processes that end with it: its own program, then the job or agents under it.
    pub fn programs(&self) -> Vec<u32> {
        let own = self.pty.pid;
        #[cfg(unix)]
        let under = self.job().and_then(|(group, _)| u32::try_from(group).ok());
        #[cfg(windows)]
        let under = {
            use crate::term::procs;
            let all = procs::processes().unwrap_or_default();
            crate::agents::procs::under(&all, &procs::command, &procs::started, own)
                .unwrap_or_default()
                .into_iter()
                .map(|run| run.pid)
        };
        std::iter::once(own).chain(under).collect()
    }

    /// Windows shows no process groups.
    #[cfg(not(unix))]
    pub fn job(&self) -> Option<(i32, Vec<String>)> {
        None
    }

    /// Asks process group `group`, its job's or its own program's, to end.
    #[cfg(unix)]
    pub fn terminate(&self, group: i32) -> anyhow::Result<()> {
        log::info!(
            "terminal {}: process group {group} is asked to end",
            self.pty.pid
        );
        super::super::pty::terminate(group)
            .map_err(|error| anyhow::anyhow!("process group {group} was not signalled: {error}"))
    }

    #[cfg(not(unix))]
    pub fn terminate(&self, group: i32) -> anyhow::Result<()> {
        anyhow::bail!("process group {group}: Windows ends no job by group")
    }

    /// Whether its program marks prompts or commands, as an integrated shell does.
    pub fn integrated(&self) -> bool {
        self.started || self.done > 0 || !matches!(self.shell, super::super::click::Shell::Busy)
    }

    /// Whether the program leading it reads raw keys, as a shell's line editor does; Windows does not say.
    pub fn reads_keys(&self) -> bool {
        #[cfg(unix)]
        return self.pty.reads_keys();
        #[cfg(not(unix))]
        true
    }

    /// Leaves the alternate screen a killed program left its shell on.
    pub fn leave_alternate(&self) {
        if leave(&mut self.pty.term.lock()) {
            log::info!(
                "terminal {}: leaves the alternate screen a killed program left",
                self.pty.pid
            );
        }
    }

    /// Empties the line the shell's editor holds, as its own key does.
    pub fn clear_line(&self) {
        log::debug!("terminal {}: its line is emptied", self.pty.pid);
        self.type_bytes(clearing(self.pty.quote));
    }

    /// Whether the session's shell can take `word` typed.
    pub fn takes(&self, word: &str) -> bool {
        line_text(&[word.to_string()], self.pty.quote).is_ok()
    }

    /// Types `words` as one line, each kept literal for the session's shell, then Enter.
    pub fn type_line(&self, words: &[String]) -> anyhow::Result<()> {
        // The error's own words hold the value, which may be a secret.
        let line = line_text(words, self.pty.quote)
            .map_err(|_| anyhow::anyhow!("the line holds a word its shell cannot take typed"))?;
        log::info!(
            "terminal {}: types a line of {} words",
            self.pty.pid,
            words.len()
        );
        self.type_bytes(format!("{line}\r").as_bytes());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn a_line_runs_in_each_shell_as_typed() {
        let line = words(&["claude", "--model", "opus[1m]", "--resume", "ab-1"]);
        let posix = line_text(&line, Quote::Posix).expect("posix");
        assert_eq!(posix, "claude --model opus\\[1m\\] --resume ab-1");
        let pwsh = line_text(&line, Quote::PowerShell).expect("pwsh");
        assert_eq!(pwsh, "& 'claude' '--model' 'opus[1m]' '--resume' 'ab-1'");
        let cmd = line_text(&line, Quote::Cmd).expect("cmd");
        assert_eq!(
            cmd,
            "\"claude\" \"--model\" \"opus[1m]\" \"--resume\" \"ab-1\""
        );
        assert!(line_text(&words(&["a\nb"]), Quote::Posix).is_err());
        assert_eq!(clearing(Quote::Posix), b"\x15");
        assert_eq!(clearing(Quote::Cmd), b"\x1b");
    }

    #[test]
    fn a_shell_leaves_the_screen_a_killed_codex_left() {
        use alacritty_terminal::{
            event::VoidListener,
            term::{Config, test::TermSize},
        };
        let config = Config {
            kitty_keyboard: true,
            ..Config::default()
        };
        let mut term = Term::new(config, &TermSize::new(20, 4), VoidListener);
        let mut parser: Processor = Processor::new();
        // What codex 0.180 sets, and leaves on at SIGTERM.
        parser.advance(&mut term, b"$ codex\r\n\x1b[>7u\x1b[?1049h\x1b[>7udrawn");
        assert!(leave(&mut term));
        let on = TermMode::ALT_SCREEN | TermMode::KITTY_KEYBOARD_PROTOCOL;
        assert!(!term.mode().intersects(on), "{:?}", term.mode());
        assert_eq!(term.grid().cursor.point.line.0, 1, "under its command");
        assert!(!leave(&mut term), "on its main screen already");
    }

    #[cfg(windows)]
    #[test]
    fn powershell_s_line_empties_at_escape_on_windows() {
        assert_eq!(clearing(Quote::PowerShell), b"\x1b");
    }

    #[cfg(not(windows))]
    #[test]
    fn powershell_s_line_empties_without_escape_elsewhere() {
        assert_eq!(clearing(Quote::PowerShell), b"\x01\x0b");
    }
}
