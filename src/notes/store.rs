//! The notes' database, the one place that knows SQLite: its schema, and each read and write of it.

use std::{collections::HashMap, path::PathBuf, time::Duration};

use anyhow::{Context as _, bail, ensure};
use rusqlite::{
    Connection, ErrorCode, OpenFlags, OptionalExtension as _, Row, Transaction,
    TransactionBehavior, params,
};

use super::{BODY, Database, Draft, Edited, Filter, Id, Note, Reach, Scope, tidy};

/// `ELYN`, which marks a SQLite file as ours.
const APPLICATION: i32 = 0x454C_594E;
/// The newest schema this build reads and writes.
const VERSION: i32 = 1;
/// How long a deleted note can come back.
pub const KEPT: i64 = 30 * 86_400;
const BUSY: Duration = Duration::from_secs(5);

const SCHEMA: &str = "
CREATE TABLE notes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project TEXT NOT NULL,
    branch TEXT,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    author TEXT NOT NULL,
    created INTEGER NOT NULL,
    updated INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    deleted INTEGER
);
CREATE INDEX notes_place ON notes (project, branch);
CREATE TABLE note_tags (
    note_id INTEGER NOT NULL REFERENCES notes (id) ON DELETE CASCADE,
    tag TEXT NOT NULL,
    PRIMARY KEY (note_id, tag)
);
";

const COLUMNS: &str =
    "id, project, branch, title, body, author, created, updated, revision, deleted";

pub struct Store {
    db: Connection,
    path: PathBuf,
    /// The file opened, to tell one put in its place.
    file: Option<(u64, u64)>,
    /// SQLite's count of others' writes, as last seen.
    seen: i32,
}

/// The device and inode of the file at `path`; none once it is gone.
fn identity(path: &std::path::Path) -> Option<(u64, u64)> {
    let meta = path.metadata().ok()?;
    #[cfg(unix)]
    return Some((
        std::os::unix::fs::MetadataExt::dev(&meta),
        std::os::unix::fs::MetadataExt::ino(&meta),
    ));
    // An open file stays at its path on Windows.
    #[cfg(not(unix))]
    Some((0, meta.is_file().into()))
}

fn pragma(db: &Connection, name: &str) -> rusqlite::Result<i32> {
    db.pragma_query_value(None, name, |row| row.get(0))
}

impl Store {
    /// The notes in `database`; none before its first write.
    pub fn read(database: &Database) -> anyhow::Result<Option<Self>> {
        Self::read_within(database, BUSY)
    }

    /// `read`, waiting at most `busy` for another writer.
    pub fn read_within(database: &Database, busy: Duration) -> anyhow::Result<Option<Self>> {
        let path = &database.path;
        let there = path
            .try_exists()
            .with_context(|| format!("notes: cannot reach {}", path.display()))?;
        if !there {
            let folder = path.parent().is_some_and(std::path::Path::is_dir);
            ensure!(
                folder || !database.named,
                "notes: {} cannot be reached: its folder is not there",
                path.display()
            );
            return Ok(None);
        }
        let store = Self::connect(database, OpenFlags::empty(), busy)?;
        Ok((store.version()? > 0).then_some(store))
    }

    /// The notes in `database`, made there if it holds none yet.
    pub fn write(database: &Database) -> anyhow::Result<Self> {
        let path = &database.path;
        if !database.named {
            let folder = path.parent().context("notes: the database has no folder")?;
            std::fs::create_dir_all(folder)
                .with_context(|| format!("notes: cannot make {}", folder.display()))?;
        }
        let mut store = Self::connect(database, OpenFlags::SQLITE_OPEN_CREATE, BUSY)?;
        if store.version()? == 0 {
            store.found()?;
        }
        store.file = identity(path);
        Ok(store)
    }

