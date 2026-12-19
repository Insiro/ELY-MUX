//! The hook put into Claude's `settings.json` and Codex's `hooks.json` as the setting turns on, and taken out as it turns off.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, bail, ensure};
use serde_json::{Map, Value, json};

use super::{
    Agent,
    codex::{self, Call},
    hook::WORD,
};
use crate::{atomic, docs::read::stamp, usage::install::pretty};

/// The event both agents hear.
const EVENT: &str = "SessionStart";
/// Seconds an agent gives the hook.
const TIMEOUT: u64 = 10;

/// The files the hook goes into; none where the agent's folder is missing.
#[derive(Clone, Debug, PartialEq)]
pub struct Places {
    /// Claude's `settings.json`.
    pub claude: Option<PathBuf>,
    /// Codex's `hooks.json`.
    pub codex: Option<PathBuf>,
    /// `CODEX_HOME` as named, for Codex's app server; none for `~/.codex`.
    pub codex_home: Option<PathBuf>,
}

impl Places {
    /// Under `CLAUDE_CONFIG_DIR`, else `~/.claude`, and `CODEX_HOME`, else `~/.codex`, each only when it exists; a variable this process lacks is asked of the login shell, as an app the Dock started holds none of the shell's.
    pub fn found() -> Self {
        let named = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let (mut claude, mut codex) = (named("CLAUDE_CONFIG_DIR"), named("CODEX_HOME"));
        if claude.is_none() || codex.is_none() {
            let (shell_claude, shell_codex) = shell_named();
            claude = claude.or(shell_claude);
            codex = codex.or(shell_codex);
        }
        let home = dirs::home_dir();
        let codex_home = codex.map(PathBuf::from);
        let claude = claude
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|home| home.join(".claude")));
        let codex = (codex_home.clone()).or_else(|| home.map(|home| home.join(".codex")));
        Self {
            claude: claude
                .filter(|dir| dir.is_dir())
                .map(|dir| dir.join("settings.json")),
            codex: codex
                .filter(|dir| dir.is_dir())
                .map(|dir| dir.join("hooks.json")),
            codex_home,
        }
    }
}

/// Claude's config folder as a tab's shell holds it: `CLAUDE_CONFIG_DIR`, asked of the login shell when this process lacks it, else `~/.claude`.
pub fn claude_home() -> Option<PathBuf> {
    let named = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|value| !value.is_empty());
    let named = named.or_else(|| shell_named().0);
    named
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".claude")))
}

/// Codex's folder: `CODEX_HOME`, else `~/.codex`.
pub fn codex_home() -> Option<PathBuf> {
    let named = std::env::var_os("CODEX_HOME").filter(|value| !value.is_empty());
    let named = named.or_else(|| shell_named().1);
    named
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".codex")))
}

/// What the login shell names, asked once a run.
type Named = (Option<std::ffi::OsString>, Option<std::ffi::OsString>);

fn shell_named() -> Named {
    static NAMED: std::sync::OnceLock<Named> = std::sync::OnceLock::new();
    NAMED.get_or_init(ask_shell).clone()
}

/// `CLAUDE_CONFIG_DIR` and `CODEX_HOME` as the login shell sets them; none for each it leaves unset.
#[cfg(unix)]
fn ask_shell() -> Named {
    let Some(shell) = std::env::var_os("SHELL").filter(|shell| !shell.is_empty()) else {
        return (None, None);
    };
    let mut command = std::process::Command::new(shell);
    command.args([
        "-ilc",
        "printf '\\036%s\\036%s\\036' \"$CLAUDE_CONFIG_DIR\" \"$CODEX_HOME\"",
    ]);
    let wait = std::time::Duration::from_secs(5);
    let output = match crate::usage::run::run(command, b"", wait, true) {
        Ok(output) => output,
        Err(error) => {
            log::warn!("agents: the login shell named no folders: {error:#}");
            return (None, None);
        }
    };
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let mut parts = text.split('\u{1e}').skip(1);
    let mut part = || {
        let value = parts.next().filter(|value| value.starts_with('/'))?;
        log::info!("agents: the login shell names {value}");
        Some(value.into())
    };
    (part(), part())
}

#[cfg(not(unix))]
fn ask_shell() -> Named {
    (None, None)
}

/// PowerShell waits on a windowed program only while it reads the program's output.
const WAIT: &str = " | Out-Null";

