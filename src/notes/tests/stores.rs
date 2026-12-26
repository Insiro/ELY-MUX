use rusqlite::Connection;

use super::*;

const NOW: i64 = 1_800_000_000;

fn at(folder: &Path) -> Database {
    database(folder.join("n.db").to_str().expect("UTF-8")).expect("a full path")
}

fn draft(title: &str, body: &str, tags: &[&str], branch: Option<&str>) -> Draft {
    Draft {
        title: title.into(),
        body: body.into(),
        tags: tags.iter().map(|tag| tag.to_string()).collect(),
        branch: branch.map(Into::into),
    }
}

fn filter(reach: Reach) -> Filter {
    Filter {
        reach,
        tags: Vec::new(),
        search: String::new(),
        deleted: false,
    }
}

fn titles(store: &Store, filter: &Filter) -> Vec<String> {
    let notes = store.list("p", filter).expect("a list");
    notes.into_iter().map(|note| note.title).collect()
}

#[test]
fn a_note_is_written_read_edited_deleted_and_restored() {
    let folder = fresh("crud");
    let file = at(&folder);
    assert!(Store::read(&file).expect("nothing yet").is_none());
    assert!(!file.path.exists(), "a read makes no file");
    let mut store = Store::write(&file).expect("a store");
    let tags = [" #Build ", "build", "##ci", "", "#", "한글"];
    let given = draft(
        " it's; DROP TABLE notes;-- ",
        "본문 \"%_\\'",
        &tags,
        Some("main"),
    );
    let note = store.add("p", &given, "claude", NOW).expect("a note");
    assert_eq!(note.title, "it's; DROP TABLE notes;--");
    assert_eq!(note.body, given.body);
    assert_eq!(note.tags, ["Build", "ci", "한글"]);
    assert_eq!((note.revision, note.created, note.updated), (1, NOW, NOW));
    let edited = store.edit(note.id, Some(1), NOW + 5, |draft| {
        draft.tags = vec!["new".into()];
        draft.branch = None;
    });
    let Edited::Saved(saved) = edited.expect("an edit") else {
        panic!("no conflict");
    };
    assert_eq!((saved.revision, saved.updated), (2, NOW + 5));
    assert_eq!((saved.created, saved.author.as_str()), (NOW, "claude"));
    assert_eq!(
        (saved.tags.as_slice(), saved.branch.clone()),
        (&["new".to_string()][..], None)
    );
    let again = Store::read(&file).expect("a read").expect("a store");
    assert_eq!(again.get(note.id).expect("a read"), Some(saved));
    let gone = store.remove(note.id, NOW + 6).expect("a delete");
    assert_eq!((gone.deleted, gone.revision), (Some(NOW + 6), 3));
    assert_eq!(titles(&store, &filter(Reach::All)), [""; 0]);
    let deleted = Filter {
        deleted: true,
        ..filter(Reach::All)
    };
    assert_eq!(titles(&store, &deleted), [note.title.as_str()]);
    let refused = store.edit(note.id, None, NOW, |draft| draft.body.clear());
    assert!(
        refused
            .expect_err("deleted")
            .to_string()
            .contains("restore")
    );
    let back = store.restore(note.id, NOW + 7).expect("a restore");
    assert_eq!((back.deleted, back.revision), (None, 4));
    assert_eq!(titles(&store, &filter(Reach::All)), [note.title]);
    fs::remove_dir_all(&folder).expect("the folder goes");
}

