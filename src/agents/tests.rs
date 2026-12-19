use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

use super::{
    Agent, Spool, Started,
    codex::entries,
    install::{Places, apply, change, command, edit, moved, ours, verify},
    parse,
};

const PANE: &str = "0b5f8c4e-6b7a-4d2e-9f1a-2c3d4e5f6a7b";
const ID: &str = "6f1c2b3a-4d5e-4f60-8a7b-9c0d1e2f3a4b";

/// ELY Mux's executable under `folder`, as each system names it.
fn exe(folder: &Path) -> PathBuf {
    folder.join(if cfg!(windows) {
        "elyterminal.exe"
    } else {
        "elyterminal"
    })
}

fn folder(name: &str) -> PathBuf {
    let folder =
        std::env::temp_dir().join(format!("elyterminal-agents-{name}-{}", std::process::id()));
    if folder.exists() {
        fs::remove_dir_all(&folder).expect("a stale test folder goes");
    }
    fs::create_dir_all(&folder).expect("test folder");
    folder
}

fn line(agent: &str, payload: Value) -> String {
    json!({"pane": PANE, "agent": agent, "payload": payload}).to_string()
}

#[test]
fn a_session_start_names_its_tab_s_agent() {
    let app = if cfg!(windows) { r"C:\p\app" } else { "/p/app" };
    let claude = line(
        "claude",
        json!({"session_id": ID, "cwd": app, "hook_event_name": "SessionStart", "source": "clear"}),
    );
    let started = Started {
        pane: PANE.into(),
        agent: Agent::Claude,
        id: ID.into(),
        cwd: Some(app.into()),
        source: "clear".into(),
    };
    assert_eq!(parse(&claude), Some(started));
    let codex = parse(&line("codex", json!({"session_id": ID, "cwd": "rel"}))).expect("codex");
    assert_eq!(
        (codex.agent, codex.cwd, codex.source.as_str()),
        (Agent::Codex, None, "startup")
    );
}

#[test]
fn subagents_other_events_and_bad_lines_pass_by() {
    let sub = json!({"session_id": ID, "agent_id": "a1", "hook_event_name": "SessionStart"});
    assert_eq!(parse(&line("codex", sub)), None);
    let snake = json!({"session_id": ID, "hookEventName": "session_start"});
    assert!(parse(&line("codex", snake)).is_some());
    let stop = json!({"session_id": ID, "hook_event_name": "Stop"});
    assert_eq!(parse(&line("claude", stop)), None);
    assert_eq!(parse(&line("gemini", json!({"session_id": ID}))), None);
    assert_eq!(
        parse(&line("claude", json!({"session_id": "x; rm -rf"}))),
        None
    );
    assert_eq!(parse(&line("claude", json!({}))), None);
    let bad_pane = json!({"pane": "../x", "agent": "claude", "payload": {"session_id": ID}});
    assert_eq!(parse(&bad_pane.to_string()), None);
    assert_eq!(parse("{ not json"), None);
    assert_eq!(parse("[1]"), None);
}

