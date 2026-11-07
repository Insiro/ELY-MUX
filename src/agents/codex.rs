//! Codex's trust in hooks, through its app server: Codex runs only hooks whose hash it trusts, keyed by their place in `hooks.json`.

use std::path::PathBuf;

use anyhow::{Context as _, ensure};
use serde_json::{Map, Value, json};

/// One call to Codex's app server: a method and its params, its result.
pub type Call<'a> = dyn FnMut(&str, Value) -> anyhow::Result<Value> + 'a;

/// Calls a fresh `codex app-server` each time, under `CODEX_HOME` `home` if given.
pub fn server(home: Option<PathBuf>) -> impl FnMut(&str, Value) -> anyhow::Result<Value> {
    use crate::usage::appserver::{ARGS, WAIT, program, talk};
    move |method, params| {
        let codex = program().context("agents: no codex found to ask")?;
        talk(&codex, &ARGS, home.as_deref(), WAIT, |rpc| {
            rpc.call(method, params)
        })
    }
}

/// A hook `hooks/list` names.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub key: String,
    pub command: String,
    pub hash: String,
    pub trusted: bool,
}

/// What `hooks/list` lists, each key once.
pub fn entries(listed: &Value) -> Vec<Entry> {
    let mut found: Vec<Entry> = Vec::new();
    let data = listed.get("data").and_then(Value::as_array);
    let hooks = data
        .into_iter()
        .flatten()
        .filter_map(|cwd| cwd.get("hooks")?.as_array());
    for hook in hooks.flatten() {
        let text = |key: &str| hook.get(key).and_then(Value::as_str).map(String::from);
        let (Some(key), Some(command), Some(hash)) =
            (text("key"), text("command"), text("currentHash"))
        else {
            continue;
        };
        if found.iter().any(|kept| kept.key == key) {
            continue;
        }
        let trusted = hook.get("trustStatus").and_then(Value::as_str) == Some("trusted");
        found.push(Entry {
            key,
            command,
            hash,
            trusted,
        });
    }
    found
}

/// The hooks Codex lists now.
pub fn listed(call: &mut Call) -> anyhow::Result<Vec<Entry>> {
    let home = dirs::home_dir().context("agents: no home folder")?;
    Ok(entries(&call("hooks/list", json!({"cwds": [home]}))?))
}

/// Trusts each of `keys` at its current hash.
fn upsert(call: &mut Call, keys: &[&Entry]) -> anyhow::Result<()> {
    let value: Map<String, Value> = keys
        .iter()
        .map(|entry| (entry.key.clone(), json!({"trusted_hash": entry.hash})))
        .collect();
    let edits = json!([{"keyPath": "hooks.state", "value": value, "mergeStrategy": "upsert"}]);
    call(
        "config/batchWrite",
        json!({"edits": edits, "reloadUserConfig": true}),
    )?;
    Ok(())
}

/// Trusts `command`'s entries; Codex must list it.
pub fn trust(call: &mut Call, command: &str) -> anyhow::Result<()> {
    let all = listed(call)?;
    let ours: Vec<&Entry> = all
        .iter()
        .filter(|entry| entry.command == command)
        .collect();
    ensure!(
        !ours.is_empty(),
        "agents: Codex lists no hook of ours; are its hooks off in config.toml?"
    );
    let waiting: Vec<&Entry> = ours.into_iter().filter(|entry| !entry.trusted).collect();
    if waiting.is_empty() {
        log::info!("agents: Codex trusts the hook already");
        return Ok(());
    }
    upsert(call, &waiting)?;
    log::info!("agents: Codex trusts the hook now");
    Ok(())
}

/// Trusts again each hook trusted in `before` that a removal moved to a new key; how many.
pub fn retrust(call: &mut Call, before: &[Entry]) -> anyhow::Result<usize> {
    let all = listed(call)?;
    let was = |entry: &&Entry| {
        before
            .iter()
            .any(|old| old.trusted && old.command == entry.command && old.hash == entry.hash)
    };
    let moved: Vec<&Entry> = all.iter().filter(|e| !e.trusted).filter(was).collect();
    if !moved.is_empty() {
        upsert(call, &moved)?;
        log::info!("agents: Codex trusts {} moved hooks again", moved.len());
    }
    Ok(moved.len())
}
