//! An extension's process: started off the main thread, a writer, a reader and a stderr thread, stopped without a wait.

use std::{
    collections::HashMap,
    ffi::OsString,
    io::{BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, OnceLock, mpsc},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context as _, ensure};

use super::{
    heard::{Heard, Updates, digest},
    manifest::Manifest,
    rpc::{self, Line},
    tree::Node,
};

/// How long a stopped extension has to leave before each harder signal.
pub const GRACE: Duration = Duration::from_secs(2);
/// The most stderr lines logged in each window of `QUIET`, and the most of each.
const SPOKEN: usize = 50;
const QUIET: Duration = Duration::from_secs(10);
const STDERR: usize = 1024;

/// Where its threads send what they hear; a send may wait while the host is behind.
pub type Sink = Arc<dyn Fn(Heard) + Send + Sync>;

#[derive(Clone, Copy, Debug)]
enum Pid {
    Starting,
    Running(u32),
    /// Asked to stop before it started.
    Stopped,
    /// Its leader is reaped; its group may live on.
    Ended(u32),
    /// It never started.
    Never,
}

/// A started extension; a send only queues for its writer thread, `None` closing its input.
pub struct Process {
    out: mpsc::Sender<Option<String>>,
    pid: Arc<Mutex<Pid>>,
    updates: Updates,
}

fn locked(pid: &Mutex<Pid>) -> std::sync::MutexGuard<'_, Pid> {
    pid.lock().unwrap_or_else(|poison| poison.into_inner())
}

impl Process {
    /// Starts `manifest`'s command with `search` as its `PATH`, off the main thread.
    pub fn start(
        manifest: &Manifest,
        search: impl FnOnce() -> OsString + Send + 'static,
        sink: Sink,
    ) -> Self {
        let (out, queue) = mpsc::channel::<Option<String>>();
        let pid = Arc::new(Mutex::new(Pid::Starting));
        let updates = Updates::default();
        let (manifest, held, kept) = (manifest.clone(), pid.clone(), updates.clone());
        let (id, told) = (manifest.id.clone(), sink.clone());
        let started = thread::Builder::new()
            .name(format!("ext-{id}"))
            .spawn(move || run(&manifest, search(), queue, (&held, &kept), &sink));
        if let Err(error) = started {
            *locked(&pid) = Pid::Never;
            log::error!("ext: {id}'s thread did not start: {error}");
            told(Heard::Gone(format!("its thread did not start: {error}")));
        }
        Self { out, pid, updates }
    }

    /// Queues `line`; false once the writer stopped.
    pub fn send(&self, line: String) -> bool {
        self.out.send(Some(line)).is_ok()
    }

    /// The trees sent since last taken, the latest per instance.
    pub fn updates(&self) -> HashMap<String, Node> {
        std::mem::take(&mut *self.updates.lock().unwrap_or_else(|p| p.into_inner()))
    }

    /// Closes its input, then terminates its group after `grace` and kills it after another, while any of it runs; never waits on the caller's thread.
    pub fn stop(&self, grace: Duration) {
        let _ = self.out.send(None);
        let pid = self.pid.clone();
        later(move || {
            thread::sleep(grace);
            if let Some(group) = alive(&pid) {
                log::info!("ext: pid {group} outlived its closed input; it is terminated");
                signal(group, Signal::Term);
                thread::sleep(grace);
                if let Some(group) = alive(&pid) {
                    signal(group, Signal::Kill);
                }
            }
        });
        let mut held = locked(&self.pid);
        if matches!(*held, Pid::Starting) {
            *held = Pid::Stopped;
        }
    }

    /// What tells when this process and its group are gone.
    pub fn exit(&self) -> Exit {
        Exit(self.pid.clone())
    }

    /// As the app quits: its input closes and its group is terminated at once, killed after `grace` if the app still runs.
    pub fn quit(&self, grace: Duration) {
        let _ = self.out.send(None);
        if let Some(group) = alive(&self.pid) {
            signal(group, Signal::Term);
        }
        let pid = self.pid.clone();
        later(move || {
            thread::sleep(grace);
            if let Some(group) = alive(&pid) {
                signal(group, Signal::Kill);
            }
        });
    }
}

/// A stopped process's handle, which waits until none of its group runs.
#[derive(Clone)]
pub struct Exit(Arc<Mutex<Pid>>);