#[test]
fn the_spool_reads_each_whole_line_once_and_starts_fresh_past_its_size() {
    let folder = folder("spool");
    let path = folder.join("spool.ndjson");
    let mut spool = Spool::new(path.clone());
    assert!(spool.read().is_empty(), "no spool reads nothing");
    let one = line("claude", json!({"session_id": ID}));
    let mut file = fs::File::create(&path).unwrap();
    write!(file, "{one}\nnot json\n{}", &one[..10]).unwrap();
    assert_eq!(spool.read().len(), 1);
    writeln!(file, "{}", &one[10..]).unwrap();
    assert_eq!(spool.read().len(), 1, "the rest of a line joins its start");
    assert!(spool.read().is_empty());
    let pad = format!("{}\n", " ".repeat(1000));
    for _ in 0..1100 {
        file.write_all(pad.as_bytes()).unwrap();
    }
    writeln!(file, "{one}").unwrap();
    drop(file);
    assert_eq!(spool.read().len(), 1);
    assert!(!path.exists(), "a spool past its size is set aside");
    let mut late = fs::OpenOptions::new()
        .append(true)
        .open(folder.join("spool.ndjson.old"))
        .unwrap();
    writeln!(late, "{one}").unwrap();
    fs::write(&path, format!("{one}\n")).unwrap();
    assert_eq!(
        spool.read().len(),
        2,
        "a late line in the set-aside spool, then the fresh one"
    );
    assert!(spool.read().is_empty());
    assert!(!folder.join("spool.ndjson.old").exists());
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_hook_goes_in_once_beside_others_and_out_alone() {
    let cmd = command(Path::new("/a b/ely-hook.sh"), Agent::Claude).unwrap();
    assert!(command(Path::new("/it's/x"), Agent::Codex).is_err());
    let theirs = json!({"hooks": [{"type": "command", "command": "orca-hook"}]});
    let start = json!({"theme": "dark", "hooks": {"Stop": [theirs.clone()], "SessionStart": [theirs.clone()]}, "zz": 1});
    let Value::Object(mut root) = start.clone() else {
        unreachable!()
    };
    assert!(edit(&mut root, &cmd, true).unwrap());
    assert!(
        !edit(&mut root, &cmd, true).unwrap(),
        "a second install changes nothing"
    );
    let keys: Vec<&String> = root.keys().collect();
    assert_eq!(keys, ["theme", "hooks", "zz"], "keys keep their order");
    assert_eq!(root["hooks"]["SessionStart"].as_array().unwrap().len(), 2);
    assert!(edit(&mut root, &cmd, false).unwrap());
    assert!(!edit(&mut root, &cmd, false).unwrap());
    assert_eq!(
        Value::Object(root),
        start,
        "removal leaves the rest as it was"
    );
    let Value::Object(mut bare) = json!({}) else {
        unreachable!()
    };
    edit(&mut bare, &cmd, true).unwrap();
    edit(&mut bare, &cmd, false).unwrap();
    assert_eq!(Value::Object(bare), json!({}));
    let Value::Object(mut odd) = json!({"hooks": []}) else {
        unreachable!()
    };
    assert!(
        edit(&mut odd, &cmd, true).is_err(),
        "hooks of another shape stay"
    );
}

#[test]
fn a_file_is_backed_up_once_and_written_only_on_a_change() {
    let folder = folder("files");
    let path = folder.join("settings.json");
    fs::write(&path, "{\"model\": \"opus\"}").unwrap();
    assert!(change(&path, "'/h' claude", true, 100).unwrap());
    assert!(!change(&path, "'/h' claude", true, 101).unwrap());
    assert!(change(&path, "'/h' claude", false, 102).unwrap());
    let backups: Vec<String> = fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains("ely-backup"))
        .collect();
    assert_eq!(backups, ["settings.json.ely-backup-100"]);
    let back: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(back, json!({"model": "opus"}));
    fs::write(&path, "{ broken").unwrap();
    assert!(change(&path, "'/h' claude", true, 103).is_err());
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "{ broken",
        "a broken file stays"
    );
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn command_names_the_exe_and_the_word() {
    #[cfg(unix)]
    {
        let exe = Path::new("/A b/elyterminal");
        assert_eq!(
            command(exe, Agent::Claude).unwrap(),
            "'/A b/elyterminal' agent-hook claude"
        );
        assert_eq!(
            command(exe, Agent::Codex).unwrap(),
            "'/A b/elyterminal' agent-hook codex"
        );
    }
    #[cfg(windows)]
    {
        // Claude runs hooks in Git Bash, Codex in PowerShell.
        let exe = Path::new(r"C:\A b\elyterminal.exe");
        assert_eq!(
            command(exe, Agent::Claude).unwrap(),
            r"'C:\A b\elyterminal.exe' agent-hook claude"
        );
        assert_eq!(
            command(exe, Agent::Codex).unwrap(),
            r"& 'C:\A b\elyterminal.exe' agent-hook codex"
        );
    }
}

#[test]
fn ours_knows_the_script_and_any_ely_mux_exe() {
    assert!(ours("'/x/ely-hook.sh' claude", Agent::Claude));
    assert!(!ours("'/x/ely-hook.sh' claude", Agent::Codex));
    assert!(ours("'/y/elyterminal' agent-hook claude", Agent::Claude));
    assert!(ours(
        r"& 'C:\Old\ELYTerminal.exe' agent-hook codex",
        Agent::Codex
    ));
    assert!(ours(
        r"'C:\a b\elyterminal.exe' agent-hook claude",
        Agent::Claude
    ));
    assert!(!ours("'/y/other' agent-hook claude", Agent::Claude));
    assert!(!ours("'/y/elyterminal' agent-hook codex", Agent::Claude));
    assert!(!ours("orca-hook", Agent::Claude));
    assert!(!ours(
        "'/y/elyterminal' agent-hook claude && rm x",
        Agent::Claude
    ));
}

/// Codex's app server as far as trust goes: entries keyed by place in `hooks.json`, a hash of each command.
struct Fake {
    file: PathBuf,
    trusted: HashMap<String, String>,
    calls: Vec<String>,
    down: bool,
}

impl Fake {
    fn new(file: PathBuf) -> Self {
        let (trusted, calls) = (HashMap::new(), Vec::new());
        Self {
            file,
            trusted,
            calls,
            down: false,
        }
    }

