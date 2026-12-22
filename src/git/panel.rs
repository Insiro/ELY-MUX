use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    rc::Rc,
};

use ely_gpui_component::{
    forms::TextInput,
    git::{Branch, ChangeAction, ChangeSection, Commit, DiffLayout, GraphRow, Stretch},
    i18n::{I18n, text},
};
use gpui::{AppContext, Context, Entity, EventEmitter, SharedString, Subscription, Task, Window};

use self::view::{loss, shown};
use super::{Change, Repo};
use crate::settings::SettingsStore;

mod branches;
mod commits;
mod grouped;
mod history;
mod merge;
mod opened;
mod split;
mod sync;
mod tree;
mod view;

/// The newest commits the panel lists.
const RECENT: usize = 50;

/// A repository read, its recent commits and their lanes.
type Read = (Repo, Vec<Commit>, Vec<GraphRow>);

/// What the shown folder reads as.
#[derive(PartialEq)]
enum State {
    Reading,
    Outside,
    Failed(SharedString),
    Read(Box<Repo>, Rc<Vec<Commit>>, Rc<Vec<GraphRow>>),
}

/// A discard asked and not yet confirmed: what goes, its name and what it costs.
#[derive(Clone)]
struct Discarding {
    changes: Vec<Change>,
    section: ChangeSection,
    name: SharedString,
    cost: &'static str,
}

/// An open diff: file, section, lines or why none.
struct Diff {
    change: Change,
    section: ChangeSection,
    /// The commit it comes from, as the title names it; none for the work tree.
    commit: Option<SharedString>,
    lines: Result<Rc<Vec<Stretch>>, &'static str>,
    /// The file's work tree version, while it is a file there.
    open: Option<PathBuf>,
}

/// The panel changed the repository, so other views read it again.
pub struct Acted;

/// A diff's file asked to open as a document tab: its work tree path.
pub struct OpenFile(pub PathBuf);

/// The changes `section` lists.
fn listed(repo: &Repo, section: ChangeSection) -> &[Change] {
    match section {
        ChangeSection::Conflicted => &repo.conflicted,
        ChangeSection::Staged => &repo.staged,
        ChangeSection::Unstaged => &repo.unstaged,
        ChangeSection::Untracked => &repo.untracked,
        ChangeSection::Ignored => &[],
    }
}

/// What git says of `folder` now; none outside any repository.
pub(super) fn load(folder: &Path, count: usize) -> anyhow::Result<Option<Read>> {
    let Some(mut repo) = super::repo(folder)? else {
        return Ok(None);
    };
    (repo.parent, repo.merging) = super::head_state(&repo.top)?;
    if repo.commit.is_some() {
        repo.pushed = super::pushed(&repo.top)?;
    }
    // Git refuses a log before the first commit.
    let commits = match repo.commit {
        Some(_) => super::log(&repo.top, count)?,
        None => Vec::new(),
    };
    let graph = super::graph(&commits);
    Ok(Some((repo, commits, graph)))
}

