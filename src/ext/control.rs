//! What the settings window asks of extensions: their state, enabling, restarting, the folder read again, and their settings sent.

use std::time::Duration;

use gpui::App;
use serde_json::{Value, json};

use super::{Extensions, Host, finish, found, manifest, stop, vault, views_of};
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
    let Some(root) = root(cx) else {
        return;
    };
    let reading = cx
        .background_executor()
        .spawn(async move { manifest::discover(&root) });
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
        for view in waiting {
            let _ = view.update(cx, |view, cx| view.open(cx));
        }
    } else {
        for (_, view) in views_of(id, cx) {
            let _ = view.update(cx, |view, cx| view.disable(cx));
        }
        halt(id, "it is disabled", cx);
    }
    cx.refresh_windows();
    Ok(())
}

/// Stops extension `id` and opens its views again, which starts it afresh.
pub fn restart(id: &str, cx: &mut App) {
    log::info!("ext: {id} restarts");
    halt(id, "it restarts", cx);
    for (_, view) in views_of(id, cx) {
        let _ = view.update(cx, |view, cx| view.reload(cx));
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
            with_settings(&id, turn, cx, |settings, host| {
                let line = super::rpc::notice("settings/changed", &changed(settings));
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

/// Reads extension `id`'s secrets off the main thread, then hands its process of `turn` every setting, if it still runs; a store that fails stops it.
pub(super) fn with_settings(
    id: &str,
    turn: u64,
    cx: &mut App,
    then: impl FnOnce(Value, &mut Host) + 'static,
) {
    let Some(manifest) = super::find(id, cx) else {
        return;
    };
    let fields = manifest.settings.clone();
    let saved = (SettingsStore::get(cx).extensions.get(id))
        .map(|choice| choice.values.clone())
        .unwrap_or_default();
    let vault = cx.global::<Extensions>().vault.clone();
    let (id, named) = (id.to_string(), id.to_string());
    let reading = cx
        .background_executor()
        .spawn(async move { vault::secrets(vault.as_ref(), &named, &fields).map(|s| (s, fields)) });
    cx.spawn(async move |cx| {
        let read = reading.await;
        cx.update(|cx| {
            let current =
                (cx.global::<Extensions>().hosts.get(&id)).is_some_and(|h| h.turn == turn);
            if !current {
                return;
            }
            match read {
                Ok((secrets, fields)) => {
                    let settings = super::fields::merged(&fields, &saved, &secrets);
                    log::debug!("ext: {id} is handed {} settings", fields.len());
                    let host = cx.global_mut::<Extensions>().hosts.get_mut(&id);
                    then(settings, host.expect("a host just checked"));
                }
                Err(error) => {
                    log::error!("ext: {id}'s secrets do not read: {error:#}");
                    stop(&id, &format!("its secrets do not read: {error:#}"), cx);
                }
            }
        });
    })
    .detach();
}

/// The secret store, for the settings window's password fields.
pub fn secret_store(cx: &App) -> Option<std::sync::Arc<dyn vault::Vault>> {
    cx.try_global::<Extensions>().map(|all| all.vault.clone())
}
