//! Claude and Codex sessions heard through their SessionStart hooks, by the tab they run in.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::Context as _;
use gpui::{App, Global};
use serde_json::Value;

use crate::{projects::claude, term::Launch};

pub mod claude_pid;
pub mod codex;
pub mod hook;
pub mod install;
pub mod pair;
pub mod procs;
pub mod rollouts;
mod spool;
#[cfg(test)]
mod tests;

pub use spool::Spool;

/// The hook both agents run.
pub const SCRIPT: &str = include_str!("../assets/agent-hooks/ely-hook.sh");
/// The variables a tab's shell hands its agents.
pub const PANE: &str = "ELY_PANE";
pub const SPOOL: &str = "ELY_AGENT_SPOOL";
/// How long a heard start waits for its tab, which another window may hold.
const KEPT: Duration = Duration::from_secs(600);

/// An agent the hook reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
    pub fn word(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }
}

/// A session start the hook wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct Started {
    pub pane: String,
    pub agent: Agent,
    pub id: String,
    pub cwd: Option<PathBuf>,
    /// Why it started: `startup`, `resume`, `clear` or `compact`.
    pub source: String,
}

/// One spool line; none when it is not a top session's start, logged when it does not read.
pub fn parse(line: &str) -> Option<Started> {
    let Ok(Value::Object(line)) = serde_json::from_str::<Value>(line) else {
        log::warn!("agents: a spool line is not a JSON object; it is dropped");
        return None;
    };
    let pane = line.get("pane").and_then(Value::as_str)?;
    let agent = match line.get("agent").and_then(Value::as_str) {
        Some("claude") => Agent::Claude,
        Some("codex") => Agent::Codex,
        other => {
            log::warn!("agents: a spool line names agent {other:?}; it is dropped");
            return None;
        }
    };
    let payload = line.get("payload").and_then(Value::as_object)?;
    // Codex may spell the event in camel or snake case.
    let event = ["hook_event_name", "hookEventName"]
        .iter()
        .find_map(|key| payload.get(*key).and_then(Value::as_str));
    let start = |event: &str| event.replace('_', "").eq_ignore_ascii_case("sessionstart");
    if event.is_some_and(|event| !start(event)) {
        log::debug!("agents: {agent:?}'s {event:?} passes by");
        return None;
    }
    // A subagent's start names its parent's session.
    if payload.get("agent_id").is_some_and(|id| !id.is_null()) {
        log::debug!("agents: a {agent:?} subagent's start passes by");
        return None;
    }
    let id = payload.get("session_id").and_then(Value::as_str)?;
    if !claude::valid(id) || !claude::valid(pane) {
        log::warn!("agents: a {agent:?} start names no session or tab id; it is dropped");
        return None;
    }
    let cwd = payload
        .get("cwd")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .filter(|cwd| cwd.is_absolute());
    let source = payload
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("startup");
    Some(Started {
        pane: pane.into(),
        agent,
        id: id.into(),
        cwd,
        source: source.into(),
    })
}

/// The hook's folder, which every variant shares, this variant's spool, the starts heard for tabs not yet seen, and the settings row's word.
pub struct Hooks {
    pub dir: PathBuf,
    spooled: PathBuf,
    spool: Arc<Mutex<Spool>>,
    heard: HashMap<String, Vec<(Started, Instant)>>,
    /// An install or removal runs.
    pub busy: bool,
    /// What the last one failed at.
    pub trouble: Option<String>,
}

impl Global for Hooks {}

impl Hooks {
    /// Keeps the hook in the installed app's data folder, which a dev run writes only while it lacks one, and this variant's spool.
    pub fn init(cx: &mut App) -> anyhow::Result<()> {
        let dir = crate::identity::main_data_dir()?.join("agent-hooks");
        let dev = crate::identity::variant() == crate::identity::Variant::Dev;
        share_script(&dir, dev)?;
        let own = crate::identity::data_dir()?.join("agent-hooks");
        fs::create_dir_all(&own)
            .with_context(|| format!("agents: cannot create {}", own.display()))?;
        let spooled = own.join("spool.ndjson");
        let spool = Spool::at_end(spooled.clone());
        let on = crate::settings::SettingsStore::get(cx).agent_hooks;
        let former = crate::identity::former::data_dir()?.join("agent-hooks/ely-hook.sh");
        check(former, dir.join("ely-hook.sh"), on, dev);
        cx.set_global(Self {
            dir,
            spooled,
            spool: Arc::new(Mutex::new(spool)),
            heard: HashMap::new(),
            busy: false,
            trouble: None,
        });
        Ok(())
    }

