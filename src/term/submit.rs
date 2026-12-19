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

/// A CSI sequence's `params` and final byte `last` press Enter.
fn enter(params: &[u8], last: u8) -> bool {
    let text = String::from_utf8_lossy(params);
    let mut fields = text.split(';');
    let key = fields.next().and_then(|key| key.split(':').next());
    match last {
        b'u' if key == Some("13") => {
            let event = fields.next().and_then(|mods| mods.split(':').nth(1));
            event != Some("3")
        }
        b'_' if key == Some("13") => fields.nth(2) == Some("1"),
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
        assert!(submits(b"\x1b[13;2:1u"));
        assert!(submits(b"\x1b[13;28;13;1;0;1_"));
        assert!(!submits(b"\x1b[13;28;13;0;0;1_"), "a release");
        assert!(!submits(b"\x1b[13;1:3u"), "a release under kitty's events");
    }

    #[test]
    fn a_bracketed_paste_does_not_submit_but_a_cr_after_it_does() {
        assert!(!submits(b"\x1b[200~a\rb\x1b[201~"));
        assert!(submits(b"\x1b[200~a\rb\x1b[201~\r"));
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