/// The command an agent runs: ELY Mux's executable, quoted for the shell that agent runs hooks in, then `agent-hook` and the agent's word. Claude runs them in `sh`, or Git Bash on Windows; Codex in `sh`, or PowerShell on Windows, which calls a quoted program through `&`, keeps single quotes whole and waits on it through `WAIT`.
pub fn command(exe: &Path, agent: Agent) -> anyhow::Result<String> {
    let text = exe
        .to_str()
        .with_context(|| format!("agents: {} is not UTF-8", exe.display()))?;
    ensure!(!text.contains('\''), "agents: {text} holds a quote");
    let (call, wait) = if cfg!(windows) && agent == Agent::Codex {
        ("& ", WAIT)
    } else {
        ("", "")
    };
    Ok(format!("{call}'{text}' {WORD} {}{wait}", agent.word()))
}

/// Whether `command` is `agent`'s hook from any copy of ELY Mux: the script it once ran, or an executable of its name.
pub fn ours(command: &str, agent: Agent) -> bool {
    let command = match command.strip_prefix("& ") {
        Some(called) => called.strip_suffix(WAIT).unwrap_or(called),
        None => command,
    };
    let Some((path, args)) = command
        .strip_prefix('\'')
        .and_then(|rest| rest.split_once('\''))
    else {
        return false;
    };
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.to_ascii_lowercase().as_str() {
        "ely-hook.sh" => args == format!(" {}", agent.word()),
        "elyterminal" | "elyterminal.exe" => args == format!(" {WORD} {}", agent.word()),
        _ => false,
    }
}

/// Points every hook of ours for `agent` that is not `current` at it, or drops it where `current` stands already; whether `root` changed.
fn repoint(root: &mut Map<String, Value>, agent: Agent, current: &str) -> bool {
    let Some(Value::Object(hooks)) = root.get_mut("hooks") else {
        return false;
    };
    let Some(Value::Array(groups)) = hooks.get_mut(EVENT) else {
        return false;
    };
    let named = |hook: &Value| {
        hook.get("command")
            .and_then(Value::as_str)
            .map(String::from)
    };
    let lists = || {
        groups
            .iter()
            .filter_map(|group| group.get("hooks")?.as_array())
    };
    let mut kept = lists()
        .flatten()
        .any(|hook| named(hook).as_deref() == Some(current));
    let mut changed = false;
    for group in groups.iter_mut() {
        let Some(Value::Array(list)) = group.get_mut("hooks") else {
            continue;
        };
        let before = list.len();
        list.retain_mut(|hook| {
            let Some(command) = named(hook).filter(|command| command != current) else {
                return true;
            };
            if !ours(&command, agent) {
                return true;
            }
            changed = true;
            if kept {
                return false;
            }
            kept = true;
            hook["command"] = Value::String(current.into());
            true
        });
        // A group we emptied goes; one the user left empty stays.
        if before > 0 && list.is_empty() {
            *group = Value::Null;
        }
    }
    groups.retain(|group| !group.is_null());
    changed
}

/// Puts `command` under `hooks.SessionStart` once, or takes every copy out; whether `root` changed. Other hooks stay as they are.
pub fn edit(root: &mut Map<String, Value>, command: &str, on: bool) -> anyhow::Result<bool> {
    let ours = |hook: &Value| hook.get("command").and_then(Value::as_str) == Some(command);
    if on {
        let hooks = root
            .entry("hooks")
            .or_insert_with(|| Value::Object(Map::new()));
        let Value::Object(hooks) = hooks else {
            bail!("agents: hooks is not an object");
        };
        let groups = hooks
            .entry(EVENT)
            .or_insert_with(|| Value::Array(Vec::new()));
        let Value::Array(groups) = groups else {
            bail!("agents: hooks.{EVENT} is not a list");
        };
        let present = groups.iter().any(|group| {
            group
                .get("hooks")
                .and_then(Value::as_array)
                .is_some_and(|list| list.iter().any(ours))
        });
        if !present {
            groups.push(
                json!({"hooks": [{"type": "command", "command": command, "timeout": TIMEOUT}]}),
            );
        }
        return Ok(!present);
    }
    let Some(Value::Object(hooks)) = root.get_mut("hooks") else {
        return Ok(false);
    };
    let Some(Value::Array(groups)) = hooks.get_mut(EVENT) else {
        return Ok(false);
    };
    let mut changed = false;
    groups.retain_mut(|group| {
        let Some(Value::Array(list)) = group.get_mut("hooks") else {
            return true;
        };
        let before = list.len();
        list.retain(|hook| !ours(hook));
        let emptied = before != list.len();
        changed |= emptied;
        !(emptied && list.is_empty())
    });
    if changed && groups.is_empty() {
        hooks.remove(EVENT);
        if hooks.is_empty() {
            root.remove("hooks");
        }
    }
    Ok(changed)
}

