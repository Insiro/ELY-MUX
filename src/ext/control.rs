//! What the settings window asks of extensions: their state, enabling, restarting, the folder read again, and their settings sent.

use std::time::Duration;

use gpui::App;
use serde_json::{Value, json};

use super::{
    Extensions, finish, found, kept,
    manifest::{self, Manifest},
    process::Exit,
    stop, views_of,
};
use crate::settings::SettingsStore;

/// How long settings changes rest before the extension hears them.
const SETTLE: Duration = Duration::from_millis(300);

/// Where an extension stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    NotStarted,
    Running,
    Stopped,
    Failed(String),
}

/// Extension `id`'s state.
pub fn status(id: &str, cx: &App) -> Status {
    let Some(all) = cx.try_global::<Extensions>() else {
        return Status::NotStarted;
    };
    if all.hosts.contains_key(id) {
        return Status::Running;
    }
    match all.ended.get(id) {
        None => Status::NotStarted,
        Some(None) => Status::Stopped,
        Some(Some(why)) => Status::Failed(why.clone()),
    }
}

/// Whether extension `id` may run; one the settings leave out may.
pub fn enabled(id: &str, cx: &App) -> bool {
    (SettingsStore::get(cx).extensions.get(id)).is_none_or(|choice| choice.enabled)
}

/// The extensions folder.
pub fn root(cx: &App) -> Option<std::path::PathBuf> {
    cx.try_global::<Extensions>().map(|all| all.root.clone())
}

/// Reads the extensions folder again off the main thread.
pub fn rediscover(cx: &mut App) {
    read(false, cx);
}

/// Reads the extensions folder off the main thread, at start after deleting the scratch folders a run left.
pub(super) fn read(start: bool, cx: &mut App) {
    let Some(root) = root(cx) else {
        return;
    };
    let reading = cx.background_executor().spawn(async move {
        if start {
            super::unpack::sweep(&root);
        }
        manifest::discover(&root)
    });
    cx.spawn(async move |cx| {
        let (list, problems) = reading.await;
        cx.update(|cx| found(list, problems, cx));
    })
    .detach();
}

/// Turns extension `id` on or off: off, its views close to a notice and it stops; on, they open again.
pub fn set_enabled(id: &str, on: bool, cx: &mut App) -> anyhow::Result<()> {
    anyhow::ensure!(
        cx.has_global::<Extensions>(),
        "ext: extensions did not start"
    );
    SettingsStore::update(cx, |settings| {
        settings
            .extensions
            .entry(id.to_string())
            .or_default()
            .enabled = on;
    })?;
    log::info!("ext: {id} is {}", if on { "enabled" } else { "disabled" });
    if on {
        let waiting = std::mem::take(&mut cx.global_mut::<Extensions>().waiting);
        let (mine, others): (Vec<_>, Vec<_>) = waiting
            .into_iter()
            .partition(|view| view.upgrade().is_some_and(|view| view.read(cx).ext == id));
        cx.global_mut::<Extensions>().waiting = others;
        for view in mine {
            let _ = view.update(cx, |view, cx| view.open(cx));
        }
    } else {
        for (_, view) in views_of(id, cx) {
            let _ = view.update(cx, |view, cx| view.disable(cx));
        }
        halt(id, "it is disabled", cx);
        cx.global_mut::<Extensions>()
            .ended
            .insert(id.to_string(), None);
    }
    cx.global_mut::<Extensions>().generation += 1;
    cx.refresh_windows();
    Ok(())
}

/// Stops extension `id` and opens its views again, which starts it afresh; with none open, it starts alone.
pub fn restart(id: &str, cx: &mut App) {
    log::info!("ext: {id} restarts");
    halt(id, "it restarts", cx);
    let views = views_of(id, cx);
    if views.is_empty() {
        if let Some(manifest) = super::find(id, cx).cloned() {
            super::start(&manifest, cx);
        }
        return;
    }
    for (_, view) in views {
        let _ = view.update(cx, |view, cx| view.reload(cx));
    }
}

/// How long a halted extension may take to leave before its folder is touched: past both of `stop`'s graces.
pub const LEAVE: Duration = Duration::from_secs(8);

/// Stops extension `id` before its folder is replaced or deleted; whether it ran or showed views, and what waits on its exit.
pub fn halt_for_folder(id: &str, why: &str, cx: &mut App) -> (bool, Option<Exit>) {
    let busy = status(id, cx) == Status::Running || !views_of(id, cx).is_empty();
    let exit = (cx.global::<Extensions>().hosts.get(id)).map(|host| host.process.exit());
    halt(id, why, cx);
    log::info!("ext: {id} halts, {why}, busy {busy}");
    (busy, exit)
}

/// Waits off the main thread until a halted extension's process is gone; none, at once.
pub fn left(exit: Option<Exit>) -> anyhow::Result<()> {
    exit.map_or(Ok(()), |exit| exit.wait(LEAVE))
}

/// An archive is installed: the manifests read again, and an updated extension that was busy starts afresh.
pub fn installed(id: &str, busy: bool, read: (Vec<Manifest>, Vec<String>), cx: &mut App) {
    super::found(read.0, read.1, cx);
    if busy && enabled(id, cx) {
        restart(id, cx);
    }
}

