//! An extension's own settings as the manifest declares them: a field each, saved on Enter or leaving it once edited; passwords in the secret store.

use std::collections::HashMap;

use ely_gpui_component::{
    forms::{InputEvent, TextInput},
    i18n::text,
};
use gpui::{App, AppContext, Context, Entity, SharedString, Subscription, Window};
use serde_json::{Map, Value};
use zeroize::Zeroizing;

use super::super::SettingsWindow;
use crate::{
    ext::{
        control,
        fields::{Field, Kind, fits},
        kept,
        manifest::Manifest,
    },
    settings::SettingsStore,
};

/// A typed setting's field, whether it was edited since saved, and why the last edit did not save.
pub struct Typed {
    pub(super) key: String,
    pub(super) kind: Kind,
    pub(super) input: Entity<TextInput>,
    dirty: bool,
    pub(super) refused: Option<SharedString>,
    _typed: Subscription,
}

/// One extension's fields, the saved values its text fields show, and why its passwords did not read.
pub struct Inputs {
    fields: Vec<Field>,
    values: Map<String, Value>,
    pub(super) typed: Vec<Typed>,
    pub(super) failed: Option<SharedString>,
}

/// Each extension's fields by id, and the password reads that came back since the last draw.
#[derive(Default)]
pub struct ByExtension {
    pub(super) inputs: HashMap<String, Inputs>,
    read: HashMap<String, kept::Read>,
}

