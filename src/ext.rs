//! Extensions: programs of the user's own that describe views as data, which the host draws; nothing starts until a view opens.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::{
    SinkExt as _, StreamExt as _,
    channel::{mpsc, oneshot},
};
use gpui::{App, Global, WeakEntity};
use serde_json::{Value, json};

pub mod control;
pub mod draw;
pub mod fields;
pub mod heard;
pub mod index;
pub mod install;
pub mod json;
pub mod kept;
pub mod manifest;
pub mod process;
pub mod rpc;
#[cfg(test)]
mod tests;
pub mod tree;
pub mod vault;
pub mod view;

use heard::{Heard, Reply, short};
use manifest::{Manifest, PROTOCOL};
use process::Process;
use view::ExtView;

/// An answer to a call: its result, or why there is none.
pub type Answer = Result<Reply, String>;

/// How long a call may wait for its answer before the extension counts as hung.
pub const DEADLINE: Duration = Duration::from_secs(30);
/// How many things heard may wait for the main thread before a reader waits.
const BEHIND: usize = 64;

/// A started extension: its calls waiting, and what waits for `initialize`.
struct Host {
    turn: u64,
    process: Process,
    ready: bool,
    queued: Vec<String>,
    next: u64,
    pending: HashMap<u64, oneshot::Sender<Answer>>,
}

/// The extensions found, the ones running, and the views open.
pub struct Extensions {
    list: Option<Vec<Manifest>>,
    problems: Vec<String>,
    /// Views opened before the manifests were read.
    waiting: Vec<WeakEntity<ExtView>>,
    hosts: HashMap<String, Host>,
    views: HashMap<String, (String, WeakEntity<ExtView>)>,
    turn: u64,
    instances: u64,
    heard: mpsc::Sender<(String, u64, Heard)>,
    /// The extensions folder, read again after an add, a remove or an enable.
    root: PathBuf,
    kept: kept::Kept,
    /// How each extension last ended: none when stopped on purpose, else why it failed.
    ended: HashMap<String, Option<String>>,
    /// Settings changes counted per extension, so only the last of a burst is sent.
    changes: HashMap<String, u64>,
    /// Counts reads, enables and removals, so the sidebar follows only a change.
    generation: u64,
}

impl Global for Extensions {}

/// Reads the manifests off the main thread, listens for what processes say, and stops every one at quit.
pub fn init(cx: &mut App) {
    let root = match root_dir() {
        Ok(root) => root,
        Err(error) => return log::error!("ext: no config folder: {error:#}"),
    };
    let vault = match vault::system() {
        Ok(vault) => vault,
        Err(error) => return log::error!("ext: no secret store: {error:#}"),
    };
    let (heard, mut hearing) = mpsc::channel(BEHIND);
    cx.set_global(Extensions {
        list: None,
        problems: Vec::new(),
        waiting: Vec::new(),
        hosts: HashMap::new(),
        views: HashMap::new(),
        turn: 0,
        instances: 0,
        heard,
        root,
        kept: kept::Kept::new(vault),
        ended: HashMap::new(),
        changes: HashMap::new(),
        generation: 0,
    });
    control::rediscover(cx);
    cx.spawn(async move |cx| {
        while let Some((id, turn, heard)) = hearing.next().await {
            cx.update(|cx| hear(&id, turn, heard, cx));
        }
    })
    .detach();
    cx.on_app_quit(|cx| {
        let hosts = std::mem::take(&mut cx.global_mut::<Extensions>().hosts);
        for (id, host) in hosts {
            log::info!("ext: {id} is stopped at quit");
            host.process.quit(process::GRACE);
        }
        async {}
    })
    .detach();
}

/// The extensions folder, `<config>/extensions`.
pub fn root_dir() -> anyhow::Result<PathBuf> {
    Ok(crate::identity::config_dir()?.join("extensions"))
}

/// Extension `id`'s folder, found or not.
pub fn folder(id: &str) -> anyhow::Result<PathBuf> {
    Ok(root_dir()?.join(id))
}

