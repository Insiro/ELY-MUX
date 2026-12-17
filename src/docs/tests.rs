use std::{
    env, fs,
    path::{Path, PathBuf},
};

use super::{
    kind::{Kind, TEXT_MAX, binary, language},
    links::{Link, link},
    read::{Found, Read, look, read, stamp},
};

/// A fresh folder under the temp dir.
fn folder(name: &str) -> PathBuf {
    let folder = env::temp_dir().join(format!("elyterminal-docs-{name}-{}", std::process::id()));
    if folder.exists() {
        fs::remove_dir_all(&folder).expect("a stale test folder goes");
    }
    fs::create_dir_all(&folder).expect("a test folder");
    folder
}

#[test]
fn kinds_follow_the_extension_ignoring_case() {
    let cases = [
        ("README.md", Kind::Markdown),
        ("notes.MDX", Kind::Markdown),
        ("a.markdown", Kind::Markdown),
        ("package.json", Kind::Json),
        ("tsconfig.jsonc", Kind::Json),
        ("map.GeoJSON", Kind::Json),
        ("x.json5", Kind::Json),
        ("ci.yml", Kind::Yaml),
        ("ci.YAML", Kind::Yaml),
        ("pom.xml", Kind::Xml),
        ("Info.plist", Kind::Xml),
        ("index.html", Kind::Html),
        ("old.HTM", Kind::Html),
        ("page.xhtml", Kind::Html),
        ("logo.svg", Kind::Image),
        ("shot.PNG", Kind::Image),
        ("p.jpeg", Kind::Image),
        ("f.ico", Kind::Image),
        ("scan.tiff", Kind::Image),
        ("main.rs", Kind::Text),
        ("Dockerfile", Kind::Text),
        (".gitignore", Kind::Text),
        ("archive.tar.gz", Kind::Text),
    ];
    for (name, kind) in cases {
        assert_eq!(Kind::of(Path::new(name)), kind, "{name}");
    }
}

#[test]
fn images_may_be_larger_than_text() {
    assert_eq!(Kind::Text.max(), TEXT_MAX);
    assert!(Kind::Image.max() > Kind::Markdown.max());
}

#[test]
fn a_nul_in_the_first_8_kib_is_binary() {
    assert!(!binary(b"plain text\n"));
    assert!(binary(b"PK\x03\x04\0\0"));
    let mut late = vec![b'a'; 8 * 1024];
    late.push(0);
    assert!(!binary(&late), "a NUL past 8 KiB is not looked for");
}

#[test]
fn languages_come_from_the_extension_or_the_name() {
    assert_eq!(language(Path::new("src/main.rs")), "Rust");
    assert_eq!(language(Path::new("Cargo.TOML")), "TOML");
    assert_eq!(language(Path::new("Dockerfile")), "Dockerfile");
    assert_eq!(language(Path::new("notes")), "Plain Text");
}

#[test]
fn reads_text_and_tells_what_it_cannot_show() {
    let root = folder("read");
    let text = root.join("a.md");
    fs::write(&text, "# Hi\n").expect("a file");
    assert_eq!(read(&text, Kind::Markdown), Read::Text("# Hi\n".into()));
    let nul = root.join("b.txt");
    fs::write(&nul, b"a\0b").expect("a file");
    assert_eq!(read(&nul, Kind::Text), Read::Binary);
    let latin = root.join("c.txt");
    fs::write(&latin, b"caf\xe9").expect("a file");
    assert_eq!(read(&latin, Kind::Text), Read::Binary, "not UTF-8");
    let big = root.join("d.txt");
    fs::write(&big, vec![b'a'; TEXT_MAX as usize + 1]).expect("a file");
    assert_eq!(read(&big, Kind::Text), Read::TooLarge(TEXT_MAX + 1));
    let image = root.join("e.png");
    fs::write(&image, b"\x89PNG").expect("a file");
    assert_eq!(read(&image, Kind::Image), Read::Image);
    assert!(matches!(
        read(&root.join("gone.md"), Kind::Markdown),
        Read::Failed(_)
    ));
    assert!(
        matches!(read(&root, Kind::Text), Read::Failed(_)),
        "a folder"
    );
    fs::remove_dir_all(&root).ok();
}

#[test]
fn text_reads_up_to_the_limit_and_an_image_up_to_its_own() {
    let root = folder("limits");
    let exact = root.join("a.txt");
    fs::write(&exact, vec![b'a'; TEXT_MAX as usize]).expect("a file");
    assert!(matches!(read(&exact, Kind::Text), Read::Text(_)));
    let big = root.join("b.png");
    let file = fs::File::create(&big).expect("a file");
    file.set_len(Kind::Image.max() + 1).expect("a sparse file");
    assert_eq!(
        read(&big, Kind::Image),
        Read::TooLarge(Kind::Image.max() + 1)
    );
    fs::remove_dir_all(&root).ok();
}