    fn connect(database: &Database, create: OpenFlags, busy: Duration) -> anyhow::Result<Self> {
        let path = &database.path;
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX | create;
        let db = Connection::open_with_flags(path, flags)
            .with_context(|| format!("notes: cannot open {}", path.display()))?;
        db.busy_timeout(busy)?;
        db.pragma_update(None, "foreign_keys", true)?;
        Ok(Self {
            db,
            path: path.clone(),
            file: identity(path),
            seen: 0,
        })
    }

    /// The schema's version, 0 for a database that holds nothing; another program's, or a newer one, is refused.
    fn version(&self) -> anyhow::Result<i32> {
        let path = self.path.display();
        let read = || -> rusqlite::Result<(i32, i32, i64)> {
            // One read, so no writer comes between.
            let read = self.db.unchecked_transaction()?;
            let tables = "SELECT count(*) FROM sqlite_master";
            Ok((
                pragma(&read, "application_id")?,
                pragma(&read, "user_version")?,
                read.query_row(tables, [], |row| row.get(0))?,
            ))
        };
        let (application, version, tables) = match read() {
            Err(error) if error.sqlite_error_code() == Some(ErrorCode::NotADatabase) => {
                bail!("notes: {path} is no SQLite database; it stays as it is")
            }
            read => read.with_context(|| format!("notes: cannot read {path}"))?,
        };
        if (application, version, tables) == (0, 0, 0) {
            return Ok(0);
        }
        ensure!(
            application == APPLICATION && version > 0,
            "notes: {path} is another program's database; it stays as it is"
        );
        ensure!(
            version <= VERSION,
            "notes: {path} is of version {version}, and this ELY Mux reads up to {VERSION}; update ELY Mux to open it"
        );
        Ok(version)
    }

    /// Makes the schema, unless another writer did since.
    fn found(&mut self) -> anyhow::Result<()> {
        let db = &mut self.db;
        let made = (|| -> rusqlite::Result<bool> {
            let write = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if pragma(&write, "user_version")? != 0 {
                return Ok(false);
            }
            write.execute_batch(SCHEMA)?;
            write.pragma_update(None, "application_id", APPLICATION)?;
            write.pragma_update(None, "user_version", VERSION)?;
            write.commit()?;
            Ok(true)
        })();
        if made.with_context(|| format!("notes: cannot set up {}", self.path.display()))? {
            log::info!("notes: {} made", self.path.display());
        }
        self.version().map(drop)
    }

    /// Whether the file opened is still the one at its path.
    pub fn stands(&self) -> bool {
        self.file.is_some() && identity(&self.path) == self.file
    }

    /// Whether another writer changed the notes since this last answered.
    pub fn changed(&mut self) -> anyhow::Result<bool> {
        let seen = pragma(&self.db, "data_version")
            .with_context(|| format!("notes: cannot read {}", self.path.display()))?;
        Ok(std::mem::replace(&mut self.seen, seen) != seen)
    }

    /// Runs `work` as one write, the notes deleted long ago dropped with it.
    fn change<T>(
        &mut self,
        now: i64,
        work: impl FnOnce(&Transaction) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let path = self.path.display();
        let write = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .with_context(|| format!("notes: cannot write {path}"))?;
        let done = work(&write)?;
        let old = now - KEPT;
        let gone = write.execute("DELETE FROM notes WHERE deleted < ?1", [old])?;
        write
            .commit()
            .with_context(|| format!("notes: cannot write {path}"))?;
        if gone > 0 {
            log::info!("notes: {gone} notes deleted over 30 days ago are gone");
        }
        Ok(done)
    }

    /// Moves the notes a repository's path kept before it had an origin to its project.
    pub fn adopt(&mut self, scope: &Scope, now: i64) -> anyhow::Result<()> {
        let Some(former) = &scope.former else {
            return Ok(());
        };
        let left = "SELECT EXISTS (SELECT 1 FROM notes WHERE project = ?1)";
        if !self
            .db
            .query_row(left, [former], |row| row.get::<_, bool>(0))?
        {
            return Ok(());
        }
        let moved = self.change(now, |write| {
            let set = "UPDATE notes SET project = ?1 WHERE project = ?2";
            Ok(write.execute(set, [&scope.project, former])?)
        })?;
        log::info!("notes: {moved} notes of {former} move to {}", scope.project);
        Ok(())
    }

