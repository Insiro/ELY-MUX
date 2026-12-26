//! What a read of the notes asks and finds, off the main thread, and when the panel asks again.

use std::path::PathBuf;

use crate::{
    git,
    notes::{Filter, Id, Note, Reach, Scope, database, desk::Desk, scope, tidy},
    usage::time,
};

/// The most notes the list shows: it draws every row.
const LISTED: usize = 200;

/// Which notes the list shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum View {
    /// The branch's and the whole project's.
    Here,
    All,
    Deleted,
}

/// The shown folder's scope as last worked out, by git, and the HEAD it was worked out at.
#[derive(Default)]
pub(super) struct Known {
    pub scope: Option<Scope>,
    head: Option<String>,
    stale: bool,
}

/// What a poll leads to.
#[derive(Debug, PartialEq)]
pub(super) enum Next {
    Rest,
    /// The list alone.
    List,
    /// The scope too, which runs git.
    Scope,
}

impl Known {
    /// The folder, its branch or the database may be another.
    pub fn forget(&mut self) {
        self.stale = true;
    }

    /// The scope a read goes by, and its HEAD; none to work it out.
    pub fn current(&self) -> Option<(Scope, Option<String>)> {
        let scope = self.scope.clone().filter(|_| !self.stale)?;
        Some((scope, self.head.clone()))
    }

    pub fn take(&mut self, head: Option<String>, scope: Option<Scope>) {
        (self.head, self.scope, self.stale) = (head, scope, false);
    }

    /// What follows a poll that found HEAD at `head` and the database `changed` or not, the last read `failed` or not. A scope that failed waits for another HEAD or the user, since each try runs git.
    pub fn next(&self, head: &Option<String>, changed: bool, failed: bool) -> Next {
        match () {
            () if *head != self.head => Next::Scope,
            () if self.scope.is_some() && (changed || failed) => Next::List,
            () => Next::Rest,
        }
    }
}

pub(super) struct Asked {
    pub folder: PathBuf,
    pub home: Option<PathBuf>,
    /// The folder's scope and its HEAD, none to work them out.
    pub known: Option<(Scope, Option<String>)>,
    pub view: View,
    pub tag: Option<String>,
    pub search: String,
    /// The open note, read with the list.
    pub open: Option<Id>,
}

/// The folder's HEAD, its scope, and the notes.
pub(super) struct Found {
    pub head: Option<String>,
    pub scope: anyhow::Result<(Scope, anyhow::Result<Listed>)>,
}

#[derive(Default)]
pub(super) struct Listed {
    pub notes: Vec<Note>,
    /// How many there are, those past the most listed too.
    pub total: usize,
    pub tags: Vec<String>,
    pub open: Option<Note>,
}

impl Asked {
    pub fn look(self, desk: &Desk) -> Found {
        let (scope, head) = match self.known.clone() {
            Some((scope, head)) => (Ok(scope), head),
            None => {
                // Read first, so a switch that comes between shows at the next poll.
                let head = git::head(&self.folder);
                (self.scope(desk), head)
            }
        };
        let scope = scope.map(|scope| {
            let listed = desk.read(|store| {
                store.adopt(&scope, time::now())?;
                let mut filter = Filter {
                    reach: match self.view {
                        View::Here => Reach::With(scope.branch.clone()),
                        View::All | View::Deleted => Reach::All,
                    },
                    tags: Vec::new(),
                    search: String::new(),
                    deleted: self.view == View::Deleted,
                };
                let mut notes = store.list(&scope.project, &filter)?;
                let all: Vec<String> = notes.iter().flat_map(|note| note.tags.clone()).collect();
                let mut tags = tidy(&all);
                tags.sort_by_key(|tag| tag.to_lowercase());
                filter.tags = self.tag.into_iter().collect();
                match self.search.trim() {
                    "" => notes.retain(|note| filter.takes(note)),
                    search => {
                        filter.search = search.into();
                        notes = store.list(&scope.project, &filter)?;
                    }
                }
                let total = notes.len();
                notes.truncate(LISTED);
                let open = self.open.map(|id| store.get(id)).transpose()?.flatten();
                Ok(Listed {
                    notes,
                    total,
                    tags,
                    open,
                })
            });
            (scope, listed.map(Option::unwrap_or_default))
        });
        Found { head, scope }
    }

