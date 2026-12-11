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

/// Whether `value` is a list's: objects of sound keys and scalars.
fn listed(value: &Value) -> bool {
    value.as_array().is_some_and(|entries| {
        entries.iter().all(|entry| {
            entry.as_object().is_some_and(|entry| {
                (entry.iter()).all(|(key, value)| sound_key(key) && scalar(value))
            })
        })
    })
}

/// Every id and key sound, every value a scalar or a list of objects of them; the error names it.
pub fn check(extensions: &BTreeMap<String, ExtChoice>) -> anyhow::Result<()> {
    for (id, choice) in extensions {
        anyhow::ensure!(sound_id(id), "extensions holds {id:?}, no sound id");
        for (key, value) in &choice.values {
            anyhow::ensure!(
                sound_key(key),
                "extensions.{id} holds the key {key:?}, no sound key"
            );
            anyhow::ensure!(
                scalar(value) || listed(value),
                "extensions.{id}.values.{key} is no string, number, boolean or list of objects of them"
            );
        }
    }
    Ok(())
}
