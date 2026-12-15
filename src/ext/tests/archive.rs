//! Archives: names and listings checked, a manifest found at the top or in one folder, an update in place, links and own folders refused.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::json;

use super::Temp;
use crate::ext::{
    install,
    manifest::{self, discover},
    unpack::{self, Before, Kind, Swap},
};

/// A folder holding a manifest of `id` at `version` and a file beside it.
fn extension(at: &Path, id: &str, version: &str) {
    fs::create_dir_all(at.join("dist")).expect("a folder");
    let text = json!({"id": id, "name": id, "version": version, "protocol": 1, "command": ["node", "dist/main.js"]});
    fs::write(at.join(manifest::FILE), text.to_string()).expect("a manifest");
    fs::write(at.join("dist/main.js"), version).expect("a file");
}

/// `from`'s contents packed as `<name>.tar.gz` by the system's tar.
fn pack(from: &Path, name: &str) -> PathBuf {
    let archive = from.with_file_name(format!("{name}.tar.gz"));
    let made = Command::new("tar")
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(from)
        .arg(".")
        .status()
        .expect("tar runs");
    assert!(made.success());
    archive
}

fn scratch_left(root: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with('.'))
        .collect()
}

#[test]
fn names_outside_the_archive_are_refused() {
    for bad in [
        "../x",
        "a/../../x",
        "/etc/passwd",
        "\\x",
        "C:/x",
        "a\\..\\x",
        "a/f.js:hidden",
    ] {
        assert!(unpack::check_names(bad).is_err(), "{bad}");
    }
    assert!(unpack::check_names("./\n./extension.json\nd/f..g\n").is_ok());
    assert!(unpack::check_names("").is_err(), "empty");
    let many = "f\n".repeat(20_001);
    assert!(unpack::check_names(&many).is_err(), "too many");
}

#[test]
fn links_in_a_listing_are_refused() {
    let tar = "drwxr-xr-x 0 u g 0 Dec 1 ./\n-rw-r--r-- 0 u g 3 Dec 1 ./f\n";
    assert!(unpack::check_detail(Kind::TarGz, tar).is_ok());
    let link = format!("{tar}lrwxr-xr-x 0 u g 0 Dec 1 ./l -> /etc\n");
    assert!(unpack::check_detail(Kind::TarGz, &link).is_err());
    assert_eq!(unpack::check_detail(Kind::TarGz, tar).ok(), Some(3));
    let hard = format!("{tar}hrw-r--r-- 0 u g 0 Dec 1 ./g link to ./f\n");
    assert!(unpack::check_detail(Kind::TarGz, &hard).is_err());
    assert!(unpack::kind(Path::new("a.TGZ")).is_ok_and(|k| k == Kind::TarGz));
    assert!(unpack::kind(Path::new("a.ZIP")).is_ok_and(|k| k == Kind::Zip));
    assert!(unpack::kind(Path::new("a.rar")).is_err());
}

#[test]
fn an_archive_installs_then_updates_and_is_deleted_whole() {
    let temp = Temp::new("archive-update");
    let root = temp.0.join("extensions");
    let one = temp.0.join("one");
    extension(&one, "logs", "1.0.0");
    let first = unpack::unpack(&root, &pack(&one, "one")).expect("unpacked");
    assert_eq!(first.before, Before::Nothing);
    unpack::place(first).expect("placed");
    let (found, problems) = discover(&root);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(found[0].archived && found[0].link.is_none());
    assert!(scratch_left(&root).is_empty(), "no scratch stays");
    let two = temp.0.join("two");
    extension(&two, "logs", "2.0.0");
    let second = unpack::unpack(&root, &pack(&two, "two")).expect("unpacked");
    assert_eq!(second.before, Before::Archive);
    assert_eq!(second.manifest.version, "2.0.0");
    unpack::place(second).expect("replaced");
    let main = fs::read_to_string(root.join("logs/dist/main.js")).expect("reads");
    assert_eq!(main, "2.0.0");
    let mark = fs::read_to_string(root.join("logs").join(unpack::MARK)).expect("marked");
    assert_eq!(mark, "2.0.0", "the mark holds the version");
    assert!(scratch_left(&root).is_empty(), "the old one is gone");
    install::remove(&root, "logs").expect("deleted");
    assert!(!root.join("logs").exists());
    assert!(one.join(manifest::FILE).is_file(), "the source stays");
}

