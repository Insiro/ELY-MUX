//! The Notes panel: the shown folder's notes, and the one open in it, saved as it is typed.

use std::{
    cell::Cell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use ely_gpui_component::forms::{InputEvent, TextInput};
use gpui::{App, AppContext, Context, Entity, SharedString, Subscription, Task, Window};

use super::{
    Note,
    desk::{Desk, Job, settle},
};
use crate::settings::SettingsStore;

mod body;
mod open;
mod read;
mod view;

use open::Open;
use read::{Asked, Found, Known, Next, View};

/// How often a shown panel asks whether another wrote.
const POLL: Duration = Duration::from_secs(1);

#[derive(Debug, PartialEq)]
enum State {
    Reading,
    Failed(SharedString),
    Read,
}

/// The Notes panel.
pub struct NotesPanel {
    folder: PathBuf,
    /// The home folder of the tab shown, which stands for its folders outside git.
    home: Option<PathBuf>,
    /// Nothing is read before it first shows, nor while it hides.
    showing: bool,
    desk: Arc<Desk>,
    known: Known,
    state: State,
    notes: Rc<Vec<Note>>,
    /// How many there are, those not listed too.
    total: usize,
    tags: Vec<SharedString>,
    view: View,
    tag: Option<SharedString>,
    search: Entity<TextInput>,
    /// The open note of each project, so one left with its home comes back with its draft.
    opens: HashMap<String, Open>,
    /// The next open note's token.
    next: u64,
    reading: Task<()>,
    /// A read or a poll runs.
    busy: bool,
    polling: Option<Task<()>>,
    /// The drafts were written, or put aside, as the window closed.
    flushed: Cell<bool>,
    _searched: Subscription,
    _settings: Subscription,
}

impl NotesPanel {
    pub fn new(folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new(window, cx).placeholder_key("et.notes.search"));
        let searched = cx.subscribe(&search, |panel, _, event: &InputEvent, cx| {
            if let InputEvent::Changed = event {
                panel.read(cx);
            }
        });
        Self {
            folder,
            home: None,
            showing: false,
            desk: Arc::new(Desk::new(SettingsStore::get(cx).notes_db.clone())),
            known: Known::default(),
            state: State::Reading,
            notes: Rc::default(),
            total: 0,
            tags: Vec::new(),
            view: View::Here,
            tag: None,
            search,
            opens: HashMap::new(),
            next: 0,
            reading: Task::ready(()),
            busy: false,
            polling: None,
            flushed: Cell::new(false),
            _searched: searched,
            _settings: cx.observe_global::<SettingsStore>(Self::rename),
        }
    }

    /// Shows the notes of `folder`, in a tab whose home folder is `home`.
    pub fn show(&mut self, folder: &Path, home: Option<PathBuf>, cx: &mut Context<Self>) {
        if folder != self.folder || home != self.home {
            log::debug!("notes: the panel shows {}", folder.display());
            if home != self.home {
                self.tag = None;
                self.take_halves();
            }
            (self.folder, self.home) = (folder.to_path_buf(), home);
            self.save_all(cx);
        }
        self.known.forget();
        self.read(cx);
    }

    /// Reads the notes again, the branch too.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.known.forget();
        self.read(cx);
    }

    /// Shown, it reads and asks once a second whether another wrote; hidden, it saves what is open and rests.
    pub fn set_showing(&mut self, showing: bool, cx: &mut Context<Self>) {
        if self.showing == showing {
            return;
        }
        self.showing = showing;
        log::debug!(
            "notes: the panel {}",
            if showing { "shows" } else { "rests" }
        );
        if !showing {
            self.polling = None;
            self.take_halves();
            return self.save_all(cx);
        }
        // The branch may be another since.
        self.refresh(cx);
        self.polling = Some(cx.spawn(async move |panel, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                if panel.update(cx, |panel, cx| panel.poll(cx)).is_err() {
                    break;
                }
            }
        }));
    }

    /// The settings name another database: what is open is saved to its own, and the list reads the new one.
    fn rename(&mut self, cx: &mut Context<Self>) {
        let named = &SettingsStore::get(cx).notes_db;
        if named == self.desk.named() {
            return;
        }
        self.desk = Arc::new(Desk::new(named.clone()));
        log::info!("notes: the panel reads the database now named");
        let open: Vec<u64> = self.opens.values().map(|open| open.token).collect();
        for token in open {
            self.leave(token, cx);
        }
        (self.state, self.notes, self.tag) = (State::Reading, Rc::default(), None);
        self.known.forget();
        self.read(cx);
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let (desk, folder) = (self.desk.clone(), self.folder.clone());
        self.reading = cx.spawn(async move |panel, cx| {
            let polled = async move { (crate::git::head(&folder), desk.changed()) };
            let (head, changed) = cx.background_spawn(polled).await;
            let _ = panel.update(cx, |panel, cx| {
                panel.busy = false;
                // A database out of reach may be back.
                let failed = panel.state != State::Read;
                let any = matches!(changed, Ok(true));
                match (panel.known.next(&head, any, failed), changed) {
                    (Next::Scope, _) => panel.refresh(cx),
                    (_, Err(error)) => panel.fail(error, cx),
                    (Next::List, _) => panel.read(cx),
                    (Next::Rest, _) => {}
                }
            });
        });
    }

    /// Reads the list, and the open note with it.
    fn read(&mut self, cx: &mut Context<Self>) {
        if !self.showing {
            return self.known.forget();
        }
        let asked = Asked {
            folder: self.folder.clone(),
            home: self.home.clone(),
            known: self.known.current(),
            view: self.view,
            tag: self.tag.as_ref().map(ToString::to_string),
            search: self.search.read(cx).text().to_string(),
            // One of another database has an id of its own there.
            open: (self.current().filter(|open| open.of(&self.desk))).and_then(Open::id),
        };
        let desk = self.desk.clone();
        self.busy = true;
        self.reading = cx.spawn(async move |panel, cx| {
            let found = cx.background_spawn(async move { asked.look(&desk) }).await;
            let _ = panel.update(cx, |panel, cx| {
                panel.busy = false;
                panel.take(found, cx);
            });
        });
    }

    fn fail(&mut self, error: anyhow::Error, cx: &mut Context<Self>) {
        let failed = State::Failed(format!("{error:#}").into());
        // The same failure at each poll is logged once.
        if self.state != failed {
            log::error!("{error:#}");
            self.state = failed;
            cx.notify();
        }
    }

    fn take(&mut self, found: Found, cx: &mut Context<Self>) {
        let Found { head, scope } = found;
        let (scope, notes) = match scope {
            Ok(found) => found,
            Err(error) => {
                self.known.take(head, None);
                return self.fail(error, cx);
            }
        };
        // Its repository gained an origin.
        if let Some(former) = &scope.former
            && let Some(mut open) = self.opens.remove(former)
        {
            open.project = scope.project.clone();
            self.opens.insert(scope.project.clone(), open);
        }
        if self.known.scope.as_ref() != Some(&scope) {
            let branch = scope.branch.as_deref().unwrap_or("no branch");
            log::info!("notes: the panel shows {}, {branch}", scope.project);
        }
        self.known.take(head, Some(scope));
        let listed = match notes {
            Ok(listed) => listed,
            Err(error) => return self.fail(error, cx),
        };
        self.state = State::Read;
        (self.notes, self.total) = (Rc::new(listed.notes), listed.total);
        self.tags = listed.tags.into_iter().map(Into::into).collect();
        if let Some(open) = self.current_mut()
            && let Some(note) = listed.open
        {
            open.refresh(note, cx);
        }
        cx.notify();
    }

    /// The open note of the project shown.
    fn current(&self) -> Option<&Open> {
        self.opens.get(&self.known.scope.as_ref()?.project)
    }

    fn current_mut(&mut self) -> Option<&mut Open> {
        self.opens.get_mut(&self.known.scope.as_ref()?.project)
    }

    /// Saves each draft not yet written.
    fn save_all(&mut self, cx: &mut Context<Self>) {
        let open: Vec<u64> = self.opens.values().map(|open| open.token).collect();
        for token in open {
            self.save(token, cx);
        }
    }

    /// Writes each draft before the window closes or the app quits, once, since both ask.
    pub fn flush(&self, cx: &App) {
        if self.flushed.replace(true) {
            return;
        }
        let jobs: Vec<Job> = (self.opens.values())
            .filter_map(|open| open.last(cx))
            .collect();
        settle(jobs);
    }
}