#[test]
fn an_edit_of_an_older_revision_writes_nothing() {
    let folder = fresh("conflict");
    let mut mine = Store::write(&at(&folder)).expect("a store");
    let mut theirs = Store::write(&at(&folder)).expect("a second one");
    assert!(mine.changed().expect("a first look"));
    assert!(!mine.changed().expect("nothing since"));
    let id = mine.add("p", &draft("t", "one", &[], None), "user", NOW);
    let id = id.expect("a note").id;
    assert!(!mine.changed().expect("its own write"), "its own write");
    let edit = theirs.edit(id, Some(1), NOW, |draft| draft.body = "theirs".into());
    let Edited::Saved(theirs) = edit.expect("an edit") else {
        panic!("no conflict");
    };
    assert!(mine.changed().expect("another's write"));
    let edit = mine.edit(id, Some(1), NOW, |draft| draft.body = "mine".into());
    assert_eq!(edit.expect("an answer"), Edited::Conflict(theirs.clone()));
    assert_eq!(mine.get(id).expect("a read"), Some(theirs));
    fs::remove_dir_all(&folder).expect("the folder goes");
}

#[test]
fn writers_at_once_lose_nothing() {
    let folder = fresh("writers");
    let file = at(&folder);
    let write = |name: usize| {
        let file = file.clone();
        std::thread::spawn(move || {
            let mut store = Store::write(&file).expect("a store made at once");
            let title = format!("{name}");
            for at in 0..25 {
                let given = draft(&title, "", &["t"], None);
                let id = store.add("p", &given, "user", NOW + at).expect("a note").id;
                let edit = store.edit(id, Some(1), NOW, |draft| draft.body = "x".into());
                assert!(matches!(edit.expect("an edit"), Edited::Saved(_)));
            }
        })
    };
    let writers: Vec<_> = (0..4).map(write).collect();
    for writer in writers {
        writer.join().expect("a writer ends");
    }
    let store = Store::read(&file).expect("a read").expect("a store");
    let notes = store.list("p", &filter(Reach::All)).expect("a list");
    assert_eq!(notes.len(), 100);
    let whole = |note: &Note| store.get(note.id).expect("a read").expect("there");
    assert!(
        notes
            .iter()
            .map(whole)
            .all(|note| note.body == "x" && note.revision == 2)
    );
    let db = Connection::open(&file.path).expect("the file");
    let mode: String = db
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .expect("a mode");
    assert_eq!(mode, "delete");
    fs::remove_dir_all(&folder).expect("the folder goes");
}

#[test]
fn a_file_that_is_not_ours_stays_as_it_is() {
    let folder = fresh("foreign");
    let file = at(&folder);
    let refused = |word: &str| {
        let before = fs::read(&file.path).expect("the file");
        for error in [Store::read(&file).err(), Store::write(&file).err()] {
            let error = error.expect("a refusal").to_string();
            assert!(error.contains(word), "{error}");
        }
        assert_eq!(fs::read(&file.path).expect("the file"), before);
        fs::remove_file(&file.path).expect("the file goes");
    };
    fs::write(&file.path, "a letter, not a database\n".repeat(80)).expect("a file");
    refused("no SQLite database");
    let db = Connection::open(&file.path).expect("another's");
    db.execute_batch("CREATE TABLE theirs (x); INSERT INTO theirs VALUES (1);")
        .expect("a table");
    drop(db);
    refused("another program's");
    drop(Store::write(&file).expect("a store"));
    let db = Connection::open(&file.path).expect("ours");
    db.pragma_update(None, "user_version", 2)
        .expect("a newer one");
    drop(db);
    refused("version 2");
    fs::remove_dir_all(&folder).expect("the folder goes");
}

#[test]
fn a_named_database_out_of_reach_is_an_error_and_makes_nothing() {
    let folder = fresh("away");
    let file = at(&folder.join("share"));
    assert!(Store::read(&file).is_err_and(|error| error.to_string().contains("cannot be reached")));
    assert!(Store::write(&file).is_err());
    assert!(!folder.join("share").exists());
    let own = Database {
        named: false,
        ..file
    };
    assert!(Store::read(&own).expect("not made yet").is_none());
    let store = Store::write(&own).expect("the data folder is made");
    assert!(store.stands());
    fs::remove_file(&own.path).expect("the file goes");
    assert!(!store.stands(), "a file gone is not written to");
    fs::remove_dir_all(&folder).expect("the folder goes");
}

