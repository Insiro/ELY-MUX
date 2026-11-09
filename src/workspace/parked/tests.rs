use std::path::{Path, PathBuf};

use super::*;
use crate::projects::store::State;

const ID: &str = "0b5f8c4e-6b7a-4d2e-9f1a-2c3d4e5f6a7b";

fn parked(claude: Option<&str>) -> Parked {
    Parked {
        home: Home::Tree {
            project: "/p".into(),
            path: "/p/wt".into(),
        },
        name: "build".into(),
        renamed: true,
        folder: Some("/p/wt/src".into()),
        shell: "/bin/zsh".into(),
        args: vec!["-l".into()],
        claude: claude.map(str::to_string),
        codex: None,
        saved: 1_700_000_000,
        screen: "$ make\nok".into(),
    }
}

#[test]
fn a_saved_tab_round_trips_and_a_file_without_any_loads() {
    let mut state = State::empty();
    state.parked = vec![parked(Some(ID)), parked(None)];
    let text = serde_json::to_string(&state).unwrap();
    assert_eq!(serde_json::from_str::<State>(&text).unwrap(), state);
    let empty = serde_json::to_string(&State::empty()).unwrap();
    assert!(!empty.contains("parked"), "none saved writes none");
    let old = r#"{"version":1,"selected":"others","projects":[],"others":{"shown":0,"tabs":[]}}"#;
    assert!(
        serde_json::from_str::<State>(old)
            .unwrap()
            .parked
            .is_empty()
    );
}

#[test]
fn a_shell_resumes_in_its_folder_else_its_home_s() {
    let tab = parked(None);
    let all = resume(&tab, |_| true);
    assert_eq!(all.folder, Some(PathBuf::from("/p/wt/src")));
    assert!(!all.moved && all.claude.is_none());
    let gone = resume(&tab, |path: &Path| path == Path::new("/p/wt"));
    assert_eq!(gone.folder, Some(PathBuf::from("/p/wt")));
    assert!(gone.moved);
    let none = resume(&tab, |_| false);
    assert_eq!((none.folder, none.moved), (None, true));
}

#[test]
fn codex_resumes_by_its_id_in_its_folder_alone() {
    let mut tab = parked(None);
    tab.codex = Some(ID.into());
    let plan = resume(&tab, |_| true);
    assert_eq!(plan.claude, Some((ID.to_string(), Mode::Codex)));
    let moved = resume(&tab, |path: &Path| path == Path::new("/p/wt"));
    assert!(moved.moved && moved.claude.is_none());
    assert_eq!(
        crate::projects::claude::env(ID, Mode::Codex),
        format!("codex:{ID}")
    );
    let mut state = State::empty();
    state.parked = vec![tab];
    let text = serde_json::to_string(&state).unwrap();
    assert_eq!(serde_json::from_str::<State>(&text).unwrap(), state);
}

#[test]
fn claude_resumes_by_its_id() {
    let plan = resume(&parked(Some(ID)), |_| true);
    assert_eq!(plan.claude, Some((ID.to_string(), Mode::Resume)));
    let moved = resume(&parked(Some(ID)), |path: &Path| path == Path::new("/p/wt"));
    assert!(
        moved.moved && moved.claude.is_none(),
        "Claude ties its id to the folder"
    );
    assert_eq!(
        crate::projects::claude::env(ID, Mode::Resume),
        format!("resume:{ID}")
    );
}

#[test]
fn only_absolute_utf8_folders_are_kept() {
    assert_eq!(keepable(Path::new("/a")), Some(PathBuf::from("/a")));
    assert_eq!(keepable(Path::new("a")), None);
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let bad = Path::new(std::ffi::OsStr::from_bytes(b"/a\xff"));
        assert_eq!(keepable(bad), None);
    }
}

#[test]
fn past_fifty_the_oldest_go() {
    let mut kept: Vec<Parked> = (0..KEPT as u64 + 3)
        .map(|at| Parked {
            saved: 1_000 + (at * 7) % 53,
            name: format!("t{at}"),
            ..parked(None)
        })
        .collect();
    let oldest: Vec<u64> = {
        let mut saved: Vec<u64> = kept.iter().map(|p| p.saved).collect();
        saved.sort();
        saved[..3].to_vec()
    };
    assert_eq!(cap(&mut kept), 3);
    assert_eq!(kept.len(), KEPT);
    assert!(kept.iter().all(|p| !oldest.contains(&p.saved)));
    assert_eq!(cap(&mut kept), 0);
}

#[test]
fn a_home_lists_its_own_saved_tabs_newest_first() {
    let at = |saved, name: &str, home: &Home| Parked {
        saved,
        name: name.into(),
        home: home.clone(),
        ..parked(None)
    };
    let (tree, other) = (parked(None).home, Home::Others);
    let kept = vec![
        at(10, "old", &tree),
        at(30, "new", &tree),
        at(20, "elsewhere", &other),
        at(30, "tie, saved after", &tree),
    ];
    let names: Vec<&str> = of_home(&kept, &tree)
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(names, ["tie, saved after", "new", "old"]);
    assert_eq!(of_home(&kept, &other).len(), 1);
    assert!(of_home(&[], &tree).is_empty());
}

#[test]
fn a_saved_tab_is_called_by_its_name_title_then_command() {
    let args = vec!["--resume".to_string(), "x".to_string()];
    assert_eq!(label(" mine ", "title", "/bin/zsh", &[]), "mine");
    assert_eq!(
        label("", "✳ 키오스크 정리", "/bin/zsh", &[]),
        "✳ 키오스크 정리"
    );
    assert_eq!(
        label("", " ", "/usr/local/bin/claude", &args),
        "claude --resume x"
    );
    assert_eq!(label("", "", "", &[]), crate::identity::name());
}

#[test]
fn a_saved_tab_is_known_by_its_home_and_time() {
    let tab = parked(None);
    let renamed = Parked {
        name: "other".into(),
        ..parked(None)
    };
    assert!(same(&renamed, &tab));
    assert!(!same(
        &Parked {
            saved: 1,
            ..parked(None)
        },
        &tab
    ));
    assert!(!same(
        &Parked {
            home: Home::Others,
            ..parked(None)
        },
        &tab
    ));
}

#[test]
fn a_rename_keeps_a_name_and_refuses_an_empty_one() {
    let mut tab = Parked {
        renamed: false,
        ..parked(None)
    };
    assert!(!rename(&mut tab, "  "));
    assert_eq!((tab.name.as_str(), tab.renamed), ("build", false));
    assert!(rename(&mut tab, " deploy "));
    assert_eq!((tab.name.as_str(), tab.renamed), ("deploy", true));
}
