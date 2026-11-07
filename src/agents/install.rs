//! The hook put into Claude's `settings.json` and Codex's `hooks.json` as the setting turns on, and taken out as it turns off.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, bail, ensure};
use serde_json::{Map, Value, json};

use super::Agent;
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
}

impl Places {
    /// Under `CLAUDE_CONFIG_DIR`, else `~/.claude`, and `CODEX_HOME`, else `~/.codex`, each only when it exists.
    pub fn found() -> Self {
        let codex = match std::env::var_os("CODEX_HOME") {
            Some(home) if !home.is_empty() => Some(PathBuf::from(home)),
            _ => dirs::home_dir().map(|home| home.join(".codex")),
        };
        let claude = crate::projects::claude::config_dir();
        Self {
            claude: claude
                .filter(|dir| dir.is_dir())
                .map(|dir| dir.join("settings.json")),
            codex: codex
                .filter(|dir| dir.is_dir())
                .map(|dir| dir.join("hooks.json")),
        }
    }
}

/// The command an agent runs: the script's path, quoted for `sh`, and the agent's word.
pub fn command(script: &Path, agent: Agent) -> anyhow::Result<String> {
    let text = script
        .to_str()
        .with_context(|| format!("agents: {} is not UTF-8", script.display()))?;
    ensure!(!text.contains('\''), "agents: {text} holds a quote");
    Ok(format!("'{text}' {}", agent.word()))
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
    if !edit(&mut root, command, on)? {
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
    let done = if on { "holds" } else { "lost" };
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
    let mut copy = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&backup)
        .with_context(|| format!("agents: cannot create {}", backup.display()))?;
    io::copy(&mut fs::File::open(path)?, &mut copy)
        .with_context(|| format!("agents: cannot write {}", backup.display()))?;
    log::info!(
        "agents: {} backed up as {}",
        path.display(),
        backup.display()
    );
    Ok(())
}

/// Asks Codex's app server to trust `command`'s entries in `hooks.json`, as Codex runs only hooks it trusts.
pub fn trust(command: &str) -> anyhow::Result<()> {
    use crate::usage::appserver::{ARGS, WAIT, program, talk};
    let codex = program().context("agents: no codex found to trust its hook")?;
    let home = dirs::home_dir().context("agents: no home folder")?;
    talk(&codex, &ARGS, WAIT, |rpc| {
        let listed = rpc.call("hooks/list", json!({"cwds": [home]}))?;
        let ours = untrusted(&listed, command);
        ensure!(
            ours.found,
            "agents: Codex lists no hook of ours; are its hooks off in config.toml?"
        );
        if ours.keys.is_empty() {
            log::info!("agents: Codex trusts the hook already");
            return Ok(());
        }
        let value: Map<String, Value> = ours
            .keys
            .into_iter()
            .map(|(key, hash)| (key, json!({"trusted_hash": hash})))
            .collect();
        let edits = json!([{"keyPath": "hooks.state", "value": value, "mergeStrategy": "upsert"}]);
        rpc.call(
            "config/batchWrite",
            json!({"edits": edits, "reloadUserConfig": true}),
        )?;
        log::info!("agents: Codex trusts the hook now");
        Ok(())
    })
}

/// What `hooks/list` says of `command`.
#[derive(Debug, Default, PartialEq)]
pub struct Listed {
    pub found: bool,
    /// Each entry not yet trusted: its key and current hash.
    pub keys: Vec<(String, String)>,
}

pub fn untrusted(listed: &Value, command: &str) -> Listed {
    let mut ours = Listed::default();
    let data = listed.get("data").and_then(Value::as_array);
    let hooks = data
        .into_iter()
        .flatten()
        .filter_map(|cwd| cwd.get("hooks")?.as_array());
    for hook in hooks.flatten() {
        if hook.get("command").and_then(Value::as_str) != Some(command) {
            continue;
        }
        ours.found = true;
        let key = hook.get("key").and_then(Value::as_str);
        let hash = hook.get("currentHash").and_then(Value::as_str);
        let trusted = hook.get("trustStatus").and_then(Value::as_str) == Some("trusted");
        if let (Some(key), Some(hash), false) = (key, hash, trusted)
            && !ours.keys.iter().any(|(kept, _)| kept == key)
        {
            ours.keys.push((key.into(), hash.into()));
        }
    }
    ours
}

/// Puts the hook in, or takes it out, for each agent `places` finds; Codex's is trusted through `trusted`. Every agent is tried; the failures, joined.
pub fn apply(
    places: &Places,
    script: &Path,
    on: bool,
    now: u64,
    trusted: impl FnOnce(&str) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(!cfg!(windows), "agents: Windows waits for its own pass");
    let mut failed = Vec::new();
    if let Some(path) = &places.claude {
        let done = command(script, Agent::Claude).and_then(|cmd| change(path, &cmd, on, now));
        if let Err(error) = done {
            failed.push(format!("{error:#}"));
        }
    }
    if let Some(path) = &places.codex {
        let done = command(script, Agent::Codex).and_then(|cmd| {
            change(path, &cmd, on, now)?;
            if on { trusted(&cmd) } else { Ok(()) }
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
