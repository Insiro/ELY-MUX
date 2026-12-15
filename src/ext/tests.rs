//! Manifests, framing, trees and a fake extension's process.

use std::{
    io::Cursor,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

use super::{
    manifest::{self, discover, parse},
    rpc::{self, Incoming, Line},
};

mod archive;
#[cfg(unix)]
mod host;
mod lists;
mod settings;
mod tree;
mod widgets;

/// A temporary folder, removed when it goes.
pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("ely-ext-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("a temp folder");
        Self(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sample() -> Value {
    json!({
        "id": "logs", "name": "Logs", "version": "0.1.0", "protocol": 1,
        "command": ["node", "dist/main.js"], "cwd": ".", "later": true,
        "sections": [{"title": "Logs", "items": [
            {"view": "app-log", "label": "App log", "icon": "circle-alert"},
            {"view": "other", "label": "Other", "icon": "no-such-icon"}
        ]}]
    })
}

#[test]
fn a_manifest_reads_with_its_folder_and_icons() {
    let folder = Path::new("/x/logs");
    let read = parse(&sample().to_string(), folder).expect("a sound manifest");
    assert_eq!(read.id, "logs");
    assert_eq!(read.cwd, folder.join("."));
    let items = &read.sections[0].items;
    assert_eq!(items[0].icon.name(), "circle-alert");
    assert_eq!(
        items[1].icon.name(),
        "puzzle",
        "an unknown icon stands as a puzzle piece"
    );
}

#[test]
fn a_bad_manifest_says_why() {
    let folder = Path::new("/x/logs");
    let broken = |change: &dyn Fn(&mut Value)| {
        let mut manifest = sample();
        change(&mut manifest);
        format!(
            "{:#}",
            parse(&manifest.to_string(), folder).expect_err("refused")
        )
    };
    assert!(broken(&|m| m["protocol"] = json!(2)).contains("protocol 2"));
    assert!(broken(&|m| m["id"] = json!("other")).contains("folder"));
    assert!(broken(&|m| m["id"] = json!("a b")).contains("no sound id"));
    assert!(broken(&|m| m["command"] = json!([])).contains("no program"));
    assert!(broken(&|m| m["name"] = json!(" ")).contains("name"));
    assert!(broken(&|m| m["sections"][0]["items"] = json!([])).contains("no item"));
    assert!(broken(&|m| m["sections"][0]["items"][0]["label"] = json!("")).contains("no label"));
    assert!(
        broken(&|m| m["sections"][0]["items"][0]["view"] = json!("../x")).contains("no sound id")
    );
    let twice = broken(&|m| m["sections"][0]["items"][1]["view"] = json!("app-log"));
    assert!(twice.contains("twice"), "{twice}");
    assert!(parse("{", folder).is_err());
}

#[test]
fn discovery_keeps_the_sound_and_names_the_rest() {
    let temp = Temp::new("discover");
    let (none, problems) = discover(&temp.0.join("absent"));
    assert!(
        none.is_empty() && problems.is_empty(),
        "no folder is no extension"
    );
    for (name, text) in [("logs", sample().to_string()), ("broken", "{".to_string())] {
        std::fs::create_dir_all(temp.0.join(name)).expect("a folder");
        std::fs::write(temp.0.join(name).join(manifest::FILE), text).expect("a manifest");
    }
    std::fs::create_dir_all(temp.0.join("empty")).expect("a folder");
    let (found, problems) = discover(&temp.0);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, "logs");
    assert_eq!(problems.len(), 1);
    assert!(problems[0].contains("broken"));
}

#[test]
fn lines_are_split_and_a_long_one_is_read_past() {
    let mut heard = Vec::new();
    let input = format!("{{\"a\":1}}\r\n{}\nshort\nlast", "x".repeat(40));
    rpc::lines(Cursor::new(input), 16, |line| {
        heard.push(line);
        true
    });
    assert_eq!(
        heard,
        [
            Line::Text("{\"a\":1}".into()),
            Line::TooLong(41),
            Line::Text("short".into()),
            Line::Text("last".into()),
        ]
    );
    let mut exact = Vec::new();
    rpc::lines(Cursor::new(format!("{}\n", "y".repeat(16))), 16, |line| {
        exact.push(line);
        true
    });
    assert_eq!(
        exact,
        [Line::Text("y".repeat(16))],
        "a line of the limit itself passes"
    );
}

#[test]
fn messages_are_told_apart() {
    let answer = rpc::read(r#"{"jsonrpc":"2.0","id":3,"result":{"type":"text","text":"a"}}"#);
    assert!(matches!(
        answer,
        Some(Incoming::Answer {
            id: 3,
            result: Ok(_)
        })
    ));
    let refused = rpc::read(r#"{"jsonrpc":"2.0","id":4,"error":{"code":1,"message":"no"}}"#);
    assert_eq!(
        refused,
        Some(Incoming::Answer {
            id: 4,
            result: Err("no".into())
        })
    );
    let notice = rpc::read(r#"{"jsonrpc":"2.0","method":"notify","params":{"level":"info"}}"#);
    assert!(matches!(notice, Some(Incoming::Notice { method, .. }) if method == "notify"));
    let call = rpc::read(r#"{"jsonrpc":"2.0","id":"q","method":"x"}"#);
    assert!(matches!(call, Some(Incoming::Call { method, .. }) if method == "x"));
    for bad in [
        "nope",
        "[1]",
        r#"{"id":1,"result":1}"#,
        r#"{"jsonrpc":"2.0","id":"s","result":1}"#,
        r#"{"jsonrpc":"2.0"}"#,
    ] {
        assert!(matches!(rpc::read(bad), Some(Incoming::Bad(_))), "{bad}");
    }
    assert_eq!(rpc::read("  "), None);
    let made: Value =
        serde_json::from_str(&rpc::call(7, "view/open", &json!({"view": "v"}))).expect("JSON");
    assert_eq!(
        made,
        json!({"jsonrpc": "2.0", "id": 7, "method": "view/open", "params": {"view": "v"}})
    );
    let told: Value = serde_json::from_str(&rpc::notice("view/close", &json!({}))).expect("JSON");
    assert!(told.get("id").is_none());
    let refusal: Value = serde_json::from_str(&rpc::refusal(&json!("q"), "x")).expect("JSON");
    assert_eq!(refusal["error"]["code"], -32601);
}

#[test]
fn a_reader_reads_trees_and_cuts_what_it_logs() {
    use super::heard::{Heard, Updates, digest, short};
    let updates = Updates::default();
    let line = |text: &str| Line::Text(text.into());
    let answer = digest(
        line(r#"{"jsonrpc":"2.0","id":2,"result":{"type":"loading"}}"#),
        &updates,
    );
    assert!(
        matches!(answer, Some(Heard::Answer { id: 2, result: Ok(reply) }) if reply.tree.is_some())
    );
    let plain = digest(
        line(r#"{"jsonrpc":"2.0","id":0,"result":{"protocol":1}}"#),
        &updates,
    );
    assert!(matches!(plain, Some(Heard::Answer { result: Ok(reply), .. }) if reply.tree.is_none()));
    let update = r#"{"jsonrpc":"2.0","method":"view/update","params":{"instance":"v1","tree":{"type":"loading"}}}"#;
    assert_eq!(digest(line(update), &updates), Some(Heard::Updated));
    assert_eq!(
        digest(line(update), &updates),
        None,
        "a second waits with the first"
    );
    assert_eq!(digest(Line::TooLong(9), &updates), Some(Heard::TooLong(9)));
    let long = "x".repeat(500);
    assert_eq!(short(&long).chars().count(), 121);
    assert_eq!(short("short"), "short");
}
