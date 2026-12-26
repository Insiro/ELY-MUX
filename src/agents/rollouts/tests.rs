use std::{fs, io::Write as _, time::Duration};

use super::*;

const META: &str = r#"{"timestamp":"2026-12-18T08:46:23.522Z","ordinal":0,"type":"session_meta","payload":{"session_id":"01a28467-40f9-7b63-a059-918e321324e8","id":"01a28854-b91e-7891-ac2b-1568eb28d6a9","parent_thread_id":null,"timestamp":"2026-12-18T08:46:23.520Z","cwd":"CWD","originator":"codex_cli_rs"}}"#;
const USER: &str = r#"{"timestamp":"2026-12-18T08:46:24.022Z","ordinal":9,"type":"response_item","payload":{"type":"message","id":"msg_01","role":"user","content":[{"type":"input_text","text":"hi"}]}}"#;
#[cfg(windows)]
const CWD: &str = r"D:\\Dev\\x";
#[cfg(unix)]
const CWD: &str = "/dev/x";

fn meta(parent: &str) -> String {
    META.replace("CWD", CWD).replace(
        r#""parent_thread_id":null"#,
        &format!(r#""parent_thread_id":{parent}"#),
    )
}

#[test]
fn meta_reads_a_top_thread_and_marks_a_child() {
    let (id, cwd, child) = super::meta(&meta("null")).unwrap();
    assert_eq!(id, "01a28854-b91e-7891-ac2b-1568eb28d6a9");
    assert_eq!(cwd, PathBuf::from(CWD.replace(r"\\", r"\")));
    assert!(!child);
    assert!(
        super::meta(&meta(r#""01a28467-40f9-7b63-a059-918e321324e8""#))
            .unwrap()
            .2
    );
    assert_eq!(super::meta(USER), None);
    assert_eq!(super::meta("{"), None);
}

#[test]
fn meta_passes_by_a_rollout_the_cli_did_not_start() {
    let source = |source: &str| {
        meta("null").replace(
            r#""originator""#,
            &format!(r#""source":{source},"originator""#),
        )
    };
    assert!(!super::meta(&source(r#""cli""#)).unwrap().2);
    assert!(
        !super::meta(&meta("null")).unwrap().2,
        "no source, as older ones"
    );
    for other in [
        r#""exec""#,
        r#""vscode""#,
        r#"{"subagent":{"other":"guardian"}}"#,
    ] {
        assert!(super::meta(&source(other)).unwrap().2, "{other}");
    }
}

#[test]
fn meta_takes_a_tab_s_session_codex_s_daemon_wrote() {
    let daemon = |source: &str| {
        let to = format!(r#""source":{source},"originator":"codex-tui""#);
        meta("null").replace(r#""originator":"codex_cli_rs""#, &to)
    };
    assert!(!super::meta(&daemon(r#""vscode""#)).unwrap().2);
    assert!(!super::meta(&daemon(r#""cli""#)).unwrap().2);
    let child = r#"{"subagent":{"other":"guardian"}}"#;
    assert!(super::meta(&daemon(child)).unwrap().2, "a subagent's");
}

#[test]
fn an_absurd_year_reads_as_no_stamp() {
    assert_eq!(stamp("999999999999-12-18T08:46:24.022Z"), None);
}

#[test]
fn user_turn_counts_only_a_user_message() {
    let at = SystemTime::UNIX_EPOCH + Duration::from_millis(1_797_583_584_022);
    assert_eq!(user_turn(USER), Some(at));
    assert_eq!(
        user_turn(&USER.replace(r#""role":"user""#, r#""role":"assistant""#)),
        None
    );
    assert_eq!(user_turn(&USER.replace("response_item", "event_msg")), None);
    assert_eq!(
        user_turn(r#"{"timestamp":"2026-12-18T08:46:24.022Z","type":"turn_context","payload":{}}"#),
        None
    );
    assert_eq!(user_turn(&meta("null")), None);
}

#[test]
fn stamps_read_as_utc() {
    let at = |text| stamp(text).map(|at| at.duration_since(SystemTime::UNIX_EPOCH).unwrap());
    assert_eq!(at("1970-01-01T00:00:00Z"), Some(Duration::ZERO));
    assert_eq!(
        at("2000-03-01T00:00:01.5Z"),
        Some(Duration::from_millis(951_868_801_500))
    );
    assert_eq!(
        at("2026-12-18T08:46:24.022Z"),
        Some(Duration::from_millis(1_797_583_584_022))
    );
    assert_eq!(at("2026-13-18T08:46:24Z"), None);
    assert_eq!(at("yesterday"), None);
}

fn home(name: &str) -> (PathBuf, PathBuf) {
    let home = std::env::temp_dir().join(format!("ely-rollouts-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    let day = home.join("sessions/2026/12/19");
    fs::create_dir_all(&day).unwrap();
    (home, day)
}

fn append(path: &Path, text: &str) {
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    file.write_all(text.as_bytes()).unwrap();
}

#[test]
fn scan_reads_only_what_was_appended_and_waits_for_a_whole_line() {
    let (home, day) = home("append");
    let path = day.join("rollout-2026-12-19T10-00-00-a.jsonl");
    append(&path, &format!("{}\n{USER}\n", meta("null")));
    let mut rollouts = Rollouts::new(home.clone());
    assert!(
        rollouts.scan(&[]).is_empty(),
        "what an earlier run wrote is passed by"
    );
    append(&path, &format!("{USER}\n"));
    let turns = rollouts.scan(&[]);
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].id, "01a28854-b91e-7891-ac2b-1568eb28d6a9");
    let (head, tail) = USER.split_at(40);
    append(&path, head);
    assert!(rollouts.scan(&[]).is_empty());
    append(&path, &format!("{tail}\n"));
    assert_eq!(rollouts.scan(&[]).len(), 1);
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn scan_passes_a_child_thread_by() {
    let (home, day) = home("child");
    let mut rollouts = Rollouts::new(home.clone());
    let parent = r#""01a28467-40f9-7b63-a059-918e321324e8""#;
    append(
        &day.join("rollout-b.jsonl"),
        &format!("{}\n{USER}\n", meta(parent)),
    );
    assert!(rollouts.scan(&[]).is_empty());
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn scan_reads_a_file_made_after_new_from_its_start() {
    let (home, day) = home("fresh");
    let mut rollouts = Rollouts::new(home.clone());
    append(
        &day.join("rollout-c.jsonl"),
        &format!("{}\n{USER}\n", meta("null")),
    );
    assert_eq!(rollouts.scan(&[]).len(), 1);
    assert!(rollouts.scan(&[]).is_empty());
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn scan_hears_a_resumed_rollout_in_an_older_day() {
    let (home, _) = home("resumed");
    let old = home.join("sessions/2026/11/02");
    fs::create_dir_all(&old).unwrap();
    fs::create_dir_all(home.join("sessions/2026/12/18")).unwrap();
    let path = old.join("rollout-e.jsonl");
    append(&path, &format!("{}\n{USER}\n", meta("null")));
    let mut rollouts = Rollouts::new(home.clone());
    append(&path, &format!("{USER}\n"));
    let heard: usize = (0..super::WALK).map(|_| rollouts.scan(&[]).len()).sum();
    assert_eq!(heard, 1);
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn scan_reads_a_user_turn_after_a_line_too_long_to_keep() {
    let (home, day) = home("long");
    let path = day.join("rollout-d.jsonl");
    let mut rollouts = Rollouts::new(home.clone());
    let long = format!(
        r#"{{"timestamp":"2026-12-18T08:46:24.022Z","type":"event_msg","payload":{{"x":"{}"}}}}"#,
        "y".repeat(2 << 20)
    );
    append(&path, &format!("{}\n{long}\n{USER}\n", meta("null")));
    assert_eq!(rollouts.scan(&[]).len(), 1);
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn scan_hears_a_held_session_in_an_older_day_each_time() {
    let (home, _) = home("held");
    let old = home.join("sessions/2026/11/02");
    fs::create_dir_all(&old).unwrap();
    fs::create_dir_all(home.join("sessions/2026/12/18")).unwrap();
    let id = "01a28854-b91e-7891-ac2b-1568eb28d6a9";
    let path = old.join(format!("rollout-2026-11-02T10-00-00-{id}.jsonl"));
    append(&path, &format!("{}\n{USER}\n", meta("null")));
    let mut rollouts = Rollouts::new(home.clone());
    append(&path, &format!("{USER}\n"));
    assert!(rollouts.scan(&["another"]).is_empty());
    assert_eq!(rollouts.scan(&[id]).len(), 1);
    assert!(rollouts.scan(&[id]).is_empty());
    fs::remove_dir_all(&home).unwrap();
}
