use super::*;

const ID: &str = "0b5f8c4e-6b7a-4d2e-9f1a-2c3d4e5f6a7b";

fn running(agent: Option<bool>, need: Need, busy: bool) -> Running {
    Running { agent, need, busy }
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
        folder: Some("/p/app".into()),
        claude: Some(ID.into()),
        codex: None,
        screen: "$ make\nok".into(),
        screen_at: 9,
        viewed: Some("/p/app-wt".into()),
    }
}

#[test]
fn idle_shells_and_idle_agents_that_resume_ask_nothing() {
    let idle = losses(&[
        running(None, Need::Calm, false),
        running(None, Need::Error, false),
        // Its shell runs it, which is no command of its own.
        running(Some(true), Need::Calm, true),
        running(Some(true), Need::Done, true),
        running(Some(true), Need::Bell, false),
    ]);
    assert_eq!(idle, Losses::default());
    assert!(!idle.ask());
}

#[test]
fn each_loss_asks_and_is_counted_once() {
    let some = losses(&[
        running(Some(true), Need::Working, true),
        running(Some(true), Need::Waiting, false),
        running(None, Need::Calm, true),
        // An agent at work that cannot resume is lost, not stopped.
        running(Some(false), Need::Working, true),
        running(Some(false), Need::Calm, false),
        running(None, Need::Calm, false),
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
        running(Some(true), Need::Waiting, false),
        running(None, Need::Calm, true),
        running(Some(false), Need::Calm, false),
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
fn a_tab_sleeps_as_a_quit_would_write_it() {
    let kept = SavedTab::Terminal(term());
    assert_eq!(asleep(Some(kept.clone()), false, true), Ok(term()));
    assert_eq!(
        asleep(Some(kept.clone()), true, true),
        Err("et.sleep.restarting")
    );
    assert_eq!(asleep(Some(kept), false, false), Err("et.sleep.no_resume"));
    assert_eq!(asleep(None, false, true), Err("et.sleep.unkept"));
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
        assert_eq!(asleep(kept, false, true), Err("et.sleep.unkept"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let folder = std::ffi::OsStr::from_bytes(b"/a\xff").into();
        let kept = Some(SavedTab::Terminal(SavedTerm {
            folder: Some(folder),
            ..term()
        }));
        assert_eq!(asleep(kept, false, true), Err("et.sleep.unkept"));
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
