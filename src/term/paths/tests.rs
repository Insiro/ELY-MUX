use std::path::Path;

use alacritty_terminal::{
    event::VoidListener,
    index::{Column, Line, Point},
    term::{Config, Term, test::TermSize},
    vte::ansi::Processor,
};

use super::*;
use crate::term::links::{hit_at, link_at};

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

fn hover(path: &str) -> Ask {
    Ask {
        path: path.into(),
        want: Want::Hover,
    }
}

fn cells() -> RangeInclusive<Point> {
    at(0, 0)..=at(0, 3)
}

#[test]
fn one_check_flies_and_the_newest_waits() {
    let mut paths = Paths::new(None);
    assert_eq!(paths.request(hover("/a")), Some(hover("/a")));
    assert_eq!(paths.request(hover("/a")), None, "the same path asks once");
    assert_eq!(paths.request(hover("/b")), None);
    assert_eq!(paths.request(hover("/c")), None, "/c replaces /b");
    let now = Instant::now();
    assert_eq!(paths.settle(true, now), (Act::Redraw, Some(hover("/c"))));
    assert_eq!(paths.settle(false, now), (Act::Redraw, None));
    assert_eq!(
        paths.request(hover("/d")),
        Some(hover("/d")),
        "none in flight"
    );
}

#[test]
fn a_press_waiting_outlives_later_hovers() {
    let mut paths = Paths::new(None);
    paths.request(hover("/a"));
    let press = Ask {
        path: "/b".into(),
        want: Want::Open(Some(4)),
    };
    assert_eq!(paths.request(press.clone()), None);
    assert_eq!(paths.request(hover("/c")), None);
    let now = Instant::now();
    assert_eq!(paths.settle(false, now), (Act::Redraw, Some(press)));
    assert_eq!(
        paths.settle(true, now),
        (Act::Open("/b".into(), Some(4)), None)
    );
}

#[test]
fn a_press_on_the_path_in_flight_takes_its_answer() {
    let mut paths = Paths::new(None);
    paths.request(hover("/a"));
    let press = Ask {
        path: "/a".into(),
        want: Want::Open(None),
    };
    assert_eq!(paths.request(press), None);
    assert_eq!(
        paths.settle(true, Instant::now()),
        (Act::Open("/a".into(), None), None)
    );
}

#[test]
fn an_answer_redraws_only_when_it_changes_and_is_asked_again_once_stale() {
    let mut paths = Paths::new(None);
    let start = Instant::now();
    let (shown, ask) = paths.hover_at("/a".into(), cells(), start);
    assert_eq!((shown, ask), (None, Some(hover("/a"))));
    assert_eq!(paths.settle(true, start), (Act::Redraw, None));
    let (shown, ask) = paths.hover_at("/a".into(), cells(), start + FRESH / 2);
    assert_eq!((shown, ask), (Some(cells()), None), "fresh: no check");
    let stale = start + FRESH;
    let (shown, ask) = paths.hover_at("/a".into(), cells(), stale);
    assert_eq!(
        (shown, ask),
        (Some(cells()), Some(hover("/a"))),
        "the old answer stands"
    );
    assert_eq!(paths.settle(true, stale), (Act::Nothing, None), "unchanged");
    paths.hover_at("/a".into(), cells(), stale + FRESH);
    assert_eq!(paths.settle(false, stale + FRESH), (Act::Redraw, None));
}

#[test]
fn answers_clear_once_full() {
    let mut paths = Paths::new(None);
    let now = Instant::now();
    for index in 0..KEPT {
        paths.request(hover(&format!("/{index}")));
        paths.settle(true, now);
    }
    assert_eq!(paths.known.len(), KEPT);
    paths.request(hover("/0"));
    paths.settle(true, now);
    assert_eq!(paths.known.len(), KEPT, "a known path replaces itself");
    paths.request(hover("/new"));
    paths.settle(true, now);
    assert_eq!(paths.known.len(), 1);
}

#[cfg(unix)]
#[test]
fn a_press_opens_fresh_files_and_checks_the_rest() {
    let term = parsed("see a/b.rs:3 x");
    let mut paths = Paths::new(None);
    paths.report("/work".into());
    let now = Instant::now();
    assert_eq!(paths.pressed(&term, at(0, 1), now), Press::Pass, "a word");
    let ask = Ask {
        path: "/work/a/b.rs".into(),
        want: Want::Open(Some(3)),
    };
    assert_eq!(paths.pressed(&term, at(0, 5), now), Press::Wait(Some(ask)));
    assert_eq!(
        paths.settle(true, now),
        (Act::Open("/work/a/b.rs".into(), Some(3)), None)
    );
    assert_eq!(
        paths.pressed(&term, at(0, 5), now),
        Press::Open("/work/a/b.rs".into(), Some(3))
    );
    assert!(matches!(
        paths.pressed(&term, at(0, 5), now + FRESH),
        Press::Wait(Some(_))
    ));
    paths.settle(false, now + FRESH);
    assert_eq!(
        paths.pressed(&term, at(0, 5), now + FRESH),
        Press::Pass,
        "fresh: no file"
    );
}

#[cfg(unix)]
#[test]
fn a_link_opens_a_file_as_a_document_and_a_page_in_the_system() {
    assert_eq!(link_file("file:///tmp/a.md"), Some("/tmp/a.md".into()));
    assert_eq!(link_file("file:///tmp/a.HTML"), None, "a page");
    assert_eq!(link_file("https://a.b/c.md"), None);
    let mut paths = Paths::new(None);
    let url = "file:///tmp/a.md".to_string();
    let ask = Ask {
        path: "/tmp/a.md".into(),
        want: Want::Link(url.clone()),
    };
    paths.request(ask.clone());
    let now = Instant::now();
    assert_eq!(
        paths.settle(true, now),
        (Act::Open("/tmp/a.md".into(), None), None)
    );
    paths.request(ask);
    assert_eq!(paths.settle(false, now), (Act::System(url), None));
}

#[cfg(windows)]
#[test]
fn a_file_url_names_a_drive_path() {
    assert_eq!(local("file:///C:/x/y.md"), Some("C:/x/y.md".into()));
}