    fn call(&mut self, method: &str, params: Value) -> anyhow::Result<Value> {
        self.calls.push(method.into());
        anyhow::ensure!(!self.down, "no codex");
        if method == "config/batchWrite" {
            let value = params["edits"][0]["value"].as_object().unwrap();
            for (key, state) in value {
                let hash = state["trusted_hash"].as_str().unwrap();
                self.trusted.insert(key.clone(), hash.into());
            }
            return Ok(json!({"status": "ok"}));
        }
        let text = fs::read_to_string(&self.file).unwrap_or("{}".into());
        let root: Value = serde_json::from_str(&text).unwrap();
        let groups = root["hooks"]["SessionStart"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut hooks = Vec::new();
        for (group, list) in groups.iter().enumerate() {
            for (at, hook) in list["hooks"].as_array().unwrap().iter().enumerate() {
                let key = format!("{}:session_start:{group}:{at}", self.file.display());
                let hash = format!("h:{}", hook["command"].as_str().unwrap());
                let status = match self.trusted.get(&key) == Some(&hash) {
                    true => "trusted",
                    false => "untrusted",
                };
                let command = &hook["command"];
                hooks.push(json!({"key": key, "command": command, "currentHash": hash, "trustStatus": status}));
            }
        }
        Ok(json!({"data": [{"hooks": hooks}]}))
    }
}

#[test]
fn apply_edits_each_agent_and_keeps_codex_s_trust_whole() {
    let folder = folder("apply");
    let (claude, codex) = (folder.join("claude"), folder.join("codex"));
    fs::create_dir_all(&claude).unwrap();
    fs::create_dir_all(&codex).unwrap();
    let hooks = codex.join("hooks.json");
    let places = Places {
        claude: Some(claude.join("settings.json")),
        codex: Some(hooks.clone()),
        codex_home: None,
    };
    let script = exe(&folder);
    let ours = command(&script, Agent::Codex).unwrap();
    let mut fake = Fake::new(hooks.clone());
    apply(&places, &script, true, 1, &mut |m, p| fake.call(m, p)).unwrap();
    assert!(
        fake.trusted
            .values()
            .any(|hash| *hash == format!("h:{ours}"))
    );
    // The user's hook lands after ours and is trusted at its place.
    let mut root: Value = serde_json::from_str(&fs::read_to_string(&hooks).unwrap()).unwrap();
    let theirs = json!({"hooks": [{"type": "command", "command": "theirs"}]});
    root["hooks"]["SessionStart"]
        .as_array_mut()
        .unwrap()
        .push(theirs);
    fs::write(&hooks, root.to_string()).unwrap();
    let key = |at: usize| format!("{}:session_start:{at}:0", hooks.display());
    fake.trusted.insert(key(1), "h:theirs".into());
    apply(&places, &script, false, 2, &mut |m, p| fake.call(m, p)).unwrap();
    assert_eq!(
        fake.trusted.get(&key(0)),
        Some(&"h:theirs".to_string()),
        "moved, trusted again"
    );
    assert_eq!(
        fs::read_to_string(claude.join("settings.json")).unwrap(),
        "{}\n"
    );
    fake.down = true;
    let failed = apply(&places, &script, true, 3, &mut |m, p| fake.call(m, p));
    assert!(failed.unwrap_err().to_string().contains("no codex"));
    let failed = apply(&places, &script, false, 4, &mut |m, p| fake.call(m, p));
    assert!(
        failed.unwrap_err().to_string().contains("/hooks"),
        "a removal Codex could not see says so"
    );
    let none = Places {
        claude: None,
        codex: None,
        codex_home: None,
    };
    assert!(apply(&none, &script, true, 5, &mut |m, p| fake.call(m, p)).is_err());
    assert!(apply(&none, &script, false, 5, &mut |m, p| fake.call(m, p)).is_ok());
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn verify_names_a_missing_or_untrusted_hook() {
    let folder = folder("verify");
    let hooks = folder.join("hooks.json");
    let places = Places {
        claude: None,
        codex: Some(hooks.clone()),
        codex_home: None,
    };
    let script = exe(&folder);
    let mut fake = Fake::new(hooks.clone());
    fs::write(&hooks, "{}").unwrap();
    assert_eq!(
        verify(&places, &script, &mut |m, p| fake.call(m, p)).len(),
        2
    );
    apply(&places, &script, true, 1, &mut |m, p| fake.call(m, p)).unwrap();
    assert!(verify(&places, &script, &mut |m, p| fake.call(m, p)).is_empty());
    fs::remove_dir_all(folder).unwrap();
}

#[cfg(unix)]
#[test]
fn a_linked_file_is_written_through_and_its_backup_keeps_its_mode() {
    use std::os::unix::fs::PermissionsExt;
    let folder = folder("link");
    let real = folder.join("dotfiles-settings.json");
    fs::write(&real, "{}").unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
    let link = folder.join("settings.json");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert!(change(&link, "'/h' claude", true, 7).unwrap());
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink(),
        "the link stays"
    );
    assert!(fs::read_to_string(&real).unwrap().contains("'/h' claude"));
    let backup = folder.join("dotfiles-settings.json.ely-backup-7");
    assert_eq!(
        fs::metadata(&backup).unwrap().permissions().mode() & 0o777,
        0o600
    );
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn codex_s_list_reads_each_entry_once() {
    let listed = json!({"data": [{"hooks": [
        {"key": "k0", "command": "ours", "currentHash": "a", "trustStatus": "untrusted"},
        {"key": "k1", "command": "theirs", "currentHash": "b", "trustStatus": "trusted"},
        {"key": "k1", "command": "theirs", "currentHash": "b", "trustStatus": "trusted"},
        {"key": "k2", "command": "broken"}
    ]}]});
    let found = entries(&listed);
    assert_eq!(found.len(), 2);
    assert!(!found[0].trusted && found[1].trusted);
}

#[test]
fn a_new_run_reads_the_spool_from_its_end_and_drops_an_endless_line() {
    let folder = folder("spool-end");
    let path = folder.join("spool.ndjson");
    let one = line("claude", json!({"session_id": ID}));
    fs::write(&path, format!("{one}\n")).unwrap();
    let mut spool = Spool::at_end(path.clone());
    assert!(
        spool.read().is_empty(),
        "an earlier run's lines stay unread"
    );
    let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
    file.write_all(&vec![b'x'; 200 << 10]).unwrap();
    assert!(spool.read().is_empty());
    writeln!(file, "tail of the long line\n{one}").unwrap();
    assert_eq!(
        spool.read().len(),
        1,
        "the long line goes whole, the next reads"
    );
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn moved_points_an_old_or_stale_command_at_this_exe() {
    let folder = folder("moved");
    let (claude, codex) = (folder.join("claude"), folder.join("codex"));
    fs::create_dir_all(&claude).unwrap();
    fs::create_dir_all(&codex).unwrap();
    let (settings, hooks) = (claude.join("settings.json"), codex.join("hooks.json"));
    let places = Places {
        claude: Some(settings.clone()),
        codex: Some(hooks.clone()),
        codex_home: None,
    };
    let now = exe(&folder.join("new"));
    let mut fake = Fake::new(hooks.clone());
    assert!(
        !moved(&places, &now, 1, &mut |m, p| fake.call(m, p)).unwrap(),
        "no files, nothing"
    );
    let group =
        |command: &str| json!({"hooks": [{"type": "command", "command": command, "timeout": 10}]});
    let old = format!("'{}' claude", folder.join("old/ely-hook.sh").display());
    let stale = command(&exe(&folder.join("gone")), Agent::Codex).unwrap();
    let theirs = group("orca-hook");
    let claude_start = json!({"hooks": {"SessionStart": [theirs.clone(), group(&old)]}});
    fs::write(&settings, claude_start.to_string()).unwrap();
    fs::write(
        &hooks,
        json!({"hooks": {"SessionStart": [group(&stale), theirs.clone()]}}).to_string(),
    )
    .unwrap();
    assert!(moved(&places, &now, 2, &mut |m, p| fake.call(m, p)).unwrap());
    let read =
        |path: &Path| serde_json::from_str::<Value>(&fs::read_to_string(path).unwrap()).unwrap();
    let (new_claude, new_codex) = (
        command(&now, Agent::Claude).unwrap(),
        command(&now, Agent::Codex).unwrap(),
    );
    assert_eq!(
        read(&settings),
        json!({"hooks": {"SessionStart": [theirs.clone(), group(&new_claude)]}})
    );
    assert_eq!(
        read(&hooks),
        json!({"hooks": {"SessionStart": [group(&new_codex), theirs.clone()]}})
    );
    assert!(
        fake.trusted
            .values()
            .any(|hash| *hash == format!("h:{new_codex}"))
    );
    assert!(verify(&places, &now, &mut |m, p| fake.call(m, p)).is_empty());
    assert!(
        !moved(&places, &now, 3, &mut |m, p| fake.call(m, p)).unwrap(),
        "once moved, nothing"
    );
    // A stale copy beside the current one only goes.
    fs::write(
        &settings,
        json!({"hooks": {"SessionStart": [group(&new_claude), group(&old)]}}).to_string(),
    )
    .unwrap();
    assert!(moved(&places, &now, 4, &mut |m, p| fake.call(m, p)).unwrap());
    assert_eq!(
        read(&settings),
        json!({"hooks": {"SessionStart": [group(&new_claude)]}})
    );
    fs::remove_dir_all(folder).unwrap();
}
