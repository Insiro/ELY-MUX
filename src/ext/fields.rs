//! An extension's settings as its manifest declares them, and their values with the defaults.

use anyhow::{bail, ensure};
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
    /// Entries of the fields it declares, each with an id.
    List,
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
    /// A list's field whose value titles each entry.
    pub item_label: Option<String>,
    /// A list's fields.
    pub fields: Vec<Field>,
    /// A list field's condition to show in its entry's card.
    pub when: Option<When>,
}

/// A list field shown only while a select of its entry holds one of `is`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct When {
    pub field: String,
    pub is: Vec<String>,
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
    #[serde(default, rename = "itemLabel")]
    item_label: Option<String>,
    #[serde(default)]
    fields: Vec<RawField>,
    #[serde(default)]
    when: Option<When>,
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
    parse_in(raw, None)
}

/// Checks `raw`, the fields of the list `inside` if any.
fn parse_in(raw: Vec<RawField>, inside: Option<&str>) -> anyhow::Result<Vec<Field>> {
    let mut fields: Vec<Field> = Vec::new();
    for field in raw {
        let key = match inside {
            Some(list) => format!("{list}.{}", field.key),
            None => field.key.clone(),
        };
        ensure!(sound_key(&field.key), "setting {key:?} is no sound key");
        ensure!(
            inside.is_none() || field.key != "id",
            "setting {key} takes the name each entry's id holds"
        );
        ensure!(
            !fields.iter().any(|kept| kept.key == field.key),
            "setting {key} is declared twice"
        );
        ensure!(!field.label.trim().is_empty(), "setting {key} has no label");
        ensure!(
            inside.is_some() || field.when.is_none(),
            "setting {key} has a when, which only a list's field may"
        );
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
        let listed = match field.kind {
            Kind::List => {
                ensure!(inside.is_none(), "setting {key} is a list inside a list");
                ensure!(
                    !field.fields.is_empty(),
                    "setting {key} is a list without fields"
                );
                ensure!(
                    field.default.is_none(),
                    "setting {key} is a list with a default"
                );
                let listed = parse_in(field.fields, Some(&key))?;
                let titled = (field.item_label.as_ref()).is_some_and(|label| {
                    (listed.iter()).any(|sub| sub.key == *label && sub.kind == Kind::Text)
                });
                ensure!(
                    titled,
                    "setting {key}'s itemLabel names none of its text fields"
                );
                listed
            }
            _ => {
                ensure!(
                    field.fields.is_empty() && field.item_label.is_none(),
                    "setting {key} holds fields or an itemLabel, which only a list may"
                );
                Vec::new()
            }
        };
        let made = Field {
            key: field.key,
            label: field.label,
            kind: field.kind,
            options,
            default: field.default.filter(|value| !value.is_null()),
            placeholder: field.placeholder,
            help: field.help,
            group: field.group.filter(|group| !group.trim().is_empty()),
            item_label: field.item_label,
            fields: listed,
            when: field.when,
        };
        ensure!(
            made.kind != Kind::Password || made.default.is_none(),
            "setting {key} is a password with a default, which a manifest may not hold"
        );
        if let Some(default) = &made.default {
            ensure!(
                fits(&made, default),
                "setting {key}'s default does not fit its kind"
            );
        }
        fields.push(made);
    }
    if let Some(list) = inside {
        for field in &fields {
            conditioned(list, field, &fields)?;
        }
    }
    Ok(fields)
}

/// Checks `field`'s `when` among its list's `fields`: another select of them, and values among its options.
fn conditioned(list: &str, field: &Field, fields: &[Field]) -> anyhow::Result<()> {
    let Some(when) = &field.when else {
        return Ok(());
    };
    let key = format!("{list}.{}", field.key);
    let target = fields.iter().find(|other| other.key == when.field);
    let Some(target) = target.filter(|t| t.kind == Kind::Select && t.key != field.key) else {
        bail!("setting {key}'s when names no other select of its list");
    };
    ensure!(!when.is.is_empty(), "setting {key}'s when lists no value");
    for value in &when.is {
        ensure!(
            target.options.iter().any(|(option, _)| option == value),
            "setting {key}'s when names {value:?}, no option of {}",
            target.key
        );
    }
    Ok(())
}

/// Whether list field `field` shows in an entry holding `values`, among its list's `fields`.
pub fn shows(field: &Field, fields: &[Field], values: &Map<String, Value>) -> bool {
    let Some(when) = &field.when else {
        return true;
    };
    let target = fields.iter().find(|other| other.key == when.field);
    let chosen = target.and_then(|target| {
        (values.get(&target.key).filter(|value| fits(target, value)))
            .or(target.default.as_ref())
            .and_then(Value::as_str)
    });
    chosen.is_some_and(|chosen| when.is.iter().any(|value| value == chosen))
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
        Kind::List => value.is_array(),
    }
}

