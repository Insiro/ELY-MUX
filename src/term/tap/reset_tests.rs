//! Which command ends reset the input modes: the shell's own D after its own C.

use super::*;

/// Resets the rewriter writes for `marks`, each `(body, group)` read alone in session 10, whose group leader reads as a shell.
fn resets(marks: &[(&str, i32)]) -> usize {
    let (events, _heard) = futures::channel::mpsc::unbounded();
    let (mut kitty, mut titles, mut named, mut last) =
        (Kitty::default(), Titles::default(), false, None);
    let mut rewriter = Prompts::default();
    for &(body, group) in marks {
        report(
            Found::Osc(body.as_bytes(), body.len()),
            &events,
            10,
            &mut last,
            (&mut kitty, &mut titles, &mut named, &mut rewriter),
            &|| Some(group),
            &|_, _| true,
        );
        rewriter.pass(format!("\x1b]{body}\x07").as_bytes());
    }
    rewriter.resets
}

#[test]
fn the_shell_s_d_resets_only_after_its_own_c() {
    assert_eq!(
        resets(&[
            ("133;C;aid=elyterminal", 10),
            ("133;D;0;aid=elyterminal", 10)
        ]),
        1
    );
    // fish 4.3 marks its own C and D unnamed.
    assert_eq!(resets(&[("133;C", 10), ("133;D;0", 10)]), 1);
    // A remote shell's C and D over ssh are another group's.
    assert_eq!(
        resets(&[
            ("133;C;aid=elyterminal", 20),
            ("133;D;0;aid=elyterminal", 20)
        ]),
        0
    );
}

#[test]
fn a_background_job_s_d_at_the_prompt_resets_nothing() {
    let prompt = [("133;A;aid=elyterminal", 10), ("133;B", 10)];
    assert_eq!(resets(&[prompt[0], prompt[1], ("133;D;0", 10)]), 0);
    assert_eq!(
        resets(&[prompt[0], prompt[1], ("133;D;0;aid=elyterminal", 10)]),
        0
    );
}

#[test]
fn bash_3_2_s_redrawn_d_resets_nothing() {
    // bash 3.2 sends no C, and readline sends PS1's D again at each redraw.
    let redraw = ("133;D;0;aid=elyterminal", 10);
    assert_eq!(resets(&[redraw, redraw, redraw]), 0);
}

#[cfg(unix)]
#[test]
fn a_job_ctrl_z_stopped_keeps_its_modes_until_it_ends() {
    let stopped = format!("133;D;{};aid=elyterminal", 128 + libc::SIGTSTP);
    let c = ("133;C;aid=elyterminal", 10);
    assert_eq!(resets(&[c, (&stopped, 10)]), 0, "Ctrl-Z");
    // `fg` is a command of its own.
    assert_eq!(
        resets(&[c, (&stopped, 10), c, ("133;D;0;aid=elyterminal", 10)]),
        1
    );
}