    /// The project's notes `filter` takes, newest first, their bodies left out.
    pub fn list(&self, project: &str, filter: &Filter) -> anyhow::Result<Vec<Note>> {
        let (reach, branch) = match &filter.reach {
            Reach::With(branch) => (0, branch.as_deref()),
            Reach::Branch(branch) => (1, Some(branch.as_str())),
            Reach::Project => (2, None),
            Reach::All => (3, None),
        };
        // Only a search reads the bodies.
        let columns = COLUMNS.replace(" body,", " iif(?5, body, ''),");
        let searched = !filter.search.trim().is_empty();
        let sql = format!(
            "SELECT {columns} FROM notes WHERE project = ?1 AND (deleted IS NOT NULL) = ?2
             AND (?3 = 3 OR (?3 IN (0, 1) AND branch = ?4) OR (?3 IN (0, 2) AND branch IS NULL))
             ORDER BY coalesce(deleted, updated) DESC, id DESC"
        );
        // One read, so the tags are of these notes.
        let db = self.db.unchecked_transaction()?;
        let mut tagged = tagged(&db, project)?;
        let mut asked = db.prepare(&sql)?;
        let given = params![project, filter.deleted, reach, branch, searched];
        let mut notes = Vec::new();
        for row in asked.query_map(given, read)? {
            let mut note = row?;
            note.tags = tagged.remove(&note.id.0).unwrap_or_default();
            if filter.takes(&note) {
                note.body.clear();
                notes.push(note);
            }
        }
        Ok(notes)
    }

    /// How many notes the scope's branch shows, the whole project's with them.
    pub fn count(&self, scope: &Scope) -> anyhow::Result<i64> {
        let sql = "SELECT count(*) FROM notes WHERE project IN (?1, ?2) AND deleted IS NULL
                   AND (branch IS NULL OR branch = ?3)";
        let kept = params![scope.project, scope.former, scope.branch];
        Ok(self.db.query_row(sql, kept, |row| row.get(0))?)
    }

    pub fn get(&self, id: Id) -> anyhow::Result<Option<Note>> {
        get(&self.db, id)
    }

    pub fn add(
        &mut self,
        project: &str,
        draft: &Draft,
        author: &str,
        now: i64,
    ) -> anyhow::Result<Note> {
        let note = self.change(now, |write| {
            fits(draft)?;
            write.execute(
                "INSERT INTO notes (project, branch, title, body, author, created, updated, revision)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, 1)",
                params![project, draft.branch, draft.title.trim(), draft.body, author, now],
            )?;
            let id = Id(write.last_insert_rowid());
            tag(write, id, &draft.tags)?;
            must(write, id)
        })?;
        log::info!("notes: note {} added by {author}", note.id);
        Ok(note)
    }

    /// Edits note `id` in one step; with `revision`, only while the note still has it.
    pub fn edit(
        &mut self,
        id: Id,
        revision: Option<i64>,
        now: i64,
        edit: impl FnOnce(&mut Draft),
    ) -> anyhow::Result<Edited> {
        let edited = self.change(now, |write| {
            let was = must(write, id)?;
            if revision.is_some_and(|revision| revision != was.revision) {
                return Ok(Edited::Conflict(was));
            }
            ensure!(
                was.deleted.is_none(),
                "notes: note {id} is deleted; restore it first"
            );
            let mut draft = Draft::from(&was);
            edit(&mut draft);
            fits(&draft)?;
            write.execute(
                "UPDATE notes SET branch = ?2, title = ?3, body = ?4, updated = ?5, revision = revision + 1
                 WHERE id = ?1",
                params![id.0, draft.branch, draft.title.trim(), draft.body, now],
            )?;
            write.execute("DELETE FROM note_tags WHERE note_id = ?1", [id.0])?;
            tag(write, id, &draft.tags)?;
            Ok(Edited::Saved(must(write, id)?))
        })?;
        match &edited {
            Edited::Saved(note) => log::info!("notes: note {id} saved, revision {}", note.revision),
            Edited::Conflict(note) => log::warn!(
                "notes: note {id} not saved: it is at revision {}, not {}",
                note.revision,
                revision.unwrap_or_default()
            ),
        }
        Ok(edited)
    }

