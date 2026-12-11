//! A view's tree as an extension sends it, read into widgets; a widget that does not read becomes an error in its place.

use std::sync::Arc;

use ely_gpui_component::devtools::Datum;
use serde_json::{Map, Value};

pub mod more;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Style {
    Plain,
    Muted,
    Title,
    Error,
    Mono,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Text,
    Number,
    Date,
    DateTime,
    /// Several lines; Enter breaks a line, Cmd-Enter or Ctrl-Enter submits.
    Textarea,
    /// A path the system's chooser gives.
    File,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Variant {
    Default,
    Primary,
    Danger,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub key: String,
    pub label: String,
    /// Its width in pixels; none shares what is left.
    pub width: Option<f32>,
    pub mono: bool,
    /// Its cells are booleans drawn as switches.
    pub toggle: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: String,
    pub cells: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub id: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    /// One key, or any number under `multi`; none when the tree leaves it out, so the held choice stays.
    pub selected: Option<Vec<String>>,
    pub action: Option<String>,
    pub empty: Option<String>,
    /// Sent when a toggle cell changes.
    pub cell_action: Option<String>,
    pub multi: bool,
}

/// A button's question; `typed` must be typed exactly before it confirms.
#[derive(Clone, Debug, PartialEq)]
pub struct Confirm {
    pub message: String,
    pub typed: Option<String>,
    pub danger: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Log {
    /// The last `LOG` lines it was sent.
    pub lines: Arc<Vec<String>>,
    pub follow: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pager {
    pub page: u64,
    pub size: u64,
    pub total: Option<u64>,
    pub more: bool,
    pub action: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Json {
    pub pretty: String,
    pub datum: Arc<Datum>,
}

impl Json {
    pub fn new(value: &Value) -> Self {
        Self {
            pretty: serde_json::to_string_pretty(value).unwrap_or_default(),
            datum: Arc::new(Datum::from(value)),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Column(Vec<Node>),
    Row(Vec<Node>),
    Text {
        text: String,
        style: Style,
    },
    Input {
        id: String,
        label: Option<String>,
        value: Option<String>,
        placeholder: Option<String>,
        kind: Kind,
        submit: Option<String>,
        /// A textarea's height in lines.
        rows: usize,
        mono: bool,
        /// A file's extensions, lower case, without dots; none takes any.
        accept: Vec<String>,
        /// A file's action, sent when one is chosen.
        action: Option<String>,
    },
    Checkbox {
        id: String,
        label: String,
        value: Option<bool>,
        action: Option<String>,
    },
    Select {
        id: String,
        label: Option<String>,
        value: Option<String>,
        options: Vec<(String, String)>,
        action: Option<String>,
    },
    Button {
        label: String,
        action: String,
        variant: Variant,
        confirm: Option<Confirm>,
        value: Option<String>,
    },
    Table(Table),
    Pager(Pager),
    /// Any JSON, pretty-printed for its copy and read for its tree.
    Json(Json),
    Split {
        left: Box<Node>,
        right: Box<Node>,
        ratio: f32,
    },
    Loading(Option<String>),
    /// A share from 0 to 1, none while unknown.
    Progress {
        value: Option<f32>,
        text: Option<String>,
    },
    Log(Log),
    Section {
        /// Keys its fold; its path when absent.
        id: Option<String>,
        title: String,
        children: Vec<Node>,
        collapsed: Option<bool>,
    },
    Tabs {
        id: String,
        value: String,
        items: Vec<(String, String)>,
        action: String,
    },
    /// A widget that did not read, and why.
    Error(String),
}

/// The deepest a tree may nest.
const DEEPEST: usize = 64;

/// `value` read as a tree.
pub fn parse(value: &Value) -> Node {
    node(value, 0)
}

fn node(value: &Value, depth: usize) -> Node {
    if depth > DEEPEST {
        return Node::Error(format!("the tree nests past {DEEPEST} levels"));
    }
    let Some(object) = value.as_object() else {
        return Node::Error("a widget is no object".into());
    };
    let kind = object
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match widget(kind, object, depth) {
        Ok(node) => node,
        Err(why) if kind.is_empty() => Node::Error(why),
        Err(why) => Node::Error(format!("{kind}: {why}")),
    }
}

fn text(object: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("{key} is no string")),
    }
}

/// The longest an action's name may be.
pub const ACTION: usize = 256;

/// An action's name, any text of 1 to `ACTION` characters.
fn action(object: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match text(object, key)? {
        Some(name) if name.is_empty() || name.chars().count() > ACTION => {
            Err(format!("{key} is not 1 to {ACTION} characters"))
        }
        name => Ok(name),
    }
}

fn needed(object: &Map<String, Value>, key: &str) -> Result<String, String> {
    text(object, key)?.ok_or_else(|| format!("{key} is missing"))
}

fn number(object: &Map<String, Value>, key: &str) -> Result<Option<u64>, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| format!("{key} is no whole number")),
    }
}

fn children(object: &Map<String, Value>, depth: usize) -> Result<Vec<Node>, String> {
    match object.get("children") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => Ok(items.iter().map(|item| node(item, depth + 1)).collect()),
        Some(_) => Err("children is no list".into()),
    }
}