#[test]
fn a_note_deleted_over_thirty_days_ago_goes_at_the_next_write() {
    let folder = fresh("purge");
    let mut store = Store::write(&at(&folder)).expect("a store");
    let mut add = |title: &str| {
        let given = draft(title, "", &["tag"], None);
        store.add("p", &given, "user", NOW).expect("a note").id
    };
    let (old, young) = (add("old"), add("young"));
    store.remove(old, NOW).expect("a delete");
    store.remove(young, NOW + 1).expect("a delete");
    let given = draft("new", "", &[], None);
    store
        .add("p", &given, "user", NOW + store::KEPT)
        .expect("a note");
    assert!(
        store.get(old).expect("a read").is_some(),
        "30 days to the second"
    );
    store
        .add("p", &given, "user", NOW + store::KEPT + 1)
        .expect("a note");
    assert!(store.get(old).expect("a read").is_none());
    assert!(store.get(young).expect("a read").is_some());
    let db = Connection::open(at(&folder).path).expect("the file");
    let tags: i64 = db
        .query_row("SELECT count(*) FROM note_tags", [], |row| row.get(0))
        .expect("a count");
    assert_eq!(tags, 1, "its tags went with it");
    assert!(store.restore(old, NOW).is_err());
    fs::remove_dir_all(&folder).expect("the folder goes");
}

#[test]
fn filters_take_branch_tags_and_text_as_written() {
    let folder = fresh("filters");
    let mut store = Store::write(&at(&folder)).expect("a store");
    let notes = [
        draft("one", "100% done", &["Build", "한글"], Some("main")),
        draft("two", "snake_case", &["build"], Some("feat/x")),
        draft("three", "it's \"quoted\" \\ back", &[], None),
        draft("넷", "검색할 본문 ÉTÉ", &["한글"], Some("main")),
    ];
    for (at, note) in (0..).zip(&notes) {
        store.add("p", note, "user", NOW + at).expect("a note");
    }
    store
        .add("q", &notes[0], "user", NOW)
        .expect("another project's");
    let main = Reach::With(Some("main".into()));
    let reaches = [
        (main, vec!["넷", "three", "one"]),
        (Reach::With(None), vec!["three"]),
        (Reach::Branch("feat/x".into()), vec!["two"]),
        (Reach::Project, vec!["three"]),
        (Reach::All, vec!["넷", "three", "two", "one"]),
    ];
    for (reach, expected) in reaches {
        assert_eq!(
            titles(&store, &filter(reach.clone())),
            expected,
            "{reach:?}"
        );
    }
    let searches = [
        ("%", vec!["one"]),
        ("_", vec!["two"]),
        ("it's \"q", vec!["three"]),
        ("\\", vec!["three"]),
        ("본문", vec!["넷"]),
        ("été", vec!["넷"]),
        ("한글", vec!["넷", "one"]),
        ("BUILD", vec!["two", "one"]),
        ("' OR 1=1 --", vec![]),
    ];
    for (search, expected) in searches {
        let asked = Filter {
            search: search.into(),
            ..filter(Reach::All)
        };
        assert_eq!(titles(&store, &asked), expected, "{search}");
    }
    let tagged = |tags: &[&str]| Filter {
        tags: tags.iter().map(|tag| tag.to_string()).collect(),
        ..filter(Reach::All)
    };
    assert_eq!(titles(&store, &tagged(&["#BUILD"])), ["two", "one"]);
    assert_eq!(titles(&store, &tagged(&["build", "한글"])), ["one"]);
    assert_eq!(titles(&store, &tagged(&["%"])), [""; 0]);
    let search = Filter {
        search: "본문".into(),
        ..filter(Reach::All)
    };
    let found = store.list("p", &search).expect("a list");
    assert_eq!(
        found[0].body, "",
        "a list holds no body, a search's neither"
    );
    assert_eq!(found[0].tags, ["한글"]);
    fs::remove_dir_all(&folder).expect("the folder goes");
}
