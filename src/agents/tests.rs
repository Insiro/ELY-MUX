use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use serde_json::{Value, json};

use super::{
    Agent, SCRIPT, Spool, Started,
    install::{Places, apply, change, command, edit, untrusted},
    parse, write_script,
};

const PANE: &str = "0b5f8c4e-6b7a-4d2e-9f1a-2c3d4e5f6a7b";
const ID: &str = "6f1c2b3a-4d5e-4f60-8a7b-9c0d1e2f3a4b";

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
    let claude = line(
        "claude",
        json!({"session_id": ID, "cwd": "/p/app", "hook_event_name": "SessionStart", "source": "clear"}),
    );
    let started = Started {
        pane: PANE.into(),
        agent: Agent::Claude,
        id: ID.into(),
        cwd: Some("/p/app".into()),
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

#[cfg(unix)]
#[test]
fn the_hook_writes_one_line_and_nothing_without_its_tab() {
    let folder = folder("hook");
    write_script(&folder).expect("writes");
    let script = folder.join("ely-hook.sh");
    assert_eq!(fs::read_to_string(&script).unwrap(), SCRIPT);
    let spool = folder.join("spool.ndjson");
    let run = |env: &[(&str, &str)], agent: &str, input: &str| {
        let mut child = Command::new(&script)
            .arg(agent)
            .env_remove("ELY_PANE")
            .env_remove("ELY_AGENT_SPOOL")
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the hook runs");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
    };
    let spooled = spool.to_str().unwrap();
    let payload = format!("{{\n  \"session_id\": \"{ID}\",\n  \"cwd\": \"/p/a b\"\n}}\n");
    run(&[("ELY_AGENT_SPOOL", spooled)], "claude", &payload);
    run(
        &[("ELY_PANE", "$(x)"), ("ELY_AGENT_SPOOL", spooled)],
        "claude",
        &payload,
    );
    run(
        &[("ELY_PANE", PANE), ("ELY_AGENT_SPOOL", spooled)],
        "other",
        &payload,
    );
    assert!(
        !spool.exists(),
        "no tab, a strange tab or agent writes nothing"
    );
    run(
        &[("ELY_PANE", PANE), ("ELY_AGENT_SPOOL", spooled)],
        "codex",
        &payload,
    );
    let text = fs::read_to_string(&spool).unwrap();
    assert_eq!(text.lines().count(), 1, "{text}");
    let started = parse(text.trim()).expect("a start");
    assert_eq!((started.agent, started.id.as_str()), (Agent::Codex, ID));
    assert_eq!(started.cwd, Some("/p/a b".into()));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_hook_goes_in_once_beside_others_and_out_alone() {
    let cmd = command(Path::new("/a b/ely-hook.sh"), Agent::Claude).unwrap();
    assert_eq!(cmd, "'/a b/ely-hook.sh' claude");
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

#[cfg(unix)]
#[test]
fn apply_edits_each_agent_and_trusts_codex_s_hook() {
    let folder = folder("apply");
    let (claude, codex) = (folder.join("claude"), folder.join("codex"));
    fs::create_dir_all(&claude).unwrap();
    fs::create_dir_all(&codex).unwrap();
    let places = Places {
        claude: Some(claude.join("settings.json")),
        codex: Some(codex.join("hooks.json")),
    };
    let script = folder.join("ely-hook.sh");
    let mut asked = Vec::new();
    apply(&places, &script, true, 1, |cmd| {
        asked.push(cmd.to_string());
        Ok(())
    })
    .unwrap();
    assert_eq!(asked, [format!("'{}' codex", script.display())]);
    let hooks: Value =
        serde_json::from_str(&fs::read_to_string(codex.join("hooks.json")).unwrap()).unwrap();
    assert_eq!(hooks["hooks"]["SessionStart"][0]["hooks"][0]["timeout"], 10);
    let failed = apply(&places, &script, true, 2, |_| anyhow::bail!("no codex"));
    assert!(failed.unwrap_err().to_string().contains("no codex"));
    apply(&places, &script, false, 3, |_| unreachable!()).unwrap();
    assert_eq!(
        fs::read_to_string(claude.join("settings.json")).unwrap(),
        "{}\n"
    );
    let none = Places {
        claude: None,
        codex: None,
    };
    assert!(apply(&none, &script, true, 4, |_| Ok(())).is_err());
    assert!(apply(&none, &script, false, 4, |_| Ok(())).is_ok());
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn codex_s_list_names_our_untrusted_entries() {
    let listed = json!({"data": [{"hooks": [
        {"key": "/h/hooks.json:session_start:0:0", "command": "ours", "currentHash": "sha256:a", "trustStatus": "untrusted"},
        {"key": "/h/hooks.json:session_start:1:0", "command": "theirs", "currentHash": "sha256:b", "trustStatus": "untrusted"},
        {"key": "/h/hooks.json:session_start:2:0", "command": "ours", "currentHash": "sha256:c", "trustStatus": "trusted"}
    ]}]});
    let ours = untrusted(&listed, "ours");
    assert!(ours.found);
    assert_eq!(
        ours.keys,
        [(
            "/h/hooks.json:session_start:0:0".to_string(),
            "sha256:a".to_string()
        )]
    );
    assert!(!untrusted(&listed, "none").found);
}
