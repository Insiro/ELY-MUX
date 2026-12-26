//! The open note: its fields, saved a second after typing rests, and what another's write or a failure leaves to settle.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use ely_gpui_component::forms::{InputEvent, TextInput};
use gpui::{App, AppContext, Context, Entity, Focusable, SharedString, Subscription, Task, Window};

use super::NotesPanel;
use crate::{
    git,
    notes::{
        Draft, Edited, Id, Note,
        desk::{Desk, Held, Job, rebase},
        tidy,
    },
};

/// How long typing rests before the draft is saved.
const REST: Duration = Duration::from_secs(1);

/// The rows the body starts with, till its room is measured.
const ROWS: usize = 12;

pub(super) struct Open {
    /// Tells it from another opened since.
    pub token: u64,
    pub project: String,
    /// The database it came from, which the settings may have left.
    desk: Arc<Desk>,
    /// The note as this shows it unchanged; none for a new one not saved yet.
    pub base: Option<Note>,
    held: Arc<Mutex<Held>>,
    pub title: Entity<TextInput>,
    pub body: Entity<TextInput>,
    pub tags: Vec<String>,
    /// The tag still being typed.
    half: String,
    /// How many half typed tags were taken; each gives the field a new id, so it lets go of the text.
    pub taken: usize,
    pub branch: Option<String>,
    /// The local branches the note may go to.
    pub branches: Vec<SharedString>,
    /// The body shows as its source.
    pub editing: bool,
    serial: u64,
    saving: bool,
    /// It closes once it is saved.
    leaving: bool,
    /// The note as another wrote it while this was typed.
    pub theirs: Option<Note>,
    /// Why the last save failed.
    pub error: Option<SharedString>,
    resting: Task<()>,
    _typed: [Subscription; 2],
}

impl Open {
    pub(super) fn id(&self) -> Option<Id> {
        self.base.as_ref().map(|note| note.id)
    }

    /// Whether it came from `desk`.
    pub(super) fn of(&self, desk: &Arc<Desk>) -> bool {
        Arc::ptr_eq(&self.desk, desk)
    }

    pub(super) fn deleted(&self) -> bool {
        self.base
            .as_ref()
            .is_some_and(|note| note.deleted.is_some())
    }

    fn draft(&self, cx: &App) -> Draft {
        Draft {
            title: self.title.read(cx).text().trim().to_string(),
            body: self.body.read(cx).text().to_string(),
            tags: self.tags.clone(),
            branch: self.branch.clone(),
        }
    }

    /// Whether it holds what no save wrote; a new note only once something is typed.
    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.unsaved(&self.draft(cx))
    }

    fn unsaved(&self, draft: &Draft) -> bool {
        match &self.base {
            Some(base) => *draft != Draft::from(base),
            None => {
                !(draft.title.is_empty() && draft.body.trim().is_empty() && draft.tags.is_empty())
            }
        }
    }

    pub(super) fn job(&self, cx: &App) -> Job {
        Job {
            desk: self.desk.clone(),
            held: self.held.clone(),
            project: self.project.clone(),
            draft: self.draft(cx),
            serial: self.serial,
        }
    }

    /// Takes a half typed tag as it stands, for its field goes.
    pub(super) fn take_half(&mut self) {
        if self.half.is_empty() {
            return;
        }
        self.taken += 1;
        self.tags.push(std::mem::take(&mut self.half));
        self.tags = tidy(&self.tags);
    }

    /// The draft to write as the app quits, a half typed tag with it; none when all is saved.
    pub(super) fn last(&self, cx: &App) -> Option<Job> {
        let mut job = self.job(cx);
        job.draft.tags.push(self.half.clone());
        job.draft.tags = tidy(&job.draft.tags);
        // Newer than one on its way without the tag.
        job.serial += 1;
        self.unsaved(&job.draft).then_some(job)
    }

    /// Shows `note` in every field, and edits it from there.
    fn put(&mut self, note: Note, cx: &mut Context<NotesPanel>) {
        let (title, body) = (note.title.clone(), note.body.clone());
        (self.tags, self.branch) = (note.tags.clone(), note.branch.clone());
        rebase(&self.held, note.clone());
        self.base = Some(note);
        self.title.update(cx, |input, cx| {
            if input.text() != title {
                input.set_text(title, cx);
            }
        });
        self.body.update(cx, |input, cx| {
            if input.text() != body {
                input.set_text(body, cx);
            }
        });
    }

    /// Takes in what another wrote, unless a draft stands or is on its way.
    pub(super) fn refresh(&mut self, note: Note, cx: &mut Context<NotesPanel>) {
        let newer = (self.base.as_ref())
            .is_some_and(|base| base.id == note.id && base.revision < note.revision);
        if newer && !self.saving && self.theirs.is_none() && !self.dirty(cx) {
            log::info!("notes: note {} shows another's change", note.id);
            self.put(note, cx);
        }
    }
}

impl NotesPanel {
    fn find(&mut self, token: u64) -> Option<&mut Open> {
        self.opens.values_mut().find(|open| open.token == token)
    }

