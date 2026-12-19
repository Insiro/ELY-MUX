//! Which tab a Codex user turn belongs to: the one tab running Codex in its folder that sent Enter just before it.

use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use super::rollouts::Turn;

/// How long before a turn its tab's Enter may come.
pub const WINDOW: Duration = Duration::from_secs(3);

/// A tab a Codex turn may be: its id, its shell's folder, whether Codex runs under it, and its recent Enters.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub pane: String,
    pub folder: PathBuf,
    pub codex: bool,
    pub entered: Vec<SystemTime>,
}

/// Where a turn goes.
#[derive(Debug, PartialEq, Eq)]
pub enum Pairing {
    Tab(String),
    /// This many tabs fit, so none takes it.
    Ambiguous(usize),
    None,
}

/// The one tab running Codex in `turn`'s folder with an Enter at most `WINDOW` before it.
pub fn pair(turn: &Turn, tabs: &[Candidate]) -> Pairing {
    let earliest = turn
        .at
        .checked_sub(WINDOW)
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let fits: Vec<&Candidate> = tabs
        .iter()
        .filter(|tab| tab.codex && same_folder(&tab.folder, &turn.cwd))
        .filter(|tab| {
            tab.entered
                .iter()
                .any(|at| earliest <= *at && *at <= turn.at)
        })
        .collect();
    match fits.as_slice() {
        [] => Pairing::None,
        [one] => Pairing::Tab(one.pane.clone()),
        many => Pairing::Ambiguous(many.len()),
    }
}

/// Whether two paths name one folder: on Windows by either separator and any case; elsewhere byte for byte, else as their links resolve, on macOS in any case, as its volumes mostly read names; a last separator aside.
pub fn same_folder(a: &Path, b: &Path) -> bool {
    let plain = |path: &Path| {
        let text = path.to_string_lossy();
        let text = if cfg!(windows) {
            text.replace('/', "\\").to_lowercase()
        } else {
            text.into_owned()
        };
        let separator = if cfg!(windows) { '\\' } else { '/' };
        match text.trim_end_matches(separator) {
            "" => text,
            trimmed => trimmed.to_string(),
        }
    };
    if plain(a) == plain(b) {
        return true;
    }
    if cfg!(windows) {
        return false;
    }
    let real = |path: &Path| {
        let real = std::fs::canonicalize(path)
            .ok()?
            .to_string_lossy()
            .into_owned();
        Some(if cfg!(target_os = "macos") {
            real.to_lowercase()
        } else {
            real
        })
    };
    real(a).zip(real(b)).is_some_and(|(a, b)| a == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(cwd: &str) -> Turn {
        Turn {
            id: "01a28854-b91e-7891-ac2b-1568eb28d6a9".into(),
            cwd: cwd.into(),
            at: SystemTime::UNIX_EPOCH + Duration::from_secs(1000),
        }
    }

    fn tab(pane: &str, folder: &str, codex: bool, entered: &[i64]) -> Candidate {
        let at = |secs: i64| {
            let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
            match secs >= 0 {
                true => base + Duration::from_secs(secs as u64),
                false => base - Duration::from_secs(secs.unsigned_abs()),
            }
        };
        Candidate {
            pane: pane.into(),
            folder: folder.into(),
            codex,
            entered: entered.iter().copied().map(at).collect(),
        }
    }

    #[cfg(windows)]
    const DIR: &str = r"D:\Dev\x";
    #[cfg(unix)]
    const DIR: &str = "/dev/x";

    #[test]
    fn one_recent_enter_takes_the_turn() {
        let tabs = [tab("a", DIR, true, &[-1]), tab("b", DIR, true, &[])];
        assert_eq!(pair(&turn(DIR), &tabs), Pairing::Tab("a".into()));
    }

    #[test]
    fn two_tabs_entering_inside_the_window_take_nothing() {
        let tabs = [tab("a", DIR, true, &[-1]), tab("b", DIR, true, &[-2])];
        assert_eq!(pair(&turn(DIR), &tabs), Pairing::Ambiguous(2));
    }

    #[test]
    fn a_tab_without_codex_or_without_a_recent_enter_takes_nothing() {
        assert_eq!(
            pair(&turn(DIR), &[tab("a", DIR, false, &[-1])]),
            Pairing::None
        );
        assert_eq!(
            pair(&turn(DIR), &[tab("a", DIR, true, &[-4])]),
            Pairing::None
        );
        assert_eq!(
            pair(&turn(DIR), &[tab("a", DIR, true, &[1])]),
            Pairing::None
        );
        assert_eq!(pair(&turn(DIR), &[tab("a", DIR, true, &[])]), Pairing::None);
        let elsewhere = if cfg!(windows) { r"D:\Dev\y" } else { "/dev/y" };
        assert_eq!(
            pair(&turn(DIR), &[tab("a", elsewhere, true, &[-1])]),
            Pairing::None
        );
    }

    #[test]
    fn a_later_enter_hides_no_earlier_one() {
        let tabs = [tab("a", DIR, true, &[-1, 1])];
        assert_eq!(pair(&turn(DIR), &tabs), Pairing::Tab("a".into()));
        let both = [tab("a", DIR, true, &[-1, 1]), tab("b", DIR, true, &[-2])];
        assert_eq!(pair(&turn(DIR), &both), Pairing::Ambiguous(2));
    }

    #[test]
    fn the_window_holds_its_edges() {
        assert_eq!(
            pair(&turn(DIR), &[tab("a", DIR, true, &[-3])]),
            Pairing::Tab("a".into())
        );
        assert_eq!(
            pair(&turn(DIR), &[tab("a", DIR, true, &[0])]),
            Pairing::Tab("a".into())
        );
    }

    #[cfg(windows)]
    #[test]
    fn same_folder_reads_windows_spellings() {
        assert!(same_folder(Path::new(r"D:\Dev\x"), Path::new("d:/dev/x/")));
        assert!(!same_folder(
            Path::new(r"D:\Dev\x"),
            Path::new(r"D:\Dev\xy")
        ));
    }

    #[cfg(unix)]
    #[test]
    fn same_folder_follows_a_link_and_on_macos_any_case() {
        let dir = std::env::temp_dir().join(format!("ely-pair-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Real")).unwrap();
        std::os::unix::fs::symlink(dir.join("Real"), dir.join("link")).unwrap();
        assert!(same_folder(&dir.join("link"), &dir.join("Real")));
        assert!(!same_folder(&dir.join("link"), &dir));
        if cfg!(target_os = "macos") {
            assert!(same_folder(&dir.join("real"), &dir.join("Real")));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn same_folder_keeps_case_on_unix() {
        assert!(!same_folder(Path::new("/a/B"), Path::new("/a/b")));
        assert!(same_folder(Path::new("/a/b/"), Path::new("/a/b")));
    }
}