/// What a setting holds with no value and no default: empty text, off, or `null`.
pub fn blank(kind: Kind) -> Value {
    match kind {
        Kind::Text | Kind::Password | Kind::Path => Value::String(String::new()),
        Kind::Toggle => Value::Bool(false),
        Kind::Number | Kind::Select => Value::Null,
        Kind::List => Value::Array(Vec::new()),
    }
}

/// Where the secret store keeps the password `field` of `list`'s entry `id`.
pub fn account(list: &str, id: &str, field: &str) -> String {
    format!("{list}/{id}/{field}")
}

/// A list's entries with their ids, or none when it is malformed: no array, an entry no object, or an id missing, unsound or twice.
pub fn entries(value: &Value) -> Option<Vec<(&str, &Map<String, Value>)>> {
    let mut found: Vec<(&str, &Map<String, Value>)> = Vec::new();
    for entry in value.as_array()? {
        let entry = entry.as_object()?;
        let id = entry.get("id")?.as_str()?;
        if !sound_key(id) || found.iter().any(|(kept, _)| *kept == id) {
            return None;
        }
        found.push((id, entry));
    }
    Some(found)
}

/// The secret store's accounts of list `field`'s entry `id`.
pub fn entry_accounts(field: &Field, id: &str) -> Vec<String> {
    (field.fields.iter())
        .filter(|sub| sub.kind == Kind::Password)
        .map(|sub| account(&field.key, id, &sub.key))
        .collect()
}

/// Every account the secret store may hold for `fields`: each password's key, and each list entry's passwords.
pub fn accounts(fields: &[Field], saved: &Map<String, Value>) -> Vec<String> {
    let mut found = Vec::new();
    for field in fields {
        match field.kind {
            Kind::Password => found.push(field.key.clone()),
            Kind::List => {
                let listed = saved.get(&field.key).and_then(entries).unwrap_or_default();
                for (id, _) in listed {
                    found.extend(entry_accounts(field, id));
                }
            }
            _ => {}
        }
    }
    found
}

/// Drops from `saved` every value a password holds, a list entry's too; the names dropped.
pub fn drop_passwords(fields: &[Field], saved: &mut Map<String, Value>) -> Vec<String> {
    let mut dropped = Vec::new();
    for field in fields {
        match field.kind {
            Kind::Password if saved.remove(&field.key).is_some() => dropped.push(field.key.clone()),
            Kind::List => {
                let Some(Value::Array(listed)) = saved.get_mut(&field.key) else {
                    continue;
                };
                for (at, entry) in listed.iter_mut().enumerate() {
                    let Some(entry) = entry.as_object_mut() else {
                        continue;
                    };
                    for sub in field.fields.iter().filter(|sub| sub.kind == Kind::Password) {
                        if entry.remove(&sub.key).is_some() {
                            dropped.push(format!("{}[{at}].{}", field.key, sub.key));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    dropped
}

/// The value `found` if it suits `field`, else the default, else blank.
fn one(field: &Field, found: Option<&Value>) -> Value {
    (found.filter(|value| fits(field, value)))
        .or(field.default.as_ref())
        .cloned()
        .unwrap_or_else(|| blank(field.kind))
}

/// A list's entries, each field merged as a setting is; a malformed list is empty, logged by key.
fn listed(field: &Field, saved: &Map<String, Value>, secrets: &Map<String, Value>) -> Value {
    let Some(value) = saved.get(&field.key) else {
        return blank(Kind::List);
    };
    let Some(found) = entries(value) else {
        log::warn!(
            "ext: the list {} is malformed; it is handed empty",
            field.key
        );
        return blank(Kind::List);
    };
    let merged = found.into_iter().map(|(id, entry)| {
        let mut values = Map::new();
        values.insert("id".into(), Value::String(id.to_string()));
        for sub in &field.fields {
            let found = match sub.kind {
                Kind::Password => secrets.get(&account(&field.key, id, &sub.key)),
                _ => entry.get(&sub.key),
            };
            values.insert(sub.key.clone(), one(sub, found));
        }
        Value::Object(values)
    });
    Value::Array(merged.collect())
}

/// Every declared key's value: the saved one if it suits, else the default, else blank; passwords from `secrets` by account.
pub fn merged(fields: &[Field], saved: &Map<String, Value>, secrets: &Map<String, Value>) -> Value {
    let mut values = Map::new();
    for field in fields {
        let value = match field.kind {
            Kind::List => listed(field, saved, secrets),
            Kind::Password => one(field, secrets.get(&field.key)),
            _ => one(field, saved.get(&field.key)),
        };
        values.insert(field.key.clone(), value);
    }
    Value::Object(values)
}
