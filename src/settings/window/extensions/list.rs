//! A list setting: a card per entry titled by its label field, its fields inside, and Add, Remove, Move up and Move down.

use ely_gpui_component::{
    buttons::{Button, ButtonVariant, IconButton},
    i18n::text,
    layout::Collapsible,
    overlays::ConfirmDialog,
    primitives::{Disclosure, IconName},
    settings::SettingsRow,
    theme::{ActiveTheme, ControlSize, Radius},
};
use gpui::{
    AnyElement, App, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div,
};
use serde_json::{Map, Value};

use super::{
    super::SettingsWindow,
    fields::{Entry, Inputs, put},
};
use crate::{
    ext::{
        fields::{Field, Kind, account, entries, entry_accounts, shows},
        kept,
        manifest::Manifest,
    },
    settings::SettingsStore,
};

/// A list entry asked to be removed: its extension, list, id and title.
#[derive(Clone)]
pub struct Removing {
    ext: String,
    list: Field,
    id: String,
    title: SharedString,
}

/// The page's key of an entry's card.
fn card(ext: &str, list: &str, id: &str) -> String {
    format!("{ext}/{list}/{id}")
}

/// Saves `ext`'s list `list` after `change`, which says whether it found what it changes; a malformed list is refused.
fn edit(
    ext: &str,
    list: &str,
    cx: &mut App,
    change: impl FnOnce(&mut Vec<Value>) -> bool,
) -> Result<(), SharedString> {
    let saved = SettingsStore::get(cx).extensions.get(ext);
    let saved = saved.and_then(|choice| choice.values.get(list));
    let mut listed = match saved {
        None => Vec::new(),
        Some(value) => match (entries(value), value.as_array()) {
            (Some(_), Some(listed)) => listed.clone(),
            _ => {
                log::error!("settings: {ext}'s {list} is malformed; it is not edited");
                return Err(
                    format!("settings: {ext}'s {list} is malformed in settings.json").into(),
                );
            }
        },
    };
    if !change(&mut listed) {
        return Err(format!("settings: {ext}'s {list} no longer holds that entry").into());
    }
    put(ext, list, Some(Value::Array(listed)), cx)
}

/// Saves the field `key` of list entry `entry`, none for its default.
pub(super) fn put_entry(
    ext: &str,
    entry: &Entry,
    key: &str,
    value: Option<Value>,
    cx: &mut App,
) -> Result<(), SharedString> {
    edit(ext, &entry.list, cx, |listed| {
        let found = (listed.iter_mut())
            .filter_map(Value::as_object_mut)
            .find(|kept| kept.get("id").and_then(Value::as_str) == Some(entry.id.as_str()));
        let Some(found) = found else {
            return false;
        };
        match value {
            Some(value) => found.insert(key.to_string(), value),
            None => found.remove(key),
        };
        true
    })
}

impl SettingsWindow {
    /// List `field`'s heading with Add, then a card per entry.
    pub(super) fn list_rows(
        &self,
        manifest: &Manifest,
        inputs: &Inputs,
        field: &Field,
        saved: &Map<String, Value>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let listed = saved.get(&field.key).and_then(entries).unwrap_or_default();
        let this = cx.entity();
        let (ext, list) = (manifest.id.clone(), field.clone());
        let add = Button::new(
            SharedString::from(format!("ext-{ext}-{}-add", field.key)),
            text(cx, "et.ext.add_entry", &[]),
        )
        .icon(IconName::Plus)
        .variant(ButtonVariant::Ghost)
        .size(ControlSize::Sm)
        .on_click(move |_, _, cx| this.update(cx, |this, cx| this.add_entry(&ext, &list, cx)));
        let mut head = SettingsRow::new(field.label.clone()).control(add);
        if let Some(help) = &field.help {
            head = head.description(help.clone());
        }
        let count = listed.len();
        let cards = (listed.into_iter().enumerate()).map(|(at, (id, values))| {
            self.entry_card(manifest, inputs, field, (at, count), (id, values), cx)
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(head)
            .children(cards)
            .into_any_element()
    }

    /// One entry's card: its title opens and shuts it, its buttons move and remove it, and its fields.
    fn entry_card(
        &self,
        manifest: &Manifest,
        inputs: &Inputs,
        field: &Field,
        (at, count): (usize, usize),
        (id, values): (&str, &Map<String, Value>),
        cx: &Context<Self>,
    ) -> AnyElement {
        let ext = manifest.id.clone();
        let key = card(&ext, &field.key, id);
        let open = self.extensions.open.contains(&key);
        let labelled = field
            .item_label
            .as_ref()
            .and_then(|label| values.get(label));
        let title = (labelled.and_then(Value::as_str))
            .filter(|title| !title.trim().is_empty())
            .map(|title| SharedString::from(title.to_string()))
            .unwrap_or_else(|| text(cx, "et.ext.untitled", &[]));
        let name = format!("ext-{key}");
        let this = cx.entity();
        let toggled = key.clone();
        let opener = div()
            .id(SharedString::from(format!("{name}-open")))
            .flex_1()
            .flex()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .child(Disclosure::new(
                SharedString::from(format!("{name}-mark")),
                open,
            ))
            .child(title.clone())
            .on_click(move |_, _, cx| {
                this.update(cx, |this, cx| {
                    if !this.extensions.open.remove(&toggled) {
                        this.extensions.open.insert(toggled.clone());
                    }
                    cx.notify();
                })
            });
        let button = |what: &str, icon: IconName, tip: &str, off: bool| {
            IconButton::new(SharedString::from(format!("{name}-{what}")), icon)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .tooltip(text(cx, tip, &[]))
                .disabled(off)
        };
        let moved = |by: isize| {
            let (this, ext, list, id) =
                (cx.entity(), ext.clone(), field.key.clone(), id.to_string());
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| this.move_entry(&ext, &list, &id, by, cx))
            }
        };
        let up = button("up", IconName::ArrowUp, "et.ext.move_up", at == 0).on_click(moved(-1));
        let down = button(
            "down",
            IconName::ArrowDown,
            "et.ext.move_down",
            at + 1 == count,
        )
        .on_click(moved(1));
        let removing = Removing {
            ext: ext.clone(),
            list: field.clone(),
            id: id.to_string(),
            title,
        };
        let this = cx.entity();
        let remove = button("remove", IconName::Trash2, "et.ext.remove_entry", false).on_click(
            move |_, _, cx| {
                let removing = removing.clone();
                this.update(cx, |this, cx| {
                    this.extensions.removing_entry = Some(removing);
                    cx.notify();
                })
            },
        );
        let entry = Entry {
            list: field.key.clone(),
            id: id.to_string(),
        };
        let shown = (field.fields.iter()).filter(|sub| shows(sub, &field.fields, values));
        let rows = shown.map(|sub| {
            let control = self.control(manifest, inputs, sub, values, Some(&entry), cx);
            let mut row = SettingsRow::new(sub.label.clone()).control(control);
            if let Some(help) = &sub.help {
                row = row.description(help.clone());
            }
            row
        });
        let head = div()
            .flex()
            .items_center()
            .gap_1()
            .child(opener)
            .child(up)
            .child(down)
            .child(remove);
        let body = Collapsible::new(SharedString::from(format!("{name}-body")), open)
            .child(div().flex().flex_col().pt_1().children(rows));
        let theme = cx.theme();
        div()
            .flex()
            .flex_col()
            .p_2()
            .border_1()
            .border_color(theme.colors.border)
            .rounded(theme.radius(Radius::Md))
            .child(head)
            .child(body)
            .into_any_element()
    }

