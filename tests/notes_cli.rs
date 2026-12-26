//! `elyterminal note` end to end, under a home of its own, which Windows' folders do not follow.
#![cfg(unix)]

use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

struct Shell {
    home: PathBuf,
    folder: PathBuf,
}

impl Shell {
    /// A repository on `main` under a fresh home.
    fn new(name: &str) -> Self {
        let home = std::env::temp_dir().join(format!("ely-note-cli-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let folder = home.join("repo");
        fs::create_dir_all(&folder).expect("a folder");
        let shell = Self { home, folder };
        shell.git(&["init", "-q", "-b", "main"]);
        shell
    }

    fn git(&self, args: &[&str]) {
        let mut git = Command::new("git");
        let done = git.arg("-C").arg(&self.folder).args(args).status();
        assert!(done.expect("git runs").success(), "git {args:?}");
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = self.program();
        command.arg("note").args(args);
        command
    }

    /// The executable under this home, with no tab's or agent's variables.
    fn program(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_elyterminal"));
        command
            .current_dir(&self.folder)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join("config"))
            .env("XDG_DATA_HOME", self.home.join("data"))
            .env("APPDATA", &self.home)
            .env("LOCALAPPDATA", &self.home)
            .env_remove("ELY_MUX_VARIANT")
            .env_remove("ELY_NOTE_VARIANT")
            .env_remove("ELY_NOTE_HOME")
            .env_remove("ELY_MUX_BIN")
            .env_remove("CLAUDECODE")
            .env_remove("CODEX_THREAD_ID")
            .env_remove("RUST_LOG");
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("note runs")
    }

    fn said(&self, args: &[&str]) -> String {
        said(self.run(args))
    }

    /// What a refusal says, with nothing on stdout.
    fn refused(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        String::from_utf8(output.stderr).expect("UTF-8")
    }

    fn json(&self, args: &[&str]) -> serde_json::Value {
        serde_json::from_str(&self.said(args)).expect("JSON")
    }

    fn typed(&self, args: &[&str], input: &str) -> String {
        let mut child = self
            .command(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("note starts");
        let mut stdin = child.stdin.take().expect("its input");
        stdin.write_all(input.as_bytes()).expect("a body");
        drop(stdin);
        said(child.wait_with_output().expect("note ends"))
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.home);
    }
}

fn said(output: Output) -> String {
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    assert!(error.is_empty(), "{error}");
    String::from_utf8(output.stdout).expect("UTF-8")
}

/// Every `notes.db` under `folder`.
fn databases(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).expect("a folder") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            found.extend(databases(&path));
        } else if path.file_name().is_some_and(|name| name == "notes.db") {
            found.push(path);
        }
    }
    found
}

#[test]
fn a_note_goes_through_every_command() {
    let shell = Shell::new("all");
    assert_eq!(shell.said(&["list"]), "no notes\n");
    assert!(databases(&shell.home).is_empty(), "a read makes no file");
    let added = shell.said(&[
        "add",
        "--title",
        "첫 노트",
        "--tag",
        "#빌드",
        "--body",
        "본문",
    ]);
    assert_eq!(added, "note 1 added [main], revision 1\n");
    assert_eq!(databases(&shell.home).len(), 1);
    let added = shell.typed(&["add", "--title=All", "--project", "-"], "from\nstdin\n");
    assert_eq!(added, "note 2 added [project], revision 1\n");
    let list = shell.said(&["list"]);
    assert!(
        list.contains("1  [main]  첫 노트 #빌드  (user, now)"),
        "{list}"
    );
    assert!(list.contains("2  [project]  All  (user, now)"), "{list}");
    let shown = shell.json(&["show", "2", "--json"]);
    assert_eq!(shown["body"], "from\nstdin\n");
    assert!(shown["branch"].is_null());
    let edited = shell.said(&[
        "edit",
        "1",
        "--append",
        "둘째 줄",
        "--untag",
        "빌드",
        "--tag",
        "new",
        "--rev",
        "1",
    ]);
    assert_eq!(edited, "note 1 saved [main], revision 2\n");
    let shown = shell.json(&["show", "1", "--json"]);
    assert_eq!(shown["body"], "본문\n둘째 줄");
    assert_eq!(shown["tags"], serde_json::json!(["new"]));
    let error = shell.refused(&["edit", "1", "--title", "late", "--rev", "1"]);
    assert!(error.contains("revision 2, not 1"), "{error}");
    let file = shell.home.join("body.md");
    fs::write(&file, "# 파일").expect("a file");
    let file = file.to_str().expect("UTF-8");
    let blind = shell.refused(&["edit", "1", "--body-file", file]);
    assert!(blind.contains("--rev"), "{blind}");
    let blind = shell.refused(&["edit", "1", "--body", "blind"]);
    assert!(blind.contains("--rev"), "{blind}");
    let rest = ["--rev", "2", "--branch", "other"];
    shell.said(&[&["edit", "1", "--body-file", file][..], &rest].concat());
    assert!(!shell.said(&["list"]).contains("첫 노트"));
    let other = shell.json(&["list", "--branch", "other", "--json"]);
    assert_eq!(other[0]["title"], "첫 노트");
    assert!(other[0].get("body").is_none(), "a list holds no body");
    assert_eq!(
        shell
            .json(&["list", "--all", "--json"])
            .as_array()
            .map(Vec::len),
        Some(2)
    );
    assert!(shell.said(&["show", "1"]).ends_with("\n\n# 파일\n"));
    shell.said(&["rm", "1"]);
    assert!(!shell.said(&["list", "--all"]).contains("첫 노트"));
    assert!(
        shell
            .said(&["list", "--all", "--deleted"])
            .contains("첫 노트")
    );
    shell.said(&["restore", "1"]);
    let found = shell.said(&["list", "--all", "--tag", "NEW", "--search", "파일"]);
    assert!(found.starts_with("1  [other]"), "{found}");
}

