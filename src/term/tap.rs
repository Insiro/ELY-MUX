use std::{io, path::PathBuf, sync::Arc};

use alacritty_terminal::{
    event::{OnResize, WindowSize},
    tty::{ChildEvent, EventedPty, EventedReadWrite},
};
use futures::channel::mpsc::UnboundedSender;
use polling::{Event, PollMode, Poller};

use super::{
    clipboard,
    marks::{self, Mark},
    notify::{self, Kitty},
    prompts::{self, Prompts},
    pty::PtyEvent,
    status::{self, Holder},
    titles::Titles,
};

/// The longest OSC body kept; longer ones are dropped whole.
pub(super) const MOST: usize = 4096;

/// alacritty's `MAX_LOCKED_READ`: the bytes one turn of its loop reads.
#[cfg(windows)]
pub(super) const TURN: usize = u16::MAX as usize;

/// A pty whose reader shows each byte to its scanners before the parser.
pub(crate) struct Tapped<P> {
    /// The view's copy of the master, naming the foreground group; drops before `inner`.
    #[cfg(unix)]
    master: Option<Arc<std::fs::File>>,
    pub inner: P,
    scanner: Osc,
    modes: Modes,
    prompts: Prompts,
    kitty: Kitty,
    titles: Titles,
    events: UnboundedSender<PtyEvent>,
    pid: u32,
    /// A reset the view asked for, which the next read in ground carries.
    wake: Arc<Wake>,
    /// What the parser holds that the scanners do not, which a reset would split.
    edge: Edge,
    /// A reset went to the parser, which the next read reports.
    landed: bool,
    last: Option<PathBuf>,
    /// The session's own shell names its prompts.
    named: bool,
    /// Bytes since the pty ran dry or the loop woke.
    #[cfg(windows)]
    unwoken: usize,
}

impl<P> Tapped<P> {
    pub fn new(inner: P, events: UnboundedSender<PtyEvent>, pid: u32, wake: Arc<Wake>) -> Self {
        Self {
            inner,
            scanner: Osc::default(),
            modes: Modes::default(),
            prompts: Prompts::default(),
            kitty: Kitty::default(),
            titles: Titles::default(),
            events,
            pid,
            wake,
            edge: Edge::default(),
            landed: false,
            last: None,
            named: false,
            #[cfg(windows)]
            unwoken: 0,
            #[cfg(unix)]
            master: None,
        }
    }

    /// Names, by `master`, the process group each report comes from.
    #[cfg(unix)]
    pub fn holding(mut self, master: Arc<std::fs::File>) -> Self {
        self.master = Some(master);
        self
    }
}

impl<P: EventedReadWrite> io::Read for Tapped<P> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            // What a rewrite adds stays inside the buffer, with room for the held sequence's own.
            let room = buf
                .len()
                .saturating_sub(self.prompts.held() + prompts::SLACK);
            let take = room / prompts::GROWTH;
            if take == 0 {
                return Ok(0);
            }
            let (count, dry) = self.fill_resetting(buf, take)?;
            let passed = self.pass(buf, count);
            self.settle(&buf[..passed]);
            #[cfg(windows)]
            self.keep_waking(passed, dry);
            // Zero would end alacritty's turn while bytes wait.
            if passed > 0 || dry {
                return Ok(passed);
            }
        }
    }
}

impl<P: EventedReadWrite> Tapped<P> {
    /// Fills `buf`; true once the pty ran dry.
    fn fill(&mut self, buf: &mut [u8]) -> io::Result<(usize, bool)> {
        let mut count = 0;
        while count < buf.len() {
            match io::Read::read(self.inner.reader(), &mut buf[count..]) {
                Ok(0) => return Ok((count, true)),
                Ok(got) => count += got,
                Err(error) if count == 0 => return Err(error),
                // The error comes again at the next read.
                Err(_) => return Ok((count, true)),
            }
        }
        Ok((count, false))
    }