    /// Opens note `id` of the list, once it is read whole.
    pub(super) fn pick(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let desk = self.desk.clone();
        cx.spawn_in(window, async move |panel, cx| {
            let from = desk.clone();
            let read = cx.background_spawn(async move { from.read(|store| store.get(id)) });
            let read = read.await;
            let _ = panel.update_in(cx, |panel, window, cx| match read {
                Err(error) => panel.fail(error, cx),
                Ok(note) => {
                    let shown = panel.known.scope.as_ref().map(|scope| &scope.project);
                    let note = note.flatten().filter(|note| Some(&note.project) == shown);
                    // Another database, project or open note came between.
                    let stands = Arc::ptr_eq(&panel.desk, &desk) && panel.current().is_none();
                    match note.filter(|_| stands) {
                        Some(note) => panel.open(Some(note), window, cx),
                        None => panel.read(cx),
                    }
                }
            });
        })
        .detach();
    }

    /// Opens `note`, or a new one on the shown branch.
    pub(super) fn open(&mut self, note: Option<Note>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.known.scope.clone() else {
            return;
        };
        let title = cx.new(|cx| TextInput::new(window, cx).placeholder_key("et.notes.title"));
        let body = cx.new(|cx| {
            TextInput::new(window, cx)
                .multi_line(ROWS, ROWS)
                .placeholder_key("et.notes.body")
        });
        let (token, fresh) = (self.next, note.is_none());
        self.next += 1;
        let typed = [&title, &body].map(|input| {
            cx.subscribe(input, move |panel, _, event: &InputEvent, cx| {
                if let InputEvent::Changed = event {
                    panel.touched(token, cx);
                }
            })
        });
        if fresh {
            window.focus(&title.focus_handle(cx), cx);
        }
        let mut open = Open {
            token,
            project: scope.project.clone(),
            desk: self.desk.clone(),
            base: None,
            held: Arc::new(Mutex::new(Held::new(None))),
            title,
            body,
            tags: Vec::new(),
            half: String::new(),
            taken: 0,
            branch: scope.branch,
            branches: Vec::new(),
            editing: fresh,
            serial: 0,
            saving: false,
            leaving: false,
            theirs: None,
            error: None,
            resting: Task::ready(()),
            _typed: typed,
        };
        match note {
            Some(note) => {
                log::info!("notes: note {} opens", note.id);
                open.put(note, cx);
            }
            None => log::info!("notes: a new note opens"),
        }
        self.opens.insert(scope.project, open);
        self.list_branches(token, cx);
        cx.notify();
    }

    /// Reads the local branches a note may go to.
    fn list_branches(&mut self, token: u64, cx: &mut Context<Self>) {
        let folder = self.folder.clone();
        cx.spawn(async move |panel, cx| {
            let listed = cx.background_spawn(async move {
                match git::place(&folder)? {
                    Some(_) => git::branches(&folder),
                    None => Ok(Vec::new()),
                }
            });
            let listed = listed.await;
            let _ = panel.update(cx, |panel, cx| match (listed, panel.find(token)) {
                (Ok(listed), Some(open)) => {
                    let local = listed.into_iter().filter(|branch| !branch.remote);
                    open.branches = local.map(|branch| branch.name).collect();
                    cx.notify();
                }
                (Ok(_), None) => {}
                (Err(error), _) => log::error!("notes: the branches do not list: {error:#}"),
            });
        })
        .detach();
    }

    /// A field changed: a draft is saved once it rests.
    pub(super) fn touched(&mut self, token: u64, cx: &mut Context<Self>) {
        let Some(open) = self.opens.values_mut().find(|open| open.token == token) else {
            return;
        };
        if !open.dirty(cx) {
            return;
        }
        open.serial += 1;
        open.resting = cx.spawn(async move |panel, cx| {
            cx.background_executor().timer(REST).await;
            let _ = panel.update(cx, |panel, cx| panel.save(token, cx));
        });
    }

    pub(super) fn retag(&mut self, token: u64, tags: Vec<SharedString>, cx: &mut Context<Self>) {
        let tags: Vec<String> = tags.iter().map(ToString::to_string).collect();
        if let Some(open) = self.find(token) {
            open.tags = tidy(&tags);
            self.touched(token, cx);
            cx.notify();
        }
    }

    pub(super) fn half_typed(&mut self, token: u64, half: String) {
        if let Some(open) = self.find(token) {
            open.half = half;
        }
    }

    /// Takes each half typed tag, for the open note's fields go from view.
    pub(super) fn take_halves(&mut self) {
        self.opens.values_mut().for_each(Open::take_half);
    }

    pub(super) fn rebranch(&mut self, token: u64, branch: Option<String>, cx: &mut Context<Self>) {
        if let Some(open) = self.find(token) {
            open.branch = branch;
            self.touched(token, cx);
            cx.notify();
        }
    }

    pub(super) fn flip_editing(&mut self, token: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.find(token) {
            open.editing = !open.editing;
            if open.editing {
                let body = open.body.clone();
                window.focus(&body.focus_handle(cx), cx);
            }
            cx.notify();
        }
    }

