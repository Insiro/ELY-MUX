//! The program a shell setting names, found as a session starts it.

use std::{
    env,
    ffi::OsStr,
    path::{Component, Path, PathBuf},
};

use anyhow::Context as _;

/// The program `shell` names, as a session starts it: a file at a full path, or the first in `PATH`'s full folders.
pub fn program_path(shell: &str) -> anyhow::Result<String> {
    program_path_in(shell, &env::var_os("PATH").unwrap_or_default())
}

/// The program `shell` names, in `folders` as `PATH` lists them.
pub fn program_path_in(shell: &str, folders: &impl AsRef<OsStr>) -> anyhow::Result<String> {
    find(shell, folders.as_ref(), cfg!(windows))
}

/// Whether `shell` can name a program at all: a full path, or a bare name `PATH` may hold.
pub(super) fn form(shell: &str) -> anyhow::Result<()> {
    let path = Path::new(shell);
    let bare = matches!(
        path.components().collect::<Vec<_>>()[..],
        [Component::Normal(name)] if name == OsStr::new(shell)
    );
    anyhow::ensure!(
        path.is_absolute() || bare,
        "shell is {shell:?}, neither a full path nor a bare name"
    );
    Ok(())
}

/// Why `shell` names no program, where it names none in `PATH`.
pub fn gone(shell: &str) -> Option<anyhow::Error> {
    let folders = env::var_os("PATH").unwrap_or_default();
    locate(shell, &folders, cfg!(windows))
        .is_none()
        .then(|| names_none(shell))
}

/// `shell` naming no program.
fn names_none(shell: &str) -> anyhow::Error {
    anyhow::anyhow!("shell is {shell:?}, which names no program")
}

/// `shell`'s program, or the first one named so in `folders`, listed as `PATH` lists them; with `exe`, as on Windows, a name without an extension means name.exe.
pub(super) fn find(shell: &str, folders: &OsStr, exe: bool) -> anyhow::Result<String> {
    let found = locate(shell, folders, exe).ok_or_else(|| names_none(shell))?;
    let text = found.to_str().with_context(|| {
        format!(
            "shell is {shell:?}, found at {}, which is not UTF-8",
            found.display()
        )
    })?;
    Ok(text.to_string())
}

/// The file `find` takes for `shell`, if any.
fn locate(shell: &str, folders: &OsStr, exe: bool) -> Option<PathBuf> {
    let path = Path::new(shell);
    // A relative path, or a relative folder, would hang on each session's own folder.
    if path.is_absolute() {
        program(path).then(|| path.to_path_buf())
    } else if path.components().count() == 1 {
        let name = if exe && !shell.contains('.') {
            format!("{shell}.exe")
        } else {
            shell.to_string()
        };
        env::split_paths(folders)
            .filter(|folder| folder.is_absolute())
            .map(|folder| folder.join(&name))
            .find(|file| program(file))
    } else {
        None
    }
}

/// Whether `path` is a file the running user may run, as the system answers, ACLs too.
#[cfg(unix)]
pub(super) fn program(path: &Path) -> bool {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let Ok(name) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    path.is_file() && unsafe { libc::access(name.as_ptr(), libc::X_OK) } == 0
}

/// An App Execution Alias's reparse point opens for no program, so its own entry stands; `CreateProcess` starts it.
#[cfg(not(unix))]
pub(super) fn program(path: &Path) -> bool {
    path.is_file() || (alias(path) && path.symlink_metadata().is_ok_and(|meta| !meta.is_dir()))
}

/// Whether `path` lies in the folder Windows puts its App Execution Aliases in.
pub fn alias(path: &Path) -> bool {
    path.parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name.eq_ignore_ascii_case("WindowsApps"))
}
