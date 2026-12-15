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
    unpack::{self, Before, Kind},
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