    pub fn script(&self) -> PathBuf {
        self.dir.join("ely-hook.sh")
    }

    /// The spool to read while the settings track agents.
    pub fn spool(cx: &App) -> Option<Arc<Mutex<Spool>>> {
        let on = crate::settings::SettingsStore::get(cx).agent_hooks;
        on.then(|| cx.try_global::<Self>().map(|hooks| hooks.spool.clone()))
            .flatten()
    }

    /// Keeps `started`, in order per tab, until a window takes them.
    pub fn hear(&mut self, started: Vec<Started>) {
        let now = Instant::now();
        for heard in self.heard.values_mut() {
            heard.retain(|(_, at)| now.duration_since(*at) < KEPT);
        }
        self.heard.retain(|_, heard| !heard.is_empty());
        for started in started {
            log::info!(
                "agents: tab {} runs {:?} {} ({})",
                started.pane,
                started.agent,
                started.id,
                started.source
            );
            let heard = self.heard.entry(started.pane.clone()).or_default();
            heard.push((started, now));
        }
    }

    /// Takes the starts heard for `pane`, oldest first.
    pub fn take(&mut self, pane: &str) -> Vec<Started> {
        let heard = self.heard.remove(pane).unwrap_or_default();
        heard.into_iter().map(|(started, _)| started).collect()
    }
}

/// Hands `launch`'s shell a new tab id and the spool; the id.
pub fn pane(launch: &mut Launch, cx: &App) -> String {
    let pane = claude::new_id();
    launch.env.push((PANE.into(), pane.clone()));
    crate::ide::env(launch, cx);
    // The spool waits only while the settings track agents.
    let on = crate::settings::SettingsStore::get(cx).agent_hooks;
    if let Some(hooks) = cx.try_global::<Hooks>().filter(|_| on) {
        launch
            .env
            .push((SPOOL.into(), hooks.spooled.to_string_lossy().into_owned()));
    }
    pane
}

/// Off the main thread, moves a hook left at `former`'s path to `script`, unless `dev`, which writes no agent's file, then, while `on`, checks that each agent holds it, Codex trusting it; what is wrong is logged.
fn check(former: PathBuf, script: PathBuf, on: bool, dev: bool) {
    std::thread::spawn(move || {
        let places = install::Places::found();
        let mut call = codex::server(places.codex_home.clone());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_secs());
        if dev {
            log::info!("agents: a dev run leaves the agents' files to ELY Mux");
        } else if let Err(error) = install::moved(&places, &former, &script, now, &mut call) {
            log::warn!("{error:#}");
        }
        if !on {
            return;
        }
        let wrong = install::verify(&places, &script, &mut call);
        if wrong.is_empty() {
            log::info!("agents: every agent holds the hook");
        }
        for wrong in wrong {
            log::warn!("{wrong}; turn Track Claude and Codex sessions off and on again");
        }
    });
}

/// Writes the shared hook; a dev run writes it only where none stands, and warns once of one that differs.
pub fn share_script(dir: &Path, dev: bool) -> anyhow::Result<()> {
    let path = dir.join("ely-hook.sh");
    if !dev || fs::symlink_metadata(&path).is_err() {
        return write_script(dir);
    }
    if !fs::read_to_string(&path).is_ok_and(|kept| kept == SCRIPT) {
        log::warn!(
            "agents: {} differs from this dev run's hook; ELY Mux keeps it",
            path.display()
        );
    }
    Ok(())
}

/// Writes the hook, executable, unless it holds it already.
pub fn write_script(dir: &Path) -> anyhow::Result<()> {
    let path = dir.join("ely-hook.sh");
    fs::create_dir_all(dir).with_context(|| format!("agents: cannot create {}", dir.display()))?;
    if fs::read_to_string(&path).is_ok_and(|kept| kept == SCRIPT) {
        return Ok(());
    }
    crate::atomic::write(&path, SCRIPT, "agents")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
            .with_context(|| format!("agents: cannot make {} executable", path.display()))?;
    }
    log::info!("agents: wrote {}", path.display());
    Ok(())
}