/// A scalar a cell or a value shows as text.
pub fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn widget(kind: &str, object: &Map<String, Value>, depth: usize) -> Result<Node, String> {
    Ok(match kind {
        "column" => Node::Column(children(object, depth)?),
        "row" => Node::Row(children(object, depth)?),
        "text" => Node::Text {
            text: needed(object, "text")?,
            style: match text(object, "style")?.as_deref() {
                None => Style::Plain,
                Some("muted") => Style::Muted,
                Some("title") => Style::Title,
                Some("error") => Style::Error,
                Some("mono") => Style::Mono,
                Some(other) => {
                    return Err(format!(
                        "style {other:?} is none of muted, title, error, mono"
                    ));
                }
            },
        },
        "input" => more::input(object)?,
        "checkbox" => more::checkbox(object)?,
        "progress" => more::progress(object)?,
        "log" => more::log(object)?,
        "section" => Node::Section {
            id: text(object, "id")?,
            title: needed(object, "title")?,
            children: children(object, depth)?,
            collapsed: more::flag(object, "collapsed")?,
        },
        "tabs" => more::tabs(object)?,
        "select" => {
            let Some(Value::Array(listed)) = object.get("options") else {
                return Err("options is no list".into());
            };
            let mut options = Vec::new();
            for option in listed {
                let option = option.as_object().ok_or("an option is no object")?;
                let value = needed(option, "value")?;
                let label = text(option, "label")?.unwrap_or_else(|| value.clone());
                options.push((value, label));
            }
            if options.is_empty() {
                return Err("it offers no option".into());
            }
            Node::Select {
                id: needed(object, "id")?,
                label: text(object, "label")?,
                value: text(object, "value")?,
                options,
                action: action(object, "action")?,
            }
        }
        "button" => Node::Button {
            label: needed(object, "label")?,
            action: action(object, "action")?.ok_or("action is missing")?,
            variant: match text(object, "variant")?.as_deref() {
                None | Some("default") => Variant::Default,
                Some("primary") => Variant::Primary,
                Some("danger") => Variant::Danger,
                Some(other) => {
                    return Err(format!(
                        "variant {other:?} is none of primary, default, danger"
                    ));
                }
            },
            confirm: more::confirm(object)?,
            value: text(object, "value")?,
        },
        "table" => Node::Table(table(object)?),
        "pager" => {
            let size = number(object, "pageSize")?.ok_or("pageSize is missing")?;
            if size == 0 {
                return Err("pageSize is 0".into());
            }
            Node::Pager(Pager {
                page: number(object, "page")?.ok_or("page is missing")?.max(1),
                size,
                total: number(object, "total")?,
                more: object
                    .get("hasMore")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                action: action(object, "action")?.ok_or("action is missing")?,
            })
        }
        "json" => Node::Json(Json::new(object.get("value").unwrap_or(&Value::Null))),
        "split" => {
            let part = |key: &str| {
                object
                    .get(key)
                    .map(|part| node(part, depth + 1))
                    .ok_or(format!("{key} is missing"))
            };
            let ratio = match object.get("ratio") {
                None | Some(Value::Null) => 0.6,
                Some(ratio) => ratio.as_f64().ok_or("ratio is no number")? as f32,
            };
            if !(0.1..=0.9).contains(&ratio) {
                return Err(format!("ratio {ratio} lies outside 0.1 to 0.9"));
            }
            Node::Split {
                left: Box::new(part("left")?),
                right: Box::new(part("right")?),
                ratio,
            }
        }
        "loading" => Node::Loading(text(object, "text")?),
        "" => return Err("a widget has no type".into()),
        other => return Err(format!("no widget is called {other:?}")),
    })
}

fn table(object: &Map<String, Value>) -> Result<Table, String> {
    let Some(Value::Array(listed)) = object.get("columns") else {
        return Err("columns is no list".into());
    };
    let mut columns = Vec::new();
    for column in listed {
        let column = column.as_object().ok_or("a column is no object")?;
        let width = match column.get("width") {
            None | Some(Value::Null) => None,
            Some(width) => Some(
                width
                    .as_f64()
                    .filter(|w| *w > 0.0)
                    .ok_or("a column's width is no positive number")? as f32,
            ),
        };
        columns.push(Column {
            key: needed(column, "key")?,
            label: text(column, "label")?.unwrap_or_default(),
            width,
            mono: column.get("mono").and_then(Value::as_bool).unwrap_or(false),
            toggle: match text(column, "kind")?.as_deref() {
                None | Some("text") => false,
                Some("toggle") => true,
                Some(other) => {
                    return Err(format!(
                        "a column's kind {other:?} is neither text nor toggle"
                    ));
                }
            },
        });
    }
    if columns.is_empty() {
        return Err("it has no column".into());
    }
    let rows = match object.get("rows") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(rows)) => {
            let mut read = Vec::new();
            for row in rows {
                let row = row.as_object().ok_or("a row is no object")?;
                let cells = match row.get("cells") {
                    None | Some(Value::Null) => Map::new(),
                    Some(Value::Object(cells)) => cells.clone(),
                    Some(_) => return Err("a row's cells is no object".into()),
                };
                read.push(Row {
                    key: needed(row, "key")?,
                    cells,
                });
            }
            read
        }
        Some(_) => return Err("rows is no list".into()),
    };
    let multi = more::flag(object, "multiSelect")?.unwrap_or(false);
    let selected = match object.get("selected") {
        None => None,
        Some(Value::Null) => Some(Vec::new()),
        Some(Value::String(key)) => Some(vec![key.clone()]),
        Some(Value::Array(keys)) if multi => Some(
            keys.iter()
                .map(|key| key.as_str().map(str::to_string))
                .collect::<Option<_>>()
                .ok_or("selected holds a key that is no string")?,
        ),
        Some(_) if multi => return Err("selected is neither a string nor a list".into()),
        Some(_) => return Err("selected is no string".into()),
    };
    let cell_action = action(object, "cellAction")?;
    if cell_action.is_none() && columns.iter().any(|column| column.toggle) {
        return Err("a toggle column needs cellAction".into());
    }
    Ok(Table {
        id: needed(object, "id")?,
        columns,
        rows,
        selected,
        action: action(object, "rowAction")?,
        empty: text(object, "empty")?,
        cell_action,
        multi,
    })
}
