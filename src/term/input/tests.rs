use super::*;

#[test]
fn a_record_press_takes_its_repeats_and_release_with_it() {
    let plain = Kitty::default();
    // Ctrl-Shift-] goes as a record; Ctrl and Shift come up while ] repeats and types.
    assert!(records(plain, Action::Press, false, false));
    assert!(records(plain, Action::Repeat, true, true));
    assert!(records(plain, Action::Release, true, true));
    // A key that types goes as text, and so does its release.
    assert!(!records(plain, Action::Press, true, false));
    assert!(!records(plain, Action::Repeat, true, false));
    assert!(!records(plain, Action::Release, true, false));
    let kitty = Kitty {
        disambiguate: true,
        ..plain
    };
    assert!(
        !records(kitty, Action::Press, false, false),
        "kitty's flags go first"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn an_editing_press_takes_its_repeats_and_release_with_it() {
    let editing = Some(Went::Editing);
    assert!(edits(Action::Press, None, true));
    assert!(
        !edits(Action::Press, editing, false),
        "a press goes by its own keys"
    );
    // Option came up while Left repeats and lets go: still the editing key's.
    assert!(edits(Action::Repeat, editing, false));
    assert!(edits(Action::Release, editing, false));
    // Option went down while Left was held: Left's own release still goes.
    assert!(!edits(Action::Repeat, Some(Went::Bytes), true));
    assert!(!edits(Action::Release, Some(Went::Bytes), true));
    assert!(
        edits(Action::Repeat, None, true),
        "a repeat of an unseen press"
    );
}