    /// Appends an entry of `list`'s defaults to `ext`, open, its first text field to be focused.
    fn add_entry(&mut self, ext: &str, list: &Field, cx: &mut Context<Self>) {
        let id = crate::projects::claude::new_id();
        let mut made = Map::new();
        made.insert("id".into(), Value::String(id.clone()));
        for sub in list.fields.iter().filter(|sub| sub.kind != Kind::Password) {
            if let Some(default) = &sub.default {
                made.insert(sub.key.clone(), default.clone());
            }
        }
        let added = edit(ext, &list.key, cx, |listed| {
            listed.push(Value::Object(made));
            true
        });
        match added {
            Ok(()) => {
                log::info!("settings: {ext}'s {} gains an entry", list.key);
                self.extensions.open.insert(card(ext, &list.key, &id));
                let first = (list.fields.iter())
                    .find(|sub| matches!(sub.kind, Kind::Text | Kind::Number | Kind::Path));
                self.extensions.focus =
                    first.map(|sub| (ext.to_string(), account(&list.key, &id, &sub.key)));
                self.extensions.trouble = None;
            }
            Err(why) => self.extensions.trouble = Some(why),
        }
        cx.notify();
    }

    /// Moves entry `id` of `ext`'s `list` up or down by one.
    fn move_entry(&mut self, ext: &str, list: &str, id: &str, by: isize, cx: &mut Context<Self>) {
        let moved = edit(ext, list, cx, |listed| {
            let at =
                (listed.iter()).position(|kept| kept.get("id").and_then(Value::as_str) == Some(id));
            let Some(at) = at else {
                return false;
            };
            match at.checked_add_signed(by).filter(|to| *to < listed.len()) {
                Some(to) => listed.swap(at, to),
                None => log::debug!("settings: {ext}'s {list} entry stays at its end"),
            }
            true
        });
        match moved {
            Ok(()) => log::info!("settings: {ext}'s {list} entry moves by {by}"),
            Err(why) => self.extensions.trouble = Some(why),
        }
        cx.notify();
    }

    /// The question before a list entry is removed; yes removes it and forgets its passwords off the main thread.
    pub(super) fn entry_dialog(&self, removing: &Removing, cx: &Context<Self>) -> AnyElement {
        let this = cx.entity();
        let closed = {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| {
                    this.extensions.removing_entry = None;
                    cx.notify();
                })
            }
        };
        let title = text(
            cx,
            "et.ext.remove_entry_title",
            &[("name", &removing.title)],
        );
        let message = text(cx, "et.ext.remove_entry_body", &[]);
        let (ext, list, id) = (
            removing.ext.clone(),
            removing.list.clone(),
            removing.id.clone(),
        );
        ConfirmDialog::new("ext-remove-entry-confirm", title, message, closed)
            .confirm(text(cx, "et.ext.remove_entry", &[]))
            .destructive()
            .on_confirm(move |_, cx| {
                this.update(cx, |this, cx| this.remove_entry(&ext, &list, &id, cx))
            })
            .into_any_element()
    }

    /// Removes entry `id` of `ext`'s `list`, then forgets its passwords.
    fn remove_entry(&mut self, ext: &str, list: &Field, id: &str, cx: &mut Context<Self>) {
        let removed = edit(ext, &list.key, cx, |listed| {
            let before = listed.len();
            listed.retain(|kept| kept.get("id").and_then(Value::as_str) != Some(id));
            listed.len() < before
        });
        match removed {
            Ok(()) => {
                log::info!("settings: {ext}'s {} loses an entry", list.key);
                self.extensions.open.remove(&card(ext, &list.key, id));
                kept::forget_accounts(ext, entry_accounts(list, id), cx);
            }
            Err(why) => self.extensions.trouble = Some(why),
        }
        self.extensions.removing_entry = None;
        cx.notify();
    }
}
