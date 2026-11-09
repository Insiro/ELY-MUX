use std::path::Path;

use alacritty_terminal::{
    event::VoidListener,
    index::{Column, Line, Point},
    term::{Config, Term, test::TermSize},
    vte::ansi::Processor,
};

use super::*;
use crate::term::links::{hit_at, link_at, path_at};

fn named(token: &str, at: usize) -> Option<(Range<usize>, Option<u32>, String)> {
    parse(token, at).map(|(bytes, named)| (bytes, named.line, named.path))
}

#[test]
fn a_name_drops_the_punctuation_around_it() {
    assert_eq!(
        named("src/app.rs", 0),
        Some((0..10, None, "src/app.rs".into()))
    );
    assert_eq!(
        named("(src/app.rs).", 3),
        Some((1..11, None, "src/app.rs".into()))
    );
    assert_eq!(
        named("[./a/b.rs],", 2),
        Some((1..9, None, "./a/b.rs".into()))
    );
    assert_eq!(named("**x/y.md**", 4), Some((2..8, None, "x/y.md".into())));
    assert_eq!(named("(src/app.rs).", 0), None, "the pointer on a bracket");
}

#[test]
fn a_line_suffix_is_kept_apart() {
    assert_eq!(
        named("src/app.rs:42", 1),
        Some((0..13, Some(42), "src/app.rs".into()))
    );
    assert_eq!(
        named("src/app.rs:42:7:", 12),
        Some((0..15, Some(42), "src/app.rs".into()))
    );
    assert_eq!(
        named("a/b.rs#L9", 0),
        Some((0..9, Some(9), "a/b.rs".into()))
    );
    assert_eq!(named("a/b.rs:x", 0), Some((0..8, None, "a/b.rs:x".into())));
}

#[test]
fn only_what_looks_like_a_path_counts() {
    assert_eq!(named("README.md", 0).map(|n| n.2), Some("README.md".into()));
    assert_eq!(named("/abs/file", 0).map(|n| n.2), Some("/abs/file".into()));
    assert_eq!(named("~/x/y.txt", 0).map(|n| n.2), Some("~/x/y.txt".into()));
    for word in ["hello", "v0.1.0", "1.5", "http://a.b/c", "...", ""] {
        assert_eq!(named(word, 0), None, "{word}");
    }
    assert_eq!(named(&format!("a/{}", "x".repeat(LONGEST)), 0), None);
}

#[test]
fn a_name_resolves_by_its_start() {
    let (folder, home) = (Path::new("/work"), Path::new("/home/u"));
    let at = |name| resolve(name, Some(folder), Some(home));
    assert_eq!(at("src/a.rs"), Some("/work/src/a.rs".into()));
    assert_eq!(at("./a.rs"), Some("/work/./a.rs".into()));
    assert_eq!(at("~/x/y.txt"), Some("/home/u/x/y.txt".into()));
    #[cfg(unix)]
    assert_eq!(at("/abs/f.md"), Some("/abs/f.md".into()));
    assert_eq!(resolve("a.rs", None, Some(home)), None, "no folder yet");
    assert_eq!(resolve("~/a.rs", Some(folder), None), None, "no home");
}

#[cfg(unix)]
#[test]
fn a_file_url_names_its_local_path() {
    assert_eq!(local("file:///tmp/a%20b.md"), Some("/tmp/a b.md".into()));
    assert_eq!(local("FILE://localhost/x"), Some("/x".into()));
    assert_eq!(local("file://elsewhere.invalid/x"), None);
    assert_eq!(local("https://a.b/x"), None);
}

#[test]
fn is_file_takes_regular_files_alone() {
    let dir = std::env::temp_dir().join(format!("ely-paths-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temp folder");
    let file = dir.join("f.txt");
    std::fs::write(&file, "x").expect("a temp file");
    assert!(is_file(&file));
    assert!(!is_file(&dir));
    assert!(!is_file(&dir.join("gone.txt")));
    #[cfg(unix)]
    assert!(!is_file(Path::new("/dev/null")));
    std::fs::remove_dir_all(&dir).expect("the temp folder goes");
}

fn parsed(text: &str) -> Term<VoidListener> {
    let mut term = Term::new(Config::default(), &TermSize::new(12, 4), VoidListener);
    <Processor>::new().advance(&mut term, text.as_bytes());
    term
}

fn at(line: i32, column: usize) -> Point {
    Point::new(Line(line), Column(column))
}

#[test]
fn a_path_runs_across_wrapped_rows_and_wide_cells() {
    let term = parsed("x 中/ab.rs:42).");
    let (named, cells) = path_at(&term, at(0, 2)).expect("a path");
    assert_eq!(
        named,
        Named {
            path: "中/ab.rs".into(),
            line: Some(42)
        }
    );
    assert_eq!(cells, at(0, 2)..=at(1, 0));
    assert_eq!(
        path_at(&term, at(0, 3)).map(|(_, cells)| cells),
        Some(cells.clone())
    );
    assert_eq!(path_at(&term, at(1, 1)), None, "the closing bracket");
}

#[test]
fn links_go_before_paths() {
    let term = parsed("\x1b]8;;https://a.b\x07src/a.rs\x1b]8;;\x07");
    assert_eq!(link_at(&term, at(0, 2)).as_deref(), Some("https://a.b"));
    let term = parsed("http://a.b/c.rs");
    assert!(link_at(&term, at(1, 1)).is_some());
    assert!(path_at(&term, at(1, 1)).is_none(), "a URL is no path");
    let term = parsed("src/a.rs");
    assert!(link_at(&term, at(0, 2)).is_none());
    assert!(
        hit_at(&term, at(0, 2)).is_none(),
        "no underline before a file is known"
    );
}

#[cfg(unix)]
#[test]
fn a_press_opens_only_a_path_known_to_name_a_file() {
    let term = parsed("see a/b.rs:3");
    let mut paths = Paths {
        folder: Some("/work".into()),
        ..Paths::default()
    };
    assert_eq!(paths.pressed(&term, at(0, 5)), None, "not known yet");
    paths
        .known
        .insert("/work/a/b.rs".into(), (false, Instant::now()));
    assert_eq!(paths.pressed(&term, at(0, 5)), None, "no file");
    paths
        .known
        .insert("/work/a/b.rs".into(), (true, Instant::now()));
    let named = Named {
        path: "/work/a/b.rs".into(),
        line: Some(3),
    };
    assert_eq!(paths.pressed(&term, at(0, 5)), Some(named));
    assert_eq!(paths.pressed(&term, at(0, 1)), None, "a word, no path");
}
