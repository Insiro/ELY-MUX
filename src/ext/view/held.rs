//! What the user set in a view's fields, kept across trees, and the values an action sends.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use serde_json::{Map, Value, json};

use crate::ext::index::Index;

/// The key a toggle cell's change goes under.
pub const CELL: &str = "$cell";

/// The fields' state that lives outside their own entities.
#[derive(Default)]
pub struct Held {
    pub selects: HashMap<String, String>,
    pub tables: HashMap<String, Vec<String>>,
    pub checks: HashMap<String, bool>,
    pub files: HashMap<String, String>,
    /// Toggle cells changed since the last tree, by table, row and column.
    pub cells: HashMap<(String, String, String), bool>,
    /// Sections folded or opened, by id, else path.
    pub folded: HashMap<String, bool>,
}

impl Held {
    /// Takes the values a new tree gives, and drops what it no longer holds.
    pub fn carry(&mut self, index: &Index) {
        for (id, value) in &index.selects {
            if let Some(value) = value {
                self.selects.insert(id.clone(), value.clone());
            }
        }
        for table in &index.tables {
            if let Some(selected) = &table.selected {
                self.tables.insert(table.id.clone(), selected.clone());
            }
            if table.multi
                && let Some(held) = self.tables.get_mut(&table.id)
            {
                held.retain(|key| table.rows.contains(key));
            }
        }
        for (id, value) in &index.checks {
            if let Some(value) = value {
                self.checks.insert(id.clone(), *value);
            }
        }
        for file in &index.files {
            if let Some(value) = &file.value {
                self.files.insert(file.id.clone(), value.clone());
            }
        }
        for fold in &index.sections {
            if let Some(collapsed) = fold.collapsed {
                self.folded.insert(fold.key.clone(), collapsed);
            }
        }
        self.cells.clear();
        keep(&mut self.selects, index.selects.iter().map(|(id, _)| id));
        keep(&mut self.tables, index.tables.iter().map(|table| &table.id));
        keep(&mut self.checks, index.checks.iter().map(|(id, _)| id));
        keep(&mut self.files, index.files.iter().map(|file| &file.id));
        keep(
            &mut self.folded,
            index.sections.iter().map(|fold| &fold.key),
        );
    }
}

/// Drops what `map` holds under a key `kept` does not name.
fn keep<'a, V>(map: &mut HashMap<String, V>, kept: impl Iterator<Item = &'a String>) {
    let kept: HashSet<&String> = kept.collect();
    map.retain(|key, _| kept.contains(key));
}

/// Every field's value by its id; `typed` gives an input's text.
pub fn values(
    index: &Index,
    held: &Held,
    typed: impl Fn(&str) -> Option<String>,
) -> Map<String, Value> {
    let mut values = Map::new();
    for field in &index.inputs {
        let text = typed(&field.id).or_else(|| field.value.clone());
        values.insert(field.id.clone(), Value::String(text.unwrap_or_default()));
    }
    for file in &index.files {
        let path = held.files.get(&file.id).or(file.value.as_ref());
        values.insert(
            file.id.clone(),
            Value::String(path.cloned().unwrap_or_default()),
        );
    }
    for (id, value) in &index.selects {
        let chosen = held.selects.get(id).or(value.as_ref());
        values.insert(
            id.clone(),
            chosen.map_or(Value::Null, |c| Value::String(c.clone())),
        );
    }
    for (id, value) in &index.checks {
        let on = held.checks.get(id).copied().or(*value).unwrap_or(false);
        values.insert(id.clone(), Value::Bool(on));
    }
    for table in &index.tables {
        let selected = (held.tables.get(&table.id))
            .or(table.selected.as_ref())
            .map_or(&[][..], Vec::as_slice);
        let value = match (table.multi, selected.first()) {
            (true, _) => Value::from(selected.to_vec()),
            (false, Some(key)) => Value::String(key.clone()),
            (false, None) => Value::Null,
        };
        values.insert(table.id.clone(), value);
    }
    values
}

/// A toggle cell's change as an action carries it.
pub fn cell(row: &str, col: &str, on: bool) -> (String, Value) {
    (
        CELL.to_string(),
        json!({"row": row, "col": col, "value": on}),
    )
}

/// A multi-select table's row pressed: in if it was out, out if it was in.
pub fn flip(selected: &mut Vec<String>, key: &str) {
    match selected.iter().position(|kept| kept == key) {
        Some(at) => {
            selected.remove(at);
        }
        None => selected.push(key.to_string()),
    }
}

/// Whether `path`'s extension is among `accept`, any when it lists none.
pub fn accepted(path: &Path, accept: &[String]) -> bool {
    accept.is_empty()
        || path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| accept.iter().any(|kept| kept.eq_ignore_ascii_case(ext)))
}