#[test]
fn every_kind_has_its_own_icon() {
    use std::collections::HashSet;
    let kinds = [
        Kind::Markdown,
        Kind::Json,
        Kind::Yaml,
        Kind::Xml,
        Kind::Image,
        Kind::Html,
        Kind::Text,
    ];
    let icons: HashSet<_> = kinds
        .iter()
        .map(|kind| format!("{:?}", kind.icon()))
        .collect();
    assert_eq!(icons.len(), kinds.len());
}

#[test]
fn a_file_that_comes_back_after_it_went_reads_again() {
    let root = folder("back");
    let path = root.join("a.md");
    fs::write(&path, "one").expect("a file");
    let Found::Changed(first, _) = look(&path, Kind::Markdown, None) else {
        panic!("a new file reads");
    };
    fs::remove_file(&path).expect("gone");
    assert_eq!(look(&path, Kind::Markdown, Some(first)), Found::Gone);
    // A gone file clears the known stamp, so the same file returning reads again.
    fs::write(&path, "one").expect("a file");
    assert!(matches!(
        look(&path, Kind::Markdown, None),
        Found::Changed(_, Read::Text(_))
    ));
    fs::remove_dir_all(&root).ok();
}

#[test]
fn a_stamp_changes_with_the_file_and_is_none_while_missing() {
    let root = folder("stamp");
    let path = root.join("a.txt");
    assert_eq!(stamp(&path).expect("a stamp"), None);
    fs::write(&path, "one").expect("a file");
    let first = stamp(&path).expect("a stamp").expect("present");
    assert_eq!(first.len, 3);
    fs::write(&path, "three").expect("a file");
    assert_ne!(stamp(&path).expect("a stamp"), Some(first));
    fs::remove_dir_all(&root).ok();
}

#[test]
fn links_lead_out_to_a_doc_or_to_a_heading() {
    let base = Path::new("/repo/docs");
    let cases = [
        (
            "https://example.com/a",
            Link::External("https://example.com/a".into()),
        ),
        ("HTTP://x.y", Link::External("HTTP://x.y".into())),
        ("mailto:a@b.c", Link::External("mailto:a@b.c".into())),
        ("#usage", Link::Anchor("usage".into())),
        ("guide.md", Link::Doc("/repo/docs/guide.md".into())),
        (
            "./guide.md#install",
            Link::Doc("/repo/docs/guide.md".into()),
        ),
        ("../README.md?plain=1", Link::Doc("/repo/README.md".into())),
        ("my%20notes.md", Link::Doc("/repo/docs/my notes.md".into())),
        (
            "data/config.json",
            Link::Doc("/repo/docs/data/config.json".into()),
        ),
        ("/etc/hosts", Link::Doc("/etc/hosts".into())),
        ("file:///tmp/a%23b.md", Link::Doc("/tmp/a#b.md".into())),
        ("javascript:alert(1)", Link::Bad),
        ("ftp://host/x", Link::Bad),
        ("bad%2", Link::Bad),
        ("bad%ff.md", Link::Bad),
        ("?q=1", Link::Bad),
        ("file://localhost/tmp/a.md", Link::Doc("/tmp/a.md".into())),
        ("file://server/share/a.md", Link::Bad),
        ("//server/share/a.md", Link::Bad),
        (r"\\server\share\a.md", Link::Bad),
        ("", Link::Bad),
    ];
    for (href, expected) in cases {
        assert_eq!(link(base, href), expected, "{href:?}");
    }
}

#[test]
fn a_look_reads_only_a_changed_stamp() {
    let root = folder("look");
    let path = root.join("a.json");
    assert_eq!(look(&path, Kind::Json, None), Found::Gone);
    fs::write(&path, "{}").expect("a file");
    let Found::Changed(first, Read::Text(text)) = look(&path, Kind::Json, None) else {
        panic!("a new file reads");
    };
    assert_eq!(text, "{}");
    assert_eq!(look(&path, Kind::Json, Some(first)), Found::Same);
    fs::write(&path, "[1, 2]").expect("a file");
    assert!(matches!(
        look(&path, Kind::Json, Some(first)),
        Found::Changed(_, Read::Text(_))
    ));
    fs::remove_file(&path).expect("gone");
    assert_eq!(look(&path, Kind::Json, Some(first)), Found::Gone);
    fs::remove_dir_all(&root).ok();
}

#[test]
fn a_page_address_escapes_its_path_and_carries_the_stamp() {
    use std::time::{Duration, UNIX_EPOCH};
    let stamp = super::read::Stamp {
        mtime: Some(UNIX_EPOCH + Duration::from_nanos(1_500)),
        len: 42,
    };
    let url = super::web::file_url(Path::new("/tmp/my site/a#b%.html"), &stamp);
    assert_eq!(
        url.as_deref(),
        Some("file:///tmp/my%20site/a%23b%25.html?v=1500-42")
    );
}

