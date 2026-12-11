//! How an extension's settings draw: grouped rows, each its control.

use ely_gpui_component::{
    buttons::{Button, ButtonVariant},
    feedback::InlineMessage,
    forms::{Choice, Input, PathInput, Select, Switch},
    i18n::text,
    primitives::{IconName, Severity},
    settings::SettingsRow,
    theme::{ActiveTheme, ControlSize},
    typography::Caption,
};
use gpui::{AnyElement, App, Context, IntoElement, ParentElement, SharedString, Styled, div};
use serde_json::{Map, Value};

use super::{
    super::SettingsWindow,
    fields::{Entry, Inputs, Typed, put, shown},
    list::put_entry,
};
use crate::{
    ext::{
        fields::{Field, Kind, account},
        manifest::Manifest,
    },
    settings::SettingsStore,
};

impl SettingsWindow {
    /// The rows of `manifest`'s settings, grouped under their headings in the order first named.
    pub(super) fn setting_rows(&self, manifest: &Manifest, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(inputs) = self.extensions.fields.inputs.get(&manifest.id) else {
            return Vec::new();
        };
        let mut groups: Vec<Option<&String>> = vec![None];
        for field in &manifest.settings {
            if !groups.contains(&field.group.as_ref()) {
                groups.push(field.group.as_ref());
            }
        }
        let empty = Map::new();
        let saved = (SettingsStore::get(cx).extensions.get(&manifest.id))
            .map_or(&empty, |choice| &choice.values);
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
                if field.kind == Kind::List {
                    rows.push(self.list_rows(manifest, inputs, field, saved, cx));
                    continue;
                }
                let control = self.control(manifest, inputs, field, saved, None, cx);
                let mut row = SettingsRow::new(field.label.clone()).control(control);
                if let Some(help) = &field.help {
                    row = row.description(help.clone());
                }
                rows.push(row.into_any_element());
            }
        }
        rows
    }

    /// The control that edits `field`, of list entry `entry` if any, its value among `saved`.
    pub(super) fn control(
        &self,
        manifest: &Manifest,
        inputs: &Inputs,
        field: &Field,
        saved: &Map<String, Value>,
        entry: Option<&Entry>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = manifest.id.clone();
        let slot = entry.map_or_else(
            || field.key.clone(),
            |entry| account(&entry.list, &entry.id, &field.key),
        );
        let element = SharedString::from(format!("ext-{id}-{slot}"));
        let value = shown(field, saved);
        let entry = entry.cloned();
        match field.kind {
            Kind::Toggle => {
                let key = field.key.clone();
                Switch::new(element, value == "true")
                    .on_change(move |on, _, cx| {
                        change(&id, &key, entry.as_ref(), Value::Bool(on), cx)
                    })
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
                    let chosen = Value::String(chosen.to_string());
                    change(&id, &key, entry.as_ref(), chosen, cx)
                });
                div()
                    .w(cx.theme().prose_width())
                    .child(select)
                    .into_any_element()
            }
            _ => match (
                inputs.typed.iter().find(|typed| typed.slot == slot),
                &inputs.failed,
            ) {
                (Some(typed), _) => typed_control(&id, field, typed, element, cx),
                (None, Some(why)) => {
                    let (this, manifest) = (cx.entity(), manifest.clone());
                    let retry = Button::new(element, text(cx, "et.ext.retry", &[]))
                        .icon(IconName::RotateCw)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .on_click(move |_, _, cx| {
                            this.update(cx, |this, cx| this.read_secrets(&manifest, cx))
                        });
                    div()
                        .w(cx.theme().prose_width())
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(InlineMessage::new(Severity::Danger, why.clone()))
                        .child(div().flex().child(retry))
                        .into_any_element()
                }
                (None, None) => text(cx, "et.ext.reading", &[]).into_any_element(),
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
            let (input, id, key) = (typed.input.clone(), id.to_string(), typed.slot.clone());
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
            // Off macOS the store is a plain file the user alone may read.
            let note = (!cfg!(target_os = "macos"))
                .then(|| Caption::new(text(cx, "et.ext.secret_file", &[])));
            let line = div().flex().gap_1().child(field).child(button);
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(line)
                .children(note)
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

/// Saves a select's or a switch's value, a list entry's too; a refusal is logged.
fn change(ext: &str, key: &str, entry: Option<&Entry>, value: Value, cx: &mut App) {
    let saved = match entry {
        None => put(ext, key, Some(value), cx),
        Some(entry) => put_entry(ext, entry, key, Some(value), cx),
    };
    if let Err(why) = saved {
        log::error!("settings: {ext}'s {key} stays: {why}");
    }
}
