//! An archive's listings through the system's tar or unzip, read before anything unpacks: names, types and sizes.

use std::{
    fs,
    io::Read as _,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use anyhow::{Context as _, bail, ensure};

use super::{Kind, MOST_ENTRIES, MOST_UNPACKED};

impl Kind {
    /// The system's tool: bsdtar reads zip on macOS and Windows; Linux's GNU tar does not, so unzip.
    fn zip_by_unzip(self) -> bool {
        self == Kind::Zip && cfg!(target_os = "linux")
    }

    pub(super) fn list(self, archive: &Path) -> Command {
        match self.zip_by_unzip() {
            true => tool("unzip", &["-Z1"], archive),
            false => tool("tar", &["-tf"], archive),
        }
    }

    pub(super) fn detail(self, archive: &Path) -> Command {
        match self.zip_by_unzip() {
            true => tool("unzip", &["-Z"], archive),
            false => tool("tar", &["--numeric-owner", "-tvf"], archive),
        }
    }

    pub(super) fn extract(self, archive: &Path, into: &Path) -> Command {
        let mut command = match self.zip_by_unzip() {
            true => tool("unzip", &["-qq"], archive),
            false => tool("tar", &["-xf"], archive),
        };
        command.arg(if self.zip_by_unzip() { "-d" } else { "-C" });
        command.arg(into);
        command
    }
}

fn tool(program: &str, args: &[&str], archive: &Path) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(
        &mut command,
        crate::git::CREATE_NO_WINDOW,
    );
    command.args(args).arg(archive);
    command
}

/// Runs a listing or an extraction; a failure names the tool and what it said.
pub(super) fn run(mut command: Command) -> anyhow::Result<String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let output = command
        .output()
        .with_context(|| format!("ext: {program} did not start"))?;
    ensure!(
        output.status.success(),
        "ext: {program} failed, {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Runs an extraction while watching what it writes, killed once `into` holds more than 1 GiB, as a zip whose directory lies would.
pub(super) fn watched(mut command: Command, into: &Path) -> anyhow::Result<()> {
    let program = command.get_program().to_string_lossy().into_owned();
    let mut child = (command.stdout(Stdio::null()).stderr(Stdio::piped()).spawn())
        .with_context(|| format!("ext: {program} did not start"))?;
    let mut stderr = child.stderr.take().context("ext: no stderr to read")?;
    let said = thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = said.join();
                return Err(error).with_context(|| format!("ext: {program} did not report"));
            }
        }
        if held(into) > MOST_UNPACKED {
            let _ = child.kill();
            let _ = child.wait();
            bail!("ext: the archive unpacked past {MOST_UNPACKED} bytes; {program} is stopped");
        }
        thread::sleep(Duration::from_millis(200));
    };
    let said = said.join().unwrap_or_default();
    ensure!(
        status.success(),
        "ext: {program} failed, {status}: {}",
        said.trim()
    );
    Ok(())
}

/// The bytes `folder`'s files hold now, links not followed; what does not read counts none.
pub fn held(folder: &Path) -> u64 {
    let (mut bytes, mut stack) = (0u64, vec![folder.to_path_buf()]);
    while let Some(folder) = stack.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            match entry.path().symlink_metadata() {
                Ok(meta) if meta.is_dir() => stack.push(entry.path()),
                Ok(meta) => bytes = bytes.saturating_add(meta.len()),
                Err(_) => {}
            }
        }
    }
    bytes
}

/// Every entry's name stays inside: none absolute, with a `:`, climbing with `..` or, on Windows, a device's name; 20,000 at most.
pub fn check_names(listing: &str) -> anyhow::Result<()> {
    let names: Vec<&str> = listing.lines().filter(|line| !line.is_empty()).collect();
    ensure!(
        names.len() <= MOST_ENTRIES,
        "ext: the archive holds {} entries, more than {MOST_ENTRIES}",
        names.len()
    );
    ensure!(!names.is_empty(), "ext: the archive is empty");
    for name in names {
        let rooted = name.starts_with(['/', '\\']) || name.contains(':');
        let climbs = name.split(['/', '\\']).any(|part| part == "..");
        ensure!(
            !rooted && !climbs,
            "ext: the archive's entry {name:?} lies outside it"
        );
        let device = cfg!(windows) && name.split(['/', '\\']).any(crate::ext::manifest::reserved);
        ensure!(!device, "ext: the archive's entry {name:?} names a device");
    }
    Ok(())
}

/// No entry is a link or a special file, by the type its verbose listing starts with, and its files hold 1 GiB at most; the bytes they hold.
pub fn check_detail(kind: Kind, listing: &str) -> anyhow::Result<u64> {
    let mut bytes = 0u64;
    for line in listing.lines().filter(|line| !line.is_empty()) {
        let first = line.chars().next().unwrap_or_default();
        let refused = match kind.zip_by_unzip() {
            true => first == 'l',
            false => !matches!(first, '-' | 'd'),
        };
        ensure!(
            !refused,
            "ext: the archive holds a link or a special file: {line}"
        );
        if first != '-' {
            continue;
        }
        bytes = bytes.saturating_add(size(kind, line)?);
        ensure!(
            bytes <= MOST_UNPACKED,
            "ext: the archive unpacks to more than {MOST_UNPACKED} bytes"
        );
    }
    Ok(bytes)
}

/// A file's size in its verbose line, owners numeric so none holds a space: unzip's fourth field, GNU tar's third after `uid/gid`, bsdtar's fifth.
fn size(kind: Kind, line: &str) -> anyhow::Result<u64> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    let at = match kind.zip_by_unzip() {
        true => 3,
        false if fields.get(1).is_some_and(|owner| owner.contains('/')) => 2,
        false => 4,
    };
    (fields.get(at).and_then(|size| size.parse().ok()))
        .with_context(|| format!("ext: no size reads in the archive's listing: {line}"))
}