#[test]
fn a_windows_page_address_names_its_drive_or_share() {
    let stamp = super::read::Stamp {
        mtime: None,
        len: 7,
    };
    let at = |path, windows| super::web::address(path, windows, &stamp).unwrap_or_default();
    assert_eq!(
        at(r"C:\my site\a#b.html", true),
        "file:///C:/my%20site/a%23b.html?v=0-7"
    );
    assert_eq!(at(r"\\?\D:\x.html", true), "file:///D:/x.html?v=0-7");
    assert_eq!(
        at(r"\\server\share\x.html", true),
        "file://server/share/x.html?v=0-7"
    );
    assert_eq!(
        at(r"\\?\UNC\server\share\x.html", true),
        "file://server/share/x.html?v=0-7"
    );
    assert_eq!(
        at(r"\\wsl$\Ubuntu\x.html", true),
        "file://wsl$/Ubuntu/x.html?v=0-7",
        "a share's host as written"
    );
    assert_eq!(at(r"\\.\COM1", true), "", "a device has no page");
    assert_eq!(at(r"\\?\GLOBALROOT\Device\x.html", true), "");
    assert_eq!(at(r"\\?\Volume{1234}\x.html", true), "");
    assert_eq!(
        at(r"/tmp/a\b:c.html", false),
        "file:///tmp/a%5Cb%3Ac.html?v=0-7",
        "a backslash and a colon are a Unix name's own"
    );
}

#[test]
fn a_file_moved_on_only_when_its_text_differs_or_it_went() {
    use super::{edit::stale, read::Stamp};
    let at = |len| Some(Stamp { mtime: None, len });
    let unread = || -> std::io::Result<String> { panic!("the same stamp reads nothing") };
    assert!(!stale("a", at(1), at(1), unread).unwrap());
    assert!(
        !stale("a", at(1), at(2), || Ok("a".into())).unwrap(),
        "touched, same text"
    );
    assert!(stale("a", at(1), at(2), || Ok("b".into())).unwrap());
    assert!(
        stale("a", at(1), None, unread).unwrap(),
        "a file gone moved on"
    );
}

#[test]
fn a_save_refuses_a_file_changed_on_disk_unless_forced() {
    use super::edit::{Refused, write};
    let folder = folder("save-changed");
    let path = folder.join("note.md");
    fs::write(&path, "first").unwrap();
    let known = stamp(&path).unwrap();
    fs::write(&path, "someone else's").unwrap();
    let refused = write(&path, "mine", ("first", known), false);
    assert!(matches!(refused, Err(Refused::Changed)), "{refused:?}");
    assert_eq!(fs::read_to_string(&path).unwrap(), "someone else's");
    let now = write(&path, "mine", ("first", known), true).expect("forced");
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
    assert_eq!(
        Some(now),
        stamp(&path).unwrap(),
        "the stamp it gives is the file's"
    );
    // Saved again from that stamp, it writes.
    write(&path, "mine, again", ("mine", Some(now)), false).expect("a clean save");
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine, again");
    fs::remove_dir_all(folder).unwrap();
}

#[cfg(unix)]
#[test]
fn a_save_keeps_the_mode_and_writes_through_a_link() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::edit::write;
    let folder = folder("save-link");
    let (real, link) = (folder.join("real.txt"), folder.join("link.txt"));
    fs::write(&real, "old").unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
    symlink(&real, &link).unwrap();
    let known = stamp(&link).unwrap();
    write(&link, "new", ("old", known), false).expect("saved");
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_to_string(&real).unwrap(), "new");
    let mode = fs::metadata(&real).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert_eq!(
        fs::read_dir(&folder).unwrap().count(),
        2,
        "no temp file stays"
    );
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_selection_washes_over_the_code_colors_split_at_its_ends() {
    use gpui::{HighlightStyle, Hsla};

    use super::code::overlay;
    let (red, wash) = (Hsla::red(), Hsla::blue());
    let color = HighlightStyle {
        color: Some(red),
        ..HighlightStyle::default()
    };
    let washed = |style: HighlightStyle| HighlightStyle {
        background_color: Some(wash),
        ..style
    };
    let styles = vec![(0..4, color), (6..10, color)];
    assert_eq!(
        overlay(&styles, 3..3, wash),
        styles,
        "no selection, no wash"
    );
    assert_eq!(
        overlay(&styles, 2..8, wash),
        vec![
            (0..2, color),
            (2..4, washed(color)),
            (4..6, washed(HighlightStyle::default())),
            (6..8, washed(color)),
            (8..10, color),
        ]
    );
    assert_eq!(
        overlay(&[], 1..3, wash),
        vec![(1..3, washed(HighlightStyle::default()))]
    );
}

#[test]
fn a_tree_search_keeps_what_holds_it_and_opens_the_way() {
    let text = "spec:\n  image: web:1.2\nkind: Deployment\n";
    let datum = ely_gpui_component::devtools::read_yaml(text).expect("yaml");
    let mut open = Vec::new();
    let rows = super::tree::nodes(&datum, "$", "web", &mut open);
    assert_eq!(rows.len(), 1, "only spec holds web");
    assert_eq!(open, ["$.spec"]);
}