#[test]
fn a_manifest_in_one_folder_is_found_and_none_is_refused() {
    let temp = Temp::new("archive-nested");
    let root = temp.0.join("extensions");
    let wrap = temp.0.join("wrap");
    extension(&wrap.join("logs-1.0.0"), "logs", "1.0.0");
    fs::create_dir_all(wrap.join("__MACOSX")).expect("litter");
    let unpacked = unpack::unpack(&root, &pack(&wrap, "wrap")).expect("unpacked");
    assert_eq!(unpacked.manifest.folder, root.join("logs"));
    drop(unpacked);
    assert!(
        scratch_left(&root).is_empty(),
        "a dropped unpack is cleaned"
    );
    let bare = temp.0.join("bare");
    fs::create_dir_all(bare.join("a")).expect("a folder");
    fs::create_dir_all(bare.join("b")).expect("a folder");
    let refused = format!(
        "{:#}",
        unpack::unpack(&root, &pack(&bare, "bare"))
            .err()
            .expect("none")
    );
    assert!(refused.contains("holds no extension.json"), "{refused}");
    assert!(scratch_left(&root).is_empty(), "a failure is cleaned");
}

#[test]
fn a_link_or_an_own_folder_is_never_replaced() {
    let temp = Temp::new("archive-refuse");
    let root = temp.0.join("extensions");
    let dev = temp.0.join("dev");
    extension(&dev, "logs", "0.1.0");
    install::add(&root, &dev).expect("linked");
    let one = temp.0.join("one");
    extension(&one, "logs", "1.0.0");
    let archive = pack(&one, "one");
    let refused = format!(
        "{:#}",
        unpack::unpack(&root, &archive).err().expect("a link")
    );
    assert!(
        refused.contains("link to a development folder"),
        "{refused}"
    );
    install::remove(&root, "logs").expect("unlinked");
    extension(&root.join("logs"), "logs", "0.2.0");
    let refused = format!("{:#}", unpack::unpack(&root, &archive).err().expect("own"));
    assert!(refused.contains("folder of its own"), "{refused}");
    assert!(
        root.join("logs/dist/main.js").is_file(),
        "nothing is deleted"
    );
    assert!(scratch_left(&root).is_empty());
}

#[cfg(unix)]
#[test]
fn a_symlink_inside_an_archive_is_refused() {
    let temp = Temp::new("archive-link");
    let root = temp.0.join("extensions");
    let one = temp.0.join("one");
    extension(&one, "logs", "1.0.0");
    std::os::unix::fs::symlink("/etc", one.join("out")).expect("a link");
    let refused = format!(
        "{:#}",
        unpack::unpack(&root, &pack(&one, "one"))
            .err()
            .expect("a link")
    );
    assert!(refused.contains("link or a special file"), "{refused}");
    assert!(!root.join("logs").exists());
    assert!(scratch_left(&root).is_empty());
}

/// bsdtar writes a zip by its name where it is the system's tar.
#[cfg(not(target_os = "linux"))]
#[test]
fn a_zip_installs() {
    let temp = Temp::new("archive-zip");
    let root = temp.0.join("extensions");
    let one = temp.0.join("one");
    extension(&one, "logs", "1.0.0");
    let archive = temp.0.join("one.zip");
    let made = Command::new("tar")
        .arg("-a")
        .arg("-cf")
        .arg(&archive)
        .arg("-C")
        .arg(&one)
        .arg(".")
        .status()
        .expect("tar runs");
    assert!(made.success());
    let unpacked = unpack::unpack(&root, &archive).expect("unpacked");
    unpack::place(unpacked).expect("placed");
    assert!(root.join("logs/dist/main.js").is_file());
}

#[test]
fn a_listing_that_unpacks_past_a_gib_is_refused() {
    let big = "-rw-r--r-- 0 u g 600000000 Dec 1 ./a\n-rw-r--r-- 0 u g 600000000 Dec 1 ./b\n";
    let refused = format!(
        "{:#}",
        unpack::check_detail(Kind::TarGz, big).expect_err("a bomb")
    );
    assert!(refused.contains("more than"), "{refused}");
    let gnu = "-rw-r--r-- u/g 600000000 2026-12-01 10:00 a\n-rw-r--r-- u/g 600000000 2026-12-01 10:00 b\n";
    assert!(
        unpack::check_detail(Kind::TarGz, gnu).is_err(),
        "GNU tar's sizes"
    );
    let unreadable = "-rw-r--r-- 0 u g many Dec 1 ./a\n";
    let spaced = "-rw-r--r-- 0 John Doe staff 999999999999 Dec 1 ./a\n";
    assert!(
        unpack::check_detail(Kind::TarGz, spaced).is_err(),
        "a spaced owner reads no size"
    );
    assert!(
        unpack::check_detail(Kind::TarGz, unreadable).is_err(),
        "no size, no install"
    );
}

