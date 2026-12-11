//! The widgets protocol 1 added later: textareas and files, checkboxes, progress, logs, tabs and typed confirms.

use std::sync::Arc;

use serde_json::{Map, Value};

use super::{Confirm, Kind, Log, Node, action, needed, text};

/// The most lines a log keeps, its last.
pub const LOG: usize = 2000;

/// The most lines a textarea stands.
const ROWS: u64 = 40;

pub(super) fn flag(object: &Map<String, Value>, key: &str) -> Result<Option<bool>, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(flag)) => Ok(Some(*flag)),
        Some(_) => Err(format!("{key} is no boolean")),
    }
}

pub(super) fn input(object: &Map<String, Value>) -> Result<Node, String> {
    let kind = match text(object, "kind")?.as_deref() {
        None | Some("text") => Kind::Text,
        Some("number") => Kind::Number,
        Some("date") => Kind::Date,
        Some("datetime") => Kind::DateTime,
        Some("textarea") => Kind::Textarea,
        Some("file") => Kind::File,
        Some(other) => {
            return Err(format!(
                "kind {other:?} is none of text, number, date, datetime, textarea, file"
            ));
        }
    };
    let rows = match object.get("rows") {
        None | Some(Value::Null) => 8,
        Some(rows) => {
            rows.as_u64()
                .filter(|rows| (1..=ROWS).contains(rows))
                .ok_or(format!("rows is no whole number from 1 to {ROWS}"))? as usize
        }
    };
    let accept = match object.get("accept") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(listed)) => listed
            .iter()
            .map(|item| {
                let item = item.as_str().ok_or("accept holds no string")?;
                let item = item.strip_prefix('.').unwrap_or(item).to_lowercase();
                if item.is_empty() || item.contains('.') {
                    return Err("accept holds an extension that is empty or holds a dot");
                }
                Ok(item)
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err("accept is no list".into()),
    };
    Ok(Node::Input {
        id: needed(object, "id")?,
        label: text(object, "label")?,
        value: text(object, "value")?,
        placeholder: text(object, "placeholder")?,
        kind,
        submit: action(object, "submit")?,
        rows,
        mono: flag(object, "mono")?.unwrap_or(false),
        accept,
        action: action(object, "action")?,
    })
}

pub(super) fn checkbox(object: &Map<String, Value>) -> Result<Node, String> {
    Ok(Node::Checkbox {
        id: needed(object, "id")?,
        label: needed(object, "label")?,
        value: flag(object, "value")?,
        action: action(object, "action")?,
    })
}

pub(super) fn progress(object: &Map<String, Value>) -> Result<Node, String> {
    let value = match object.get("value") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_f64()
                .filter(|share| (0.0..=1.0).contains(share))
                .ok_or("value is no number from 0 to 1")? as f32,
        ),
    };
    Ok(Node::Progress {
        value,
        text: text(object, "text")?,
    })
}

pub(super) fn log(object: &Map<String, Value>) -> Result<Node, String> {
    let Some(Value::Array(listed)) = object.get("lines") else {
        return Err("lines is no list".into());
    };
    if !listed.iter().all(Value::is_string) {
        return Err("lines holds a line that is no string".into());
    }
    let skip = listed.len().saturating_sub(LOG);
    let lines = listed[skip..]
        .iter()
        .filter_map(Value::as_str)
        .map(crate::sessions::one_line)
        .collect();
    Ok(Node::Log(Log {
        lines: Arc::new(lines),
        follow: flag(object, "follow")?.unwrap_or(false),
    }))
}

pub(super) fn tabs(object: &Map<String, Value>) -> Result<Node, String> {
    let Some(Value::Array(listed)) = object.get("items") else {
        return Err("items is no list".into());
    };
    let mut items = Vec::new();
    for item in listed {
        let item = item.as_object().ok_or("an item is no object")?;
        let value = needed(item, "value")?;
        let label = text(item, "label")?.unwrap_or_else(|| value.clone());
        items.push((value, label));
    }
    if items.is_empty() {
        return Err("it has no item".into());
    }
    Ok(Node::Tabs {
        id: needed(object, "id")?,
        value: needed(object, "value")?,
        items,
        action: action(object, "action")?.ok_or("action is missing")?,
    })
}

/// A button's `confirm`: a message, or an object with its message, the text to type and whether it destroys.
pub(super) fn confirm(object: &Map<String, Value>) -> Result<Option<Confirm>, String> {
    match object.get("confirm") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(message)) => Ok(Some(Confirm {
            message: message.clone(),
            typed: None,
            danger: false,
        })),
        Some(Value::Object(asked)) => {
            let typed = text(asked, "typed")?;
            if typed.as_deref() == Some("") {
                return Err("confirm's typed is empty".into());
            }
            Ok(Some(Confirm {
                message: needed(asked, "message").map_err(|why| format!("confirm's {why}"))?,
                typed,
                danger: flag(asked, "danger")?.unwrap_or(false),
            }))
        }
        Some(_) => Err("confirm is neither a string nor an object".into()),
    }
}

/// Whether a typed confirm may go: what it asks typed exactly, or nothing asked.
pub fn typed_ok(typed: Option<&str>, entered: &str) -> bool {
    typed.is_none_or(|typed| typed == entered)
}
