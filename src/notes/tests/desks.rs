use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use super::*;
use crate::notes::desk::{Desk, Held, Job, rebase, settle_in};

fn desk(folder: &Path) -> Arc<Desk> {
    Arc::new(Desk::new(folder.join("n.db").display().to_string()))
}

fn job(desk: &Arc<Desk>, held: &Arc<Mutex<Held>>, body: &str, serial: u64) -> Job {
    Job {
        desk: desk.clone(),
        held: held.clone(),
        project: "p".into(),
        draft: Draft {
            title: "t".into(),
            body: body.into(),
            ..Draft::default()
        },
        serial,
    }
}

fn saved(job: &Job) -> Note {
    match job.run().expect("a save") {
        Some(Edited::Saved(note)) => note,
        other => panic!("not saved: {other:?}"),
    }
}

/// The bodies of the project's notes, deleted ones or the others.
fn bodies(desk: &Desk, deleted: bool) -> Vec<String> {
    let filter = Filter {
        reach: Reach::All,
        tags: Vec::new(),
        search: String::new(),
        deleted,
    };
    let listed = desk.read(|store| {
        let notes = store.list("p", &filter)?;
        let whole = |note: Note| Ok(store.get(note.id)?.expect("there").body);
        notes.into_iter().map(whole).collect()
    });
    let mut bodies: Vec<String> = listed.expect("a list").unwrap_or_default();
    bodies.sort();
    bodies
}

#[test]
fn an_open_note_is_added_once_and_a_late_draft_never_goes_over_a_newer() {
    let folder = fresh("desk-order");
    let desk = desk(&folder);
    assert!(desk.read(|_| Ok(())).expect("nothing yet").is_none());
    let held = Arc::new(Mutex::new(Held::new(None)));
    let first = saved(&job(&desk, &held, "one", 1));
    let second = saved(&job(&desk, &held, "three", 3));
    assert_eq!((second.id, second.revision), (first.id, 2));
    let late = job(&desk, &held, "two", 2).run().expect("no failure");
    assert_eq!(late, None);
    assert_eq!(bodies(&desk, false), ["three"]);
    fs::remove_dir_all(&folder).expect("the folder goes");
}

#[test]
fn a_draft_met_by_another_s_change_waits_and_the_quit_keeps_both_once() {
    let folder = fresh("desk-conflict");
    let (desk, other) = (desk(&folder), desk(&folder));
    let held = Arc::new(Mutex::new(Held::new(None)));
    let note = saved(&job(&desk, &held, "one", 1));
    let theirs = other.write(|store| {
        let theirs = |draft: &mut Draft| draft.body = "theirs".into();
        store.edit(note.id, None, note.updated, theirs)
    });
    let Ok(Edited::Saved(theirs)) = theirs else {
        panic!("another writes")
    };
    let mine = job(&desk, &held, "mine", 2);
    let met = mine.run().expect("no failure");
    assert_eq!(met, Some(Edited::Conflict(theirs.clone())));
    assert_eq!(bodies(&desk, false), ["theirs"]);
    // The window's close, then the app's quit.
    mine.last().expect("the draft is kept");
    mine.last().expect("and only once");
    assert_eq!(bodies(&desk, false), ["mine", "theirs"]);
    // Keep mine: the draft goes over what the other wrote.
    rebase(&held, theirs);
    let kept = saved(&job(&desk, &held, "kept", 3));
    assert_eq!((kept.id, kept.body.as_str()), (note.id, "kept"));
    fs::remove_dir_all(&folder).expect("the folder goes");
}

#[test]
fn a_deleted_note_keeps_its_last_draft_and_a_kept_draft_brings_one_back() {
    let folder = fresh("desk-remove");
    let desk = desk(&folder);
    let held = Arc::new(Mutex::new(Held::new(None)));
    let note = saved(&job(&desk, &held, "one", 1));
    let gone = job(&desk, &held, "two", 2).remove(true).expect("it goes");
    assert_eq!(gone, None);
    assert!(bodies(&desk, false).is_empty());
    assert_eq!(bodies(&desk, true), ["two"]);
    let back = saved(&job(&desk, &held, "three", 3));
    assert_eq!((back.id, back.deleted), (note.id, None));
    assert_eq!(bodies(&desk, false), ["three"]);
    fs::remove_dir_all(&folder).expect("the folder goes");
}