impl Exit {
    /// Blocks until the process is gone, a start still under way counted as running, polling, or fails after `most`.
    pub fn wait(&self, most: Duration) -> anyhow::Result<()> {
        let since = Instant::now();
        loop {
            let pending = matches!(*locked(&self.0), Pid::Starting | Pid::Stopped);
            let running = alive(&self.0);
            if !pending && running.is_none() {
                return Ok(());
            }
            let who = running.map_or("its starting process".to_string(), |pid| {
                format!("pid {pid}")
            });
            ensure!(
                since.elapsed() < most,
                "ext: {who} still runs after {most:?}; a process still holds files in the folder"
            );
            thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Runs `work` on a thread of its own; a thread that does not start is logged.
fn later(work: impl FnOnce() + Send + 'static) {
    if let Err(error) = thread::Builder::new().name("ext-stop".into()).spawn(work) {
        log::error!("ext: no thread to stop a process: {error}");
    }
}

/// The process group still running under `pid`, if any.
fn alive(pid: &Mutex<Pid>) -> Option<u32> {
    match *locked(pid) {
        Pid::Running(group) => Some(group),
        Pid::Ended(group) if group_lives(group) => Some(group),
        _ => None,
    }
}

/// The program `program` names: a full path, a path in `folder`, or the first file of that name in `search`'s full folders; one the user may run.
pub fn resolve(program: &str, folder: &Path, search: &OsString) -> anyhow::Result<PathBuf> {
    let path = Path::new(program);
    let found = if path.is_absolute() {
        Some(path.to_path_buf())
    } else if path.components().count() > 1 {
        Some(folder.join(path))
    } else {
        let names: Vec<String> = match cfg!(windows) && !program.contains('.') {
            true => ["exe", "cmd", "bat"]
                .map(|ext| format!("{program}.{ext}"))
                .into(),
            false => vec![program.to_string()],
        };
        std::env::split_paths(search)
            .filter(|folder| folder.is_absolute())
            .flat_map(|folder| names.iter().map(move |name| folder.join(name)))
            .find(|file| runnable(file))
    };
    let found = found.with_context(|| format!("{program:?} is on no folder of PATH"))?;
    ensure!(
        runnable(&found),
        "{} is no file the user may run",
        found.display()
    );
    Ok(found)
}

#[cfg(unix)]
fn runnable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn runnable(path: &Path) -> bool {
    path.is_file()
}

/// The login shell's `PATH`, asked once a run, else this process's.
pub fn login_path() -> OsString {
    static FOUND: OnceLock<OsString> = OnceLock::new();
    FOUND.get_or_init(asked).clone()
}

#[cfg(unix)]
fn asked() -> OsString {
    let own = std::env::var_os("PATH").unwrap_or_default();
    let Some(shell) = std::env::var_os("SHELL").filter(|shell| !shell.is_empty()) else {
        return own;
    };
    let mut command = Command::new(&shell);
    command.args(["-ilc", "printf '\\036%s\\036' \"$PATH\""]);
    let ran = crate::usage::run::run(command, b"", Duration::from_secs(5), true);
    let said = ran.map(|output| String::from_utf8_lossy(&output.stdout).into_owned());
    match said
        .as_deref()
        .ok()
        .and_then(|said| said.split('\u{1e}').nth(1))
    {
        Some(path) if !path.is_empty() => {
            log::info!(
                "ext: the login shell's PATH holds {} folders",
                path.split(':').count()
            );
            path.into()
        }
        _ => {
            log::warn!("ext: the login shell gave no PATH; this process's stands in");
            own
        }
    }
}

#[cfg(not(unix))]
fn asked() -> OsString {
    std::env::var_os("PATH").unwrap_or_default()
}

/// Starts the program, then reads its output until it ends.
fn run(
    manifest: &Manifest,
    search: OsString,
    queue: mpsc::Receiver<Option<String>>,
    (pid, updates): (&Mutex<Pid>, &Updates),
    sink: &Sink,
) {
    let id = manifest.id.as_str();
    let mut child = match spawn(manifest, &search) {
        Ok(child) => child,
        Err(error) => {
            *locked(pid) = Pid::Never;
            log::error!("ext: {id} did not start: {error:#}");
            return sink(Heard::Gone(format!("{error:#}")));
        }
    };
    {
        let mut held = locked(pid);
        if matches!(*held, Pid::Stopped) {
            signal(child.id(), Signal::Term);
        }
        *held = Pid::Running(child.id());
    }
    log::info!("ext: {id} started, pid {}", child.id());
    if let Err(error) = pipes(id, &mut child, queue) {
        log::error!("ext: {id}'s threads did not start: {error}");
        signal(child.id(), Signal::Kill);
    }
    if let Some(stdout) = child.stdout.take() {
        rpc::lines(BufReader::new(stdout), rpc::LINE, |line| {
            if let Some(heard) = digest(line, updates) {
                sink(heard);
            }
            true
        });
    }
    let why = reap(&mut child, pid);
    log::info!("ext: {id} ended; {why}");
    if let Some(group) = alive_group(pid) {
        log::info!("ext: {id}'s group {group} outlived it; it is terminated");
        signal(group, Signal::Term);
        thread::sleep(GRACE);
        if alive_group(pid).is_some() {
            signal(group, Signal::Kill);
        }
    }
    sink(Heard::Gone(why));
}

fn alive_group(pid: &Mutex<Pid>) -> Option<u32> {
    match *locked(pid) {
        Pid::Ended(group) if group_lives(group) => Some(group),
        _ => None,
    }
}

/// The writer and stderr threads.
fn pipes(
    id: &str,
    child: &mut Child,
    queue: mpsc::Receiver<Option<String>>,
) -> std::io::Result<()> {
    if let Some(mut stdin) = child.stdin.take() {
        let named = id.to_string();
        thread::Builder::new()
            .name(format!("ext-{id}-write"))
            .spawn(move || {
                while let Ok(Some(line)) = queue.recv() {
                    if writeln!(stdin, "{line}")
                        .and_then(|()| stdin.flush())
                        .is_err()
                    {
                        return log::info!("ext: {named} closed its input");
                    }
                }
            })?;
    }
    if let Some(stderr) = child.stderr.take() {
        let named = id.to_string();
        thread::Builder::new()
            .name(format!("ext-{id}-stderr"))
            .spawn(move || said(&named, stderr))?;
    }
    Ok(())
}

/// Waits for the leader's end, marks it ended while it is not yet reaped, then reaps it, so no signal finds its id reused.
fn reap(child: &mut Child, pid: &Mutex<Pid>) -> String {
    #[cfg(unix)]
    {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let id = child.id() as libc::id_t;
        // SAFETY: waits on our own child without reaping it.
        while unsafe { libc::waitid(libc::P_PID, id, &mut info, libc::WEXITED | libc::WNOWAIT) }
            == -1
            && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
        {}
    }
    let mut held = locked(pid);
    *held = Pid::Ended(child.id());
    match child.wait() {
        Ok(status) => format!("it exited: {status}"),
        Err(error) => format!("its end did not read: {error}"),
    }
}

fn spawn(manifest: &Manifest, search: &OsString) -> anyhow::Result<Child> {
    let program = resolve(&manifest.command[0], &manifest.folder, search)?;
    ensure!(
        manifest.cwd.is_dir(),
        "its folder {} is no folder",
        manifest.cwd.display()
    );
    let mut command = Command::new(&program);
    command
        .args(&manifest.command[1..])
        .current_dir(&manifest.cwd)
        .env("PATH", search)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::term::scrub_env(&mut command);
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        if text.starts_with("ELY_") || text.starts_with("HERDR_") || text == "CLAUDE_CODE_SSE_PORT"
        {
            command.env_remove(&name);
        }
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(
        &mut command,
        crate::git::CREATE_NO_WINDOW,
    );
    command
        .spawn()
        .with_context(|| format!("{} did not start", program.display()))
}

/// Logs what the extension says on stderr, `SPOKEN` lines a window at most, each at most `STDERR` bytes.
fn said(id: &str, stderr: impl std::io::Read) {
    let (mut since, mut spoken, mut dropped) = (Instant::now(), 0, 0);
    rpc::lines(BufReader::new(stderr), STDERR, |line| {
        if since.elapsed() >= QUIET {
            if dropped > 0 {
                log::info!("ext {id}: {dropped} stderr lines were not logged");
            }
            (since, spoken, dropped) = (Instant::now(), 0, 0);
        }
        spoken += 1;
        match (line, spoken <= SPOKEN) {
            (Line::Text(text), true) => log::info!("ext {id}: {text}"),
            (Line::TooLong(bytes), true) => log::info!("ext {id}: a stderr line of {bytes} bytes"),
            (_, false) => dropped += 1,
        }
        true
    });
}

#[derive(Clone, Copy)]
enum Signal {
    Term,
    Kill,
}

#[cfg(unix)]
fn signal(group: u32, signal: Signal) {
    let number = match signal {
        Signal::Term => libc::SIGTERM,
        Signal::Kill => libc::SIGKILL,
    };
    if let Ok(group) = libc::pid_t::try_from(group) {
        // SAFETY: a plain signal to the group the child leads.
        unsafe { libc::kill(-group, number) };
    }
}

#[cfg(unix)]
fn group_lives(group: u32) -> bool {
    // SAFETY: signal 0 only asks whether the group exists.
    libc::pid_t::try_from(group).is_ok_and(|group| unsafe { libc::kill(-group, 0) } == 0)
}

#[cfg(windows)]
fn group_lives(_: u32) -> bool {
    false
}

#[cfg(windows)]
fn signal(pid: u32, _: Signal) {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess},
    };
    // SAFETY: a handle opened, used and closed here.
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !handle.is_null() {
            TerminateProcess(handle, 1);
            CloseHandle(handle);
        }
    }
}
