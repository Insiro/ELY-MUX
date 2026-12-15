//! The job a terminal's shell runs, ended and followed by a line typed for it.

use super::*;

impl TerminalView {
    /// The job leading the terminal, other than its own program: its process group and its leader's arguments.
    #[cfg(unix)]
    pub fn job(&self) -> Option<(i32, Vec<String>)> {
        self.pty.job().unwrap_or_else(|error| {
            log::warn!(
                "terminal {}: its foreground does not read: {error}",
                self.pty.pid
            );
            None
        })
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

    /// Types `words` as one line, each kept literal for the session's shell, then Enter.
    pub fn type_line(&self, words: &[String]) -> anyhow::Result<()> {
        let paths: Vec<PathBuf> = words.iter().map(PathBuf::from).collect();
        let line = super::super::drop::typed(&paths, self.pty.quote)?;
        log::info!("terminal {}: types {:?}", self.pty.pid, line.trim_end());
        self.type_bytes(format!("{}\r", line.trim_end()).as_bytes());
        Ok(())
    }
}
