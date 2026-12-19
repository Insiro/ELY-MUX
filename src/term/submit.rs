//! Whether bytes the keyboard sends a program end a line, Enter in any encoding.

/// Whether `bytes` press Enter: CR outside a bracketed paste, kitty's `CSI 13 u` but its release, or win32-input-mode's key-down record of VK_RETURN.
pub fn submits(bytes: &[u8]) -> bool {
    let (mut at, mut pasting) = (0, false);
    while at < bytes.len() {
        if bytes[at..].starts_with(b"\x1b[") {
            let body = &bytes[at + 2..];
            let Some(end) = body.iter().position(|byte| (0x40..=0x7e).contains(byte)) else {
                return false;
            };
            let (params, last) = (&body[..end], body[end]);
            match (params, last) {
                (b"200", b'~') => pasting = true,
                (b"201", b'~') => pasting = false,
                _ if !pasting && enter(params, last) => return true,
                _ => {}
            }
            at += 2 + end + 1;
            continue;
        }
        if bytes[at] == b'\r' && !pasting {
            return true;
        }
        at += 1;
    }
    false
}

/// The Enters a terminal keeps.
const KEPT: usize = 8;
/// How long it keeps them: a scan pairs a turn with one up to 3 s before it, every second.
const AGE: std::time::Duration = std::time::Duration::from_secs(10);

/// Adds an Enter at `now` to `entered`, dropping those past `KEPT` or older than `AGE`.
pub fn note(
    entered: &mut std::collections::VecDeque<std::time::SystemTime>,
    now: std::time::SystemTime,
) {
    entered.retain(|at| now.duration_since(*at).is_ok_and(|age| age <= AGE));
    entered.push_back(now);
    while entered.len() > KEPT {
        entered.pop_front();
    }
}

/// kitty's modifier bits a plain Enter may carry: Caps Lock and Num Lock.
const KITTY_LOCKS: u32 = 64 | 128;
/// win32-input-mode's control state a plain Enter may carry: Num Lock, Scroll Lock, Caps Lock and the enhanced block.
const WIN32_LOCKS: u32 = 0x20 | 0x40 | 0x80 | 0x100;

/// A CSI sequence's `params` and final byte `last` press Enter, no Shift, Ctrl or Alt with it, which make a new line in an agent's prompt.
fn enter(params: &[u8], last: u8) -> bool {
    let text = String::from_utf8_lossy(params);
    let mut fields = text.split(';');
    let key = fields.next().and_then(|key| key.split(':').next());
    match last {
        b'u' if key == Some("13") => {
            let mut mods = fields.next().unwrap_or("1").split(':');
            let bits = mods.next().and_then(|bits| bits.parse::<u32>().ok());
            let plain = bits.is_some_and(|bits| bits.saturating_sub(1) & !KITTY_LOCKS == 0);
            plain && mods.next() != Some("3")
        }
        b'_' if key == Some("13") => {
            let (_, _, down) = (fields.next(), fields.next(), fields.next());
            let state = fields.next().and_then(|state| state.parse::<u32>().ok());
            down == Some("1") && state.is_some_and(|state| state & !WIN32_LOCKS == 0)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::submits;

    #[test]
    fn submits_reads_enter_in_every_encoding() {
        assert!(submits(b"\r"));
        assert!(submits(b"ls\r"));
        assert!(submits(b"\x1b[13u"));
        assert!(submits(b"\x1b[13;1u"));
        assert!(submits(b"\x1b[13;1:1u"));
        assert!(submits(b"\x1b[13;65u"), "with Caps Lock");
        assert!(submits(b"\x1b[13;28;13;1;0;1_"));
        assert!(submits(b"\x1b[13;28;13;1;32;1_"), "with Num Lock");
        assert!(!submits(b"\x1b[13;28;13;0;0;1_"), "a release");
        assert!(!submits(b"\x1b[13;1:3u"), "a release under kitty's events");
    }

    #[test]
    fn a_modified_enter_makes_a_new_line_and_submits_nothing() {
        assert!(!submits(b"\x1b[13;2u"), "Shift");
        assert!(!submits(b"\x1b[13;2:1u"));
        assert!(!submits(b"\x1b[13;5u"), "Ctrl");
        assert!(!submits(b"\x1b[13;3u"), "Alt");
        assert!(!submits(b"\x1b[13;28;13;1;48;1_"), "Shift with Num Lock");
        assert!(!submits(b"\x1b[13;28;13;1;8;1_"), "left Ctrl");
        assert!(!submits(b"\x1b[13;28;13;1;2;1_"), "left Alt");
    }

    #[test]
    fn a_bracketed_paste_does_not_submit_but_a_cr_after_it_does() {
        assert!(!submits(b"\x1b[200~a\rb\x1b[201~"));
        assert!(submits(b"\x1b[200~a\rb\x1b[201~\r"));
    }

    #[test]
    fn note_keeps_recent_enters_only() {
        use std::time::{Duration, SystemTime};
        let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        let mut entered = std::collections::VecDeque::new();
        super::note(&mut entered, base);
        super::note(&mut entered, base + Duration::from_secs(11));
        assert_eq!(entered.len(), 1, "an Enter past 10 s goes");
        for at in 0..20 {
            super::note(&mut entered, base + Duration::from_millis(11_000 + at));
        }
        assert_eq!(entered.len(), 8);
    }

    #[test]
    fn plain_keys_do_not_submit() {
        assert!(!submits(b"a"));
        assert!(!submits(b"\x1b[A"));
        assert!(!submits(b"\n"));
        assert!(!submits(b"\x1b[65;30;65;1;0;1_"));
        assert!(!submits(b""));
    }
}
