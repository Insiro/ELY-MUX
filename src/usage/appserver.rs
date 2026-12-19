//! Codex's limits from `codex app-server` over JSON-RPC on stdio, as Orca asks it; ChatGPT's page when it fails.

use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context as _, bail};
use serde_json::{Value, json};

use super::{
    Limits, Window,
    live::{Fetched, Origin, Outcome, Trouble},
    run::{Reaped, drain},
    time, web,
};

/// The longest line the server may write.
const LINE: u64 = 1 << 20;
/// Each answer's wait.
pub const WAIT: Duration = Duration::from_secs(10);
/// The arguments Orca starts the server with: read only, never asking.
pub const ARGS: [&str; 5] = ["-s", "read-only", "-a", "never", "app-server"];

/// What the login shell found, asked once a run: `codex` and the folder of its `node`, each by its real path.
static FOUND: Mutex<Option<Option<Found>>> = Mutex::new(None);

/// `codex` and its `node`'s folder.
type Found = (PathBuf, Option<PathBuf>);

/// Fetches Codex's limits: the app server first, then ChatGPT's page; runs off the main thread.
pub fn fetch() -> Outcome {
    log::info!("usage: codex's live fetch starts");
    let now = time::now();
    let failed = match program() {
        None => {
            log::info!("usage: no codex found on PATH, in its usual folders or by the login shell");
            None
        }
        Some(codex) => match ask(&codex, &ARGS, WAIT).and_then(|result| parse(&result, now)) {
            Ok(fetched) => {
                log::info!("usage: codex's app server at {} answers", codex.display());
                return Outcome::Read(fetched);
            }
            Err(error) => {
                log::warn!("usage: codex's app server failed: {error:#}; ChatGPT's page next");
                Some(format!("{error:#}"))
            }
        },
    };
    let web = web::fetch(now).inspect_err(|error| log::warn!("{error:#}"));
    match (web, failed) {
        (Ok(Some(outcome)), _) => outcome,
        (_, None) => Outcome::Trouble(Trouble::NoCodex),
        (_, Some(why)) => Outcome::Trouble(Trouble::Failed(why)),
    }
}

/// Starts `program` with `args`, says initialize, initialized, then asks `account/rateLimits/read`; the child is always killed.
pub fn ask(program: &Path, args: &[&str], wait: Duration) -> anyhow::Result<Value> {
    talk(program, args, None, wait, |rpc| {
        rpc.call("account/rateLimits/read", json!({}))
    })
}

/// A started server's input and its lines, numbering each call.
pub struct Rpc {
    stdin: std::process::ChildStdin,
    read: mpsc::Receiver<String>,
    wait: Duration,
    next: i64,
}

impl Rpc {
    fn say(&mut self, message: Value) -> anyhow::Result<()> {
        writeln!(self.stdin, "{message}").context("usage: codex's app server closed its input")?;
        self.stdin
            .flush()
            .context("usage: codex's app server closed its input")
    }

    /// Asks `method` with `params`; its result.
    pub fn call(&mut self, method: &str, params: Value) -> anyhow::Result<Value> {
        let id = self.next;
        self.next += 1;
        self.say(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        answer(&self.read, id, self.wait)
    }
}

/// Starts `program` with `args`, under `CODEX_HOME` `home` if given, says initialize and initialized, then lets `asks` talk; the child is always killed.
pub fn talk<T>(
    program: &Path,
    args: &[&str],
    home: Option<&Path>,
    wait: Duration,
    asks: impl FnOnce(&mut Rpc) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(std::env::temp_dir())
        .env("PATH", search_path(program))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(home) = home {
        command.env("CODEX_HOME", home);
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(
        &mut command,
        crate::git::CREATE_NO_WINDOW,
    );
    let child = command
        .spawn()
        .with_context(|| format!("usage: {} did not start", program.display()))?;
    let mut child = Reaped {
        child,
        group: cfg!(unix),
    };
    let stdin = child.child.stdin.take().context("usage: no stdin")?;
    let stdout = child.child.stdout.take().context("usage: no stdout")?;
    let stderr = drain(child.child.stderr.take());
    let (lines, read) = mpsc::channel();
    thread::spawn(move || capped(BufReader::new(stdout), LINE, &lines));
    let mut rpc = Rpc {
        stdin,
        read,
        wait,
        next: 2,
    };
    rpc.say(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"clientInfo": {"name": "elyterminal", "version": crate::updates::VERSION}}}))?;
    let answered = answer(&rpc.read, 1, wait).and_then(|_| {
        rpc.say(json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}))?;
        asks(&mut rpc)
    });
    drop(child);
    answered.map_err(|error| {
        let (said, _) = stderr.join();
        let said = String::from_utf8_lossy(&said);
        let tail = said.trim().lines().last().unwrap_or_default().to_string();
        match tail.is_empty() {
            true => error,
            false => error.context(tail),
        }
    })
}

