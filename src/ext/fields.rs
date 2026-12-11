//! An extension's settings as its manifest declares them, and their values with the defaults.

use anyhow::ensure;
use serde::Deserialize;
use serde_json::{Map, Value};

/// What a setting holds and how the settings window edits it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text,
    /// Kept in the system's secret store, never in `settings.json`.
    Password,
    Number,
    Select,
    Toggle,
    Path,
}

/// One declared setting.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub key: String,
    pub label: String,
    pub kind: Kind,
    /// A select's values and labels.
    pub options: Vec<(String, String)>,
    pub default: Option<Value>,
    pub placeholder: Option<String>,
    pub help: Option<String>,
    pub group: Option<String>,
}

/// A setting as the manifest writes it.
#[derive(Deserialize)]
pub struct RawField {
    key: String,
    label: String,
    kind: Kind,
    #[serde(default)]
    options: Vec<RawOption>,
    #[serde(default)]
    default: Option<Value>,
    #[serde(default)]
    placeholder: Option<String>,
    #[serde(default)]
    help: Option<String>,
    #[serde(default)]
    group: Option<String>,
}

#[derive(Deserialize)]
struct RawOption {
    value: String,
    #[serde(default)]
    label: Option<String>,
}

/// Whether `key` is a sound setting key: 1 to 64 of ASCII letters, digits, `_`, `.` and `-`.
pub fn sound_key(key: &str) -> bool {
    (1..=64).contains(&key.len())
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// Checks the declared settings; the error names the setting.
pub fn parse(raw: Vec<RawField>) -> anyhow::Result<Vec<Field>> {
    let mut fields: Vec<Field> = Vec::new();
    for field in raw {
        let key = field.key;
        ensure!(sound_key(&key), "setting {key:?} is no sound key");
        ensure!(
            !fields.iter().any(|kept| kept.key == key),
            "setting {key} is declared twice"
        );
        ensure!(!field.label.trim().is_empty(), "setting {key} has no label");
        let options: Vec<(String, String)> = (field.options.into_iter())
            .map(|option| {
                let label = option.label.unwrap_or_else(|| option.value.clone());
                (option.value, label)
            })
            .collect();
        ensure!(
            field.kind != Kind::Select || !options.is_empty(),
            "setting {key} is a select without options"
        );
        let made = Field {
            key,
            label: field.label,
            kind: field.kind,
            options,
            default: field.default.filter(|value| !value.is_null()),
            placeholder: field.placeholder,
            help: field.help,
            group: field.group.filter(|group| !group.trim().is_empty()),
        };
        ensure!(
            made.kind != Kind::Password || made.default.is_none(),
            "setting {} is a password with a default, which a manifest may not hold",
            made.key
        );
        if let Some(default) = &made.default {
            ensure!(
                fits(&made, default),
                "setting {}'s default does not fit its kind",
                made.key
            );
        }
        fields.push(made);
    }
    Ok(fields)
}

/// Whether `value` suits `field`: a string, a finite number, a boolean, or one of a select's values.
pub fn fits(field: &Field, value: &Value) -> bool {
    match field.kind {
        Kind::Text | Kind::Password | Kind::Path => value.is_string(),
        Kind::Number => value.as_f64().is_some_and(f64::is_finite),
        Kind::Toggle => value.is_boolean(),
        Kind::Select => value
            .as_str()
            .is_some_and(|chosen| field.options.iter().any(|(value, _)| value == chosen)),
    }
}

/// What a setting holds with no value and no default: empty text, off, or `null`.
pub fn blank(kind: Kind) -> Value {
    match kind {
        Kind::Text | Kind::Password | Kind::Path => Value::String(String::new()),
        Kind::Toggle => Value::Bool(false),
        Kind::Number | Kind::Select => Value::Null,
    }
}

/// Every declared key's value: the saved one if it suits, else the default, else blank; passwords from `secrets`.
pub fn merged(fields: &[Field], saved: &Map<String, Value>, secrets: &Map<String, Value>) -> Value {
    let mut values = Map::new();
    for field in fields {
        let source = match field.kind {
            Kind::Password => secrets,
            _ => saved,
        };
        let value = (source.get(&field.key).filter(|value| fits(field, value)))
            .or(field.default.as_ref())
            .cloned()
            .unwrap_or_else(|| blank(field.kind));
        values.insert(field.key.clone(), value);
    }
    Value::Object(values)
}