/// The Git panel: the shown folder's repository, its changes, a commit, recent commits and diffs.
pub struct GitPanel {
    folder: PathBuf,
    state: State,
    /// Where `state` was read: an action waits until it is `folder`.
    read: PathBuf,
    /// The last action's failure: what failed, and git's words.
    error: Option<(&'static str, SharedString)>,
    subject: Entity<TextInput>,
    body: Entity<TextInput>,
    amend: bool,
    diff: Option<Diff>,
    layout: DiffLayout,
    discarding: Option<Discarding>,
    /// Changes grouped by folder, as the settings keep it.
    tree: bool,
    /// The folders shut in each section, by key.
    shut: HashSet<(&'static str, SharedString)>,
    reading: Task<()>,
    opening: Task<()>,
    /// The last action asked; each waits for the one before it.
    acting: Task<()>,
    /// The network call running, apart from `acting`; one at a time.
    syncing: Task<()>,
    /// The network call running: where, and the key its failure takes.
    busy: Option<(PathBuf, &'static str)>,
    /// A branch without upstream asked to go to origin.
    publishing: Option<(PathBuf, String)>,
    /// The branch picker's list while it is open.
    branches: Option<(Rc<Vec<Branch>>, bool)>,
    listing: Task<()>,
    /// A switch asked over uncommitted changes, not yet confirmed.
    switching: Option<branches::Pick>,
    /// The message amend put in the fields, and its read.
    prefilled: Option<(String, String)>,
    prefilling: Task<()>,
    /// Undoing the last commit asked, not yet confirmed.
    undoing: bool,
    /// A merge's abort asked, and conflicted files asked to stage over their markers.
    aborting: bool,
    resolving: Option<(Vec<Change>, usize)>,
    checking: Task<()>,
    /// The commits asked of the log, and whether more are being read.
    count: usize,
    more: bool,
    /// The commit picked in the list, its files once read.
    picked: Option<commits::Picked>,
    picking: Task<()>,
    /// The divider between changes and commits.
    split: split::Split,
    _language: Subscription,
    _settings: Subscription,
}

impl EventEmitter<Acted> for GitPanel {}
impl EventEmitter<OpenFile> for GitPanel {}

impl GitPanel {
    pub fn new(folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (summary, description) = (
            text(cx, "et.git.summary", &[]),
            text(cx, "et.git.description", &[]),
        );
        let subject = cx.new(|cx| TextInput::new(window, cx).placeholder(summary));
        let body = cx.new(|cx| {
            TextInput::new(window, cx)
                .multi_line(3, 6)
                .placeholder(description)
        });
        Self {
            read: folder.clone(),
            folder,
            state: State::Reading,
            error: None,
            subject,
            body,
            amend: false,
            diff: None,
            layout: DiffLayout::Unified,
            discarding: None,
            tree: SettingsStore::get(cx).git_tree,
            shut: HashSet::new(),
            reading: Task::ready(()),
            opening: Task::ready(()),
            acting: Task::ready(()),
            syncing: Task::ready(()),
            busy: None,
            publishing: None,
            branches: None,
            listing: Task::ready(()),
            switching: None,
            prefilled: None,
            prefilling: Task::ready(()),
            undoing: false,
            aborting: false,
            resolving: None,
            checking: Task::ready(()),
            count: RECENT,
            more: false,
            picked: None,
            picking: Task::ready(()),
            split: split::Split::default(),
            _language: cx.observe_global::<I18n>(Self::speak),
            _settings: cx.observe_global::<SettingsStore>(|panel, cx| {
                let tree = SettingsStore::get(cx).git_tree;
                if tree != panel.tree {
                    panel.tree = tree;
                    cx.notify();
                }
            }),
        }
    }

    /// Lists changes flat or by folder, and keeps the choice.
    fn flip_tree(&mut self, cx: &mut Context<Self>) {
        let tree = !self.tree;
        match SettingsStore::update(cx, |settings| settings.git_tree = tree) {
            Ok(()) => log::info!(
                "git panel: changes {}",
                if tree { "by folder" } else { "flat" }
            ),
            Err(error) => log::error!("git panel: git_tree did not save: {error:#}"),
        }
        self.tree = SettingsStore::get(cx).git_tree;
        cx.notify();
    }

    /// Words its fields again in the language just chosen.
    fn speak(&mut self, cx: &mut Context<Self>) {
        let (subject, body) = (self.subject.clone(), self.body.clone());
        subject.update(cx, |input, cx| {
            input.set_placeholder(text(cx, "et.git.summary", &[]), cx)
        });
        body.update(cx, |input, cx| {
            input.set_placeholder(text(cx, "et.git.description", &[]), cx)
        });
    }

    /// Shows `folder`'s repository, read afresh; a new folder drops what the old one had open.
    pub fn show(&mut self, folder: &Path, cx: &mut Context<Self>) {
        if folder != self.folder {
            log::info!("git panel: shows {}", folder.display());
            // Inside the shown work tree the view stays while it reads, so a cd does not blank it.
            let inside =
                matches!(&self.state, State::Read(repo, ..) if folder.starts_with(&repo.top));
            if !inside {
                (self.state, self.count) = (State::Reading, RECENT);
                self.amend = false;
                self.unfill(cx);
                (self.prefilling, self.checking) = (Task::ready(()), Task::ready(()));
            }
            (self.picked, self.picking) = (None, Task::ready(()));
            self.folder = folder.to_path_buf();
            (self.error, self.diff, self.discarding) = (None, None, None);
            (self.publishing, self.branches, self.switching) = (None, None, None);
            (self.undoing, self.aborting, self.resolving) = (false, false, None);
            self.listing = Task::ready(());
            self.opening = Task::ready(());
            cx.notify();
        }
        self.read(cx);
    }

    /// Reads the shown folder again as the user asks; what is typed and open stays.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        log::info!("git panel: reads {} again", self.folder.display());
        self.read(cx);
    }

    /// Whether the repository shown is the one at `top`.
    fn shows_top(&self, top: &Path) -> bool {
        // A cd inside the work tree keeps it shown while the new folder reads.
        matches!(&self.state, State::Read(repo, ..) if repo.top == top)
    }

    /// Ends the network call `what` at `top`, if it is the one running.
    fn unbusy(&mut self, top: &Path, what: &str) {
        if (self.busy.as_ref()).is_some_and(|(at, op)| at == top && *op == what) {
            self.busy = None;
        }
    }

    /// Whether a network call runs on the repository shown.
    fn busy_here(&self) -> bool {
        (self.busy.as_ref()).is_some_and(|(top, _)| self.shows_top(top))
    }

    /// The repository shown, once it was read in the shown folder.
    fn current(&self) -> Option<&Repo> {
        match &self.state {
            State::Read(repo, ..) if self.read == self.folder => Some(repo),
            _ => None,
        }
    }

    fn waits(&self, asked: &str) {
        let folder = self.folder.display();
        log::info!("git panel: {asked} waits for {folder} to read; nothing done");
    }

    /// Reads the repository and its recent commits, off the main thread.
    fn read(&mut self, cx: &mut Context<Self>) {
        let (folder, count) = (self.folder.clone(), self.count);
        let read = cx.background_spawn(async move { load(&folder, count) });
        self.reading = cx.spawn(async move |panel, cx| {
            let read = read.await;
            panel.update(cx, |panel, cx| panel.store(read, cx)).ok();
        });
    }

    fn store(&mut self, read: anyhow::Result<Option<Read>>, cx: &mut Context<Self>) {
        let more = std::mem::take(&mut self.more);
        let state = match read {
            Ok(Some((repo, commits, graph))) => {
                State::Read(Box::new(repo), Rc::new(commits), Rc::new(graph))
            }
            Ok(None) => State::Outside,
            Err(error) => {
                let folder = self.folder.display();
                log::error!("git panel: {folder} did not read: {error:#}");
                State::Failed(format!("{error:#}").into())
            }
        };
        self.read = self.folder.clone();
        if state == self.state {
            return if more {
                cx.notify()
            };
        }
        match &state {
            State::Read(repo, commits, _) => log::debug!(
                "git panel: {} on {:?}, {} conflicted, {} staged, {} unstaged, {} untracked, {} commits",
                repo.top.display(),
                repo.branch,
                repo.conflicted.len(),
                repo.staged.len(),
                repo.unstaged.len(),
                repo.untracked.len(),
                commits.len()
            ),
            State::Outside => log::debug!("git panel: {} is no repository", self.folder.display()),
            State::Reading | State::Failed(_) => {}
        }
        self.state = state;
        self.merge_prefill(cx);
        cx.notify();
    }

    /// Runs `work` on the repository at `top` off the main thread once the action before it is done; on success `then`; after it, a fresh read and word to other views.
    fn act(
        &mut self,
        what: &'static str,
        top: PathBuf,
        work: impl FnOnce(&Path) -> anyhow::Result<()> + Send + 'static,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.error = None;
        let before = std::mem::replace(&mut self.acting, Task::ready(()));
        self.acting = cx.spawn(async move |panel, cx| {
            before.await;
            let ran = top.clone();
            let done = cx.background_spawn(async move { work(&ran) }).await;
            // A result for a repository no longer shown changes nothing shown.
            let acted = |panel: &mut Self, cx: &mut Context<Self>| {
                panel.unbusy(&top, what);
                let shown = panel.shows_top(&top);
                match done {
                    Ok(()) if shown => then(panel, cx),
                    Ok(()) => log::info!(
                        "git panel: {what} done in {}, no longer shown",
                        top.display()
                    ),
                    Err(error) => {
                        let said = format!("{error:#}");
                        let what = (error.downcast_ref::<super::Refused>())
                            .map_or_else(|| super::failure(what, &said), |no| no.key());
                        log::error!("git panel: {what} in {}: {said}", top.display());
                        if shown {
                            panel.error = Some((what, said.into()));
                        }
                    }
                }
                panel.read(cx);
                cx.emit(Acted);
                cx.notify();
            };
            panel.update(cx, acted).ok();
        });
        cx.notify();
    }

    /// What a row asked: `row` names its file in `section`.
    fn row_action(
        &mut self,
        row: &SharedString,
        section: ChangeSection,
        action: ChangeAction,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.current() else {
            return self.waits(&format!("{action:?} {row}"));
        };
        let found = listed(repo, section)
            .iter()
            .find(|change| shown(&change.path) == *row);
        let (Some(change), top) = (found.cloned(), repo.top.clone()) else {
            log::warn!("git panel: {row} is no longer in {section:?}");
            return;
        };
        log::debug!("git panel: {action:?} {row} in {section:?}");
        match action {
            ChangeAction::Stage if section == ChangeSection::Conflicted => {
                self.resolve(vec![change], cx)
            }
            ChangeAction::Stage => {
                let work = move |top: &Path| super::stage(top, &[change]);
                self.act("et.git.stage_failed", top, work, |_, _| {}, cx)
            }
            ChangeAction::Unstage => {
                let work = move |top: &Path| super::unstage(top, &[change]);
                self.act("et.git.unstage_failed", top, work, |_, _| {}, cx)
            }
            ChangeAction::Discard => {
                let (name, cost) = (shown(&change.path), loss(&change, section));
                let changes = vec![change];
                self.discarding = Some(Discarding {
                    changes,
                    section,
                    name,
                    cost,
                });
                cx.notify();
            }
            ChangeAction::Open => self.open(top, change, section, cx),
        }
    }

    /// Stages every unstaged change, or unstages every staged one.
    fn all(&mut self, stage: bool, cx: &mut Context<Self>) {
        let Some(repo) = self.current() else {
            return self.waits(if stage { "Stage all" } else { "Unstage all" });
        };
        let top = repo.top.clone();
        if stage {
            let changes = repo.unstaged.clone();
            let work = move |top: &Path| super::stage(top, &changes);
            self.act("et.git.stage_failed", top, work, |_, _| {}, cx);
        } else {
            let changes = repo.staged.clone();
            let work = move |top: &Path| super::unstage(top, &changes);
            self.act("et.git.unstage_failed", top, work, |_, _| {}, cx);
        }
    }

    fn discard(&mut self, discarding: Discarding, cx: &mut Context<Self>) {
        let Some(repo) = self.current() else {
            return self.waits(&format!("Discard {}", discarding.name));
        };
        let top = repo.top.clone();
        log::info!("git panel: discarding {} confirmed", discarding.name);
        let Discarding {
            changes, section, ..
        } = discarding;
        let work = move |top: &Path| super::discard_all(top, &changes, section);
        self.act("et.git.discard_failed", top, work, |_, _| {}, cx);
    }
}
