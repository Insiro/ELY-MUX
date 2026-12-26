use super::*;

#[test]
fn every_form_of_a_url_names_one_project() {
    let forms = [
        "https://github.com/Owner/Repo.git",
        "https://github.com/Owner/Repo",
        "https://GitHub.com/Owner/Repo/",
        "https://user@github.com/Owner/Repo.git",
        "https://user:hunter2@github.com/Owner/Repo.git",
        "https://user:hun@ter2@github.com/Owner/Repo.git",
        "https://github.com:443/Owner/Repo.git?token=hunter2#hunter2",
        "ssh://git@github.com:22/Owner/Repo.git",
        "git@github.com:Owner/Repo.git",
        "github.com:Owner/Repo",
        "git@github.com:/Owner/Repo.git",
        "git://github.com/Owner/Repo.git",
    ];
    for form in forms {
        let key = scope::origin_key(form);
        assert_eq!(key.as_deref(), Some("github.com/Owner/Repo"), "{form}");
    }
    let deep = scope::origin_key("ssh://git@[::1]:2222/a/b/c.git");
    assert_eq!(deep.as_deref(), Some("::1/a/b/c"));
    for local in [
        "/srv/repo.git",
        "../repo.git",
        "./a:b",
        "file:///srv/repo.git",
        r"C:\repo",
        "C:/repo",
        "https://user:hunter2@github.com",
        "",
    ] {
        assert_eq!(scope::origin_key(local), None, "{local}");
    }
}

#[test]
fn worktrees_share_a_project_and_each_has_its_branch() {
    let root = fresh("worktrees");
    let (main, other) = (root.join("main 한글"), root.join("other"));
    fs::create_dir_all(main.join("deep/er")).expect("folders");
    git(&main, &["init", "-q", "-b", "trunk"]);
    let unborn = scope::of(&main, None).expect("before the first commit");
    let project = format!("path:{}", main.display());
    assert_eq!(unborn.project, project);
    assert_eq!(unborn.branch.as_deref(), Some("trunk"));
    assert_eq!(unborn.former, None);
    git(&main, &["commit", "-q", "--allow-empty", "-m", "one"]);
    let path = other.to_str().expect("UTF-8");
    git(
        &main,
        &["worktree", "add", "-q", "-b", "feature/한글", path],
    );
    let there = scope::of(&other, None).expect("a worktree");
    assert_eq!(there.project, project);
    assert_eq!(there.branch.as_deref(), Some("feature/한글"));
    let deep = scope::of(&main.join("deep/er"), None).expect("a folder inside");
    assert_eq!(deep, unborn);
    git(&other, &["checkout", "-q", "--detach"]);
    assert_eq!(scope::of(&other, None).expect("detached").branch, None);
    git(
        &main,
        &["remote", "add", "origin", "https://u:p@h.io/o/r.git"],
    );
    let named = scope::of(&other, None).expect("with an origin");
    assert_eq!(named.project, "h.io/o/r");
    assert_eq!(named.former, Some(project));
    fs::remove_dir_all(&root).expect("the folder goes");
}

#[test]
fn outside_git_the_tab_s_home_stands_for_the_folders_under_it() {
    let root = fresh("plain");
    let (home, away) = (root.join("home"), root.join("homely"));
    fs::create_dir_all(home.join("sub")).expect("folders");
    fs::create_dir_all(&away).expect("folders");
    let key = |path: &Path| format!("path:{}", path.display());
    let of = |folder: &Path, home: Option<&Path>| scope::of(folder, home).expect("a scope");
    let under = of(&home.join("sub"), Some(&home));
    assert_eq!((under.project, under.branch), (key(&home), None));
    assert_eq!(of(&home.join("sub"), None).project, key(&home.join("sub")));
    assert_eq!(of(&away, Some(&home)).project, key(&away));
    assert_eq!(of(&away, Some(&root.join("gone"))).project, key(&away));
    fs::remove_dir_all(&root).expect("the folder goes");
}

