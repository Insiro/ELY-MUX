use std::process::Command;

use super::*;
use crate::term::drop::Quote;

/// Set in a test's process of its own, where no other test opens a file.
const ALONE: &str = "ELY_TEST_ALONE";

/// Whether this process runs test `name` alone; else it runs one that does and checks it.
fn alone(name: &str) -> bool {
    if std::env::var_os(ALONE).is_some() {
        return true;
    }
    let ran = Command::new(std::env::current_exe().expect("this test's path"))
        .args(["--exact", &format!("term::pty::fds::{name}")])
        .env(ALONE, "1")
        .output()
        .expect("the test starts again");
    let said = String::from_utf8_lossy(&ran.stdout);
    assert!(
        ran.status.success() && said.contains("1 passed"),
        "{said}{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    false
}

#[test]
fn a_terminal_holds_two_copies_of_its_master() {
    if !alone("a_terminal_holds_two_copies_of_its_master") {
        return;
    }
    let masters = || {
        let open = std::fs::read_dir("/dev/fd").expect("the open files");
        let fds = open.filter_map(|fd| fd.ok()?.file_name().to_str()?.parse().ok());
        // SAFETY: a plain call on a number, a closed one answering null.
        fds.filter(|fd: &i32| unsafe { !libc::ptsname(*fd).is_null() })
            .count()
    };
    let before = masters();
    let launch = Launch {
        program: Some(("/bin/cat".into(), Vec::new())),
        cwd: std::env::temp_dir(),
        env: Vec::new(),
        reports: false,
        quote: Quote::Posix,
    };
    let _ran = spawn(&launch, (20, 4), (8, 16), config(&Settings::default())).expect("cat starts");
    assert_eq!(masters() - before, 2);
}
