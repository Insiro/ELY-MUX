//! An extension's own settings as the manifest declares them: a field each, saved on Enter or leaving it; passwords in the secret store.

use std::collections::HashMap;

use ely_gpui_component::{
    buttons::{Button, ButtonVariant},
    feedback::InlineMessage,
    forms::{Choice, Input, InputEvent, PathInput, Select, Switch, TextInput},
    i18n::text,
    primitives::{IconName, Severity},
    settings::SettingsRow,
    theme::{ActiveTheme, ControlSize},
};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, IntoElement, ParentElement, SharedString, Styled,
    Subscription, Window, div,
};
use serde_json::{Map, Value};

use super::super::SettingsWindow;
use crate::{
    ext::{
        control,
        fields::{Field, Kind, fits},
        manifest::Manifest,
        vault,
    },
    settings::SettingsStore,
};

/// A typed setting's field, the text last saved, and why the last edit did not save.
pub struct Typed {
    key: String,
    kind: Kind,
    input: Entity<TextInput>,
    saved: String,
    refused: Option<SharedString>,
    _typed: Subscription,
}

/// One extension's fields, made from the settings it declared; passwords wait for the store.
pub struct Inputs {
    fields: Vec<Field>,
    typed: Vec<Typed>,
}

/// A setting's value as its field shows it.
fn shown(field: &Field, saved: &Map<String, Value>) -> String {
    let value =
        (saved.get(&field.key).filter(|value| fits(field, value))).or(field.default.as_ref());
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

impl SettingsWindow {
    /// Fields for each extension listed, made again when its declared settings change; a gone one's go.
    pub(in super::super) fn follow_extensions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let list: Vec<Manifest> = crate::ext::list(cx).to_vec();
        (self.extensions.inputs).retain(|id, _| list.iter().any(|manifest| manifest.id == *id));
        for manifest in list {
            let made = self.extensions.inputs.get(&manifest.id);
            if made.is_some_and(|inputs| inputs.fields == manifest.settings) {
                continue;
            }
            let saved = (SettingsStore::get(cx).extensions.get(&manifest.id))
                .map(|choice| choice.values.clone())
                .unwrap_or_default();
            let mut typed = Vec::new();
            for field in &manifest.settings {
                if matches!(field.kind, Kind::Text | Kind::Number | Kind::Path) {
                    let value = shown(field, &saved);
                    typed.push(self.typed(&manifest.id, field, value, window, cx));
                }
            }
            if manifest.settings.iter().any(|f| f.kind == Kind::Password) {
                self.read_secrets(&manifest, window, cx);
            }
            let inputs = Inputs {
                fields: manifest.settings.clone(),
                typed,
            };
            self.extensions.inputs.insert(manifest.id, inputs);
        }
    }

    /// A text field holding `value`, saved on Enter or on leaving it.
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
            input.set_text(value.clone(), cx);
            input
        });
        let (ext, key) = (ext.to_string(), field.key.clone());
        let _typed = cx.subscribe(&input, move |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Submit | InputEvent::Blur) {
                this.commit(&ext, &key, cx);
            }
        });
        Typed {
            key: field.key.clone(),
            kind: field.kind,
            input,
            saved: value,
            refused: None,
            _typed,
        }
    }

    /// Reads `manifest`'s passwords off the main thread, then makes their fields.
    fn read_secrets(&self, manifest: &Manifest, window: &mut Window, cx: &mut Context<Self>) {
        let Some(store) = control::secret_store(cx) else {
            return;
        };
        let (id, fields) = (manifest.id.clone(), manifest.settings.clone());
        let named = id.clone();
        let reading = cx
            .background_executor()
            .spawn(async move { vault::secrets(store.as_ref(), &named, &fields) });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(fields) = (this.extensions.inputs.get(&id)).map(|i| i.fields.clone())
                else {
                    return;
                };
                let secrets = match read {
                    Ok(secrets) => secrets,
                    Err(error) => {
                        log::error!("settings: {id}'s secrets do not read: {error:#}");
                        this.extensions.trouble = Some(format!("{error:#}").into());
                        return cx.notify();
                    }
                };
                let made: Vec<Typed> = (fields.iter())
                    .filter(|field| field.kind == Kind::Password)
                    .map(|field| this.typed(&id, field, shown(field, &secrets), window, cx))
                    .collect();
                if let Some(inputs) = this.extensions.inputs.get_mut(&id) {
                    inputs.typed.extend(made);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Saves the field `key` of `ext` if its text changed: a password to the store off the main thread, the rest to the settings.
    fn commit(&mut self, ext: &str, key: &str, cx: &mut Context<Self>) {
        let Some(typed) = (self.extensions.inputs.get_mut(ext))
            .and_then(|inputs| inputs.typed.iter_mut().find(|typed| typed.key == key))
        else {
            return;
        };
        let now = typed.input.read(cx).text().to_string();
        if now == typed.saved {
            return;
        }
        let value = match typed.kind {
            Kind::Password => return self.keep_secret(ext, key, now, cx),
            Kind::Number if now.trim().is_empty() => None,
            Kind::Number => match now.trim().parse::<f64>() {
                Ok(number) if number.is_finite() => Some(number_value(number)),
                _ => {
                    typed.refused = Some(text(cx, "et.ext.not_number", &[]));
                    return cx.notify();
                }
            },
            _ => Some(Value::String(now.clone())),
        };
        let refused = put(ext, key, value, cx).err();
        if let Some(typed) = self.typed_mut(ext, key) {
            if refused.is_none() {
                typed.saved = now;
            }
            typed.refused = refused;
        }
        cx.notify();
    }

    fn typed_mut(&mut self, ext: &str, key: &str) -> Option<&mut Typed> {
        let inputs = self.extensions.inputs.get_mut(ext)?;
        inputs.typed.iter_mut().find(|typed| typed.key == key)
    }

    /// Keeps a password in the store off the main thread, then tells the extension.
    fn keep_secret(&mut self, ext: &str, key: &str, value: String, cx: &mut Context<Self>) {
        let Some(store) = control::secret_store(cx) else {
            return;
        };
        let (ext, key) = (ext.to_string(), key.to_string());
        let (named, keyed, kept) = (ext.clone(), key.clone(), value.clone());
        let writing = cx
            .background_executor()
            .spawn(async move { store.write(&named, &keyed, &kept) });
        log::info!(
            "settings: {ext}'s secret {key} changes, {} bytes",
            value.len()
        );
        cx.spawn(async move |this, cx| {
            let written = writing.await;
            let _ = this.update(cx, |this, cx| {
                let refused = written.err().map(|error| {
                    log::error!("settings: {ext}'s secret {key} is not kept: {error:#}");
                    SharedString::from(format!("{error:#}"))
                });
                if refused.is_none() {
                    control::settings_changed(&ext, cx);
                }
                if let Some(typed) = this.typed_mut(&ext, &key) {
                    if refused.is_none() {
                        typed.saved = value;
                    }
                    typed.refused = refused;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The rows of `manifest`'s settings, grouped under their headings in the order first named.
    pub(super) fn setting_rows(&self, manifest: &Manifest, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(inputs) = self.extensions.inputs.get(&manifest.id) else {
            return Vec::new();
        };
        let mut groups: Vec<Option<&String>> = vec![None];
        for field in &manifest.settings {
            if !groups.contains(&field.group.as_ref()) {
                groups.push(field.group.as_ref());
            }
        }
        let saved =
            (SettingsStore::get(cx).extensions.get(&manifest.id)).map(|choice| &choice.values);
        let mut rows = Vec::new();
        for group in groups {
            let fields: Vec<&Field> = (manifest.settings.iter())
                .filter(|field| field.group.as_ref() == group)
                .collect();
            if fields.is_empty() {
                continue;
            }
            if let Some(group) = group {
                let heading = ely_gpui_component::typography::Overline::new(group.clone());
                rows.push(div().pt_2().child(heading).into_any_element());
            }
            for field in fields {
                let control = self.control(manifest, inputs, field, saved, cx);
                let mut row = SettingsRow::new(field.label.clone()).control(control);
                if let Some(help) = &field.help {
                    row = row.description(help.clone());
                }
                rows.push(row.into_any_element());
            }
        }
        rows
    }

    /// The control that edits `field`.
    fn control(
        &self,
        manifest: &Manifest,
        inputs: &Inputs,
        field: &Field,
        saved: Option<&Map<String, Value>>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = manifest.id.clone();
        let element = SharedString::from(format!("ext-{id}-{}", field.key));
        let empty = Map::new();
        let value = shown(field, saved.unwrap_or(&empty));
        match field.kind {
            Kind::Toggle => {
                let key = field.key.clone();
                Switch::new(element, value == "true")
                    .on_change(move |on, _, cx| change(&id, &key, Value::Bool(on), cx))
                    .into_any_element()
            }
            Kind::Select => {
                let choices = (field.options.iter())
                    .map(|(value, label)| Choice::new(value.clone(), label.clone()));
                let mut select = Select::new(element, choices).size(ControlSize::Sm);
                if !value.is_empty() {
                    select = select.selected(value);
                }
                let key = field.key.clone();
                let select = select.on_change(move |chosen, _, cx| {
                    change(&id, &key, Value::String(chosen.to_string()), cx)
                });
                div()
                    .w(cx.theme().prose_width())
                    .child(select)
                    .into_any_element()
            }
            _ => match inputs.typed.iter().find(|typed| typed.key == field.key) {
                Some(typed) => typed_control(&id, field, typed, element, cx),
                None => text(cx, "et.ext.reading", &[]).into_any_element(),
            },
        }
    }
}

/// A typed setting's field, Browse for a path, reveal for a password, and why it did not save.
fn typed_control(
    id: &str,
    field: &Field,
    typed: &Typed,
    element: SharedString,
    cx: &Context<SettingsWindow>,
) -> AnyElement {
    let input: AnyElement = match field.kind {
        Kind::Path => {
            let (input, id, key) = (typed.input.clone(), id.to_string(), field.key.clone());
            let this = cx.entity();
            PathInput::new(element, &typed.input)
                .on_choose(move |path, _, cx| match path.to_str() {
                    Some(chosen) => {
                        input.update(cx, |input, cx| input.set_text(chosen, cx));
                        this.update(cx, |this, cx| this.commit(&id, &key, cx));
                    }
                    None => log::error!("settings: {} is not in UTF-8", path.display()),
                })
                .into_any_element()
        }
        Kind::Password => {
            let masked = typed.input.read(cx).is_masked();
            let reveal = typed.input.clone();
            let icon = if masked {
                IconName::Eye
            } else {
                IconName::EyeOff
            };
            let label = text(
                cx,
                if masked {
                    "et.ext.reveal"
                } else {
                    "et.ext.hide"
                },
                &[],
            );
            let button = Button::new(element, label)
                .icon(icon)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .on_click(move |_, _, cx| {
                    reveal.update(cx, |input, cx| input.set_masked(!masked, cx))
                });
            let field = div().flex_1().child(Input::new(&typed.input));
            div()
                .flex()
                .gap_1()
                .child(field)
                .child(button)
                .into_any_element()
        }
        _ => Input::new(&typed.input).into_any_element(),
    };
    let refused = typed.refused.clone();
    div()
        .w(cx.theme().prose_width())
        .flex()
        .flex_col()
        .gap_1()
        .child(input)
        .children(refused.map(|why| InlineMessage::new(Severity::Danger, why)))
        .into_any_element()
}

/// A whole number as an integer, so `8080` stays `8080`.
fn number_value(number: f64) -> Value {
    match number.fract() == 0.0 && number.abs() < 9e15 {
        true => Value::from(number as i64),
        false => Value::from(number),
    }
}

/// Saves a select's or a switch's value; a refusal is logged.
fn change(ext: &str, key: &str, value: Value, cx: &mut App) {
    if let Err(why) = put(ext, key, Some(value), cx) {
        log::error!("settings: {ext}'s {key} stays: {why}");
    }
}

/// Saves `ext`'s `key` as `value`, none for its default, and tells the extension once the changes rest.
fn put(ext: &str, key: &str, value: Option<Value>, cx: &mut App) -> Result<(), SharedString> {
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

/// Each extension's fields, by id.
pub type ByExtension = HashMap<String, Inputs>;