#[test]
fn a_deleted_note_another_brought_back_and_changed_is_a_conflict() {
    let folder = fresh("desk-back");
    let (desk, other) = (desk(&folder), desk(&folder));
    let held = Arc::new(Mutex::new(Held::new(None)));
    let note = saved(&job(&desk, &held, "one", 1));
    job(&desk, &held, "one", 2).remove(false).expect("it goes");
    let theirs = other.write(|store| {
        store.restore(note.id, note.updated)?;
        let theirs = |draft: &mut Draft| draft.body = "theirs".into();
        store.edit(note.id, None, note.updated, theirs)
    });
    let Ok(Edited::Saved(theirs)) = theirs else {
        panic!("another writes")
    };
    let met = job(&desk, &held, "mine", 3).run().expect("no failure");
    assert_eq!(met, Some(Edited::Conflict(theirs)));
    assert_eq!(bodies(&desk, false), ["theirs"]);
    fs::remove_dir_all(&folder).expect("the folder goes");
}

#[test]
fn a_draft_whose_note_is_gone_for_good_is_a_new_note() {
    let folder = fresh("desk-gone");
    let desk = desk(&folder);
    let held = Arc::new(Mutex::new(Held::new(None)));
    let note = saved(&job(&desk, &held, "one", 1));
    let db = rusqlite::Connection::open(folder.join("n.db")).expect("the file");
    db.execute("DELETE FROM notes", []).expect("a purge");
    let left = settle_in(
        &folder,
        Duration::from_secs(20),
        vec![job(&desk, &held, "two", 2)],
    );
    assert!(left.is_empty(), "the database took it");
    assert_eq!(bodies(&desk, false), ["two"]);
    let kept = desk.read(|store| store.get(note.id)).expect("a read");
    assert_eq!(kept.flatten(), None, "under an id of its own");
    fs::remove_dir_all(&folder).expect("the folder goes");
}

#[test]
fn a_draft_the_database_does_not_take_lies_in_a_file_and_the_quit_waits_no_longer() {
    let folder = fresh("desk-aside");
    let (away, slow) = (desk(&folder.join("away")), desk(&folder));
    let held = || Arc::new(Mutex::new(Held::new(None)));
    saved(&job(&slow, &held(), "there", 1));
    let db = rusqlite::Connection::open(folder.join("n.db")).expect("the file");
    db.execute_batch("BEGIN IMMEDIATE").expect("another writes");
    let jobs = vec![
        job(&away, &held(), "out of reach", 1),
        job(&slow, &held(), "locked", 1),
        job(&slow, &held(), "locked too", 1),
    ];
    crate::testlog::init();
    let begun = std::time::Instant::now();
    let files = settle_in(&folder.join("data"), Duration::from_millis(300), jobs);
    assert!(begun.elapsed() < Duration::from_secs(3), "all in one wait");
    let texts: Vec<String> = files
        .iter()
        .map(|file| fs::read_to_string(file).expect("a draft"))
        .collect();
    assert_eq!(texts.len(), 3, "{files:?}");
    for (text, body) in texts.iter().zip(["out of reach", "locked", "locked too"]) {
        assert!(text.starts_with("# t\n") && text.contains(body), "{text}");
    }
    #[cfg(unix)]
    for file in &files {
        let mode = std::os::unix::fs::PermissionsExt::mode(&file.metadata().unwrap().permissions());
        assert_eq!(mode & 0o777, 0o600);
    }
    // Still locked, so the late writer puts nothing in the folder that goes.
    fs::remove_dir_all(&folder).expect("the folder goes");
    drop(db);
}

#[test]
fn another_s_writes_tell_a_change_and_ones_own_do_not() {
    let folder = fresh("desk-changed");
    let (desk, other) = (desk(&folder), desk(&folder));
    assert!(!desk.changed().expect("nothing yet"));
    let draft = Draft::default();
    let add = |desk: &Desk| desk.write(|store| store.add("p", &draft, "user", 1_800_000_000));
    add(&other).expect("a note");
    assert!(desk.changed().expect("a first look"));
    assert!(!desk.changed().expect("nothing since"));
    add(&desk).expect("a note of its own");
    assert!(!desk.changed().expect("nothing of another's"));
    add(&other).expect("a note");
    assert!(desk.changed().expect("another's"));
    fs::remove_dir_all(&folder).expect("the folder goes");
}

#[test]
fn a_shared_database_out_of_reach_fails_and_opens_once_it_is_back() {
    let folder = fresh("desk-share");
    let share = folder.join("share");
    let named = share.join("n.db").display().to_string();
    let desk = Desk::new(named);
    assert!(desk.changed().is_err(), "no folder, and no other database");
    fs::create_dir(&share).expect("the share");
    assert!(!desk.changed().expect("no notes yet"));
    fs::write(share.join("n.db"), "not a database, but some text").expect("a file");
    assert!(desk.changed().is_err());
    let kept = fs::read_to_string(share.join("n.db")).expect("the file");
    assert_eq!(kept, "not a database, but some text");
    fs::remove_dir_all(&folder).expect("the folder goes");
}