/// The manifests are read: one no longer listed stops, the sidebar shows them, waiting views open, and a window tells what was skipped.
fn found(list: Vec<Manifest>, problems: Vec<String>, cx: &mut App) {
    let all = cx.global::<Extensions>();
    log::info!(
        "ext: {} extensions found in {}",
        list.len(),
        all.root.display()
    );
    let gone: Vec<String> = (all.hosts.keys())
        .filter(|id| !list.iter().any(|manifest| manifest.id == **id))
        .cloned()
        .collect();
    for id in gone {
        stop(&id, "it was removed", cx);
    }
    control::drop_saved_passwords(&list, cx);
    let all = cx.global_mut::<Extensions>();
    all.list = Some(list);
    all.generation += 1;
    all.problems = problems;
    for view in std::mem::take(&mut all.waiting) {
        let _ = view.update(cx, |view, cx| view.open(cx));
    }
    crate::workspace::show_ext_problems(cx);
    cx.refresh_windows();
}

/// Whether the manifests are read.
pub fn discovered(cx: &App) -> bool {
    cx.try_global::<Extensions>()
        .is_some_and(|all| all.list.is_some())
}

/// Opens `view` again once the manifests are read.
pub fn wait_for_list(view: WeakEntity<ExtView>, cx: &mut App) {
    if cx.has_global::<Extensions>() {
        cx.global_mut::<Extensions>().waiting.push(view);
    }
}

/// How many times the extensions read, turned on or off, or went, once read.
pub fn generation(cx: &App) -> Option<u64> {
    let all = cx.try_global::<Extensions>()?;
    all.list.is_some().then_some(all.generation)
}

/// The extensions the sidebar lists.
pub fn list(cx: &App) -> &[Manifest] {
    cx.try_global::<Extensions>()
        .and_then(|all| all.list.as_deref())
        .unwrap_or(&[])
}

/// The extension `id`.
pub fn find<'a>(id: &str, cx: &'a App) -> Option<&'a Manifest> {
    list(cx).iter().find(|manifest| manifest.id == id)
}

/// The manifests skipped, once.
pub fn take_problems(cx: &mut App) -> Vec<String> {
    match cx.has_global::<Extensions>() {
        true => std::mem::take(&mut cx.global_mut::<Extensions>().problems),
        false => Vec::new(),
    }
}

/// A fresh instance name for a view opened, and the view noted under it.
pub fn enlist(ext: &str, view: WeakEntity<ExtView>, cx: &mut App) -> String {
    let all = cx.global_mut::<Extensions>();
    all.instances += 1;
    let instance = format!("v{}", all.instances);
    all.views.insert(instance.clone(), (ext.to_string(), view));
    instance
}

/// Forgets `instance` and tells its extension; with `idle`, the last view of an extension gone, it stops.
pub fn close(instance: &str, idle: bool, cx: &mut App) {
    if !cx.has_global::<Extensions>() {
        return;
    }
    let Some((ext, _)) = cx.global_mut::<Extensions>().views.remove(instance) else {
        return;
    };
    tell(&ext, "view/close", &json!({"instance": instance}), cx);
    if idle && views_of(&ext, cx).is_empty() {
        log::info!("ext: {ext}'s last view closed; it stops");
        control::halt(&ext, "its last view closed", cx);
    }
}

/// Calls `method` of extension `ext`, starting it first if it does not run; past `DEADLINE` the extension ends.
pub fn call(ext: &str, method: &str, params: &Value, cx: &mut App) -> oneshot::Receiver<Answer> {
    let (answer, answered) = oneshot::channel();
    let Some(manifest) = find(ext, cx).cloned() else {
        let _ = answer.send(Err(format!("no extension is called {ext}")));
        return answered;
    };
    if !control::enabled(ext, cx) {
        let _ = answer.send(Err(format!("{ext} is disabled")));
        return answered;
    }
    if !cx.global::<Extensions>().hosts.contains_key(ext) {
        start(&manifest, cx);
    }
    let all = cx.global_mut::<Extensions>();
    let host = all.hosts.get_mut(ext).expect("a host just started");
    let (id, turn) = (host.next, host.turn);
    host.next += 1;
    let line = rpc::call(id, method, params);
    log::debug!("ext: {ext} ← {method} #{id}, {} bytes", line.len());
    host.pending.insert(id, answer);
    let sent = match host.ready {
        true => host.process.send(line),
        false => {
            host.queued.push(line);
            true
        }
    };
    if !sent {
        if let Some(waiting) = host.pending.remove(&id) {
            let _ = waiting.send(Err("its input is closed".into()));
        }
        return answered;
    }
    let (ext, method) = (ext.to_string(), method.to_string());
    deadline(cx, move |cx| {
        let waits = (cx.global::<Extensions>().hosts.get(&ext))
            .is_some_and(|host| host.turn == turn && host.pending.contains_key(&id));
        if waits {
            let why = format!("it gave no answer to {method} in {}s", DEADLINE.as_secs());
            stop(&ext, &why, cx);
        }
    });
    answered
}