/// Edits `path`'s hooks as `edit` does, backing it up once and writing it whole only on a change; whether it changed.
pub fn change(path: &Path, command: &str, on: bool, now: u64) -> anyhow::Result<bool> {
    let done = if on { "holds" } else { "lost" };
    rewrite(path, now, done, |root| edit(root, command, on))
}

/// Edits `path`'s JSON through `edit`, backing it up once and writing it whole only on a change; whether it changed. The log says the file `done` the hook.
fn rewrite(
    path: &Path,
    now: u64,
    done: &str,
    edit: impl FnOnce(&mut Map<String, Value>) -> anyhow::Result<bool>,
) -> anyhow::Result<bool> {
    // A link, as dotfiles keep, is written through to its file.
    let real = fs::canonicalize(path).ok().filter(|real| real != path);
    if let Some(real) = &real {
        log::info!("agents: {} links to {}", path.display(), real.display());
    }
    let path = real.as_deref().unwrap_or(path);
    let seen = stamp(path).with_context(|| format!("agents: cannot look at {}", path.display()))?;
    let mut root = match fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(Value::Object(root)) => root,
            Ok(_) => bail!("agents: {} is not a JSON object", path.display()),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("agents: {} is not JSON", path.display()));
            }
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => Map::new(),
        Err(error) => {
            return Err(error).with_context(|| format!("agents: cannot read {}", path.display()));
        }
    };
    if !edit(&mut root)? {
        log::info!("agents: {} needs no change", path.display());
        return Ok(false);
    }
    let mode = match seen {
        Some(_) => {
            back_up(path, now)?;
            Some(fs::metadata(path)?.permissions())
        }
        None => None,
    };
    let text = pretty(&Value::Object(root)) + "\n";
    atomic::write_if(path, &text, "agents", |temp| {
        if let Some(mode) = mode {
            fs::set_permissions(temp, mode)?;
        }
        let now = stamp(path)?;
        ensure!(
            now == seen,
            "agents: {} changed while it was written; nothing is",
            path.display()
        );
        Ok(())
    })?;
    log::info!("agents: {} {done} the hook", path.display());
    Ok(true)
}

/// Copies `path` to `NAME.ely-backup-SECS` unless a backup of it lies beside it already.
fn back_up(path: &Path, now: u64) -> anyhow::Result<()> {
    let name = path
        .file_name()
        .context("agents: a file has no name")?
        .to_string_lossy()
        .into_owned();
    let folder = path.parent().context("agents: a file has no folder")?;
    let prefix = format!("{name}.ely-backup-");
    let kept = fs::read_dir(folder)
        .with_context(|| format!("agents: cannot read {}", folder.display()))?
        .filter_map(Result::ok)
        .any(|entry| entry.file_name().to_string_lossy().starts_with(&prefix));
    if kept {
        return Ok(());
    }
    let backup = folder.join(format!("{prefix}{now}"));
    let mut open = fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    let mut copy = open
        .open(&backup)
        .with_context(|| format!("agents: cannot create {}", backup.display()))?;
    io::copy(&mut fs::File::open(path)?, &mut copy)
        .with_context(|| format!("agents: cannot write {}", backup.display()))?;
    fs::set_permissions(&backup, fs::metadata(path)?.permissions())
        .with_context(|| format!("agents: cannot set {}'s mode", backup.display()))?;
    log::info!(
        "agents: {} backed up as {}",
        path.display(),
        backup.display()
    );
    Ok(())
}

