//! The panel's one connection to the notes, used off the main thread, and the draft of an open note on its way there.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, mpsc},
    time::{Duration, Instant},
};

use anyhow::Context as _;

use super::{Draft, Edited, Note, Store, database};
use crate::usage::time;

/// The longest a quit waits for its drafts, all of them together.
const PATIENCE: Duration = Duration::from_secs(2);

/// The notes in the database the settings name, opened at the first use and again once its file is another.
pub struct Desk {
    named: String,
    store: Mutex<Option<Store>>,
}

impl Desk {
    pub fn new(named: String) -> Self {
        Self {
            named,
            store: Mutex::new(None),
        }
    }

    /// The database as the settings named it.
    pub fn named(&self) -> &str {
        &self.named
    }

    /// Runs `work` on the notes; none before the first was written. A failure opens them anew next time.
    pub fn read<T>(
        &self,
        work: impl FnOnce(&mut Store) -> anyhow::Result<T>,
    ) -> anyhow::Result<Option<T>> {
        let mut store = standing(&self.store);
        if store.is_none() {
            *store = Store::read(&database(&self.named)?)?;
        }
        let done = store.as_mut().map(work).transpose();
        if done.is_err() {
            *store = None;
        }
        done
    }

    /// `read`, the database made if there is none.
    pub fn write<T>(
        &self,
        work: impl FnOnce(&mut Store) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let mut store = standing(&self.store);
        let held = match store.take() {
            Some(held) => held,
            None => Store::write(&database(&self.named)?)?,
        };
        let done = work(store.insert(held));
        if done.is_err() {
            *store = None;
        }
        done
    }

    /// Whether another writer changed the notes since this last answered.
    pub fn changed(&self) -> anyhow::Result<bool> {
        let had = lock(&self.store).is_some();
        let changed = self.read(Store::changed)?;
        Ok(changed.unwrap_or(had))
    }
}

fn lock<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// The store, dropped if its file went or another took its place.
fn standing(store: &Mutex<Option<Store>>) -> MutexGuard<'_, Option<Store>> {
    let mut store = lock(store);
    if store.as_ref().is_some_and(|store| !store.stands()) {
        log::warn!("notes: the database's file is another; it opens again");
        *store = None;
    }
    store
}

/// A note as the panel last read or wrote it, and the last draft written.
pub struct Held {
    note: Option<Note>,
    serial: u64,
}

impl Held {
    pub fn new(note: Option<Note>) -> Self {
        Self { note, serial: 0 }
    }
}

/// Puts `note` in `held`'s place as what the next draft edits.
pub fn rebase(held: &Mutex<Held>, note: Note) {
    lock(held).note = Some(note);
}

/// A draft to write; of one note's, the later always wins, whichever thread comes first.
pub struct Job {
    pub desk: Arc<Desk>,
    pub held: Arc<Mutex<Held>>,
    pub project: String,
    pub draft: Draft,
    pub serial: u64,
}

impl Job {
    /// Writes the draft: a note's first adds it, as does one whose note is gone for good, and a deleted note comes back first. None when a later draft was written.
    pub fn run(&self) -> anyhow::Result<Option<Edited>> {
        let mut held = lock(&self.held);
        if self.serial <= held.serial {
            return Ok(None);
        }
        let now = time::now();
        let edited = self.desk.write(|store| {
            let was = match &held.note {
                Some(was) if store.get(was.id)?.is_some() => was,
                _ => {
                    let note = store.add(&self.project, &self.draft, "user", now)?;
                    return Ok(Edited::Saved(note));
                }
            };
            let revision = match was.deleted {
                Some(_) => {
                    store.restore(was.id, now)?;
                    // Any other means another wrote it since.
                    was.revision + 1
                }
                None => was.revision,
            };
            store.edit(was.id, Some(revision), now, |draft| {
                *draft = self.draft.clone()
            })
        })?;
        if let Edited::Saved(note) = &edited {
            (held.note, held.serial) = (Some(note.clone()), self.serial);
        }
        Ok(Some(edited))
    }

    /// `run` as the app quits, when no one is left to settle a conflict: the draft is kept as a note of its own.
    pub fn last(&self) -> anyhow::Result<()> {
        let Some(Edited::Conflict(theirs)) = self.run()? else {
            return Ok(());
        };
        let note = self
            .desk
            .write(|store| store.add(&self.project, &self.draft, "user", time::now()))?;
        // The window's close and the app's quit both ask; the draft is kept once.
        lock(&self.held).serial = self.serial;
        log::warn!(
            "notes: note {} changed elsewhere, so its draft is kept as note {}",
            theirs.id,
            note.id
        );
        Ok(())
    }

    /// Writes the draft if there is one, then deletes the note; the note as it stands on a conflict.
    pub fn remove(&self, dirty: bool) -> anyhow::Result<Option<Note>> {
        if dirty && let Some(Edited::Conflict(theirs)) = self.run()? {
            return Ok(Some(theirs));
        }
        let mut held = lock(&self.held);
        let Some(was) = held.note.take() else {
            return Ok(None);
        };
        let gone = self.desk.write(|store| store.remove(was.id, time::now()));
        held.note = Some(match &gone {
            Ok(gone) => gone.clone(),
            Err(_) => was,
        });
        gone.map(|_| None)
    }
}

/// Writes each draft as the app quits, tried once; one the database does not take in time lies in a file of the data folder.
pub fn settle(jobs: Vec<Job>) {
    match crate::identity::data_dir() {
        _ if jobs.is_empty() => {}
        Ok(folder) => drop(settle_in(&folder, PATIENCE, jobs)),
        Err(error) => log::error!("notes: {} drafts are lost: {error:#}", jobs.len()),
    }
}

/// `settle`, waiting `patience` and putting what is left in `folder`: the files made.
pub fn settle_in(folder: &Path, patience: Duration, jobs: Vec<Job>) -> Vec<PathBuf> {
    let jobs = Arc::new(jobs);
    let (tell, told) = mpsc::channel();
    let writing = jobs.clone();
    // A share that does not answer holds this thread alone.
    std::thread::spawn(move || {
        for (at, job) in writing.iter().enumerate() {
            let _ = tell.send((at, job.last()));
        }
    });
    let until = Instant::now() + patience;
    let mut done = HashMap::new();
    while done.len() < jobs.len()
        && let left = until.saturating_duration_since(Instant::now())
        && let Ok((at, written)) = told.recv_timeout(left)
    {
        done.insert(at, written);
    }
    let mut files = Vec::new();
    for (at, job) in jobs.iter().enumerate() {
        let written = done.remove(&at).context("notes: the database is too slow");
        let Err(error) = written.flatten() else {
            continue;
        };
        match aside(folder, at, &job.draft) {
            Ok(file) => {
                let at = file.display();
                log::error!("notes: a draft is not saved but lies in {at}: {error:#}");
                files.push(file);
            }
            Err(lost) => log::error!("notes: a draft is lost: {error:#}; {lost:#}"),
        }
    }
    files
}

/// Puts `draft` in a file of its own in `folder`, its owner's alone.
fn aside(folder: &Path, at: usize, draft: &Draft) -> anyhow::Result<PathBuf> {
    let (now, run) = (time::now(), std::process::id());
    let file = folder.join(format!("unsaved-note-{now}-{run}-{at}.md"));
    let tags: String = draft.tags.iter().map(|tag| format!("#{tag} ")).collect();
    let text = format!("# {}\n\n{}\n\n{}\n", draft.title, tags.trim(), draft.body);
    crate::atomic::write_private(&file, &text, "notes")?;
    Ok(file)
}
