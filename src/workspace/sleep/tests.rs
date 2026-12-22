use super::*;

const ID: &str = "0b5f8c4e-6b7a-4d2e-9f1a-2c3d4e5f6a7b";

#[cfg(unix)]
const FOLDER: &str = "/p/app";
#[cfg(windows)]
const FOLDER: &str = r"C:\p\app";

fn running(agent: Option<bool>, at_work: bool, runs: bool) -> Running {
    Running {
        stays: false,
        agent,
        at_work,
        runs,
    }
}

fn losses(of: &[Running]) -> Losses {
    let mut losses = Losses::default();
    for running in of {
        losses.count(*running);
    }
    losses
}

fn term() -> SavedTerm {
    SavedTerm {
        name: "build".into(),
        title: "~/app".into(),
        shell: "/bin/zsh".into(),
        args: vec!["-l".into()],
        folder: Some(FOLDER.into()),
        claude: Some(ID.into()),
        codex: None,
        screen: "$ make\nok".into(),
        screen_at: 9,
        viewed: Some(FOLDER.into()),
    }
}

#[test]
fn idle_shells_and_idle_agents_that_resume_ask_nothing() {
    let idle = losses(&[
        running(None, false, false),
        // Its shell runs it, which is no command of its own.
        running(Some(true), false, true),
        running(Some(true), false, false),
    ]);
    assert_eq!(idle, Losses::default());
    assert!(!idle.ask());
}

#[test]
fn each_loss_asks_and_is_counted_once() {
    let some = losses(&[
        running(Some(true), true, true),
        running(Some(true), true, false),
        running(None, false, true),
        // An agent at work that cannot resume is lost, not stopped.
        running(Some(false), true, true),
        running(Some(false), false, false),
        running(None, false, false),
    ]);
    let counted = Losses {
        working: 2,
        commands: 1,
        unknown: 2,
        ..Losses::default()
    };
    assert_eq!(some, counted);
    let told: Vec<_> = some.told().collect();
    assert_eq!(
        told,
        [
            ("et.sleep.working", 2),
            ("et.sleep.commands", 1),
            ("et.sleep.unknown", 2)
        ]
    );
    for one in [
        running(Some(true), true, false),
        running(None, false, true),
        running(Some(false), false, false),
    ] {
        assert!(losses(&[one]).ask(), "{one:?}");
    }
}

#[test]
fn unsaved_edits_are_told_but_ask_nothing_alone() {
    let mut losses = Losses {
        edited: 1,
        ..Losses::default()
    };
    assert!(!losses.ask());
    losses.diffs = 1;
    assert!(losses.ask());
    let told: Vec<_> = losses.told().collect();
    assert_eq!(told, [("et.sleep.diffs", 1), ("et.sleep.edited", 1)]);
}

#[test]
fn a_terminal_that_stays_is_told_as_staying_and_asks_nothing() {
    let stays = Running {
        stays: true,
        ..running(Some(true), true, true)
    };
    let held = losses(&[stays]);
    assert!(!held.ask());
    assert_eq!(held.told().collect::<Vec<_>>(), [("et.sleep.awake", 1)]);
}

#[test]
fn the_user_is_asked_again_only_when_more_would_go() {
    let told = losses(&[running(None, false, true), running(Some(true), true, true)]);
    assert!(!told.passes(&told));
    assert!(!Losses::default().passes(&told), "all ended meanwhile");
    // Fewer agents at work make up for no command more.
    let commands = losses(&[running(None, false, true), running(None, false, true)]);
    assert!(commands.passes(&told));
    let edited = Losses { edited: 3, ..told };
    assert!(!edited.passes(&told), "edits stay");
}

#[test]
fn an_agent_sleeps_only_where_its_launch_could_start_it_again() {
    assert_eq!(stays(false, true, true), None);
    assert_eq!(stays(false, true, false), Some("et.sleep.no_resume"));
    assert_eq!(stays(false, false, false), None, "a plain program");
    assert_eq!(stays(true, true, true), Some("et.sleep.restarting"));
}

#[test]
fn a_tab_sleeps_as_a_quit_would_write_it() {
    assert_eq!(asleep(Some(SavedTab::Terminal(term()))), Ok(term()));
    assert_eq!(asleep(None), Err("et.sleep.unkept"));
}

#[test]
fn a_tab_the_file_cannot_keep_stays_awake() {
    let relative = SavedTerm {
        folder: Some("app".into()),
        ..term()
    };
    let odd = SavedTerm {
        claude: Some("not-an-id".into()),
        ..term()
    };
    for bad in [relative, odd] {
        let kept = Some(SavedTab::Terminal(bad));
        assert_eq!(asleep(kept), Err("et.sleep.unkept"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let folder = std::ffi::OsStr::from_bytes(b"/a\xff").into();
        let kept = Some(SavedTab::Terminal(SavedTerm {
            folder: Some(folder),
            ..term()
        }));
        assert_eq!(asleep(kept), Err("et.sleep.unkept"));
    }
}

#[test]
fn a_row_shows_its_sleep_until_a_terminal_runs() {
    assert!(quiet([(true, false), (true, false)]));
    assert!(quiet([(false, false), (true, false)]), "one of its homes");
    assert!(!quiet([(true, false), (true, true)]), "one runs");
    assert!(!quiet([(false, false)]), "asleep since the start alone");
    assert!(!quiet([]));
}

#[test]
fn an_agent_is_at_work_under_an_error_too() {
    use crate::term::{Record, Records, State};
    let record = |state| Record {
        state,
        kind: None,
        progress: None,
        app: None,
        title: None,
        msg: None,
    };
    let mut records = Records::default();
    records.report("a".into(), record(State::Error), None);
    records.report("b".into(), record(State::Done), None);
    records.report("c".into(), record(State::Idle), None);
    assert!(!records.at_work());
    for state in [State::Working, State::Blocked] {
        records.report("c".into(), record(state), None);
        assert!(records.at_work(), "{state:?}");
    }
    records.report("c".into(), record(State::Working), None);
    let shown = records.shown().map(|(_, record)| record.state);
    assert_eq!(shown, Some(State::Error), "its row shows the error");
}
