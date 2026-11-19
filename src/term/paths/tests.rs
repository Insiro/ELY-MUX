use std::path::Path;

use alacritty_terminal::{
    event::VoidListener,
    index::{Column, Line, Point},
    term::{Config, Term, test::TermSize},
    vte::ansi::Processor,
};

use super::*;
use crate::term::links::{hit_at, link_at};

fn named(token: &str, at: usize) -> Option<(std::ops::Range<usize>, Option<u32>, String)> {
    parse(token, at)
        .into_iter()
        .next()
        .map(|(bytes, named)| (bytes, named.line, named.path))
}

fn path_at(term: &Term<VoidListener>, point: Point) -> Option<(Named, RangeInclusive<Point>)> {
    names_at(term, point).into_iter().next()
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

fn fresh() -> Paths {
    Paths::counted(None, Arc::default())
}

fn start(path: &str, serial: u64) -> Start {
    Start {
        path: path.into(),
        serial,
    }
}

fn cells() -> RangeInclusive<Point> {
    at(0, 0)..=at(0, 3)
}

#[test]
fn one_check_flies_and_the_newest_waits() {
    let mut paths = fresh();
    let now = Instant::now();
    assert_eq!(paths.request("/a".into(), now), Some(start("/a", 1)));
    assert_eq!(
        paths.request("/a".into(), now),
        None,
        "the same path asks once"
    );
    assert_eq!(paths.request("/b".into(), now), None);
    assert_eq!(paths.request("/c".into(), now), None, "/c replaces /b");
    assert_eq!(paths.settle(1, true, now), (true, Some(start("/c", 2))));
    assert_eq!(paths.settle(2, false, now), (true, None));
    assert_eq!(paths.request("/d".into(), now), Some(start("/d", 3)));
}

#[test]
fn a_new_folder_drops_the_check_waiting() {
    let mut paths = fresh();
    let now = Instant::now();
    paths.request("/a".into(), now);
    paths.request("/b".into(), now);
    paths.report("/elsewhere".into());
    assert_eq!(paths.settle(1, true, now), (true, None));
}

#[test]
fn an_answer_redraws_only_when_it_changes_and_is_asked_again_once_stale() {
    let mut paths = fresh();
    let t0 = Instant::now();
    assert_eq!(
        paths.hover_at(vec![("/a".into(), cells())], t0),
        (None, Some(start("/a", 1)))
    );
    assert_eq!(paths.settle(1, true, t0), (true, None));
    let half = t0 + FRESH / 2;
    assert_eq!(
        paths.hover_at(vec![("/a".into(), cells())], half),
        (Some(cells()), None)
    );
    let stale = t0 + FRESH;
    let (shown, again) = paths.hover_at(vec![("/a".into(), cells())], stale);
    assert_eq!(
        (shown, again),
        (Some(cells()), Some(start("/a", 2))),
        "the old answer stands"
    );
    assert_eq!(paths.settle(2, true, stale), (false, None), "unchanged");
}

#[test]
fn a_check_past_its_deadline_frees_the_flight_and_backs_off() {
    let mut paths = fresh();
    let t0 = Instant::now();
    paths.request("/hung".into(), t0);
    paths.request("/next".into(), t0);
    assert_eq!(paths.expire(1, t0), (true, Some(start("/next", 2))));
    assert_eq!(
        paths.settle(1, true, t0),
        (false, None),
        "a late answer is no answer"
    );
    assert_eq!(
        paths.request("/hung".into(), t0 + FRESH),
        None,
        "backing off"
    );
    assert_eq!(
        paths
            .hover_at(vec![("/hung".into(), cells())], t0 + FRESH)
            .0,
        None
    );
    paths.settle(2, false, t0);
    assert_eq!(
        paths.request("/hung".into(), t0 + BACKOFF),
        Some(start("/hung", 3))
    );
}

#[test]
fn stuck_checks_stop_new_ones() {
    let mut paths = fresh();
    let now = Instant::now();
    paths.stuck.store(STUCK, Ordering::Release);
    assert_eq!(paths.request("/a".into(), now), None);
    assert_eq!(paths.request("/a".into(), now), None);
    paths.stuck.store(STUCK - 1, Ordering::Release);
    assert_eq!(paths.request("/a".into(), now), Some(start("/a", 1)));
}

#[test]
fn answers_clear_once_full() {
    let mut paths = fresh();
    let now = Instant::now();
    for index in 0..KEPT as u64 {
        paths.request(format!("/{index}").into(), now);
        paths.settle(index + 1, true, now);
    }
    assert_eq!(paths.known.len(), KEPT);
    paths.request("/new".into(), now);
    paths.settle(KEPT as u64 + 1, true, now);
    assert_eq!(paths.known.len(), 1);
}

#[cfg(unix)]
#[test]
fn a_press_opens_a_known_file_and_otherwise_goes_on_and_checks() {
    let term = parsed("see c/b.rs:3 x");
    let mut paths = fresh();
    paths.report("/work".into());
    let t0 = Instant::now();
    assert_eq!(
        paths.pressed(&term, at(0, 1), t0),
        Press::Pass(None),
        "a word"
    );
    let first = paths.pressed(&term, at(0, 5), t0);
    assert_eq!(
        first,
        Press::Pass(Some(start("/work/c/b.rs", 1))),
        "unknown"
    );
    paths.settle(1, false, t0);
    assert_eq!(
        paths.pressed(&term, at(0, 5), t0),
        Press::Pass(None),
        "no file"
    );
    let stale = t0 + FRESH;
    assert_eq!(
        paths.pressed(&term, at(0, 5), stale),
        Press::Pass(Some(start("/work/c/b.rs", 2)))
    );
    paths.settle(2, true, stale);
    let open = Press::Open("/work/c/b.rs".into(), Some(3));
    assert_eq!(
        paths.pressed(&term, at(0, 5), stale + BACKOFF),
        open,
        "however old"
    );
}

#[cfg(unix)]
#[test]
fn a_link_opens_a_known_file_as_a_document_and_all_else_in_the_system() {
    assert_eq!(link_file("file:///tmp/a.md"), Some("/tmp/a.md".into()));
    assert_eq!(link_file("file:///tmp/a.HTML"), None, "a page");
    assert_eq!(link_file("https://a.b/c.md"), None);
    let mut paths = fresh();
    let now = Instant::now();
    assert_eq!(paths.linked("file:///tmp/a.md"), None, "unknown");
    paths.request("/tmp/a.md".into(), now);
    paths.settle(1, false, now);
    assert_eq!(paths.linked("file:///tmp/a.md"), None, "no file");
    paths.request("/tmp/a.md".into(), now + FRESH);
    paths.settle(2, true, now);
    assert_eq!(paths.linked("file:///tmp/a.md"), Some("/tmp/a.md".into()));
    paths.request("/tmp/a.html".into(), now);
    paths.settle(3, true, now);
    assert_eq!(
        paths.linked("file:///tmp/a.html"),
        None,
        "a page, known or not"
    );
    assert_eq!(paths.linked("https://a.b/x"), None);
}

#[cfg(windows)]
#[test]
fn a_file_url_names_a_drive_path() {
    assert_eq!(local("file:///C:/x/y.md"), Some("C:/x/y.md".into()));
}

#[test]
fn only_an_osc_8_cell_or_a_file_url_is_looked_up_on_hover() {
    use crate::term::links::may_name_file;

    let named = |text: &str, point: Point| {
        let term = parsed(text);
        let hit = hit_at(&term, point).expect("a link");
        may_name_file(&term, point, &hit)
    };
    assert!(named("\x1b]8;;https://a.b\x07ab\x1b]8;;\x07", at(0, 0)));
    assert!(named("file:///tmp/a.md", at(0, 3)));
    assert!(!named("https://a.b/c", at(0, 3)));
}

#[cfg(unix)]
#[test]
fn a_name_no_file_holds_hands_the_check_to_the_next() {
    let term = parsed("Read(x/a.rs)");
    let mut paths = fresh();
    paths.report("/w".into());
    let t0 = Instant::now();
    let press = |paths: &mut Paths| paths.pressed(&term, at(0, 7), t0);
    assert_eq!(
        press(&mut paths),
        Press::Pass(Some(start("/w/Read(x/a.rs", 1)))
    );
    assert_eq!(paths.settle(1, false, t0), (true, None));
    assert_eq!(press(&mut paths), Press::Pass(Some(start("/w/x/a.rs", 2))));
    paths.settle(2, true, t0);
    assert_eq!(press(&mut paths), Press::Open("/w/x/a.rs".into(), None));
}

mod agents;