    /// Scans `buf[..count]`; the parser's bytes start `buf`, their count returned.
    fn pass(&mut self, buf: &mut [u8], count: usize) -> usize {
        let read = &buf[..count];
        let (events, pid, last) = (&self.events, self.pid, &mut self.last);
        let (kitty, titles, named) = (&mut self.kitty, &mut self.titles, &mut self.named);
        let rewriter = &mut self.prompts;
        #[cfg(unix)]
        let (holder, prompts) = (
            || holder(self.master.as_deref(), pid),
            |group: Option<i32>, click| group.is_some_and(|group| prompts(group, click, pid)),
        );
        #[cfg(windows)]
        let (holder, prompts) = (
            || None,
            |group: Option<i32>, _| group.is_none() && nested(pid),
        );
        self.scanner.feed(read, &mut |found| {
            report(
                found,
                events,
                pid,
                last,
                (kitty, titles, named, rewriter),
                &holder,
                &prompts,
            )
        });
        let out = self.prompts.pass(&buf[..count]);
        let passed = out.len();
        buf[..passed].copy_from_slice(out);
        // The mouse modes follow what the parser meets, the resets written in too.
        self.modes.scan(&buf[..passed], events, pid);
        if std::mem::take(&mut self.prompts.resets) > 0 {
            log::info!("pty {pid}: the shell's prompt after a command resets input modes");
        }
        if std::mem::take(&mut self.prompts.first_recolor) {
            log::info!(
                "pty {pid}: PSReadLine 2.0's white on black in the line read draws in default colors"
            );
        }
        passed
    }

    /// Wakes alacritty's loop when bytes wait unread (alacritty#8147).
    #[cfg(windows)]
    fn keep_waking(&mut self, passed: usize, dry: bool) {
        if dry {
            self.unwoken = 0;
            return;
        }
        self.unwoken += passed;
        if self.unwoken < TURN {
            return;
        }
        self.unwoken = 0;
        log::debug!(
            "pty {}: a turn's bytes read, more may wait; waking the loop",
            self.pid
        );
        self.wake.ring(self.pid);
    }
}

/// Who holds a C or D: our integration's own, unless another group holds the terminal, as over ssh; else the group rule.
fn ender(
    body: &[u8],
    group: Option<i32>,
    pid: u32,
    named: bool,
    prompts: &dyn Fn(Option<i32>, marks::Click) -> bool,
) -> Holder {
    if !body.strip_prefix(b"133;").is_some_and(marks::ours) {
        return prompter(marks::Click::Arrows, group, pid, named, prompts);
    }
    match group {
        Some(group) if u32::try_from(group) != Ok(pid) => Holder::Group(group),
        _ => Holder::Shell,
    }
}

/// Whether `status` is a job Ctrl-Z stopped, 128 and SIGTSTP.
#[cfg_attr(not(unix), expect(unused_variables, reason = "Windows has no SIGTSTP"))]
fn suspended(status: Option<i32>, pid: u32) -> bool {
    #[cfg(unix)]
    let stopped = status == Some(128 + libc::SIGTSTP);
    #[cfg(not(unix))]
    let stopped = false;
    if stopped {
        log::debug!("pty {pid}: a stopped job's D resets nothing");
    }
    stopped
}

