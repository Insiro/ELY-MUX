//! The fields a view's tree holds, found once as it arrives.

use super::tree::{Json, Kind, Node};

/// An input as a tree gave it.
pub struct Field {
    pub id: String,
    pub value: Option<String>,
    pub placeholder: Option<String>,
    pub kind: Kind,
    pub submit: Option<String>,
}

/// The fields a tree holds, found once as it arrives.
#[derive(Default)]
pub struct Index {
    pub inputs: Vec<Field>,
    pub selects: Vec<(String, Option<String>)>,
    pub tables: Vec<(String, Option<String>)>,
    pub jsons: Vec<(String, Json)>,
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
                    placeholder,
                    kind,
                    submit,
                    ..
                } => index.inputs.push(Field {
                    id: id.clone(),
                    value: value.clone(),
                    placeholder: placeholder.clone(),
                    kind: *kind,
                    submit: submit.clone(),
                }),
                Node::Select { id, value, .. } => index.selects.push((id.clone(), value.clone())),
                Node::Table(table) => index
                    .tables
                    .push((table.id.clone(), table.selected.clone())),
                Node::Json(json) => index.jsons.push((path, json.clone())),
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
        Node::Column(children) | Node::Row(children) => {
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
