//! PSReadLine 2.0's pair, rewritten only in the line read.

use super::{
    super::legacy::{LEGACY, PLAIN},
    *,
};

/// A line PowerShell reads under PSReadLine 2.0, then a command's output with the same pair.
const PSREADLINE: &[u8] =
    b"\x1b]133;A\x07> \x1b]133;B\x07\x1b[93mGet\x1b[37m\x1b[40m -x\x1b]133;C\x07\x1b[37m\x1b[40mout";

#[test]
fn psreadline_2_0_s_white_on_black_draws_in_default_colors_only_in_the_line_read() {
    use alacritty_terminal::vte::ansi::{Color, NamedColor};
    let term = parsed(PSREADLINE, 20, 2);
    let ground = |column| term.grid()[Line(0)][Column(column)].bg;
    let typed = if cfg!(windows) {
        Color::Named(NamedColor::Background)
    } else {
        Color::Named(NamedColor::Black)
    };
    assert_eq!(ground(5), typed, "the space after Get");
    assert_eq!(
        ground(8),
        Color::Named(NamedColor::Black),
        "a command's output"
    );
    let whole = passed(&[PSREADLINE]);
    for at in 0..=PSREADLINE.len() {
        let (head, tail) = PSREADLINE.split_at(at);
        assert_eq!(passed(&[head, tail]), whole, "split at {at}");
    }
}

#[test]
fn near_misses_of_psreadline_s_pair_pass_as_they_came() {
    let read = |tail: &[u8]| [b"\x1b]133;A\x07\x1b]133;B\x07".as_slice(), tail].concat();
    let line = passed(&[&read(b"")]);
    for tail in [
        b"\x1b[37m\x1b[41m".as_slice(),
        b"\x1b[37mx\x1b[40m",
        b"\x1b[37m\x1b]0;t\x07",
    ] {
        assert_eq!(
            passed(&[&read(tail)]),
            [&line[..], tail].concat(),
            "{tail:?}"
        );
    }
    let doubled = passed(&[&read(b"\x1b[37m\x1b[37m\x1b[40m")]);
    let pair = if cfg!(windows) {
        [b"\x1b[37m".as_slice(), PLAIN].concat()
    } else {
        LEGACY.to_vec()
    };
    assert_eq!(doubled, [&line[..], b"\x1b[37m", &pair].concat());
}

#[test]
fn the_line_read_runs_from_b_to_a_or_c_as_click_reads_it() {
    let pair: &[u8] = if cfg!(windows) { PLAIN } else { LEGACY };
    for (marks, rewrites) in [
        (b"\x1b]133;B\x07".as_slice(), true),
        (b"\x1b]133;B\x07\x1b]133;D;0\x07", true),
        (b"\x1b]133;B\x07\x1b]133;C\x07", false),
        (b"\x1b]133;B\x07\x1b]133;A\x07", false),
        (b"\x1b]133;D;0\x07", false),
    ] {
        let mut prompts = Prompts::default();
        let mut out = prompts.pass(marks).to_vec();
        out.extend_from_slice(prompts.pass(LEGACY));
        let tail = if rewrites { pair } else { LEGACY };
        assert!(out.ends_with(tail), "{marks:?}: {out:?}");
    }
}

#[test]
fn a_whole_sgr_passes_at_once_so_a_reset_finds_ground() {
    for before in [b"\x1b]133;B\x07".as_slice(), b"\x1b]133;B"] {
        let mut prompts = Prompts::default();
        let mut out = prompts.pass(before).to_vec();
        out.extend_from_slice(prompts.pass(b"\x1b[37m"));
        assert!(out.ends_with(b"\x1b[37m"), "{before:?}: {out:?}");
        assert!(prompts.ground(), "{before:?}: a whole SGR leaves ground");
        assert_eq!(prompts.held(), 0, "{before:?}");
        let out = prompts.pass(&[RESET, b"x"].concat()).to_vec();
        assert_eq!(out, [RESET, b"x"].concat(), "{before:?}");
        prompts.pass(b"\x1b[37m\x1b");
        assert!(
            !prompts.ground(),
            "{before:?}: half the second waits outside ground"
        );
    }
}

#[test]
fn the_pair_after_an_escape_that_ended_another_sequence_is_rewritten_too() {
    let pair: &[u8] = if cfg!(windows) { PLAIN } else { LEGACY };
    for (before, rewrites) in [
        (b"\x1b]133;B".as_slice(), true),
        (b"\x1b]133;A\x07\x1b]133;B", true),
        (b"\x1b]133;B\x07\x1b", true),
        (b"\x1b]133;B\x07\x1b]0;t", true),
        (b"\x1b]133;B\x07\x1bP1", true),
        (b"\x1b]133;B\x07\x1b]133;C", false),
    ] {
        let read = [before, LEGACY].concat();
        let whole = passed(&[&read]);
        let tail = if rewrites { pair } else { LEGACY };
        assert!(whole.ends_with(tail), "{before:?}: {whole:?}");
        for at in 0..=read.len() {
            let (head, rest) = read.split_at(at);
            assert_eq!(passed(&[head, rest]), whole, "{before:?} split at {at}");
        }
    }
}
