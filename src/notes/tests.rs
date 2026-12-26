use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use super::*;

mod desks;
mod scopes;
mod stores;

/// A fresh folder under the temp dir, its links followed.
fn fresh(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("ely-notes-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).expect("a test folder");
    crate::git::resolved(&folder).expect("its path")
}

fn git(folder: &Path, args: &[&str]) {
    let done = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(["-c", "user.name=Ely", "-c", "user.email=ely@example.com"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=none"])
        .args(args)
        .output()
        .expect("git runs");
    let error = String::from_utf8_lossy(&done.stderr);
    assert!(done.status.success(), "git {args:?}: {error}");
}

#[test]
fn settings_name_the_database_and_older_files_read_as_before() {
    let folder = fresh("settings");
    let file = folder.join("settings.json");
    let own = database("").expect("the data folder's");
    assert!(!own.named && own.path.ends_with("notes.db"));
    assert_eq!(database_in(&file).expect("no file"), own);
    fs::write(&file, r#"{"theme":"x","from_a_newer_build":1}"#).expect("a file");
    assert_eq!(database_in(&file).expect("no key"), own);
    let shared = folder.join("공유 notes.db");
    let mut settings = crate::settings::Settings::default();
    let old = serde_json::to_string(&settings).expect("text");
    assert!(!old.contains("notes_db"), "an older build refuses the key");
    let read: crate::settings::Settings = serde_json::from_str(&old).expect("an older file");
    assert_eq!(read, settings);
    settings.notes_db = shared.to_str().expect("UTF-8").into();
    let text = serde_json::to_string(&settings).expect("text");
    fs::write(&file, &text).expect("a file");
    let named = database_in(&file).expect("a name");
    assert_eq!((named.path, named.named), (shared, true));
    let read: crate::settings::Settings = serde_json::from_str(&text).expect("a file of ours");
    assert_eq!(read, settings);
    settings
        .found(&Default::default())
        .expect("its folder exists");
    settings.notes_db = folder.join("gone/notes.db").display().to_string();
    let error = settings.found(&Default::default()).expect_err("no folder");
    assert!(error.to_string().contains("no folder"), "{error:#}");
    settings.notes_db = "notes.db".into();
    assert!(settings.validate().is_err(), "a relative path");
    fs::remove_dir_all(&folder).expect("the folder goes");
}