/// Runs `then` once `DEADLINE` has passed.
fn deadline(cx: &mut App, then: impl FnOnce(&mut App) + 'static) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(DEADLINE).await;
        cx.update(then);
    })
    .detach();
}

/// Sends extension `ext` a notification while it runs.
fn tell(ext: &str, method: &str, params: &Value, cx: &mut App) {
    let Some(host) = cx.global_mut::<Extensions>().hosts.get_mut(ext) else {
        return;
    };
    let line = rpc::notice(method, params);
    log::debug!("ext: {ext} ← {method}, {} bytes", line.len());
    match host.ready {
        true => {
            host.process.send(line);
        }
        false => host.queued.push(line),
    }
}

/// Starts `manifest`'s process, its first call `initialize` with its settings once their secrets are read.
fn start(manifest: &Manifest, cx: &mut App) {
    let language = crate::settings::SettingsStore::get(cx).language.tag();
    let all = cx.global_mut::<Extensions>();
    all.turn += 1;
    let (turn, id) = (all.turn, manifest.id.clone());
    let heard = Mutex::new(all.heard.clone());
    log::info!("ext: {id} starts, turn {turn}");
    let named = id.clone();
    let sink: process::Sink = Arc::new(move |said| {
        let mut heard = heard.lock().unwrap_or_else(|poison| poison.into_inner());
        let _ = futures::executor::block_on(heard.send((named.clone(), turn, said)));
    });
    let process = Process::start(manifest, process::login_path, sink);
    let host = Host {
        turn,
        process,
        ready: false,
        queued: Vec::new(),
        next: 1,
        pending: HashMap::new(),
    };
    all.hosts.insert(id.clone(), host);
    all.ended.remove(&id);
    let named = id.clone();
    control::with_settings(&named, turn, cx, move |settings, cx| {
        let params = control::initialize(language, settings);
        if let Some(host) = cx.global::<Extensions>().hosts.get(&id) {
            host.process.send(rpc::call(0, "initialize", &params));
        }
        deadline(cx, move |cx| {
            let waits = (cx.global::<Extensions>().hosts.get(&id))
                .is_some_and(|host| host.turn == turn && !host.ready);
            if waits {
                let why = format!("it did not initialize in {}s", DEADLINE.as_secs());
                stop(&id, &why, cx);
            }
        });
    });
}

/// Acts on what extension `id`'s process of `turn` said.
fn hear(id: &str, turn: u64, heard: Heard, cx: &mut App) {
    let host = cx.global::<Extensions>().hosts.get(id);
    if host.is_none_or(|host| host.turn != turn) {
        return log::debug!("ext: {id}'s turn {turn} has ended; what it said passes by");
    }
    match heard {
        Heard::Gone(why) => end(id, &why, cx),
        Heard::TooLong(bytes) => {
            log::warn!(
                "ext: {id} wrote a line of {bytes} bytes, past {}; it is dropped",
                rpc::LINE
            )
        }
        Heard::Answer { id: 0, result } => initialized(id, result, cx),
        Heard::Answer { id: call, result } => {
            log::debug!("ext: {id} → answer #{call}");
            let host = cx.global_mut::<Extensions>().hosts.get_mut(id);
            match host.and_then(|host| host.pending.remove(&call)) {
                Some(waiting) => {
                    let _ = waiting.send(result);
                }
                None => log::warn!("ext: {id} answered #{call}, which waits for nothing"),
            }
        }
        Heard::Updated => updated(id, cx),
        Heard::Notify { level, message } => {
            let views = views_of(id, cx);
            log::info!(
                "ext: {id} notifies at {}, {} views told",
                short(&level),
                views.len()
            );
            for (_, view) in views {
                let _ = view.update(cx, |view, cx| view.tell(&level, &message, cx));
            }
        }
        Heard::Call { id: call, method } => {
            log::warn!(
                "ext: {id} called {}, which the host does not serve",
                short(&method)
            );
            if let Some(host) = cx.global::<Extensions>().hosts.get(id) {
                host.process.send(rpc::refusal(&call, &method));
            }
        }
        Heard::Other(method) => log::warn!("ext: {id} sent {method}, which the host does not know"),
        Heard::Bad(why) => log::warn!("ext: {id} wrote a line that is no message: {}", short(&why)),
    }
}

