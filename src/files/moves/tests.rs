use super::*;

/// A fresh tree under the temp dir, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("elyterminal-move-{name}-{}", std::process::id()));
        if dir.exists() {
            fs::remove_dir_all(&dir).expect("a stale test folder goes");
        }
        let root = dir.join("root");
        fs::create_dir_all(root.join("a/deep")).unwrap();
        fs::create_dir_all(root.join("b")).unwrap();
        fs::write(root.join("a/f.txt"), "f").unwrap();
        fs::write(root.join("b/f.txt"), "other").unwrap();
        fs::write(root.join("g.txt"), "g").unwrap();
        Self(dir)
    }

    fn root(&self) -> PathBuf {
        self.0.join("root")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn planned(root: &Path, from: &Path, into: &Path) -> Moving {
    plan(root, from, into)
        .expect("not refused")
        .expect("a move")
}

#[test]
fn a_drop_lands_inside_a_folder_else_beside_its_target() {
    let root = Path::new("/r");
    let a = root.join("a");
    assert_eq!(landing(&a, true, DropAt::Inside), Some(a.clone()));
    assert_eq!(landing(&a, true, DropAt::Before), Some(root.to_path_buf()));
    assert_eq!(landing(&a, true, DropAt::After), Some(root.to_path_buf()));
    let f = a.join("f.txt");
    assert_eq!(landing(&f, false, DropAt::Inside), Some(a.clone()));
    assert_eq!(landing(&f, false, DropAt::After), Some(a));
}

#[test]
fn a_move_is_planned_checked_and_done() {
    let scratch = Scratch::new("planned");
    let root = scratch.root();
    let from = root.join("g.txt");
    let moving = planned(&root, &from, &root.join("a"));
    assert_eq!(moving.to, root.join("a/g.txt"));
    assert_eq!(check(&moving).expect("checked"), None);
    perform(&moving).expect("renamed");
    assert!(!from.exists());
    assert_eq!(fs::read_to_string(root.join("a/g.txt")).unwrap(), "g");
    let folder = planned(&root, &root.join("a"), &root.join("b"));
    perform(&folder).expect("renamed");
    assert!(root.join("b/a/deep").is_dir());
}

#[test]
fn the_root_and_a_node_in_its_own_folder_stay() {
    let root = Path::new("/r");
    assert_eq!(plan(root, root, &root.join("a")), Ok(None));
    assert_eq!(plan(root, &root.join("a/f"), &root.join("a")), Ok(None));
}

#[test]
fn moves_that_would_break_the_tree_are_refused_by_name() {
    let root = Path::new("/r");
    let a = root.join("a");
    assert_eq!(plan(root, &a, &a.join("deep")), Err(Refusal::Inside));
    assert_eq!(
        plan(root, &a, Path::new("/elsewhere")),
        Err(Refusal::Outside)
    );
}

#[test]
fn a_name_taken_is_refused_and_kept() {
    let scratch = Scratch::new("taken");
    let root = scratch.root();
    let moving = planned(&root, &root.join("a/f.txt"), &root.join("b"));
    let to = root.join("b/f.txt");
    assert_eq!(check(&moving).expect("checked"), Some(Refusal::Exists(to)));
    assert!(perform(&moving).is_err());
    assert_eq!(fs::read_to_string(root.join("b/f.txt")).unwrap(), "other");
}

#[test]
fn the_rename_itself_never_overwrites() {
    let scratch = Scratch::new("raced");
    let root = scratch.root();
    let error = rename::fresh(&root.join("g.txt"), &root.join("b/f.txt")).expect_err("taken");
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(root.join("b/f.txt")).unwrap(), "other");
    assert!(root.join("g.txt").exists());
}

#[cfg(unix)]
#[test]
fn a_link_out_of_the_tree_is_outside() {
    let scratch = Scratch::new("link");
    let root = scratch.root();
    let away = scratch.0.join("away");
    fs::create_dir(&away).unwrap();
    std::os::unix::fs::symlink(&away, root.join("out")).unwrap();
    let moving = planned(&root, &root.join("g.txt"), &root.join("out"));
    assert_eq!(check(&moving).expect("checked"), Some(Refusal::Outside));
    assert!(perform(&moving).is_err());
    assert!(root.join("g.txt").exists());
}
