//! The spool the hook appends to, read from where the last read stopped.

use std::{
    fs,
    io::{ErrorKind, Read, Seek, SeekFrom},
    path::PathBuf,
};

use super::{Started, parse};

/// Past this many bytes read, the spool is set aside and a fresh one starts.
pub const ROTATE: u64 = 1 << 20;
/// The longest line kept; past it the line is dropped.
const PARTIAL: usize = 128 << 10;
/// The most read at once.
const CHUNK: u64 = 4 << 20;

/// The spool, its read offset and the line still being written.
#[derive(Debug)]
pub struct Spool {
    path: PathBuf,
    offset: u64,
    partial: Vec<u8>,
    /// The spool set aside, read once more for what a hook wrote as it moved.
    aside: Option<PathBuf>,
    /// A line past `PARTIAL` is being passed by, up to its end.
    skip: bool,
}

impl Spool {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            offset: 0,
            partial: Vec::new(),
            aside: None,
            skip: false,
        }
    }

    /// The spool read from its end, so a start reads nothing an earlier run left.
    pub fn at_end(path: PathBuf) -> Self {
        let offset = fs::metadata(&path).map_or(0, |meta| meta.len());
        log::info!("agents: the spool is read from byte {offset}");
        Self {
            offset,
            ..Self::new(path)
        }
    }

    /// The starts written since the last read; a spool that cannot be read is logged and read again next time.
    pub fn read(&mut self) -> Vec<Started> {
        let mut started = Vec::new();
        if let Some(aside) = self.aside.take() {
            self.lines(&aside, &mut started);
            if let Err(error) = fs::remove_file(&aside) {
                log::error!("agents: {} stays: {error}", aside.display());
            }
            if !self.partial.is_empty() {
                log::warn!("agents: the set-aside spool ended mid-line; it is dropped");
                self.partial.clear();
            }
            self.offset = 0;
        }
        let path = self.path.clone();
        self.lines(&path, &mut started);
        if self.offset > ROTATE && self.partial.is_empty() {
            let aside = path.with_extension("ndjson.old");
            match fs::rename(&path, &aside) {
                Ok(()) => {
                    log::info!("agents: the spool passed {ROTATE} bytes; a fresh one starts");
                    self.aside = Some(aside);
                }
                Err(error) => log::error!("agents: cannot set {} aside: {error}", path.display()),
            }
        }
        started
    }

    /// Reads `path` past the offset into `started`.
    fn lines(&mut self, path: &PathBuf, started: &mut Vec<Started>) {
        let mut file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return,
            Err(error) => {
                log::error!("agents: cannot open {}: {error}", path.display());
                return;
            }
        };
        let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        if len < self.offset {
            log::warn!(
                "agents: {} shrank; it is read from its start",
                path.display()
            );
            self.offset = 0;
            self.partial.clear();
        }
        let mut bytes = Vec::new();
        let read = file
            .seek(SeekFrom::Start(self.offset))
            .and_then(|_| (&mut file).take(CHUNK).read_to_end(&mut bytes));
        if let Err(error) = read {
            log::error!("agents: cannot read {}: {error}", path.display());
            return;
        }
        self.offset += bytes.len() as u64;
        self.partial.extend_from_slice(&bytes);
        if self.skip {
            match self.partial.iter().position(|byte| *byte == b'\n') {
                Some(at) => {
                    self.partial.drain(..=at);
                    self.skip = false;
                }
                None => return self.partial.clear(),
            }
        }
        let Some(end) = self.partial.iter().rposition(|byte| *byte == b'\n') else {
            if self.partial.len() > PARTIAL {
                log::warn!("agents: a spool line passed {PARTIAL} bytes; it is dropped");
                self.partial.clear();
                self.skip = true;
            }
            return;
        };
        let whole: Vec<u8> = self.partial.drain(..=end).collect();
        for line in whole.split(|byte| *byte == b'\n') {
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            match std::str::from_utf8(line) {
                Ok(line) => started.extend(parse(line)),
                Err(_) => log::warn!("agents: a spool line is not UTF-8; it is dropped"),
            }
        }
    }
}