/// Each tree sent since last taken goes to its view.
fn updated(id: &str, cx: &mut App) {
    let Some(host) = cx.global::<Extensions>().hosts.get(id) else {
        return;
    };
    let updates = host.process.updates();
    let views = views_of(id, cx);
    for (instance, tree) in updates {
        match views.iter().find(|(kept, _)| *kept == instance) {
            Some((_, view)) => {
                let _ = view.update(cx, |view, cx| view.replace(tree, cx));
            }
            None => log::warn!(
                "ext: {id} updated {}, which is no view of its own open",
                short(&instance)
            ),
        }
    }
}

/// `initialize`'s answer: the calls queued go, or the extension ends; a second one passes by.
fn initialized(id: &str, result: Answer, cx: &mut App) {
    if cx
        .global::<Extensions>()
        .hosts
        .get(id)
        .is_some_and(|host| host.ready)
    {
        return log::warn!("ext: {id} answered initialize again; it passes by");
    }
    let spoken =
        result.and_then(
            |reply| match reply.value.get("protocol").and_then(Value::as_u64) {
                Some(PROTOCOL) => Ok(()),
                Some(other) => Err(format!(
                    "it speaks protocol {other}; this host speaks {PROTOCOL}"
                )),
                None => Err("its initialize named no protocol".into()),
            },
        );
    if let Err(why) = spoken {
        log::error!("ext: {id} did not initialize: {}", short(&why));
        return stop(id, &why, cx);
    }
    log::info!("ext: {id} is initialized");
    let Some(host) = cx.global_mut::<Extensions>().hosts.get_mut(id) else {
        return;
    };
    host.ready = true;
    for line in std::mem::take(&mut host.queued) {
        host.process.send(line);
    }
}

/// The views of extension `id` still open.
fn views_of(id: &str, cx: &App) -> Vec<(String, WeakEntity<ExtView>)> {
    let views = cx.global::<Extensions>().views.iter();
    views
        .filter(|(_, (ext, _))| ext == id)
        .map(|(instance, (_, view))| (instance.clone(), view.clone()))
        .collect()
}

/// Stops extension `id`'s process, then ends it for `why`.
fn stop(id: &str, why: &str, cx: &mut App) {
    if let Some(host) = cx.global::<Extensions>().hosts.get(id) {
        host.process.stop(process::GRACE);
    }
    end(id, why, cx);
}

/// Extension `id` failed: its calls fail, and its views show why.
fn end(id: &str, why: &str, cx: &mut App) {
    finish(id, why, true, cx);
}

/// Extension `id` ended, `failed` or on purpose: its calls fail, and its views show why.
fn finish(id: &str, why: &str, failed: bool, cx: &mut App) {
    let all = cx.global_mut::<Extensions>();
    let Some(host) = all.hosts.remove(id) else {
        return;
    };
    all.ended
        .insert(id.to_string(), failed.then(|| why.to_string()));
    log::info!("ext: {id} is gone: {}", short(why));
    for (_, waiting) in host.pending {
        let _ = waiting.send(Err(why.to_string()));
    }
    for (_, view) in views_of(id, cx) {
        let _ = view.update(cx, |view, cx| view.crashed(why, cx));
    }
}
