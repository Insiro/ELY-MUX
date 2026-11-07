use super::*;

fn commit(root: &Path, file: &str, text: &str) {
    write(root, file, text);
    prepare(root, &["add", "."]);
    prepare(root, &["commit", "-q", "-m", file]);
}

/// `main` with `a.txt`, and `feat` from it.
fn forked(name: &str) -> PathBuf {
    let root = repository(name);
    commit(&root, "a.txt", "one\n");
    prepare(&root, &["branch", "feat"]);
    root
}

fn head(root: &Path) -> String {
    let out = run(root, &["rev-parse", "HEAD"], &[]).unwrap();
    String::from_utf8(out).unwrap().trim().to_string()
}

#[test]
fn a_clean_merge_fast_forwards_or_commits() {
    let root = forked("merge-clean");
    prepare(&root, &["switch", "-q", "feat"]);
    commit(&root, "b.txt", "b\n");
    let feat = head(&root);
    prepare(&root, &["switch", "-q", "main"]);
    assert!(!merge(&root, "feat").unwrap(), "no conflict");
    assert_eq!(head(&root), feat, "a fast-forward");
    commit(&root, "c.txt", "c\n");
    prepare(&root, &["switch", "-q", "feat"]);
    commit(&root, "d.txt", "d\n");
    prepare(&root, &["switch", "-q", "main"]);
    assert!(!merge(&root, "feat").unwrap());
    assert_eq!(last_message(&root).unwrap(), "Merge branch 'feat'");
    assert_eq!(merging(&root).unwrap(), None);
    assert!(merge(&root, "nothing").is_err(), "a real failure");
}

/// A merge of `feat` stopped on `a.txt`.
fn conflicted(name: &str) -> PathBuf {
    let root = forked(name);
    commit(&root, "a.txt", "main\n");
    prepare(&root, &["switch", "-q", "feat"]);
    commit(&root, "a.txt", "feat\n");
    prepare(&root, &["switch", "-q", "main"]);
    assert!(merge(&root, "feat").unwrap(), "stopped on conflicts");
    root
}

#[test]
fn a_conflict_waits_and_an_abort_restores() {
    let root = conflicted("merge-abort");
    let repo = read(&root);
    assert_eq!(repo.conflicted, [change("a.txt", GitStatus::Conflicted)]);
    let waiting = merging(&root).unwrap().expect("a merge waits");
    assert_eq!(waiting.name, "feat");
    assert_eq!(waiting.subject, "Merge branch 'feat'");
    let marked = with_markers(&root, &["a.txt".into(), "gone.txt".into()]).unwrap();
    assert_eq!(marked, [PathBuf::from("a.txt")]);
    abort_merge(&root).unwrap();
    assert_eq!(merging(&root).unwrap(), None);
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "main\n");
    assert!(read(&root).conflicted.is_empty());
}

#[test]
fn a_resolved_conflict_staged_concludes_with_git_s_message() {
    let root = conflicted("merge-conclude");
    write(&root, "a.txt", "both\n");
    assert!(with_markers(&root, &["a.txt".into()]).unwrap().is_empty());
    stage(&root, &[change("a.txt", GitStatus::Conflicted)]).unwrap();
    assert!(read(&root).conflicted.is_empty());
    conclude(&root).unwrap();
    assert_eq!(merging(&root).unwrap(), None);
    assert!(
        last_message(&root)
            .unwrap()
            .starts_with("Merge branch 'feat'")
    );
    assert!(read(&root).staged.is_empty());
}

#[test]
fn a_merge_over_changes_is_refused_by_git_too() {
    let root = forked("merge-dirty");
    prepare(&root, &["switch", "-q", "feat"]);
    commit(&root, "a.txt", "feat\n");
    prepare(&root, &["switch", "-q", "main"]);
    write(&root, "a.txt", "local\n");
    assert!(merge(&root, "feat").is_err(), "git refuses to overwrite");
    assert_eq!(merging(&root).unwrap(), None);
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "local\n");
}
