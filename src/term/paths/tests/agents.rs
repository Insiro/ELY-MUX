//! Lines as Claude Code and Codex print them, each pressed on its name and resolved against real files.

use std::path::{Path, PathBuf};

use alacritty_terminal::{
    event::VoidListener,
    grid::Dimensions,
    index::{Column, Line, Point},
    term::{Config, Term, cell::Flags, test::TermSize},
    vte::ansi::Processor,
};

use super::super::{Paths, is_file};

fn term(text: &str) -> Term<VoidListener> {
    let mut term = Term::new(Config::default(), &TermSize::new(100, 4), VoidListener);
    <Processor>::new().advance(&mut term, text.as_bytes());
    term
}

/// The file the first name known as one at `marker` in `line` names, and its line.
fn opened(folder: &Path, line: &str, marker: &str) -> Option<(PathBuf, Option<u32>)> {
    let term = term(line);
    let (mut text, mut columns) = (String::new(), Vec::new());
    for column in 0..term.columns() {
        let cell = &term.grid()[Point::new(Line(0), Column(column))];
        if !cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            columns.push((text.len(), column));
            text.push(cell.c);
        }
    }
    let at = text.find(marker).expect("the marker");
    let column = columns
        .iter()
        .find(|(byte, _)| *byte == at)
        .expect("a cell")
        .1;
    let mut paths = Paths::new(None);
    paths.report(folder.to_path_buf());
    paths
        .resolved(&term, Point::new(Line(0), Column(column)))
        .into_iter()
        .find(|(path, ..)| is_file(path))
        .map(|(path, line, _)| (path, line))
}

#[test]
fn agent_lines_open_the_file_they_name() {
    let folder = std::env::temp_dir().join(format!("ely-agent-paths-{}", std::process::id()));
    for name in [
        "src/app.rs",
        "src/파일.rs",
        "docs/my notes.md",
        "Makefile",
        "a/b.rs",
    ] {
        let file = folder.join(name);
        std::fs::create_dir_all(file.parent().expect("a parent")).expect("a folder");
        std::fs::write(&file, "x").expect("a file");
    }
    let app = folder.join("src/app.rs");
    let full = format!("Read {}:3", app.display());
    let table: &[(&str, &str, &str, Option<u32>)] = &[
        ("⏺ Update(src/app.rs)", "app", "src/app.rs", None),
        ("⏺ Read(src/app.rs)", "src", "src/app.rs", None),
        (
            "  ⎿  Wrote 12 lines to src/app.rs",
            "app",
            "src/app.rs",
            None,
        ),
        (
            "see [app.rs](src/app.rs:12) now",
            "src/",
            "src/app.rs",
            Some(12),
        ),
        (
            "error at src/app.rs:42:7: oops",
            "app",
            "src/app.rs",
            Some(42),
        ),
        (
            "lines src/app.rs:10-20 changed",
            "app",
            "src/app.rs",
            Some(10),
        ),
        ("see src/app.rs#L5-L9.", "app", "src/app.rs", Some(5)),
        ("• Edited src/app.rs (+3 -1)", "app", "src/app.rs", None),
        ("└ src/app.rs:7", "app", "src/app.rs", Some(7)),
        ("mention @src/app.rs please", "app", "src/app.rs", None),
        ("src/app.rs를 고쳤습니다", "app", "src/app.rs", None),
        ("src/app.rs:3에서 오류", "app", "src/app.rs", Some(3)),
        ("한글 이름 src/파일.rs 입니다", "파일", "src/파일.rs", None),
        (
            "open \"docs/my notes.md\" next",
            "notes",
            "docs/my notes.md",
            None,
        ),
        (
            "open `docs/my notes.md` next",
            "my",
            "docs/my notes.md",
            None,
        ),
        (
            "Search(pattern: \"x\", path: \"src/app.rs\")",
            "app",
            "src/app.rs",
            None,
        ),
        ("--- a/src/app.rs", "app", "src/app.rs", None),
        ("+++ b/src/app.rs", "app", "src/app.rs", None),
        ("diff in a/b.rs stays its own", "b.rs", "a/b.rs", None),
        ("run Makefile.", "Make", "Makefile", None),
        ("(./src/app.rs),", "app", "./src/app.rs", None),
        (&full, "app.rs", "src/app.rs", Some(3)),
    ];
    for &(line, marker, name, number) in table {
        let want = folder.join(name);
        assert_eq!(
            opened(&folder, line, marker),
            Some((want, number)),
            "{line}"
        );
    }
    for (line, marker) in [
        ("a word here", "word"),
        ("v0.1.0 release", "v0"),
        ("src/gone.rs:3", "gone"),
        ("don't see src/missing.rs isn't", "missing"),
    ] {
        assert_eq!(opened(&folder, line, marker), None, "{line}");
    }
    std::fs::remove_dir_all(&folder).expect("the temp folder goes");
}