/// Extension `id` is removed: its passwords, its choices and its sidebar entry go.
pub fn forget(manifest: &Manifest, cx: &mut App) {
    kept::forget(&manifest.id, cx);
    let id = manifest.id.clone();
    let all = cx.global_mut::<Extensions>();
    if let Some(list) = all.list.as_mut() {
        list.retain(|kept| kept.id != id);
    }
    all.generation += 1;
    crate::workspace::drop_entry(&id, cx);
    match SettingsStore::update(cx, |settings| {
        settings.extensions.remove(&id);
    }) {
        Ok(()) => log::info!("settings: {id}'s choices are dropped"),
        Err(error) => log::error!("settings: {id}'s choices stay: {error:#}"),
    }
}

/// Drops from the settings any value a manifest declares a password, a list entry's too, which belongs in the secret store alone.
pub(super) fn drop_saved_passwords(list: &[Manifest], cx: &mut App) {
    let saved = &SettingsStore::get(cx).extensions;
    let mut found = Vec::new();
    for manifest in list {
        let Some(choice) = saved.get(&manifest.id) else {
            continue;
        };
        let mut values = choice.values.clone();
        for key in super::fields::drop_passwords(&manifest.settings, &mut values) {
            found.push((manifest.id.clone(), key));
        }
    }
    if found.is_empty() {
        return;
    }
    let dropped = SettingsStore::update(cx, |settings| {
        for manifest in list {
            if let Some(choice) = settings.extensions.get_mut(&manifest.id) {
                super::fields::drop_passwords(&manifest.settings, &mut choice.values);
            }
        }
    });
    for (id, key) in &found {
        match &dropped {
            Ok(()) => log::warn!("settings: {id}'s {key} is a password; settings.json drops it"),
            Err(error) => log::error!("settings: {id}'s {key} stays in settings.json: {error:#}"),
        }
    }
}

/// Stops extension `id`'s process on purpose.
pub fn halt(id: &str, why: &str, cx: &mut App) {
    if let Some(host) = cx.global::<Extensions>().hosts.get(id) {
        host.process.stop(super::process::GRACE);
    }
    finish(id, why, false, cx);
}

/// Extension `id`'s settings changed: once they rest, a running extension hears them all.
pub fn settings_changed(id: &str, cx: &mut App) {
    if !cx.has_global::<Extensions>() {
        return;
    }
    let all = cx.global_mut::<Extensions>();
    let count = all.changes.entry(id.to_string()).or_default();
    *count += 1;
    let (mine, id) = (*count, id.to_string());
    cx.spawn(async move |cx| {
        cx.background_executor().timer(SETTLE).await;
        cx.update(|cx| {
            let all = cx.global::<Extensions>();
            if all.changes.get(&id) != Some(&mine) {
                return;
            }
            let Some(turn) = all.hosts.get(&id).map(|host| host.turn) else {
                return;
            };
            let named = id.clone();
            with_settings(&named, turn, cx, move |settings, cx| {
                let line = super::rpc::notice("settings/changed", &changed(settings));
                let Some(host) = cx.global_mut::<Extensions>().hosts.get_mut(&id) else {
                    return;
                };
                match host.ready {
                    true => {
                        host.process.send(line);
                    }
                    false => host.queued.push(line),
                }
            });
        });
    })
    .detach();
}

/// `initialize`'s params: the protocol, the host, the interface's language and every setting.
pub fn initialize(locale: &str, settings: Value) -> Value {
    json!({
        "protocol": super::PROTOCOL,
        "host": {"name": crate::identity::NAME, "version": crate::updates::VERSION},
        "locale": locale,
        "settings": settings,
    })
}

/// `settings/changed`'s params.
pub fn changed(settings: Value) -> Value {
    json!({ "settings": settings })
}

/// Reads extension `id`'s secrets off the main thread, then hands every setting on while its process of `turn` runs; a store that fails stops it.
pub(super) fn with_settings(
    id: &str,
    turn: u64,
    cx: &mut App,
    then: impl FnOnce(Value, &mut App) + 'static,
) {
    let Some(manifest) = super::find(id, cx) else {
        return;
    };
    let fields = manifest.settings.clone();
    let id = id.to_string();
    kept::read(&id.clone(), &fields.clone(), cx, move |read, cx| {
        let current = (cx.global::<Extensions>().hosts.get(&id)).is_some_and(|h| h.turn == turn);
        if !current {
            return;
        }
        match read {
            Ok(secrets) => {
                let saved = (SettingsStore::get(cx).extensions.get(&id))
                    .map(|choice| choice.values.clone())
                    .unwrap_or_default();
                let settings = super::fields::merged(&fields, &saved, &secrets);
                log::debug!("ext: {id} is handed {} settings", fields.len());
                then(settings, cx);
            }
            Err(why) => {
                log::error!("ext: {id}'s secrets do not read: {why}");
                stop(&id, &format!("its secrets do not read: {why}"), cx);
            }
        }
    });
}