/// Sends each line of `reader` up to `limit` bytes; a longer one is read past and dropped.
pub fn capped(mut reader: impl BufRead, limit: u64, lines: &mpsc::Sender<String>) {
    loop {
        let mut line = Vec::new();
        match (&mut reader).take(limit + 1).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if line.len() as u64 > limit {
            log::warn!("usage: codex's app server wrote a line past {limit} bytes; it is dropped");
            if !line.ends_with(b"\n") && reader.skip_until(b'\n').is_err() {
                return;
            }
            continue;
        }
        if lines
            .send(String::from_utf8_lossy(&line).into_owned())
            .is_err()
        {
            return;
        }
    }
}

/// The result of the answer to `id`, passing notifications and other lines by.
fn answer(read: &mpsc::Receiver<String>, id: i64, wait: Duration) -> anyhow::Result<Value> {
    let deadline = Instant::now() + wait;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let line = match read.recv_timeout(left) {
            Ok(line) => line,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                bail!(
                    "usage: codex's app server gave no answer to {id} in {}s",
                    wait.as_secs()
                )
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                bail!("usage: codex's app server exited before answering {id}")
            }
        };
        let Ok(message) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if message.get("id").and_then(Value::as_i64) != Some(id) {
            continue;
        }
        if let Some(error) = message.get("error") {
            let why = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("no message");
            bail!("usage: codex's app server refused {id}: {why}");
        }
        return Ok(message.get("result").cloned().unwrap_or(Value::Null));
    }
}

