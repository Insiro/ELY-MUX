//! Extensions: programs of the user's own that describe views as data, which the host draws; nothing starts until a view opens.

use std::{collections::HashMap, sync::Arc};

use futures::{
    StreamExt as _,
    channel::{mpsc, oneshot},
};
use gpui::{App, Global, WeakEntity};
use serde_json::{Value, json};

pub mod draw;
pub mod manifest;
pub mod process;
pub mod rpc;
#[cfg(test)]
mod tests;
pub mod tree;
pub mod view;

use manifest::{Manifest, PROTOCOL};
use process::{Heard, Process};
use rpc::{Incoming, Line};
use view::ExtView;

/// An answer to a call: its result, or why there is none.
pub type Answer = Result<Value, String>;

/// A started extension: its calls waiting, and what waits for `initialize`.
struct Host {
    turn: u64,
    process: Process,
    ready: bool,
    queued: Vec<String>,
    next: u64,
    pending: HashMap<u64, oneshot::Sender<Answer>>,
}

/// The extensions found at start, the ones running, and the views open.
pub struct Extensions {
    list: Vec<Manifest>,
    problems: Vec<String>,
    hosts: HashMap<String, Host>,
    views: HashMap<String, (String, WeakEntity<ExtView>)>,
    turn: u64,
    instances: u64,
    heard: mpsc::UnboundedSender<(String, u64, Heard)>,
}

impl Global for Extensions {}

/// Reads the manifests, listens for what processes say, and kills every one at quit.
pub fn init(cx: &mut App) {
    let root = match crate::identity::config_dir() {
        Ok(config) => config.join("extensions"),
        Err(error) => return log::error!("ext: no config folder: {error:#}"),
    };
    let (list, problems) = manifest::discover(&root);
    log::info!("ext: {} extensions found in {}", list.len(), root.display());
    let (heard, mut hearing) = mpsc::unbounded();
    cx.set_global(Extensions {
        list,
        problems,
        hosts: HashMap::new(),
        views: HashMap::new(),
        turn: 0,
        instances: 0,
        heard,
    });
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
            host.process.stop(process::GRACE);
        }
        async {}
    })
    .detach();
}

/// The extensions the sidebar lists.
pub fn list(cx: &App) -> &[Manifest] {
    cx.try_global::<Extensions>().map_or(&[], |ext| &ext.list)
}

/// The extension `id`.
pub fn find<'a>(id: &str, cx: &'a App) -> Option<&'a Manifest> {
    list(cx).iter().find(|manifest| manifest.id == id)
}

