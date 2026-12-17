//! HTML in a tab on macOS and Windows: the file itself in a web view, so styles and pictures beside it load.

#[cfg(windows)]
pub mod windows;

use std::{fmt::Write as _, path::Path, time::UNIX_EPOCH};

use super::read::Stamp;

/// `path` as a `file://` address, stamped so a change loads afresh; none for a path not in UTF-8 or a Windows device's.
pub fn file_url(path: &Path, stamp: &Stamp) -> Option<String> {
    address(path.to_str()?, cfg!(windows), stamp)
}

/// `text`'s address, each byte outside a path's plain set escaped; a Windows path's backslashes turn to slashes, `\\?\` before a drive or `UNC` goes, a drive gains a leading slash and a share's server is the host, kept as written; none for `\\.\` or another `\\?\`.
pub(super) fn address(text: &str, windows: bool, stamp: &Stamp) -> Option<String> {
    let path = if windows {
        let slashed = text.replace('\\', "/");
        if slashed.starts_with("//./") {
            return None;
        }
        match (
            slashed.strip_prefix("//?/UNC/"),
            slashed.strip_prefix("//?/"),
        ) {
            (Some(share), _) => format!("//{share}"),
            (None, Some(local)) if drive(local) => local.to_string(),
            (None, Some(_)) => return None,
            (None, None) => slashed,
        }
    } else {
        text.to_string()
    };
    let mut url = String::from("file://");
    let rest = match path.strip_prefix("//") {
        Some(share) if windows => {
            let (host, rest) = share.split_at(share.find('/').unwrap_or(share.len()));
            for byte in host.bytes() {
                match byte {
                    b'A'..=b'Z'
                    | b'a'..=b'z'
                    | b'0'..=b'9'
                    | b'-'
                    | b'.'
                    | b'_'
                    | b'~'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'=' => url.push(byte as char),
                    _ => write!(url, "%{byte:02X}").expect("a String takes writes"),
                }
            }
            rest
        }
        _ => {
            if windows && !path.starts_with('/') {
                url.push('/');
            }
            path.as_str()
        }
    };
    for byte in rest.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                url.push(byte as char)
            }
            b':' if windows => url.push(':'),
            _ => write!(url, "%{byte:02X}").expect("a String takes writes"),
        }
    }
    let nanos = (stamp.mtime)
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos());
    write!(url, "?v={nanos}-{}", stamp.len).expect("a String takes writes");
    Some(url)
}

/// Whether `path` starts with a drive, `C:/`.
fn drive(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/'
}