#[test]
fn what_a_command_does_not_take_is_refused() {
    let shell = Shell::new("refused");
    for (args, word) in [
        (&["list", "--titel", "x"][..], "--titel"),
        (&["list", "--branch", "x", "--all"], "exclude"),
        (&["list", "x"], "too many"),
        (&["add", "--body", "x"], "--title"),
        (&["add", "--title", " "], "empty"),
        (
            &["add", "--title", "x", "--body", "a", "--body-file", "b"],
            "exclude",
        ),
        (&["add", "--title"], "no value"),
        (&["edit", "1"], "nothing to change"),
        (&["show"], "no note's id"),
        (&["show", "x"], "no note's id"),
        (&["rm", "1"], "no note 1"),
        (&["paint"], "no command"),
        (&[], "note help"),
    ] {
        let error = shell.refused(args);
        assert!(error.contains(word), "{args:?}: {error}");
    }
    assert!(databases(&shell.home).is_empty());
    assert!(shell.said(&["help"]).contains("note add --title T"));
    assert_eq!(shell.said(&["edit", "--help"]), shell.said(&["help"]));
    assert_eq!(shell.said(&["show", "1", "-h"]), shell.said(&["help"]));
    shell.said(&["add", "--title", "--help", "--body", "-h"]);
    let added = shell.json(&["show", "1", "--json"]);
    assert_eq!(
        (&added["title"], &added["body"]),
        (&"--help".into(), &"-h".into())
    );
}

#[test]
fn another_project_s_note_needs_all() {
    let mut shell = Shell::new("others");
    shell.said(&["add", "--title", "secret"]);
    shell.folder = shell.home.join("away");
    fs::create_dir_all(&shell.folder).expect("a folder");
    assert_eq!(shell.said(&["list", "--all"]), "no notes\n");
    for args in [
        &["show", "1"][..],
        &["rm", "1"],
        &["edit", "1", "--title", "x"],
    ] {
        assert!(shell.refused(args).contains("another project"), "{args:?}");
    }
    assert!(shell.said(&["show", "1", "--all"]).contains("secret"));
}

#[test]
fn the_settings_name_the_database_at_each_call() {
    let shell = Shell::new("shared");
    shell.said(&["add", "--title", "own"]);
    let own = databases(&shell.home).remove(0);
    // macOS, Linux and Windows keep the settings in folders of their own.
    let name = own.parent().expect("a folder").file_name().expect("a name");
    let config = match own.starts_with(shell.home.join("data")) {
        true => shell.home.join("config").join(name),
        false => own.parent().expect("a folder").to_path_buf(),
    };
    fs::create_dir_all(&config).expect("a folder");
    let shared = shell.home.join("shared.db");
    let settings = |path: &Path| {
        let text = serde_json::json!({ "notes_db": path }).to_string();
        fs::write(config.join("settings.json"), text).expect("settings");
    };
    settings(&shared);
    assert_eq!(shell.said(&["list"]), "no notes\n");
    shell.said(&["add", "--title", "theirs"]);
    assert!(shared.is_file());
    assert!(!shell.said(&["list"]).contains("own"));
    settings(&shell.home.join("gone/notes.db"));
    assert!(shell.refused(&["list"]).contains("cannot be reached"));
    assert!(
        shell
            .refused(&["add", "--title", "x"])
            .contains("cannot open")
    );
    fs::write(&shared, "not a database, but someone's file").expect("a file");
    settings(&shared);
    assert!(
        shell
            .refused(&["add", "--title", "x"])
            .contains("no SQLite database")
    );
}