    /// Writes the draft off the main thread, one save at a time; a conflict waits for the user.
    pub(super) fn save(&mut self, token: u64, cx: &mut Context<Self>) {
        let Some(open) = self.opens.values_mut().find(|open| open.token == token) else {
            return;
        };
        if open.saving || open.theirs.is_some() || !open.dirty(cx) {
            return;
        }
        // One changed back and typed again counts anew.
        open.serial += 1;
        (open.saving, open.resting) = (true, Task::ready(()));
        let job = open.job(cx);
        cx.spawn(async move |panel, cx| {
            let saved = cx.background_spawn(async move { job.run() }).await;
            let _ = panel.update(cx, |panel, cx| panel.saved(token, saved, cx));
        })
        .detach();
    }

    fn saved(&mut self, token: u64, saved: anyhow::Result<Option<Edited>>, cx: &mut Context<Self>) {
        let Some(open) = self.opens.values_mut().find(|open| open.token == token) else {
            return self.read(cx);
        };
        open.saving = false;
        match saved {
            Ok(Some(Edited::Saved(note))) => {
                (open.base, open.error) = (Some(note), None);
                let (dirty, leaving) = (open.dirty(cx), open.leaving);
                match (dirty, leaving) {
                    (true, true) => self.save(token, cx),
                    (true, false) => self.touched(token, cx),
                    (false, true) => self.close(token, cx),
                    (false, false) => {}
                }
            }
            Ok(Some(Edited::Conflict(note))) => (open.theirs, open.leaving) = (Some(note), false),
            Ok(None) => log::debug!("notes: a later draft was written first"),
            Err(error) => {
                log::error!("notes: a draft is not saved: {error:#}");
                (open.error, open.leaving) = (Some(format!("{error:#}").into()), false);
            }
        }
        self.read(cx);
        cx.notify();
    }

    /// Goes back to the list, a draft saved first; one that cannot be saved stays open.
    pub(super) fn leave(&mut self, token: u64, cx: &mut Context<Self>) {
        let Some(open) = self.opens.values_mut().find(|open| open.token == token) else {
            return;
        };
        open.take_half();
        if !open.saving && !open.dirty(cx) {
            return self.close(token, cx);
        }
        // A conflict is settled first.
        open.leaving = open.theirs.is_none();
        self.save(token, cx);
    }

    /// Drops the open note, a draft no save wrote with it.
    pub(super) fn close(&mut self, token: u64, cx: &mut Context<Self>) {
        self.opens.retain(|_, open| open.token != token);
        cx.notify();
    }

    /// Saves the draft over what another wrote meanwhile.
    pub(super) fn keep_mine(&mut self, token: u64, cx: &mut Context<Self>) {
        let Some(open) = self.find(token) else {
            return;
        };
        let Some(theirs) = open.theirs.take() else {
            return;
        };
        log::info!(
            "notes: note {}'s draft goes over another's change",
            theirs.id
        );
        rebase(&open.held, theirs.clone());
        open.base = Some(theirs);
        self.save(token, cx);
        cx.notify();
    }

    /// Drops the draft for what another wrote.
    pub(super) fn take_theirs(&mut self, token: u64, cx: &mut Context<Self>) {
        let Some(open) = self.opens.values_mut().find(|open| open.token == token) else {
            return;
        };
        if let Some(theirs) = open.theirs.take() {
            log::info!(
                "notes: note {}'s draft goes for another's change",
                theirs.id
            );
            open.error = None;
            open.put(theirs, cx);
            cx.notify();
        }
    }

    /// Deletes the open note, its draft saved first, or brings a deleted one back.
    pub(super) fn mark(&mut self, token: u64, cx: &mut Context<Self>) {
        let Some(open) = self.opens.values_mut().find(|open| open.token == token) else {
            return;
        };
        if open.saving {
            return;
        }
        let (dirty, restores) = (open.dirty(cx), open.deleted());
        if open.base.is_none() && !dirty {
            return self.close(token, cx);
        }
        open.serial += 1;
        open.saving = true;
        let (job, id) = (open.job(cx), open.id());
        cx.spawn(async move |panel, cx| {
            let marked = cx.background_spawn(async move {
                match id.filter(|_| restores) {
                    Some(id) => job.desk.write(|store| {
                        let note = store.restore(id, crate::usage::time::now())?;
                        Ok((Some(note), false))
                    }),
                    None => job.remove(dirty).map(|theirs| (theirs, true)),
                }
            });
            let marked = marked.await;
            let _ = panel.update(cx, |panel, cx| panel.marked(token, marked, cx));
        })
        .detach();
    }

    fn marked(
        &mut self,
        token: u64,
        marked: anyhow::Result<(Option<Note>, bool)>,
        cx: &mut Context<Self>,
    ) {
        if let Some(open) = self.opens.values_mut().find(|open| open.token == token) {
            open.saving = false;
            match marked {
                Ok((None, _)) => self.close(token, cx),
                Ok((Some(theirs), true)) => open.theirs = Some(theirs),
                Ok((Some(restored), false)) => open.put(restored, cx),
                Err(error) => {
                    log::error!("{error:#}");
                    open.error = Some(format!("{error:#}").into());
                }
            }
        }
        self.read(cx);
        cx.notify();
    }
}