    /// Deletes note `id`, which `restore` brings back for 30 days.
    pub fn remove(&mut self, id: Id, now: i64) -> anyhow::Result<Note> {
        self.mark(id, Some(now), now)
    }

    pub fn restore(&mut self, id: Id, now: i64) -> anyhow::Result<Note> {
        self.mark(id, None, now)
    }

    fn mark(&mut self, id: Id, deleted: Option<i64>, now: i64) -> anyhow::Result<Note> {
        let word = match deleted {
            Some(_) => "deleted",
            None => "restored",
        };
        let note = self.change(now, |write| {
            let was = must(write, id)?;
            if was.deleted.is_some() == deleted.is_some() {
                return Ok(was);
            }
            write.execute(
                "UPDATE notes SET deleted = ?2, revision = revision + 1 WHERE id = ?1",
                params![id.0, deleted],
            )?;
            must(write, id)
        })?;
        log::info!("notes: note {id} {word}");
        Ok(note)
    }
}

fn read(row: &Row) -> rusqlite::Result<Note> {
    Ok(Note {
        id: Id(row.get(0)?),
        project: row.get(1)?,
        branch: row.get(2)?,
        title: row.get(3)?,
        body: row.get(4)?,
        tags: Vec::new(),
        author: row.get(5)?,
        created: row.get(6)?,
        updated: row.get(7)?,
        revision: row.get(8)?,
        deleted: row.get(9)?,
    })
}

fn tags(db: &Connection, id: Id) -> rusqlite::Result<Vec<String>> {
    let sql = "SELECT tag FROM note_tags WHERE note_id = ?1 ORDER BY rowid";
    let mut asked = db.prepare(sql)?;
    asked.query_map([id.0], |row| row.get(0))?.collect()
}

/// Each note's tags, by its id.
fn tagged(db: &Connection, project: &str) -> rusqlite::Result<HashMap<i64, Vec<String>>> {
    let sql = "SELECT note_id, tag FROM note_tags JOIN notes ON id = note_id
               WHERE project = ?1 ORDER BY note_tags.rowid";
    let mut asked = db.prepare(sql)?;
    let mut tagged: HashMap<i64, Vec<String>> = HashMap::new();
    for row in asked.query_map([project], |row| Ok((row.get(0)?, row.get(1)?)))? {
        let (id, tag) = row?;
        tagged.entry(id).or_default().push(tag);
    }
    Ok(tagged)
}

fn get(db: &Connection, id: Id) -> anyhow::Result<Option<Note>> {
    let sql = format!("SELECT {COLUMNS} FROM notes WHERE id = ?1");
    let Some(mut note) = db.query_row(&sql, [id.0], read).optional()? else {
        return Ok(None);
    };
    note.tags = tags(db, id)?;
    Ok(Some(note))
}

fn must(db: &Connection, id: Id) -> anyhow::Result<Note> {
    get(db, id)?.with_context(|| format!("notes: there is no note {id}"))
}

fn tag(write: &Transaction, id: Id, tags: &[String]) -> anyhow::Result<()> {
    for tag in tidy(tags) {
        let sql = "INSERT INTO note_tags (note_id, tag) VALUES (?1, ?2)";
        write.execute(sql, params![id.0, tag])?;
    }
    Ok(())
}

fn fits(draft: &Draft) -> anyhow::Result<()> {
    ensure!(
        draft.body.len() <= BODY,
        "notes: the body is over {BODY} bytes"
    );
    ensure!(
        !draft.title.trim().contains(['\n', '\r']),
        "notes: a title is one line"
    );
    Ok(())
}