#[test]
fn the_shell_tells_who_writes_and_where() {
    let mut shell = Shell::new("author");
    let author = |shell: &Shell, args: &[&str], env: &[(&str, &str)]| {
        let output = shell.command(args).envs(env.iter().copied()).output();
        let added = said(output.expect("note runs"));
        let id = added.split(' ').nth(1).expect("an id").to_string();
        shell.json(&["show", &id, "--all", "--json"])
    };
    let add = ["add", "--title", "x"];
    assert_eq!(
        author(&shell, &add, &[("CLAUDECODE", "1")])["author"],
        "claude"
    );
    assert_eq!(
        author(&shell, &add, &[("CODEX_THREAD_ID", "t")])["author"],
        "codex"
    );
    let named = ["add", "--title", "x", "--author", "gemini"];
    assert_eq!(
        author(&shell, &named, &[("CLAUDECODE", "1")])["author"],
        "gemini"
    );
    let home = shell.home.join("plain");
    shell.folder = home.join("sub");
    fs::create_dir_all(&shell.folder).expect("a folder");
    let note = author(
        &shell,
        &add,
        &[("ELY_NOTE_HOME", home.to_str().expect("UTF-8"))],
    );
    let project = note["project"].as_str().expect("a project");
    assert!(
        project.starts_with("path:") && project.ends_with("plain"),
        "{project}"
    );
}

#[test]
fn a_tab_s_variant_names_the_database() {
    let shell = Shell::new("variant");
    let list = |variant: &str| {
        let output = shell
            .command(&["list"])
            .env("ELY_NOTE_VARIANT", variant)
            .output();
        said(output.expect("note runs"))
    };
    let mut add = shell.command(&["add", "--title", "main's"]);
    said(
        add.env("ELY_NOTE_VARIANT", "main")
            .output()
            .expect("note runs"),
    );
    assert!(list("main").contains("main's"));
    assert_eq!(list("dev"), "no notes\n");
    let mut named = shell.command(&["list"]);
    named
        .env("ELY_NOTE_VARIANT", "dev")
        .env("ELY_MUX_VARIANT", "main");
    let named = said(named.output().expect("note runs"));
    assert!(named.contains("main's"), "a run's own variant comes first");
}

#[test]
fn no_password_of_an_origin_is_kept_or_shown() {
    let shell = Shell::new("password");
    shell.said(&["add", "--title", "early"]);
    shell.git(&[
        "remote",
        "add",
        "origin",
        "https://me:hunter2@Example.com/o/r.git",
    ]);
    let output = shell
        .command(&["list", "--json"])
        .env("RUST_LOG", "debug")
        .output();
    let output = output.expect("note runs");
    let said = String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("\"example.com/o/r\""), "{said}");
    assert!(said.contains("move to example.com/o/r"), "{said}");
    assert!(!said.contains("hunter2") && !said.contains("me:"), "{said}");
    let kept = fs::read(databases(&shell.home).remove(0)).expect("the file");
    assert!(!kept.windows(7).any(|bytes| bytes == b"hunter2"));
}

#[test]
fn the_start_hook_hints_a_count_and_no_note_s_text() {
    let shell = Shell::new("hint");
    let hook = |bin: Option<&str>| {
        let mut command = shell.program();
        command
            .args(["agent-hook", "claude"])
            .env("ELY_PANE", "0b5f8c4e-6b7a-4d2e-9f1a-2c3d4e5f6a7b")
            .env("ELY_AGENT_SPOOL", shell.home.join("spool.ndjson"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        if let Some(bin) = bin {
            command.env("ELY_MUX_BIN", bin);
        }
        let mut child = command.spawn().expect("the hook starts");
        let mut stdin = child.stdin.take().expect("its input");
        stdin
            .write_all(b"{\"session_id\":\"x\"}")
            .expect("its input takes the payload");
        drop(stdin);
        let output = child.wait_with_output().expect("the hook ends");
        assert!(output.status.success(), "the agent always starts");
        String::from_utf8(output.stdout).expect("UTF-8")
    };
    assert_eq!(hook(None), "", "a tab with no command gets no hint");
    assert!(hook(Some("/ely")).contains("Notes here now: 0."));
    assert!(databases(&shell.home).is_empty(), "a hint writes nothing");
    shell.said(&["add", "--title", "SECRETTITLE", "--body", "SECRETBODY"]);
    shell.said(&["add", "--title", "whole", "--project"]);
    shell.said(&["add", "--title", "elsewhere", "--branch", "other"]);
    let hint = hook(Some("/ely"));
    let said: serde_json::Value = serde_json::from_str(&hint).expect("JSON");
    let words = &said["hookSpecificOutput"]["additionalContext"];
    let words = words.as_str().expect("words");
    assert!(words.ends_with("Notes here now: 2."), "{words}");
    assert!(!words.contains("SECRET"), "{words}");
    fs::write(databases(&shell.home).remove(0), "no database at all").expect("a bad file");
    assert_eq!(hook(Some("/ely")), "", "trouble gives no hint");
}
