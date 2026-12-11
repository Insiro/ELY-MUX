//! What the user chose for each extension: whether it runs, and its settings' values but passwords.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::ext::{fields::sound_key, manifest::sound_id};

/// One extension's choices; an extension the file leaves out is enabled with its defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ExtChoice {
    pub enabled: bool,
    pub values: Map<String, Value>,
}

impl Default for ExtChoice {
    fn default() -> Self {
        Self {
            enabled: true,
            values: Map::new(),
        }
    }
}

/// Whether `value` is a string, a number or a boolean.
fn scalar(value: &Value) -> bool {
    value.is_string() || value.is_number() || value.is_boolean()
}

/// Checks list `key` of `ext`: each entry an object of sound keys and scalars, its `id` sound and once; the error names the entry.
fn listed(ext: &str, key: &str, entries: &[Value]) -> anyhow::Result<()> {
    let mut ids = Vec::new();
    for (at, entry) in entries.iter().enumerate() {
        let named = format!("extensions.{ext}.values.{key}[{at}]");
        let Some(entry) = entry.as_object() else {
            anyhow::bail!("{named} is no object");
        };
        let id = entry.get("id").and_then(Value::as_str);
        let Some(id) = id.filter(|id| sound_key(id)) else {
            anyhow::bail!("{named} has no sound id");
        };
        anyhow::ensure!(!ids.contains(&id), "{named} repeats the id {id}");
        ids.push(id);
        for (field, value) in entry {
            anyhow::ensure!(sound_key(field), "{named} holds {field:?}, no sound key");
            anyhow::ensure!(
                scalar(value),
                "{named}.{field} is no string, number or boolean"
            );
        }
    }
    Ok(())
}

/// Every id and key sound, every value a scalar or a list of sound entries; the error names it.
pub fn check(extensions: &BTreeMap<String, ExtChoice>) -> anyhow::Result<()> {
    for (id, choice) in extensions {
        anyhow::ensure!(sound_id(id), "extensions holds {id:?}, no sound id");
        for (key, value) in &choice.values {
            anyhow::ensure!(
                sound_key(key),
                "extensions.{id} holds the key {key:?}, no sound key"
            );
            match value {
                Value::Array(entries) => listed(id, key, entries)?,
                value => anyhow::ensure!(
                    scalar(value),
                    "extensions.{id}.values.{key} is no string, number, boolean or list"
                ),
            }
        }
    }
    Ok(())
}
