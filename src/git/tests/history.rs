use super::*;

fn commit(root: &Path, file: &str, message: &str) {
    write(root, file, file);
    prepare(root, &["add", "."]);
    prepare(root, &["commit", "-q", "-m", message]);
}

#[test]
fn an_undo_keeps_the_changes_staged_and_gives_the_message() {
    let root = repository("hist-undo");
    commit(&root, "a.txt", "one");
    assert!(!head_state(&root).unwrap().0, "a root commit has no parent");
    commit(&root, "b.txt", "two\n\nwhy it changed");
    assert!(head_state(&root).unwrap().0);
    assert_eq!(last_message(&root).unwrap(), "two\n\nwhy it changed");
    let undone = undo(&root).unwrap();
    assert_eq!(
        split_message(&undone),
        ("two".into(), "why it changed".into())
    );
    let repo = read(&root);
    assert_eq!(repo.staged, [change("b.txt", GitStatus::Added)]);
    assert_eq!(last_message(&root).unwrap(), "one");
    assert!(undo(&root).is_err(), "a root commit has nothing under it");
}

#[test]
fn a_commit_a_remote_branch_holds_reads_as_pushed() {
    let origin = folder("hist-origin");
    prepare(&origin, &["init", "-q", "--bare", "-b", "main"]);
    let root = repository("hist-pushed");
    commit(&root, "a.txt", "one");
    prepare(
        &root,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    assert!(!pushed(&root).unwrap());
    prepare(&root, &["push", "-q", "origin", "main"]);
    assert!(pushed(&root).unwrap());
    commit(&root, "b.txt", "two");
    assert!(
        !pushed(&root).unwrap(),
        "a commit after the push is not pushed"
    );
    assert_eq!(split_message("one"), ("one".into(), String::new()));
}

#[test]
fn a_plain_folder_reads_as_a_repository_once_git_init_ran() {
    let root = folder("hist-init");
    write(&root, "a.txt", "one");
    assert!(panel::load(&root, 50).unwrap().is_none());
    assert_eq!(worktrees(&root).unwrap(), None);
    prepare(&root, &["init", "-q", "-b", "main"]);
    let (repo, commits, _) = panel::load(&root, 50).unwrap().expect("a repository");
    assert_eq!(repo.branch.as_deref(), Some("main"));
    assert_eq!(repo.untracked, [change("a.txt", GitStatus::Untracked)]);
    assert!(commits.is_empty(), "no commit yet");
    assert_eq!(worktrees(&root).unwrap().expect("worktrees").len(), 1);
}