#[test]
fn a_failed_swap_puts_the_old_back_or_names_where_it_stays() {
    let temp = Temp::new("archive-swap");
    let (target, new, old) = (temp.0.join("logs"), temp.0.join("new"), temp.0.join("old"));
    extension(&target, "logs", "1.0.0");
    extension(&new, "logs", "2.0.0");
    let calls = std::cell::Cell::new(0);
    let second_fails = |from: &Path, to: &Path| {
        calls.set(calls.get() + 1);
        match calls.get() {
            2 => Err(std::io::Error::other("refused")),
            _ => fs::rename(from, to),
        }
    };
    assert!(matches!(
        unpack::swap(&target, &new, &old, second_fails),
        Err(Swap::Undone(_))
    ));
    assert_eq!(
        fs::read_to_string(target.join("dist/main.js")).expect("back"),
        "1.0.0"
    );
    calls.set(0);
    let only_first = |from: &Path, to: &Path| {
        calls.set(calls.get() + 1);
        match calls.get() {
            1 => fs::rename(from, to),
            _ => Err(std::io::Error::other("refused")),
        }
    };
    let Err(Swap::Stranded(error)) = unpack::swap(&target, &new, &old, only_first) else {
        panic!("stranded");
    };
    assert!(format!("{error:#}").contains(&old.display().to_string()));
    assert!(old.join("dist/main.js").is_file(), "the old one is kept");
}

#[test]
fn an_id_differing_only_in_case_is_refused() {
    let temp = Temp::new("archive-case");
    let root = temp.0.join("extensions");
    extension(&root.join("LOGS"), "LOGS", "0.1.0");
    let one = temp.0.join("one");
    extension(&one, "logs", "1.0.0");
    let refused = format!(
        "{:#}",
        unpack::unpack(&root, &pack(&one, "one"))
            .err()
            .expect("a clash")
    );
    assert!(refused.contains("only in case"), "{refused}");
    assert!(root.join("LOGS/dist/main.js").is_file());
    assert!(scratch_left(&root).is_empty());
}

#[test]
fn stale_scratch_folders_are_swept_and_never_read() {
    let temp = Temp::new("archive-sweep");
    let root = temp.0.join("extensions");
    extension(&root.join(".unpack-1-2"), ".unpack-1-2", "1.0.0");
    extension(&root.join(".remove-1-2/logs"), "logs", "1.0.0");
    let (found, problems) = discover(&root);
    assert!(found.is_empty() && problems.is_empty(), "{problems:?}");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("a clock")
        .as_nanos();
    let live = format!(".unpack-{}-{now}", std::process::id());
    fs::create_dir_all(root.join(&live)).expect("a live scratch");
    unpack::sweep(&root);
    assert_eq!(
        scratch_left(&root),
        vec![live],
        "a live run's scratch stays"
    );
}

#[test]
fn a_stranded_old_folder_is_put_back_only_where_nothing_stands() {
    let temp = Temp::new("archive-stranded");
    let root = temp.0.join("extensions");
    extension(&root.join(".stranded-logs-5/old"), "logs", "1.0.0");
    extension(&root.join(".stranded-taken-6/old"), "taken", "1.0.0");
    extension(&root.join("taken"), "taken", "2.0.0");
    extension(&root.join(".unpack-1-2/old"), "kept", "1.0.0");
    fs::write(root.join(".unpack-1-2/.stranded"), "kept").expect("a mark");
    unpack::sweep(&root);
    assert!(
        root.join("kept/dist/main.js").is_file(),
        "a marked scratch is put back"
    );
    assert_eq!(
        fs::read_to_string(root.join("logs/dist/main.js")).expect("back"),
        "1.0.0"
    );
    assert_eq!(
        scratch_left(&root),
        vec![".stranded-taken-6".to_string()],
        "a taken id keeps it"
    );
    assert_eq!(
        fs::read_to_string(root.join("taken/dist/main.js")).expect("kept"),
        "2.0.0"
    );
}