/// Sends the session what the scanner found, with `holder`'s group.
fn report(
    found: Found,
    events: &UnboundedSender<PtyEvent>,
    pid: u32,
    last: &mut Option<PathBuf>,
    (kitty, titles, named, rewriter): (&mut Kitty, &mut Titles, &mut bool, &mut Prompts),
    holder: &dyn Fn() -> Option<i32>,
    prompts: &dyn Fn(Option<i32>, marks::Click) -> bool,
) {
    let event = match found {
        Found::Reset => {
            log::debug!("pty {pid}: a full reset");
            titles.reset();
            PtyEvent::Reset
        }
        Found::Push => {
            titles.push();
            return;
        }
        Found::Pop => match titles.pop() {
            Some(title) => PtyEvent::Title(title),
            None => return,
        },
        Found::Long(body) => match body.strip_prefix(b"5522;").and_then(clipboard::long) {
            Some(packet) => PtyEvent::Clipboard(packet),
            None => return,
        },
        Found::Osc(body, length) => {
            if let Some(mark) = body.strip_prefix(b"133;").and_then(marks::read) {
                let holder = match mark {
                    Mark::Prompt(_) if body.strip_prefix(b"133;").is_some_and(marks::named) => {
                        // A nested shell's name stays its own.
                        *named |= holder().is_some_and(|group| u32::try_from(group) == Ok(pid));
                        Holder::Shell
                    }
                    Mark::Prompt(click) => prompter(click, holder(), pid, *named, prompts),
                    Mark::Done(_) => ender(body, holder(), pid, *named, prompts),
                    // The shell's own C opens a command its D may reset after.
                    Mark::Output => {
                        if ender(body, holder(), pid, *named, prompts) == Holder::Shell {
                            rewriter.ran();
                        }
                        Holder::Unknown
                    }
                    _ => Holder::Unknown,
                };
                log::debug!("pty {pid}: {mark:?} held by {holder:?}");
                if let Mark::Done(status) = mark {
                    // Only a command the shell's own C started resets; a stopped job resumes with its modes.
                    let shell =
                        holder == Holder::Shell && rewriter.ends() && !suspended(status, pid);
                    // The rewriter drops a mark past twice the bound, so its verdict goes too.
                    if length <= 2 * MOST {
                        rewriter.heard(shell);
                    }
                }
                PtyEvent::Mark(mark, holder)
            } else if let Some(status) = body
                .strip_prefix(b"7501;")
                .and_then(|rest| status::read(rest, length))
            {
                let group = holder();
                log::debug!("pty {pid}: {status:?} from group {group:?}");
                PtyEvent::Status(status, group)
            } else if let Some(rest) = body.strip_prefix(b"5522;") {
                match clipboard::read(rest) {
                    Some(packet) => PtyEvent::Clipboard(packet),
                    None => return,
                }
            } else if let Some(ask) = notify::ask(body, kitty) {
                let group = holder();
                log::debug!("pty {pid}: {ask:?} from group {group:?}");
                PtyEvent::Ask(ask, group)
            } else if let Some(folder) = reported(body) {
                if last.as_ref() == Some(&folder) {
                    log::debug!("pty {pid}: folder {} again", folder.display());
                } else {
                    log::info!("pty {pid}: folder {}", folder.display());
                    *last = Some(folder.clone());
                }
                PtyEvent::Folder(folder)
            } else if let Some(rest) = body
                .strip_prefix(b"0;")
                .or_else(|| body.strip_prefix(b"2;"))
            {
                PtyEvent::Title(titles.set(rest))
            } else {
                return;
            }
        }
    };
    if events.unbounded_send(event).is_err() {
        log::debug!("pty {pid}: an event after its session closed");
    }
}

impl<P: EventedReadWrite> EventedReadWrite for Tapped<P> {
    type Reader = Self;
    type Writer = P::Writer;

    unsafe fn register(
        &mut self,
        poll: &Arc<Poller>,
        event: Event,
        mode: PollMode,
    ) -> io::Result<()> {
        #[cfg(windows)]
        self.wake.keep(Some(poll.clone()));
        #[cfg(unix)]
        unsafe {
            poll.add_with_mode(self.wake.ear(), Event::readable(event.key), PollMode::Level)?;
        }
        unsafe { self.inner.register(poll, event, mode) }
    }

    fn reregister(&mut self, poll: &Arc<Poller>, event: Event, mode: PollMode) -> io::Result<()> {
        #[cfg(windows)]
        self.wake.keep(Some(poll.clone()));
        #[cfg(unix)]
        poll.modify_with_mode(self.wake.ear(), Event::readable(event.key), PollMode::Level)?;
        self.inner.reregister(poll, event, mode)
    }

    fn deregister(&mut self, poll: &Arc<Poller>) -> io::Result<()> {
        #[cfg(windows)]
        self.wake.keep(None);
        #[cfg(unix)]
        poll.delete(self.wake.ear())?;
        self.inner.deregister(poll)
    }

    fn reader(&mut self) -> &mut Self {
        self
    }

    fn writer(&mut self) -> &mut P::Writer {
        self.inner.writer()
    }
}

impl<P: EventedPty> EventedPty for Tapped<P> {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        self.inner.next_child_event()
    }

    #[cfg(windows)]
    fn clear(&mut self) -> io::Result<()> {
        self.inner.clear()
    }
}

impl<P: OnResize> OnResize for Tapped<P> {
    fn on_resize(&mut self, size: WindowSize) {
        self.inner.on_resize(size);
    }
}

pub(in crate::term) mod folder;
pub(in crate::term) mod holder;
mod modes;
mod osc;
#[cfg(test)]
mod reset_tests;
#[cfg(test)]
mod tests;
mod wake;

use folder::reported;
#[cfg(windows)]
use holder::nested;
use holder::prompter;
#[cfg(unix)]
use holder::{holder, prompts};
pub(crate) use modes::Modes;
use osc::PARAMS;
pub(crate) use osc::{Found, Osc};
use wake::Edge;
pub(crate) use wake::RESET;
pub use wake::{QUIET, Wake};
