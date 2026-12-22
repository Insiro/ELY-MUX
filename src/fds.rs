//! The soft limit on open files: raised for the app at start, given back to each terminal's program.

use std::{io, sync::OnceLock};

/// macOS takes no soft limit past its `OPEN_MAX`, infinity among them.
const CAP: libc::rlim_t = 10240;

/// The limits the app started with, kept once raised.
static STARTED: OnceLock<libc::rlimit> = OnceLock::new();

/// The soft limit to take in place of `soft`; none where that would not raise it.
fn aim(soft: libc::rlim_t, hard: libc::rlim_t, most: libc::rlim_t) -> Option<libc::rlim_t> {
    let aim = CAP.min(hard).min(most);
    (aim > soft).then_some(aim)
}

fn limits() -> io::Result<libc::rlimit> {
    let mut limits = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limits` outlives the call.
    match unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limits) } {
        0 => Ok(limits),
        _ => Err(io::Error::last_os_error()),
    }
}

/// The most files the kernel lets one process open.
#[cfg(target_os = "macos")]
fn most() -> io::Result<libc::rlim_t> {
    let mut most: libc::c_int = 0;
    let mut size = std::mem::size_of_val(&most);
    // SAFETY: `size` bounds the write into `most`.
    let read = unsafe {
        libc::sysctlbyname(
            c"kern.maxfilesperproc".as_ptr(),
            (&raw mut most).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if read != 0 {
        return Err(io::Error::last_os_error());
    }
    libc::rlim_t::try_from(most).map_err(io::Error::other)
}

#[cfg(not(target_os = "macos"))]
fn most() -> io::Result<libc::rlim_t> {
    Ok(CAP)
}

/// Raises the soft limit, never lowers it; a failure is logged and the app goes on.
pub fn raise() {
    let raised = (|| {
        let started = limits()?;
        let Some(soft) = aim(started.rlim_cur, started.rlim_max, most()?) else {
            return Ok((started.rlim_cur, started.rlim_cur));
        };
        let limits = libc::rlimit {
            rlim_cur: soft,
            ..started
        };
        // SAFETY: a plain call on limits read above.
        if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limits) } == -1 {
            return Err(io::Error::last_os_error());
        }
        STARTED.get_or_init(|| started);
        Ok((started.rlim_cur, soft))
    })();
    match raised {
        Ok((old, new)) if old == new => log::info!("app: the open files limit stays {old}"),
        Ok((old, new)) => log::info!("app: the open files limit goes from {old} to {new}"),
        Err(error) => log::warn!("app: the open files limit is not raised: {error}"),
    }
}

/// The limits a terminal's program gets back; none when nothing was raised.
pub(crate) fn started() -> Option<libc::rlimit> {
    STARTED.get().copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limit_rises_to_the_least_bound_and_never_falls() {
        let none = libc::RLIM_INFINITY;
        assert_eq!(aim(256, none, 61_440), Some(CAP));
        assert_eq!(aim(256, 4096, 61_440), Some(4096), "the hard limit");
        assert_eq!(aim(256, none, 5000), Some(5000), "the kernel's");
        assert_eq!(aim(CAP, none, 61_440), None);
        assert_eq!(aim(65_536, none, 61_440), None, "higher already");
        assert_eq!(aim(none, none, 61_440), None);
    }
}
