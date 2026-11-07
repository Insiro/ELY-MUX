use super::*;

fn commit(root: &Path, file: &str) {
    write(root, file, file);
    prepare(root, &["add", "."]);
    prepare(root, &["commit", "-q", "-m", file]);
}

/// A repository with one commit whose `main` tracks a bare origin, and `feat` beside it.
fn tracked(name: &str) -> PathBuf {
    let origin = folder(&format!("{name}-origin"));
    prepare(&origin, &["init", "-q", "--bare", "-b", "main"]);
    let root = repository(name);
    commit(&root, "a.txt");
    let origin = origin.to_str().unwrap();
    prepare(&root, &["remote", "add", "origin", origin]);
    prepare(&root, &["push", "-q", "-u", "origin", "main"]);
    prepare(&root, &["branch", "feat"]);
    root
}

fn names(root: &Path) -> Vec<(String, bool, bool, usize)> {
    let listed = branches(root).unwrap().into_iter();
    let named =
        |b: ely_gpui_component::git::Branch| (b.name.to_string(), b.remote, b.current, b.ahead);
    listed.map(named).collect()
}

#[test]
fn local_and_remote_branches_list_with_their_distance() {
    let root = tracked("br-list");
    commit(&root, "b.txt");
    let expected = [
        ("feat".to_string(), false, false, 0),
        ("main".to_string(), false, true, 1),
        ("origin/main".to_string(), true, false, 0),
    ];
    assert_eq!(names(&root), expected);
    let first = &branches(&root).unwrap()[1];
    assert_eq!(first.subject.as_ref(), "b.txt");
}

#[test]
fn a_switch_and_a_new_branch_check_out() {
    let root = tracked("br-switch");
    switch(&root, "feat").unwrap();
    assert_eq!(read(&root).branch.as_deref(), Some("feat"));
    create(&root, "topic/one").unwrap();
    assert_eq!(read(&root).branch.as_deref(), Some("topic/one"));
    let taken = create(&root, "feat").unwrap_err();
    assert!(format!("{taken:#}").contains("exists"));
    for bad in ["bad..name", "-x", "a b", "end/", "HEAD"] {
        let refused = create(&root, bad).unwrap_err();
        let refused = refused
            .downcast_ref::<Refused>()
            .expect("refused before git");
        assert_eq!(refused.key(), "et.git.bad_branch", "{bad}");
    }
}

#[test]
fn a_remote_branch_switches_to_a_local_one_that_tracks_it() {
    let root = tracked("br-track");
    prepare(&root, &["push", "-q", "origin", "feat:shared"]);
    prepare(&root, &["fetch", "-q", "origin"]);
    track_remote(&root, "origin/shared").unwrap();
    let repo = read(&root);
    assert_eq!(repo.branch.as_deref(), Some("shared"));
    assert_eq!(repo.upstream.as_deref(), Some("origin/shared"));
    // A local branch of that name exists now, so the same pick switches to it.
    switch(&root, "main").unwrap();
    track_remote(&root, "origin/shared").unwrap();
    assert_eq!(read(&root).branch.as_deref(), Some("shared"));
}

#[test]
fn a_branch_another_worktree_holds_is_refused_naming_it() {
    let root = tracked("br-held");
    let linked = root.with_file_name(format!("br-held-linked-{}", std::process::id()));
    let _ = fs::remove_dir_all(&linked);
    prepare(
        &root,
        &["worktree", "add", "-q", linked.to_str().unwrap(), "feat"],
    );
    let error = switch(&root, "feat").unwrap_err();
    let refused = error.downcast_ref::<Refused>().expect("refused before git");
    assert_eq!(refused.key(), "et.git.branch_in_worktree");
    let Refused::Held(_, path) = refused else {
        panic!("held, not {refused:?}");
    };
    assert_eq!(path.canonicalize().unwrap(), linked.canonicalize().unwrap());
    assert_eq!(read(&root).branch.as_deref(), Some("main"));
    fs::remove_dir_all(&linked).unwrap();
}
