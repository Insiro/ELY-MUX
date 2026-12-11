//! The fields a view's tree holds, found once as it arrives.

use super::tree::{Json, Kind, Node};

/// An input as a tree gave it.
pub struct Field {
    pub id: String,
    pub value: Option<String>,
    pub placeholder: Option<String>,
    pub kind: Kind,
    pub submit: Option<String>,
    /// A textarea's lines; 0 for one line.
    pub rows: usize,
}

/// A file field as a tree gave it.
pub struct File {
    pub id: String,
    pub value: Option<String>,
    pub accept: Vec<String>,
    pub action: Option<String>,
}

/// A table's selection as a tree gave it.
pub struct Picked {
    pub id: String,
    pub selected: Vec<String>,
    pub multi: bool,
}

/// The fields a tree holds, found once as it arrives.
#[derive(Default)]
pub struct Index {
    pub inputs: Vec<Field>,
    pub files: Vec<File>,
    /// Selects and tabs, each one chosen string.
    pub selects: Vec<(String, Option<String>)>,
    pub checks: Vec<(String, Option<bool>)>,
    pub tables: Vec<Picked>,
    pub jsons: Vec<(String, Json)>,
    /// Each log's path and whether it follows.
    pub logs: Vec<(String, bool)>,
    pub sections: Vec<(String, Option<bool>)>,
    /// A progress of unknown share shows, so the view steps its sweep.
    pub sweeps: bool,
}

impl Index {
    pub fn of(node: &Node) -> Self {
        let mut index = Self::default();
        let mut seen = Vec::new();
        walk(node, "r".into(), &mut seen);
        for (path, node) in seen {
            match node {
                Node::Input {
                    id,
                    value,
                    kind: Kind::File,
                    accept,
                    action,
                    ..
                } => index.files.push(File {
                    id: id.clone(),
                    value: value.clone(),
                    accept: accept.clone(),
                    action: action.clone(),
                }),
                Node::Input {
                    id,
                    value,
                    placeholder,
                    kind,
                    submit,
                    rows,
                    ..
                } => index.inputs.push(Field {
                    id: id.clone(),
                    value: value.clone(),
                    placeholder: placeholder.clone(),
                    kind: *kind,
                    submit: submit.clone(),
                    rows: if *kind == Kind::Textarea { *rows } else { 0 },
                }),
                Node::Select { id, value, .. } => index.selects.push((id.clone(), value.clone())),
                Node::Tabs { id, value, .. } => {
                    index.selects.push((id.clone(), Some(value.clone())))
                }
                Node::Checkbox { id, value, .. } => index.checks.push((id.clone(), *value)),
                Node::Table(table) => index.tables.push(Picked {
                    id: table.id.clone(),
                    selected: table.selected.clone(),
                    multi: table.multi,
                }),
                Node::Json(json) => index.jsons.push((path, json.clone())),
                Node::Log(log) => index.logs.push((path, log.follow)),
                Node::Section { collapsed, .. } => index.sections.push((path, *collapsed)),
                Node::Progress { value: None, .. } => index.sweeps = true,
                _ => {}
            }
        }
        index
    }
}

/// Every node under `node` with its path, in drawing order, itself first.
pub fn walk<'a>(node: &'a Node, path: String, seen: &mut Vec<(String, &'a Node)>) {
    seen.push((path.clone(), node));
    match node {
        Node::Column(children) | Node::Row(children) | Node::Section { children, .. } => {
            for (at, child) in children.iter().enumerate() {
                walk(child, format!("{path}.{at}"), seen);
            }
        }
        Node::Split { left, right, .. } => {
            walk(left, format!("{path}.l"), seen);
            walk(right, format!("{path}.r"), seen);
        }
        _ => {}
    }
}
