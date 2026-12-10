//! An extension's process: started off the main thread, a writer, a reader and a stderr thread, stopped without a wait.

use std::{
    ffi::OsString,
    io::{BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, OnceLock, mpsc},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context as _, ensure};

use super::{
    manifest::Manifest,
    rpc::{self, Line},
};

/// How long a stopped extension has to leave once its input closes.
pub const GRACE: Duration = Duration::from_secs(2);
/// The most stderr lines logged in each window of `QUIET`.
const SPOKEN: usize = 50;
const QUIET: Duration = Duration::from_secs(10);

/// What a process tells the host.
#[derive(Debug, PartialEq)]
pub enum Heard {
    Line(Line),
    /// It ended, or never started, and why.
    Gone(String),
}

/// Where its threads send what they hear.
pub type Sink = Arc<dyn Fn(Heard) + Send + Sync>;

#[derive(Debug)]
enum Pid {
    Starting,
    Running(u32),
    Stopped,
    Ended,
}

/// A started extension; a send only queues for its writer thread, `None` closing its input.
pub struct Process {
    out: mpsc::Sender<Option<String>>,
    pid: Arc<Mutex<Pid>>,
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
        let (manifest, held) = (manifest.clone(), pid.clone());
        let id = manifest.id.clone();
        let started = thread::Builder::new()
            .name(format!("ext-{id}"))
            .spawn(move || run(&manifest, search(), queue, &held, &sink));
        if let Err(error) = started {
            log::error!("ext: {id}'s thread did not start: {error}");
        }
        Self { out, pid }
    }

    /// Queues `line`; false once the writer stopped.
    pub fn send(&self, line: String) -> bool {
        self.out.send(Some(line)).is_ok()
    }

    /// Closes its input, then terminates it and what it started after `grace` if it still runs; never waits on the caller's thread.
    pub fn stop(&self, grace: Duration) {
        let _ = self.out.send(None);
        let pid = self.pid.clone();
        let spawned = thread::Builder::new()
            .name("ext-stop".into())
            .spawn(move || {
                thread::sleep(grace);
                let mut pid = pid.lock().unwrap_or_else(|poison| poison.into_inner());
                if let Pid::Running(running) = *pid {
                    log::info!("ext: pid {running} outlived its closed input; it is terminated");
                    terminate(running);
                }
                if !matches!(*pid, Pid::Ended) {
                    *pid = Pid::Stopped;
                }
            });
        if let Err(error) = spawned {
            log::error!("ext: no thread to stop pid {:?}: {error}", self.pid);
        }
    }
}

/// The program `program` names: a full path, a path in `folder`, or the first file of that name in `search`'s full folders.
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
            .find(|file| file.is_file())
    };
    let found = found.with_context(|| format!("{program:?} is on no folder of PATH"))?;
    ensure!(found.is_file(), "{} is no file", found.display());
    Ok(found)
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
    pid: &Mutex<Pid>,
    sink: &Sink,
) {
    let id = manifest.id.as_str();
    let mut child = match spawn(manifest, &search) {
        Ok(child) => child,
        Err(error) => {
            log::error!("ext: {id} did not start: {error:#}");
            sink(Heard::Gone(format!("{error:#}")));
            return;
        }
    };
    {
        let mut held = pid.lock().unwrap_or_else(|poison| poison.into_inner());
        if matches!(*held, Pid::Stopped) {
            terminate(child.id());
        } else {
            *held = Pid::Running(child.id());
        }
    }
    log::info!("ext: {id} started, pid {}", child.id());
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    if let Some(mut stdin) = stdin {
        let named = id.to_string();
        let _ = thread::Builder::new()
            .name(format!("ext-{id}-write"))
            .spawn(move || {
                while let Ok(Some(line)) = queue.recv() {
                    if writeln!(stdin, "{line}")
                        .and_then(|()| stdin.flush())
                        .is_err()
                    {
                        log::info!("ext: {named} closed its input");
                        return;
                    }
                }
            });
    }
    if let Some(stderr) = stderr {
        let named = id.to_string();
        let _ = thread::Builder::new()
            .name(format!("ext-{id}-stderr"))
            .spawn(move || said(&named, stderr));
    }
    if let Some(stdout) = stdout {
        rpc::lines(BufReader::new(stdout), rpc::LINE, |line| {
            sink(Heard::Line(line));
            true
        });
    }
    let ended = child.wait();
    *pid.lock().unwrap_or_else(|poison| poison.into_inner()) = Pid::Ended;
    let why = match ended {
        Ok(status) => format!("it exited: {status}"),
        Err(error) => format!("its end did not read: {error}"),
    };
    log::info!("ext: {id} ended; {why}");
    sink(Heard::Gone(why));
}

fn spawn(manifest: &Manifest, search: &OsString) -> anyhow::Result<std::process::Child> {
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

/// Logs what the extension says on stderr, `SPOKEN` lines a window at most.
fn said(id: &str, stderr: impl std::io::Read) {
    let (mut since, mut spoken, mut dropped) = (Instant::now(), 0, 0);
    rpc::lines(BufReader::new(stderr), 1 << 16, |line| {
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

#[cfg(unix)]
fn terminate(pid: u32) {
    if let Ok(pid) = libc::pid_t::try_from(pid) {
        // SAFETY: a plain signal to the group the child leads, before its reap.
        unsafe { libc::kill(-pid, libc::SIGTERM) };
    }
}

#[cfg(windows)]
fn terminate(pid: u32) {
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
