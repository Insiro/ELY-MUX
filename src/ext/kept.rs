//! Passwords read and written off the main thread: one read of an extension shared by all who ask, writes of a key in order, the latest winning.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use gpui::App;
use serde_json::{Map, Value};
use zeroize::Zeroizing;

use super::{
    Extensions,
    fields::{self, Field},
    vault::{self, Vault},
};
use crate::settings::SettingsStore;

/// What a read hands each who asked: the passwords by key, or why not.
pub type Read = Result<Map<String, Value>, String>;
type Waiter = Box<dyn FnOnce(Read, &mut App)>;

/// The store and what is under way with it.
pub struct Kept {
    vault: Arc<dyn Vault>,
    /// Reads under way by extension and the writes they follow, and who waits for each.
    reads: HashMap<(String, u64), Vec<Waiter>>,
    /// Writes asked per extension, so a read never shares one begun before a write.
    epochs: HashMap<String, u64>,
    /// Writes asked per extension and key; a write no longer the latest is skipped.
    writes: HashMap<(String, String), Arc<AtomicU64>>,
    /// One store call at a time, so writes land in order.
    lock: Arc<Mutex<()>>,
}

impl Kept {
    pub fn new(vault: Arc<dyn Vault>) -> Self {
        Self {
            vault,
            reads: HashMap::new(),
            epochs: HashMap::new(),
            writes: HashMap::new(),
            lock: Arc::new(Mutex::new(())),
        }
    }
}

/// The accounts `ext`'s `fields` may keep, its list entries' as the settings hold them now.
fn accounts(ext: &str, fields: &[Field], cx: &App) -> Vec<String> {
    let saved = SettingsStore::get(cx).extensions.get(ext);
    let saved = saved
        .map(|choice| choice.values.clone())
        .unwrap_or_default();
    fields::accounts(fields, &saved)
}

/// Reads `ext`'s passwords among `fields`, by account, joining a read under way that began after the last write.
pub fn read(
    ext: &str,
    fields: &[Field],
    cx: &mut App,
    then: impl FnOnce(Read, &mut App) + 'static,
) {
    let wanted = accounts(ext, fields, cx);
    if wanted.is_empty() || !cx.has_global::<Extensions>() {
        return then(Ok(Map::new()), cx);
    }
    let kept = &mut cx.global_mut::<Extensions>().kept;
    let epoch = kept.epochs.get(ext).copied().unwrap_or_default();
    let key = (ext.to_string(), epoch);
    if let Some(waiting) = kept.reads.get_mut(&key) {
        log::debug!("ext: {ext}'s secrets are read already; this ask waits with it");
        return waiting.push(Box::new(then));
    }
    kept.reads.insert(key.clone(), vec![Box::new(then)]);
    let (vault, lock, named) = (kept.vault.clone(), kept.lock.clone(), ext.to_string());
    let reading = cx.background_executor().spawn(async move {
        let _held = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        vault::secrets(vault.as_ref(), &named, &wanted).map_err(|error| format!("{error:#}"))
    });
    cx.spawn(async move |cx| {
        let read = reading.await;
        cx.update(|cx| {
            let waiters =
                (cx.global_mut::<Extensions>().kept.reads.remove(&key)).unwrap_or_default();
            for waiter in waiters {
                waiter(read.clone(), cx);
            }
        });
    })
    .detach();
}

/// Keeps `value` as `ext`'s `key`, empty to forget it; `then` hears how it went unless a later write was asked meanwhile.
pub fn write(
    ext: &str,
    key: &str,
    value: Zeroizing<String>,
    cx: &mut App,
    then: impl FnOnce(Result<(), String>, &mut App) + 'static,
) {
    if !cx.has_global::<Extensions>() {
        return then(Err("extensions did not start".into()), cx);
    }
    let kept = &mut cx.global_mut::<Extensions>().kept;
    *kept.epochs.entry(ext.to_string()).or_default() += 1;
    let count = kept.writes.entry((ext.to_string(), key.to_string()));
    let count = count.or_default().clone();
    let mine = count.fetch_add(1, Ordering::SeqCst) + 1;
    let (vault, lock) = (kept.vault.clone(), kept.lock.clone());
    let (named, keyed) = (ext.to_string(), key.to_string());
    let latest = count.clone();
    let writing = cx.background_executor().spawn(async move {
        let _held = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        if latest.load(Ordering::SeqCst) != mine {
            return Ok(());
        }
        vault
            .write(&named, &keyed, &value)
            .map_err(|error| format!("{error:#}"))
    });
    let (ext, key) = (ext.to_string(), key.to_string());
    cx.spawn(async move |cx| {
        let written = writing.await;
        cx.update(|cx| match count.load(Ordering::SeqCst) == mine {
            true => then(written, cx),
            false => log::debug!("ext: {ext}'s secret {key} was written again; this one passes by"),
        });
    })
    .detach();
}

/// Forgets every secret `ext` holds, whatever the manifest declares now, as it is removed.
pub fn forget(ext: &str, cx: &mut App) {
    if !cx.has_global::<Extensions>() {
        return log::error!("ext: {ext}'s secrets stay: extensions did not start");
    }
    let kept = &mut cx.global_mut::<Extensions>().kept;
    *kept.epochs.entry(ext.to_string()).or_default() += 1;
    let (vault, lock, named) = (kept.vault.clone(), kept.lock.clone(), ext.to_string());
    let forgetting = cx.background_executor().spawn(async move {
        let _held = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        vault.forget(&named)
    });
    let ext = ext.to_string();
    cx.spawn(async move |_| match forgetting.await {
        Ok(()) => log::info!("ext: {ext}'s secrets are forgotten"),
        Err(error) => log::error!("ext: {ext}'s secrets stay: {error:#}"),
    })
    .detach();
}

/// Forgets `ext`'s secrets under `accounts`, off the main thread.
pub fn forget_accounts(ext: &str, accounts: Vec<String>, cx: &mut App) {
    for account in accounts {
        let (named, key) = (ext.to_string(), account.clone());
        write(
            ext,
            &account,
            Zeroizing::default(),
            cx,
            move |done, _| match done {
                Ok(()) => log::info!("ext: {named}'s secret {key} is forgotten"),
                Err(why) => log::error!("ext: {named}'s secret {key} stays: {why}"),
            },
        );
    }
}