/// A setting's value as its field shows it.
pub(super) fn shown(field: &Field, saved: &Map<String, Value>) -> String {
    let value =
        (saved.get(&field.key).filter(|value| fits(field, value))).or(field.default.as_ref());
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// The saved values of `manifest`'s text, number and path settings.
fn typed_values(manifest: &Manifest, cx: &App) -> Map<String, Value> {
    let saved = SettingsStore::get(cx).extensions.get(&manifest.id);
    let saved = saved.map(|choice| &choice.values);
    let typed = (manifest.settings.iter())
        .filter(|field| matches!(field.kind, Kind::Text | Kind::Number | Kind::Path));
    typed
        .filter_map(|field| Some((field.key.clone(), saved?.get(&field.key)?.clone())))
        .collect()
}

impl SettingsWindow {
    /// Fields for each extension listed: made again when its declared settings change, its text fields when their saved values change elsewhere; a gone one's go.
    pub(in super::super) fn follow_extensions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let list: Vec<Manifest> = crate::ext::list(cx).to_vec();
        let page = &mut self.extensions.fields;
        page.inputs
            .retain(|id, _| list.iter().any(|manifest| manifest.id == *id));
        for manifest in &list {
            let values = typed_values(manifest, cx);
            let page = &self.extensions.fields;
            let made = page.inputs.get(&manifest.id);
            let fresh = made.is_none_or(|inputs| inputs.fields != manifest.settings);
            if !fresh && made.is_some_and(|inputs| inputs.values == values) {
                continue;
            }
            let mut typed = Vec::new();
            for field in &manifest.settings {
                if matches!(field.kind, Kind::Text | Kind::Number | Kind::Path) {
                    let value = shown(field, &values);
                    typed.push(self.typed(&manifest.id, field, value, window, cx));
                }
            }
            let page = &mut self.extensions.fields;
            match page.inputs.get_mut(&manifest.id).filter(|_| !fresh) {
                Some(inputs) => {
                    log::debug!(
                        "settings: {}'s fields show its saved values again",
                        manifest.id
                    );
                    inputs.typed.retain(|kept| kept.kind == Kind::Password);
                    inputs.typed.extend(typed);
                    inputs.values = values;
                }
                None => {
                    let inputs = Inputs {
                        fields: manifest.settings.clone(),
                        values,
                        typed,
                        failed: None,
                    };
                    page.inputs.insert(manifest.id.clone(), inputs);
                    self.read_secrets(manifest, cx);
                }
            }
        }
        let read: Vec<(String, kept::Read)> = self.extensions.fields.read.drain().collect();
        for (id, read) in read {
            self.secrets_read(&id, read, window, cx);
        }
    }

    /// A text field holding `value`, saved on Enter or on leaving it once edited.
    fn typed(
        &self,
        ext: &str,
        field: &Field,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Typed {
        let placeholder = field.placeholder.clone().unwrap_or_default();
        let masked = field.kind == Kind::Password;
        let input = cx.new(|cx| {
            let mut input = TextInput::new(window, cx).placeholder(placeholder);
            if masked {
                input = input.masked();
            }
            input.set_text(value, cx);
            input
        });
        let (ext, key) = (ext.to_string(), field.key.clone());
        let _typed = cx.subscribe(&input, move |this, _, event: &InputEvent, cx| match event {
            InputEvent::Changed => {
                if let Some(typed) = this.typed_mut(&ext, &key) {
                    typed.dirty = true;
                }
            }
            InputEvent::Submit | InputEvent::Blur => this.commit(&ext, &key, cx),
            InputEvent::Focus => {}
        });
        Typed {
            key: field.key.clone(),
            kind: field.kind,
            input,
            dirty: false,
            refused: None,
            _typed,
        }
    }

    /// Asks the store for `manifest`'s passwords; they come back to the next draw.
    pub(super) fn read_secrets(&mut self, manifest: &Manifest, cx: &mut Context<Self>) {
        if !manifest.settings.iter().any(|f| f.kind == Kind::Password) {
            return;
        }
        if let Some(inputs) = self.extensions.fields.inputs.get_mut(&manifest.id) {
            inputs.failed = None;
        }
        let (this, id) = (cx.entity().downgrade(), manifest.id.clone());
        kept::read(&manifest.id, &manifest.settings, cx, move |read, cx| {
            let _ = this.update(cx, |this, cx| {
                this.extensions.fields.read.insert(id, read);
                cx.notify();
            });
        });
    }

    /// The passwords read: their fields, or why not, with Retry.
    fn secrets_read(
        &mut self,
        id: &str,
        read: kept::Read,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(fields) = (self.extensions.fields.inputs.get(id)).map(|i| i.fields.clone()) else {
            return;
        };
        let secrets = match read {
            Ok(secrets) => secrets,
            Err(why) => {
                log::error!("settings: {id}'s secrets do not read: {why}");
                if let Some(inputs) = self.extensions.fields.inputs.get_mut(id) {
                    inputs.failed = Some(why.into());
                }
                return cx.notify();
            }
        };
        let made: Vec<Typed> = (fields.iter())
            .filter(|field| field.kind == Kind::Password)
            .map(|field| {
                let value = Zeroizing::new(shown(field, &secrets));
                self.typed(id, field, value.to_string(), window, cx)
            })
            .collect();
        drop(secrets);
        if let Some(inputs) = self.extensions.fields.inputs.get_mut(id) {
            inputs.typed.retain(|kept| kept.kind != Kind::Password);
            inputs.typed.extend(made);
        }
        cx.notify();
    }

    /// Saves the field `key` of `ext` once edited: a password to the store off the main thread, the rest to the settings.
    pub(super) fn commit(&mut self, ext: &str, key: &str, cx: &mut Context<Self>) {
        let Some(typed) = self.typed_mut(ext, key).filter(|typed| typed.dirty) else {
            return;
        };
        let now = Zeroizing::new(typed.input.read(cx).text().to_string());
        let value = match typed.kind {
            Kind::Password => {
                typed.dirty = false;
                return self.keep_secret(ext, key, now, cx);
            }
            Kind::Number if now.trim().is_empty() => None,
            Kind::Number => match now.trim().parse::<f64>() {
                Ok(number) if number.is_finite() => Some(number_value(number)),
                _ => {
                    typed.refused = Some(text(cx, "et.ext.not_number", &[]));
                    return cx.notify();
                }
            },
            _ => Some(Value::String(now.to_string())),
        };
        let refused = put(ext, key, value, cx).err();
        let saved = crate::ext::find(ext, cx).map(|manifest| typed_values(manifest, cx));
        if let Some(inputs) = self.extensions.fields.inputs.get_mut(ext) {
            inputs.values = saved.unwrap_or_default();
        }
        if let Some(typed) = self.typed_mut(ext, key) {
            typed.dirty = refused.is_some();
            typed.refused = refused;
        }
        cx.notify();
    }

    fn typed_mut(&mut self, ext: &str, key: &str) -> Option<&mut Typed> {
        let inputs = self.extensions.fields.inputs.get_mut(ext)?;
        inputs.typed.iter_mut().find(|typed| typed.key == key)
    }

    /// Keeps a password in the store off the main thread, the latest write winning, then tells the extension.
    fn keep_secret(
        &mut self,
        ext: &str,
        key: &str,
        value: Zeroizing<String>,
        cx: &mut Context<Self>,
    ) {
        log::info!("settings: {ext}'s secret {key} changes");
        let this = cx.entity().downgrade();
        let (named, keyed) = (ext.to_string(), key.to_string());
        kept::write(ext, key, value, cx, move |written, cx| {
            if written.is_ok() {
                control::settings_changed(&named, cx);
            }
            let _ = this.update(cx, |this, cx| {
                let refused = written.err().map(|why| {
                    log::error!("settings: {named}'s secret {keyed} is not kept: {why}");
                    SharedString::from(why)
                });
                if let Some(typed) = this.typed_mut(&named, &keyed) {
                    typed.dirty |= refused.is_some();
                    typed.refused = refused;
                }
                cx.notify();
            });
        });
    }
}

/// A whole number as an integer, so `8080` stays `8080`.
fn number_value(number: f64) -> Value {
    match number.fract() == 0.0 && number.abs() < 9e15 {
        true => Value::from(number as i64),
        false => Value::from(number),
    }
}

/// Saves `ext`'s `key` as `value`, none for its default, and tells the extension once the changes rest.
pub(super) fn put(
    ext: &str,
    key: &str,
    value: Option<Value>,
    cx: &mut App,
) -> Result<(), SharedString> {
    let size = value.as_ref().map_or(0, |value| value.to_string().len());
    let saved = SettingsStore::update(cx, |settings| {
        let values = &mut settings
            .extensions
            .entry(ext.to_string())
            .or_default()
            .values;
        match value {
            Some(value) => values.insert(key.to_string(), value),
            None => values.remove(key),
        };
    });
    match saved {
        Ok(()) => {
            log::info!("settings: {ext}'s {key} changes, {size} bytes");
            control::settings_changed(ext, cx);
            Ok(())
        }
        Err(error) => {
            log::debug!("settings: {ext}'s {key} stays: {error:#}");
            Err(format!("{error:#}").into())
        }
    }
}
