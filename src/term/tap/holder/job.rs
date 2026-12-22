//! Whether a terminal runs a program, not only a shell that reads its prompt.

use super::*;

/// Whether `group` leads terminal `pid` as a job, not as a shell that reads its prompt; `marked` as the shell marks its commands' starts, which then tell its own subshells.
#[cfg(unix)]
pub(in crate::term) fn works(group: i32, marked: bool, pid: u32) -> bool {
    match shell(group, pid) {
        Some((group, _)) => !marked && !alone(group, pid),
        None => !plain(group, pid),
    }
}

/// Whether `group`'s leader is a shell whose options are not known here, given none but options, or `login`.
#[cfg(unix)]
fn plain(group: i32, pid: u32) -> bool {
    const SHELLS: [&str; 8] = ["sh", "dash", "ash", "ksh", "mksh", "csh", "tcsh", "login"];
    let known = leader(group, pid).is_some_and(|exe| {
        (exe.file_name().and_then(|name| name.to_str())).is_some_and(|name| SHELLS.contains(&name))
    });
    known
        && crate::term::unix::args(group).is_ok_and(|args| {
            args.len() <= 1
                || args[1..]
                    .iter()
                    .all(|arg| arg.starts_with('-') && arg != "-c")
        })
        && alone(group, pid)
}

/// Whether shell `pid` runs a program, not a shell that reads its prompt; so too when the processes do not read.
#[cfg(windows)]
pub(in crate::term) fn works(pid: u32) -> bool {
    use crate::term::procs;
    // cmd's options are not known here, but a shell with nothing under it runs none.
    let idle =
        procs::processes().is_ok_and(|processes| leaves(&processes, pid, &procs::started) == [pid]);
    !idle && !nested(pid)
}