/// Puts the hook, ELY Mux at `exe`, in, or takes it out, for each agent `places` finds, asking Codex through `call` to trust ours, or again the hooks a removal moved. Every agent is tried; the failures, joined.
pub fn apply(
    places: &Places,
    exe: &Path,
    on: bool,
    now: u64,
    call: &mut Call,
) -> anyhow::Result<()> {
    let mut failed = Vec::new();
    if let Some(path) = &places.claude {
        let done = command(exe, Agent::Claude).and_then(|cmd| change(path, &cmd, on, now));
        if let Err(error) = done {
            failed.push(format!("{error:#}"));
        }
    }
    if let Some(path) = &places.codex {
        let done = command(exe, Agent::Codex).and_then(|cmd| match on {
            true => {
                change(path, &cmd, on, now)?;
                codex::trust(call, &cmd)
            }
            false => remove_codex(path, &cmd, now, call),
        });
        if let Err(error) = done {
            failed.push(format!("{error:#}"));
        }
    }
    if on && places.claude.is_none() && places.codex.is_none() {
        failed.push("agents: neither Claude's nor Codex's folder exists".into());
    }
    match failed.is_empty() {
        true => Ok(()),
        false => bail!("{}", failed.join("\n")),
    }
}

/// Points each agent's hook from any copy of ELY Mux, the script it once ran or an executable since moved, at `exe`, Codex trusting it again; whether any moved. Every agent is tried; the failures, joined.
pub fn moved(places: &Places, exe: &Path, now: u64, call: &mut Call) -> anyhow::Result<bool> {
    let (mut any, mut failed) = (false, Vec::new());
    for (path, agent) in [
        (&places.claude, Agent::Claude),
        (&places.codex, Agent::Codex),
    ] {
        let Some(path) = path else { continue };
        let done = command(exe, agent).and_then(|current| {
            let before = (agent == Agent::Codex)
                .then(|| codex::listed(call).ok())
                .flatten();
            if !rewrite(path, now, "moved", |root| {
                Ok(repoint(root, agent, &current))
            })? {
                return Ok(false);
            }
            if agent == Agent::Codex {
                codex::trust(call, &current)?;
                if let Some(before) = &before {
                    codex::retrust(call, before)?;
                }
            }
            log::info!("agents: {:?}'s hook now runs {}", agent, exe.display());
            Ok(true)
        });
        match done {
            Ok(moved) => any |= moved,
            Err(error) => failed.push(format!("{error:#}")),
        }
    }
    match failed.is_empty() {
        true => Ok(any),
        false => bail!("{}", failed.join("\n")),
    }
}

/// Takes our group out of `hooks.json`; Codex keys trust by place, so the hooks after it are trusted again as they were.
fn remove_codex(path: &Path, command: &str, now: u64, call: &mut Call) -> anyhow::Result<()> {
    let before = codex::listed(call);
    if !change(path, command, false, now)? {
        return Ok(());
    }
    let before = before.context(
        "agents: Codex could not be asked, so hooks after ours may need trust again in Codex's /hooks",
    )?;
    codex::retrust(call, &before)?;
    Ok(())
}

/// What is wrong with the hook as installed, each a line; none when every agent holds it, Codex trusting it.
pub fn verify(places: &Places, exe: &Path, call: &mut Call) -> Vec<String> {
    let mut wrong = Vec::new();
    let holds = |path: &Path, agent: Agent| -> anyhow::Result<bool> {
        let cmd = command(exe, agent)?;
        let text = fs::read_to_string(path)
            .with_context(|| format!("agents: cannot read {}", path.display()))?;
        let Value::Object(mut root) = serde_json::from_str(&text)? else {
            bail!("agents: {} is not a JSON object", path.display());
        };
        Ok(!edit(&mut root, &cmd, true)?)
    };
    for (path, agent) in [
        (&places.claude, Agent::Claude),
        (&places.codex, Agent::Codex),
    ] {
        let Some(path) = path else { continue };
        match holds(path, agent) {
            Ok(true) => {}
            Ok(false) => wrong.push(format!("agents: {} lacks the hook", path.display())),
            Err(error) => wrong.push(format!("{error:#}")),
        }
    }
    if places.codex.is_some() {
        let cmd = command(exe, Agent::Codex).unwrap_or_default();
        match codex::listed(call) {
            Ok(all) if all.iter().any(|e| e.command == cmd && e.trusted) => {}
            Ok(_) => wrong.push("agents: Codex does not trust the hook".into()),
            Err(error) => wrong.push(format!("{error:#}")),
        }
    }
    wrong
}