    fn scope(&self, desk: &Desk) -> anyhow::Result<Scope> {
        scope::of(&self.folder, self.home.as_deref())?.within(&database(desk.named())?)
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path, process::Command};

    use super::*;
    use crate::notes::Draft;

    fn git(folder: &Path, args: &[&str]) {
        let git = Command::new("git")
            .arg("-C")
            .arg(folder)
            .args(args)
            .output();
        assert!(git.expect("git runs").status.success(), "git {args:?}");
    }

    fn fresh(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("ely-panel-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a test folder");
        folder
    }

    /// Reads as the panel does, and what it takes from it.
    fn read(known: &mut Known, folder: &Path, desk: &Desk, search: &str) -> Listed {
        let asked = Asked {
            folder: folder.into(),
            home: None,
            known: known.current(),
            view: View::Here,
            tag: None,
            search: search.into(),
            open: None,
        };
        let found = asked.look(desk);
        let (scope, listed) = found.scope.expect("a scope");
        known.take(found.head, Some(scope));
        listed.expect("a list")
    }

    fn branch(known: &Known) -> Option<String> {
        known.scope.clone().expect("a scope").branch
    }

    #[test]
    fn a_branch_switched_while_hidden_or_shown_is_read_again() {
        let folder = fresh("branch");
        git(&folder, &["init", "-q", "-b", "main"]);
        git(&folder, &["remote", "add", "origin", "git@h.io:o/r.git"]);
        let desk = Desk::new(folder.join("n.db").display().to_string());
        for (title, branch) in [("mine", "main"), ("theirs", "other")] {
            let draft = Draft {
                title: title.into(),
                body: format!("{title} body"),
                branch: Some(branch.into()),
                ..Draft::default()
            };
            desk.write(|store| store.add("h.io/o/r", &draft, "user", 1))
                .expect("a note");
        }
        let mut known = Known::default();
        let listed = read(&mut known, &folder, &desk, "");
        assert_eq!(branch(&known).as_deref(), Some("main"));
        assert_eq!((listed.total, listed.notes[0].title.as_str()), (1, "mine"));
        let at = git::head(&folder);
        assert_eq!(known.next(&at, false, false), Next::Rest);
        assert_eq!(known.next(&at, true, false), Next::List);
        git(&folder, &["switch", "-q", "-c", "other"]);
        // Shown, the poll sees HEAD move.
        read(&mut known, &folder, &desk, "");
        let next = known.next(&git::head(&folder), false, false);
        assert_eq!(next, Next::Scope, "a read by the old scope hides no switch");
        // Hidden, showing it again forgets the scope.
        known.forget();
        assert_eq!(known.current(), None);
        let listed = read(&mut known, &folder, &desk, "THEIRS b");
        assert_eq!(branch(&known).as_deref(), Some("other"));
        assert_eq!(listed.notes[0].title, "theirs");
        assert_eq!(listed.notes[0].body, "", "a list holds no body");
        let next = known.next(&git::head(&folder), false, false);
        assert_eq!(next, Next::Rest);
        fs::remove_dir_all(&folder).expect("the folder goes");
    }

    #[test]
    fn a_scope_that_failed_is_not_tried_at_each_poll() {
        let mut known = Known::default();
        known.take(None, None);
        assert_eq!(known.next(&None, true, true), Next::Rest);
        assert_eq!(known.next(&Some("ref".into()), false, true), Next::Scope);
        let scope = Scope {
            project: "p".into(),
            former: None,
            branch: None,
        };
        known.take(None, Some(scope));
        assert_eq!(known.next(&None, false, true), Next::List, "the database");
    }

    #[test]
    fn the_list_is_cut_and_says_how_many_there_are() {
        let folder = fresh("cut");
        let desk = Desk::new(folder.join("n.db").display().to_string());
        let mut known = Known::default();
        let scope = Scope {
            project: "p".into(),
            former: None,
            branch: None,
        };
        known.take(None, Some(scope));
        desk.write(|store| {
            (0..=LISTED).try_for_each(|_| store.add("p", &Draft::default(), "user", 1).map(drop))
        })
        .expect("notes");
        let listed = read(&mut known, &folder, &desk, "");
        assert_eq!((listed.notes.len(), listed.total), (LISTED, LISTED + 1));
        fs::remove_dir_all(&folder).expect("the folder goes");
    }
}
