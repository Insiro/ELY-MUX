use super::*;

fn commit(root: &Path, file: &str, text: &str) {
    write(root, file, text);
    prepare(root, &["add", "-A"]);
    prepare(root, &["commit", "-q", "-m", file]);
}

/// The newest commits' ids and first parents, newest first.
fn listed(root: &Path, count: usize) -> Vec<(String, Option<String>)> {
    let commits = log(root, count).unwrap().into_iter();
    let first = |c: Commit| (c.id.to_string(), c.parents.first().map(|p| p.to_string()));
    commits.map(first).collect()
}

fn named(changes: &[Change]) -> Vec<(String, Option<String>, GitStatus)> {
    let shown = |c: &Change| {
        let from = c.from.as_ref().map(|from| from.display().to_string());
        (c.path.display().to_string(), from, c.status)
    };
    changes.iter().map(shown).collect()
}

#[test]
fn the_log_pages_by_count() {
    let root = repository("commits-page");
    for n in 0..7 {
        commit(&root, &format!("f{n}.txt"), "x\n");
    }
    assert_eq!(log(&root, 5).unwrap().len(), 5);
    assert_eq!(
        log(&root, 10).unwrap().len(),
        7,
        "the whole history, short of the count"
    );
}

#[test]
fn a_commit_s_files_read_against_its_first_parent_or_none() {
    let root = repository("commits-files");
    commit(&root, "a.txt", "one\ntwo\nthree\nfour\n");
    let root_commit = listed(&root, 1).remove(0);
    let files = commit_files(&root, &root_commit.0, None).unwrap();
    assert_eq!(named(&files), [("a.txt".into(), None, GitStatus::Added)]);
    prepare(&root, &["mv", "a.txt", "b.txt"]);
    write(&root, "c.txt", "c\n");
    prepare(&root, &["add", "-A"]);
    prepare(&root, &["commit", "-q", "-m", "move"]);
    let (id, parent) = listed(&root, 1).remove(0);
    let files = commit_files(&root, &id, parent.as_deref()).unwrap();
    let expected = [
        ("b.txt".into(), Some("a.txt".into()), GitStatus::Renamed),
        ("c.txt".into(), None, GitStatus::Added),
    ];
    assert_eq!(named(&files), expected);
    let renamed = &files[0];
    let lines = commit_diff(&root, &id, parent.as_deref(), renamed).unwrap();
    assert_eq!(lines, Some(Vec::new()), "a pure rename changes no line");
    let added = commit_diff(&root, &id, parent.as_deref(), &files[1]).unwrap();
    let Some([Stretch::Hunk { lines, .. }]) = added.as_deref() else {
        panic!("one hunk, not {added:?}");
    };
    assert_eq!(lines[0].text.as_ref(), "c");
    let first = commit_diff(
        &root,
        &root_commit.0,
        None,
        &change("a.txt", GitStatus::Added),
    );
    assert!(first.unwrap().is_some_and(|stretches| stretches.len() == 1));
}

#[test]
fn a_merge_s_files_are_what_it_brought_to_its_first_parent() {
    let root = repository("commits-merge");
    commit(&root, "a.txt", "a\n");
    prepare(&root, &["branch", "feat"]);
    commit(&root, "main.txt", "m\n");
    prepare(&root, &["switch", "-q", "feat"]);
    commit(&root, "feat.txt", "f\n");
    prepare(&root, &["switch", "-q", "main"]);
    prepare(&root, &["merge", "-q", "--no-edit", "feat"]);
    let (id, parent) = listed(&root, 1).remove(0);
    let files = commit_files(&root, &id, parent.as_deref()).unwrap();
    assert_eq!(named(&files), [("feat.txt".into(), None, GitStatus::Added)]);
}
