use super::*;

fn commit(root: &Path, file: &str) {
    write(root, file, file);
    prepare(root, &["add", "."]);
    prepare(root, &["commit", "-q", "-m", file]);
}

/// A bare origin and a repository on `main` that names it.
fn pair(name: &str) -> (PathBuf, PathBuf) {
    let origin = folder(&format!("{name}-origin"));
    prepare(&origin, &["init", "-q", "--bare", "-b", "main"]);
    let root = repository(name);
    commit(&root, "a.txt");
    prepare(
        &root,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    (origin, root)
}

/// A clone of `origin` whose own config keeps the user's away.
fn clone(origin: &Path, name: &str) -> PathBuf {
    let root = folder(name);
    let (from, to) = (origin.to_str().unwrap(), root.to_str().unwrap());
    prepare(origin, &["clone", "-q", from, to]);
    for [key, value] in [
        ["user.name", "Ely"],
        ["user.email", "ely@example.com"],
        ["commit.gpgsign", "false"],
        ["core.hooksPath", "no-hooks"],
    ] {
        prepare(&root, &["config", key, value]);
    }
    root
}

#[test]
fn a_branch_without_upstream_publishes_to_origin() {
    let (_, root) = pair("remote-publish");
    let before = read(&root);
    assert_eq!((before.upstream, before.ahead, before.behind), (None, 0, 0));
    assert!(has_origin(&root).unwrap());
    assert!(push(&root).is_err(), "no upstream to push to");
    publish(&root, "main").unwrap();
    let after = read(&root);
    assert_eq!(after.upstream.as_deref(), Some("origin/main"));
    commit(&root, "b.txt");
    assert_eq!(read(&root).ahead, 1);
    push(&root).unwrap();
    assert_eq!(read(&root).ahead, 0);
    assert!(!has_origin(&repository("remote-none")).unwrap());
}

#[test]
fn fetch_counts_behind_and_pull_fast_forwards() {
    let (origin, root) = pair("remote-pull");
    publish(&root, "main").unwrap();
    let other = clone(&origin, "remote-pull-clone");
    commit(&root, "b.txt");
    push(&root).unwrap();
    fetch(&other).unwrap();
    assert_eq!(read(&other).behind, 1);
    pull(&other).unwrap();
    let pulled = read(&other);
    assert_eq!((pulled.ahead, pulled.behind), (0, 0));
    assert!(other.join("b.txt").exists());
}

#[test]
fn a_diverged_pull_fails_and_says_so() {
    let (origin, root) = pair("remote-diverge");
    publish(&root, "main").unwrap();
    let other = clone(&origin, "remote-diverge-clone");
    commit(&root, "b.txt");
    push(&root).unwrap();
    commit(&other, "c.txt");
    fetch(&other).unwrap();
    let apart = read(&other);
    assert_eq!((apart.ahead, apart.behind), (1, 1));
    let said = format!("{:#}", pull(&other).unwrap_err());
    assert_eq!(failure("et.git.pull_failed", &said), "et.git.pull_diverged");
}

#[test]
fn a_failure_is_named_by_git_s_words() {
    let failed = "et.git.push_failed";
    for said in [
        "fatal: Authentication failed for 'https://example.com/r.git/'",
        "fatal: could not read Username for 'https://example.com': terminal prompts disabled",
        "git@example.com: Permission denied (publickey).",
        "Host key verification failed.",
    ] {
        assert_eq!(failure(failed, said), "et.git.auth_failed", "{said}");
    }
    let diverged = "hint: Diverging branches can't be fast-forwarded\nfatal: Not possible to fast-forward, aborting.";
    assert_eq!(failure(failed, diverged), "et.git.pull_diverged");
    let rejected = "! [rejected] main -> main (fetch first)";
    assert_eq!(failure(failed, rejected), failed);
}