#[test]
fn a_repository_that_gains_an_origin_takes_its_notes_along() {
    let root = fresh("origin");
    git(&root, &["init", "-q", "-b", "main"]);
    let file = Database {
        path: root.join("n.db"),
        named: false,
    };
    let mut store = Store::write(&file).expect("a store");
    let before = scope::of(&root, None).expect("a scope");
    let draft = Draft {
        title: "early".into(),
        ..Draft::default()
    };
    let kept = store
        .add(&before.project, &draft, "user", 1)
        .expect("a note");
    let other = store.add("path:/else", &draft, "user", 1).expect("a note");
    git(&root, &["remote", "add", "origin", "git@h.io:o/r.git"]);
    let after = scope::of(&root, None).expect("a scope");
    let after = after.within(&file).expect("the data folder's own");
    assert_eq!(store.count(&after).expect("a count"), 1);
    store.adopt(&after, 2).expect("a move");
    let project = |store: &Store, id| store.get(id).expect("a read").expect("there").project;
    assert_eq!(project(&store, kept.id), "h.io/o/r");
    assert_eq!(project(&store, other.id), "path:/else");
    crate::testlog::init();
    store
        .add(&before.project, &draft, "user", 3)
        .expect("a note");
    store.adopt(&after, 3).expect("a move");
    let line = format!("notes: 1 notes of {} move to h.io/o/r", before.project);
    assert!(crate::testlog::logged(&line));
    fs::remove_dir_all(&root).expect("the folder goes");
}

#[test]
fn a_machine_s_id_is_one_whoever_asks_first() {
    let root = fresh("first");
    let folder = root.join("data");
    let gate = std::sync::Barrier::new(16);
    let ids: Vec<String> = std::thread::scope(|all| {
        let ask = || {
            gate.wait();
            scope::machine(&folder).expect("an id")
        };
        let asked: Vec<_> = (0..16).map(|_| all.spawn(ask)).collect();
        asked
            .into_iter()
            .map(|one| one.join().expect("an answer"))
            .collect()
    });
    assert!(ids.iter().all(|id| *id == ids[0]), "{ids:?}");
    let left = fs::read_dir(&folder).expect("the folder").count();
    assert_eq!(left, 1, "only machine-id stays");
    fs::remove_dir_all(&root).expect("the folder goes");
}

#[test]
fn a_shared_database_keeps_each_machine_s_folders_apart_and_moves_no_notes() {
    let root = fresh("machines");
    let here = scope::machine(&root.join("data")).expect("an id");
    assert_eq!(scope::machine(&root.join("data")).expect("kept"), here);
    let there = scope::machine(&root.join("theirs")).expect("another's");
    assert_ne!(here, there);
    let of = |project: &str, machine: &str| {
        let scope = Scope {
            project: project.into(),
            former: Some("path:/work".into()),
            branch: None,
        };
        scope.apart(|| Ok(machine.into())).expect("a scope")
    };
    let (mine, theirs) = (of("path:/work", &here), of("path:/work", &there));
    assert_eq!(mine.project, format!("path:{here}:/work"));
    assert_ne!(mine.project, theirs.project);
    let file = database(root.join("n.db").to_str().expect("UTF-8")).expect("a path");
    let mut store = Store::write(&file).expect("a store");
    let added = store.add(&theirs.project, &Draft::default(), "user", 1);
    let id = added.expect("another's note").id;
    let origin = of("h.io/o/r", &here);
    assert_eq!(
        (origin.project.as_str(), &origin.former),
        ("h.io/o/r", &None)
    );
    store.adopt(&origin, 2).expect("nothing moves");
    let kept = store.get(id).expect("a read").expect("there");
    assert_eq!(kept.project, theirs.project);
    fs::remove_dir_all(&root).expect("the folder goes");
}
