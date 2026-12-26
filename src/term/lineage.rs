//! The programs this process runs under.

/// The most parents followed.
const DEEP: usize = 16;

/// The arguments of each process over this one, nearest first, up to one that does not read.
#[cfg(unix)]
pub(crate) fn above() -> Vec<Vec<String>> {
    use super::unix::{args, parent};
    let first = i32::try_from(std::os::unix::process::parent_id()).ok();
    std::iter::successors(first, |pid| parent(*pid).ok())
        .take_while(|pid| *pid > 1)
        .take(DEEP)
        .map_while(|pid| args(pid).ok())
        .collect()
}

#[cfg(windows)]
pub(crate) fn above() -> Vec<Vec<String>> {
    use super::procs::{command, processes, started};
    let Ok(all) = processes() else {
        return Vec::new();
    };
    let over = |pid: &u32| {
        let (_, parent, _) = all.iter().find(|(id, ..)| id == pid)?;
        // A parent id outlives its process, so a younger one is another's.
        let older = started(*parent)? <= started(*pid)?;
        older.then_some(*parent)
    };
    std::iter::successors(over(&std::process::id()), over)
        .take(DEEP)
        .map_while(command)
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_test_runs_under_the_program_that_started_it() {
        let above = super::above();
        assert!(above.first().is_some_and(|args| !args.is_empty()));
    }
}
