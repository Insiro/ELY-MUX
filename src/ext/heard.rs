//! What a reader thread makes of each line, so the main thread parses nothing: messages told apart, trees read, updates coalesced.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use serde_json::Value;

use super::{
    rpc::{self, Incoming, Line},
    tree::{self, Node},
};

/// The longest a word of an extension's goes into the log.
const LOGGED: usize = 120;

/// An answer's result, its tree read when it holds one.
#[derive(Debug, PartialEq)]
pub struct Reply {
    pub value: Value,
    pub tree: Option<Node>,
}

/// What a process tells the host.
#[derive(Debug, PartialEq)]
pub enum Heard {
    Answer {
        id: u64,
        result: Result<Reply, String>,
    },
    /// Trees wait in `Updates`, the latest per instance.
    Updated,
    Notify {
        level: String,
        message: String,
    },
    /// A call to the host, which serves none.
    Call {
        id: Value,
        method: String,
    },
    /// A notification the host does not know.
    Other(String),
    Bad(String),
    TooLong(usize),
    /// It ended, or never started, and why.
    Gone(String),
}

/// The latest tree each instance was sent and the main thread has not taken.
pub type Updates = Arc<Mutex<HashMap<String, Node>>>;

/// `text` cut to `LOGGED` characters, as the log takes an extension's words.
pub fn short(text: &str) -> String {
    match text.char_indices().nth(LOGGED) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

fn read_tree(value: &Value) -> Option<Node> {
    value
        .get("type")
        .and_then(Value::as_str)
        .map(|_| tree::parse(value))
}

/// What `line` says; an update goes into `updates`, and only the first since the main thread last took them says so.
pub fn digest(line: Line, updates: &Updates) -> Option<Heard> {
    let line = match line {
        Line::TooLong(bytes) => return Some(Heard::TooLong(bytes)),
        Line::Text(line) => line,
    };
    Some(match rpc::read(&line)? {
        Incoming::Answer { id, result } => Heard::Answer {
            id,
            result: result.map(|value| Reply {
                tree: read_tree(&value),
                value,
            }),
        },
        Incoming::Notice { method, params } => match method.as_str() {
            "view/update" => {
                let instance = params.get("instance").and_then(Value::as_str);
                let tree = params.get("tree").map(tree::parse);
                let (Some(instance), Some(tree)) = (instance, tree) else {
                    return Some(Heard::Bad("a view/update without instance or tree".into()));
                };
                let mut waiting = updates.lock().unwrap_or_else(|poison| poison.into_inner());
                let first = waiting.is_empty();
                waiting.insert(instance.to_string(), tree);
                return first.then_some(Heard::Updated);
            }
            "notify" => Heard::Notify {
                level: params
                    .get("level")
                    .and_then(Value::as_str)
                    .unwrap_or("info")
                    .into(),
                message: params
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .into(),
            },
            other => Heard::Other(short(other)),
        },
        Incoming::Call { id, method } => Heard::Call { id, method },
        Incoming::Bad(why) => Heard::Bad(why),
    })
}
