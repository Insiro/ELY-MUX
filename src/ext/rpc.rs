//! Newline-delimited JSON-RPC 2.0: lines read bounded, messages made and told apart.

use std::io::{BufRead, Read};

use serde_json::{Value, json};

/// The most one line may hold.
pub const LINE: usize = 16 << 20;

/// A line read, or one past the limit, which was read past.
#[derive(Debug, PartialEq)]
pub enum Line {
    Text(String),
    TooLong(usize),
}

/// Calls `each` with every line of `reader`, its end dropped, up to `limit` bytes; stops at the end, an error, or when `each` says so.
pub fn lines(mut reader: impl BufRead, limit: usize, mut each: impl FnMut(Line) -> bool) {
    loop {
        let mut line = Vec::new();
        match (&mut reader)
            .take(limit as u64 + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if line.len() > limit && !line.ends_with(b"\n") {
            let mut skipped = line.len();
            loop {
                let mut rest = Vec::new();
                match (&mut reader).take(1 << 16).read_until(b'\n', &mut rest) {
                    Ok(0) | Err(_) => return,
                    Ok(n) => skipped += n,
                }
                if rest.ends_with(b"\n") {
                    break;
                }
            }
            if !each(Line::TooLong(skipped)) {
                return;
            }
            continue;
        }
        while line.last().is_some_and(|b| matches!(b, b'\n' | b'\r')) {
            line.pop();
        }
        if !each(Line::Text(String::from_utf8_lossy(&line).into_owned())) {
            return;
        }
    }
}

/// A message the extension sent.
#[derive(Debug, PartialEq)]
pub enum Incoming {
    /// The answer to the host's call `id`: its result, or the error's message.
    Answer {
        id: u64,
        result: Result<Value, String>,
    },
    Notice {
        method: String,
        params: Value,
    },
    /// A call to the host, which answers none.
    Call {
        id: Value,
        method: String,
    },
    /// A line that is no message, and why.
    Bad(String),
}

/// What `line` holds; a blank line is none.
pub fn read(line: &str) -> Option<Incoming> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let message: Value = match serde_json::from_str(line) {
        Ok(message) => message,
        Err(error) => return Some(Incoming::Bad(format!("no JSON: {error}"))),
    };
    let Some(object) = message.as_object() else {
        return Some(Incoming::Bad("no object".into()));
    };
    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(Incoming::Bad("no jsonrpc 2.0".into()));
    }
    let method = object.get("method").and_then(Value::as_str);
    let id = object.get("id").filter(|id| !id.is_null());
    Some(match (method, id) {
        (Some(method), None) => Incoming::Notice {
            method: method.into(),
            params: object.get("params").cloned().unwrap_or(Value::Null),
        },
        (Some(method), Some(id)) => Incoming::Call {
            id: id.clone(),
            method: method.into(),
        },
        (None, Some(id)) => {
            let Some(id) = id.as_u64() else {
                return Some(Incoming::Bad(format!(
                    "an answer to id {id}, which the host never gave"
                )));
            };
            let result = match object.get("error") {
                Some(error) => Err(error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("an error without a message")
                    .to_string()),
                None => Ok(object.get("result").cloned().unwrap_or(Value::Null)),
            };
            Incoming::Answer { id, result }
        }
        (None, None) => Incoming::Bad("neither a method nor an id".into()),
    })
}

/// A call's line, without its newline.
pub fn call(id: u64, method: &str, params: &Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string()
}

/// A notification's line.
pub fn notice(method: &str, params: &Value) -> String {
    json!({"jsonrpc": "2.0", "method": method, "params": params}).to_string()
}

/// The host's refusal of a call it does not serve.
pub fn refusal(id: &Value, method: &str) -> String {
    let error = json!({"code": -32601, "message": format!("the host serves no {method}")});
    json!({"jsonrpc": "2.0", "id": id, "error": error}).to_string()
}
