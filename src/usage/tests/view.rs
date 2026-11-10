use super::super::{
    Limits, Window,
    summary::{Bar, Level, any_live, bar, level},
    view::count,
};

#[test]
fn token_counts_read_short() {
    assert_eq!(
        (count(999), count(68_121), count(779_913)),
        ("999".into(), "68k".into(), "779k".into())
    );
    assert_eq!(count(1_250_000), "1.2M");
}

#[test]
fn a_bar_turns_amber_then_red_as_meters_do() {
    assert_eq!(level(79.9), Level::Calm);
    assert_eq!(level(80.0), Level::Warn);
    assert_eq!(level(94.9), Level::Warn);
    assert_eq!(level(95.0), Level::Danger);
    assert_eq!(level(120.0), Level::Danger);
}

#[test]
fn the_summary_shows_only_the_weekly_window() {
    let window = |percent, resets_at, minutes| {
        Some(Window {
            percent,
            resets_at,
            minutes,
        })
    };
    let codex = Limits {
        five_hour: window(9.0, 100, Some(300)),
        seven_day: window(1.0, 5, None),
        spend: window(50.0, 100, None),
    };
    assert_eq!(
        bar(&codex, 50),
        Some(Bar {
            key: "7d",
            span: "7d".into(),
            percent: None,
            resets_at: 5,
        })
    );
    assert!(!any_live(&[None, Some(&codex)], 50));
    let claude = Limits {
        five_hour: window(9.0, 100, Some(300)),
        seven_day: window(41.0, 100, None),
        spend: None,
    };
    assert_eq!(
        bar(&claude, 50),
        Some(Bar {
            key: "7d",
            span: "7d".into(),
            percent: Some(41.0),
            resets_at: 100,
        })
    );
    assert!(any_live(&[Some(&claude), Some(&codex)], 50));
    assert!(!any_live(&[Some(&claude), None], 500));
    let hourly = Limits {
        five_hour: window(9.0, 100, Some(300)),
        seven_day: None,
        spend: None,
    };
    assert_eq!(bar(&hourly, 50), None);
    assert!(!any_live(&[Some(&hourly), None], 50));
    assert!(!any_live(&[None, None], 0));
}