/// The manifests skipped at start, once.
pub fn take_problems(cx: &mut App) -> Vec<String> {
    match cx.try_global::<Extensions>() {
        Some(_) => std::mem::take(&mut cx.global_mut::<Extensions>().problems),
        None => Vec::new(),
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

/// Forgets `instance`, and tells its extension, if it runs.
pub fn close(instance: &str, cx: &mut App) {
    let Some(all) = cx.try_global::<Extensions>() else {
        return;
    };
    if let Some((ext, _)) = all.views.get(instance).cloned() {
        tell(&ext, "view/close", &json!({"instance": instance}), cx);
        cx.global_mut::<Extensions>().views.remove(instance);
    }
}

/// Calls `method` of extension `ext`, starting it first if it does not run.
pub fn call(ext: &str, method: &str, params: &Value, cx: &mut App) -> oneshot::Receiver<Answer> {
    let (answer, answered) = oneshot::channel();
    let Some(manifest) = find(ext, cx).cloned() else {
        let _ = answer.send(Err(format!("no extension is called {ext}")));
        return answered;
    };
    if !cx.global::<Extensions>().hosts.contains_key(ext) {
        start(&manifest, cx);
    }
    let all = cx.global_mut::<Extensions>();
    let host = all.hosts.get_mut(ext).expect("a host just started");
    let id = host.next;
    host.next += 1;
    let line = rpc::call(id, method, params);
    log::debug!("ext: {ext} ← {method} #{id}, {} bytes", line.len());
    host.pending.insert(id, answer);
    match host.ready {
        true => {
            host.process.send(line);
        }
        false => host.queued.push(line),
    }
    answered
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

/// Starts `manifest`'s process, its first call `initialize`.
fn start(manifest: &Manifest, cx: &mut App) {
    let language = crate::settings::SettingsStore::get(cx).language.tag();
    let all = cx.global_mut::<Extensions>();
    all.turn += 1;
    let (turn, heard, id) = (all.turn, all.heard.clone(), manifest.id.clone());
    log::info!("ext: {id} starts, turn {turn}");
    let sink: process::Sink = Arc::new(move |said| {
        let _ = heard.unbounded_send((id.clone(), turn, said));
    });
    let process = Process::start(manifest, process::login_path, sink);
    let params = json!({
        "protocol": PROTOCOL,
        "host": {"name": crate::identity::NAME, "version": crate::updates::VERSION},
        "locale": language,
    });
    process.send(rpc::call(0, "initialize", &params));
    let host = Host {
        turn,
        process,
        ready: false,
        queued: Vec::new(),
        next: 1,
        pending: HashMap::new(),
    };
    all.hosts.insert(manifest.id.clone(), host);
}

/// Acts on what extension `id`'s process of `turn` said.
fn hear(id: &str, turn: u64, heard: Heard, cx: &mut App) {
    let current = cx
        .global::<Extensions>()
        .hosts
        .get(id)
        .is_some_and(|host| host.turn == turn);
    if !current {
        return log::debug!("ext: {id}'s turn {turn} has ended; what it said passes by");
    }
    let line = match heard {
        Heard::Gone(why) => return end(id, &why, cx),
        Heard::Line(Line::TooLong(bytes)) => {
            return log::warn!(
                "ext: {id} wrote a line of {bytes} bytes, past {}; it is dropped",
                rpc::LINE
            );
        }
        Heard::Line(Line::Text(line)) => line,
    };
    let Some(message) = rpc::read(&line) else {
        return;
    };
    match message {
        Incoming::Answer { id: 0, result } => initialized(id, result, cx),
        Incoming::Answer { id: call, result } => {
            log::debug!("ext: {id} → answer #{call}, {} bytes", line.len());
            let waiting = (cx.global_mut::<Extensions>().hosts.get_mut(id))
                .and_then(|host| host.pending.remove(&call));
            match waiting {
                Some(waiting) => {
                    let _ = waiting.send(result);
                }
                None => log::warn!("ext: {id} answered #{call}, which waits for nothing"),
            }
        }
        Incoming::Notice { method, params } => {
            log::debug!("ext: {id} → {method}, {} bytes", line.len());
            noticed(id, &method, &params, cx);
        }
        Incoming::Call { id: call, method } => {
            log::warn!("ext: {id} called {method}, which the host does not serve");
            if let Some(host) = cx.global::<Extensions>().hosts.get(id) {
                host.process.send(rpc::refusal(&call, &method));
            }
        }
        Incoming::Bad(why) => log::warn!("ext: {id} wrote a line that is no message: {why}"),
    }
}

/// `initialize`'s answer: the calls queued go, or the extension ends.
fn initialized(id: &str, result: Answer, cx: &mut App) {
    let spoken = result.and_then(
        |result| match result.get("protocol").and_then(Value::as_u64) {
            Some(PROTOCOL) => Ok(()),
            Some(other) => Err(format!(
                "it speaks protocol {other}; this host speaks {PROTOCOL}"
            )),
            None => Err("its initialize named no protocol".into()),
        },
    );
    if let Err(why) = spoken {
        log::error!("ext: {id} did not initialize: {why}");
        if let Some(host) = cx.global::<Extensions>().hosts.get(id) {
            host.process.stop(process::GRACE);
        }
        return end(id, &why, cx);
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

fn noticed(id: &str, method: &str, params: &Value, cx: &mut App) {
    match method {
        "view/update" => {
            let instance = params
                .get("instance")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let found = views_of(id, cx)
                .into_iter()
                .find(|(kept, _)| kept == instance);
            let (Some((_, view)), Some(tree)) = (found, params.get("tree")) else {
                return log::warn!(
                    "ext: {id} updated {instance:?}, which is no view of its own open"
                );
            };
            let _ = view.update(cx, |view, cx| view.replace(tree, cx));
        }
        "notify" => {
            let level = params
                .get("level")
                .and_then(Value::as_str)
                .unwrap_or("info")
                .to_string();
            let message = params
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let views = views_of(id, cx);
            log::info!("ext: {id} notifies at {level}, {} views told", views.len());
            for (_, view) in views {
                let _ = view.update(cx, |view, cx| view.tell(&level, &message, cx));
            }
        }
        other => log::warn!("ext: {id} sent {other}, which the host does not know"),
    }
}

/// Extension `id` ended: its calls fail, and its views show why.
fn end(id: &str, why: &str, cx: &mut App) {
    let Some(host) = cx.global_mut::<Extensions>().hosts.remove(id) else {
        return;
    };
    log::info!("ext: {id} is gone: {why}");
    for (_, waiting) in host.pending {
        let _ = waiting.send(Err(why.to_string()));
    }
    for (_, view) in views_of(id, cx) {
        let _ = view.update(cx, |view, cx| view.crashed(why, cx));
    }
}