/// The reading in `account/rateLimits/read`'s result.
pub fn parse(result: &Value, now: i64) -> anyhow::Result<Fetched> {
    let rates = result
        .get("rateLimits")
        .filter(|rates| rates.is_object())
        .context("usage: codex's app server named no rateLimits")?;
    let window = |key: &str| {
        let window = rates.get(key)?;
        let percent = window.get("usedPercent")?.as_f64()?;
        let minutes = window.get("windowDurationMins").and_then(Value::as_u64);
        let resets = window.get("resetsAt").and_then(Value::as_i64)?;
        Some((percent, minutes.map(|m| m as u32), resets))
    };
    let credits = rates.get("credits").and_then(|credits| {
        if credits.get("unlimited").and_then(Value::as_bool) == Some(true) {
            return Some("unlimited".to_string());
        }
        (credits.get("hasCredits").and_then(Value::as_bool) == Some(true))
            .then(|| match credits.get("balance")? {
                Value::String(text) => Some(text.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .flatten()
    });
    Ok(Fetched {
        limits: limits(window("primary"), window("secondary")),
        at: now,
        origin: Origin::AppServer,
        plan: rates
            .get("planType")
            .and_then(Value::as_str)
            .map(str::to_string),
        credits,
    })
}

/// A window: its percent, its length in minutes and its reset in Unix seconds.
pub type Raw = (f64, Option<u32>, i64);

/// Places two windows by their lengths, as Orca does: 300 minutes the 5-hour, 10080 the weekly, else primary then secondary.
pub fn limits(primary: Option<Raw>, secondary: Option<Raw>) -> Limits {
    let kind = |minutes: Option<u32>| match minutes {
        Some(m) if m.abs_diff(300) <= 1 => Some(300),
        Some(m) if m.abs_diff(10_080) <= 1 => Some(10_080),
        _ => None,
    };
    let (mut five, mut seven) = (None, None);
    for raw in [primary, secondary].into_iter().flatten() {
        match kind(raw.1) {
            Some(300) if five.is_none() => five = Some(raw),
            Some(10_080) if seven.is_none() => seven = Some(raw),
            _ => {}
        }
    }
    if five.is_none() && primary.is_some_and(|raw| kind(raw.1).is_none()) {
        five = primary;
    }
    if seven.is_none() && secondary.is_some_and(|raw| kind(raw.1).is_none()) {
        seven = secondary;
    }
    let window = |raw: Option<Raw>, default: u32| {
        raw.map(|(percent, minutes, resets_at)| Window {
            percent: percent.clamp(0.0, 100.0),
            resets_at,
            minutes: Some(minutes.unwrap_or(default)),
        })
    };
    Limits {
        five_hour: window(five, 300),
        seven_day: window(seven, 10_080),
        spend: None,
    }
}

/// `PATH` with `program`'s own folder first, so its `#!/usr/bin/env node` finds the node beside it.
fn search_path(program: &Path) -> std::ffi::OsString {
    let mut folders: Vec<PathBuf> = program
        .parent()
        .map(Path::to_path_buf)
        .into_iter()
        .collect();
    let found = FOUND.lock().unwrap_or_else(|poison| poison.into_inner());
    folders.extend(found.iter().flatten().filter_map(|(_, node)| node.clone()));
    folders.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    folders.extend(usual());
    std::env::join_paths(folders).unwrap_or_default()
}

/// Folders a GUI app's `PATH` lacks that hold `codex` and `node`.
fn usual() -> Vec<PathBuf> {
    let mut folders = vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ];
    if let Some(home) = dirs::home_dir() {
        for folder in [
            ".local/bin",
            ".local/share/fnm/aliases/default/bin",
            "Library/Application Support/fnm/aliases/default/bin",
            ".volta/bin",
            ".bun/bin",
            ".npm-global/bin",
        ] {
            folders.push(home.join(folder));
        }
    }
    folders
}

/// The names `codex` goes by: npm's shim, and on Windows winget's binary under its target triple.
const NAMES: &[&str] = if cfg!(windows) {
    &[
        "codex.cmd",
        "codex.exe",
        "codex-x86_64-pc-windows-msvc.exe",
        "codex-aarch64-pc-windows-msvc.exe",
    ]
} else {
    &["codex"]
};

/// The first of `names` in the first of `folders` holding one.
fn first_in(folders: impl Iterator<Item = PathBuf>, names: &[&str]) -> Option<PathBuf> {
    folders
        .filter(|folder| folder.is_absolute())
        .flat_map(|folder| names.iter().map(move |name| folder.join(name)))
        .find(|file| file.is_file())
}

/// `codex`: on `PATH`, on Windows the registry's as it stands now, in the usual folders, else where the user's login shell finds it.
pub fn program() -> Option<PathBuf> {
    let mut folders: Vec<PathBuf> =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    #[cfg(windows)]
    match crate::term::env::path() {
        Ok(path) => folders.extend(std::env::split_paths(&path)),
        Err(error) => log::debug!("usage: the registry's PATH does not read: {error:#}"),
    }
    folders.extend(usual());
    let on_path = first_in(folders.into_iter(), NAMES);
    if on_path.is_some() {
        return on_path;
    }
    let mut found = FOUND.lock().unwrap_or_else(|poison| poison.into_inner());
    if found
        .as_ref()
        .is_none_or(|kept| kept.as_ref().is_some_and(|(codex, _)| !codex.is_file()))
    {
        *found = Some(shell_found());
    }
    found.clone().flatten().map(|(codex, _)| codex)
}

#[cfg(unix)]
fn shell_found() -> Option<Found> {
    let shell = std::env::var_os("SHELL").filter(|shell| !shell.is_empty())?;
    let mut command = Command::new(&shell);
    command.args([
        "-ilc",
        "printf '\\036%s\\036%s\\036' \"$(command -v codex)\" \"$(command -v node)\"",
    ]);
    let output = super::run::run(command, b"", Duration::from_secs(5), true)
        .inspect_err(|error| log::warn!("{error:#}"))
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut parts = text.split('\u{1e}').skip(1);
    // A version manager's shell folder goes with that shell; the real paths stay.
    let real = |path: Option<&str>| {
        path.filter(|path| path.starts_with('/'))
            .and_then(|path| std::fs::canonicalize(path).ok())
    };
    let codex = real(parts.next()).filter(|path| path.is_file());
    let node = real(parts.next()).and_then(|node| node.parent().map(Path::to_path_buf));
    match &codex {
        Some(path) => log::info!("usage: the login shell finds codex at {}", path.display()),
        None => log::info!("usage: the login shell finds no codex"),
    }
    codex.map(|codex| (codex, node))
}

#[cfg(not(unix))]
fn shell_found() -> Option<Found> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_in_finds_any_name_in_the_first_folder_holding_one() {
        let base = std::env::temp_dir().join(format!("ely-codex-names-{}", std::process::id()));
        let (empty, winget) = (base.join("empty"), base.join("winget"));
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::create_dir_all(&winget).unwrap();
        let exe = winget.join("codex-x86_64-pc-windows-msvc.exe");
        std::fs::write(&exe, b"").unwrap();
        let names = ["codex.cmd", "codex-x86_64-pc-windows-msvc.exe"];
        let folders = vec![PathBuf::from("rel"), empty.clone(), winget.clone()];
        assert_eq!(first_in(folders.into_iter(), &names), Some(exe));
        assert_eq!(first_in(vec![empty].into_iter(), &names), None);
        std::fs::remove_dir_all(&base).unwrap();
    }
}
