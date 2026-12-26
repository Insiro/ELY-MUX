//! Settings › Agents › Notes: the database the notes are kept in, looked into before the settings take it.

use ely_gpui_component::{
    buttons::{Button, ButtonVariant},
    forms::{InputEvent, PathInput, TextInput},
    i18n::text,
    settings::{SettingsRow, SettingsSection},
    theme::ControlSize,
};
use gpui::{
    App, AppContext, Context, Entity, ParentElement, SharedString, Styled, Subscription, Task,
    Window, div,
};

use super::{
    SettingsWindow,
    terminal::{chosen, path_field},
};
use crate::{
    notes::{Store, database},
    settings::{Settings, SettingsStore},
};

pub(super) struct Fields {
    pub(super) path: Entity<TextInput>,
    /// Why the typed path is not saved.
    pub(super) refused: Option<SharedString>,
    looking: Task<()>,
    _subscriptions: [Subscription; 2],
}

impl Fields {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SettingsWindow>) -> Self {
        let path = cx.new(|cx| {
            let mut input = TextInput::new(window, cx).placeholder_key("et.notes.db_default");
            input.set_text(SettingsStore::get(cx).notes_db.clone(), cx);
            input
        });
        let typed = cx.subscribe(&path, |this, _, event: &InputEvent, cx| {
            match event {
                InputEvent::Submit | InputEvent::Blur => this.look_at_notes(cx),
                // The way back to the data folder shows by the path.
                InputEvent::Changed => cx.notify(),
                InputEvent::Focus => {}
            }
        });
        Self {
            path,
            refused: None,
            looking: Task::ready(()),
            _subscriptions: [typed, cx.on_release(keep_typed)],
        }
    }
}

/// Finds the notes a path names, or none yet; it may wait on a share.
fn look(path: &str) -> anyhow::Result<()> {
    crate::notes::folder(path)?;
    Store::read(&database(path)?).map(drop)
}

/// Saves a path still in the field as the window closes, looked into without the window.
fn keep_typed(this: &mut SettingsWindow, cx: &mut App) {
    let named = this.notes.path.read(cx).text().trim().to_string();
    let was = SettingsStore::get(cx).notes_db.clone();
    if named == was {
        return;
    }
    cx.spawn(async move |cx| {
        let path = named.clone();
        let looked = cx.background_spawn(async move { look(&path) }).await;
        cx.update(|cx| {
            // Another was chosen since.
            if SettingsStore::get(cx).notes_db != was {
                return;
            }
            let saved = looked.and_then(|()| {
                SettingsStore::update(cx, |settings| settings.notes_db = named.clone())
            });
            match saved {
                Ok(()) => log::info!("settings: notes_db is {named:?}"),
                Err(error) => log::warn!("settings: notes_db stays: {error:#}"),
            }
        });
    })
    .detach();
}

impl SettingsWindow {
    /// Saves the path once a look off the main thread finds the notes there, or none yet.
    pub(super) fn look_at_notes(&mut self, cx: &mut Context<Self>) {
        let named = self.notes.path.read(cx).text().trim().to_string();
        if named == SettingsStore::get(cx).notes_db {
            (self.notes.looking, self.notes.refused) = (Task::ready(()), None);
            return cx.notify();
        }
        self.notes.looking = cx.spawn(async move |this, cx| {
            let path = named.clone();
            let looked = cx.background_spawn(async move { look(&path) }).await;
            let _ = this.update(cx, |this, cx| {
                this.notes.refused = match looked {
                    Ok(()) => {
                        let put = |settings: &mut Settings, named| settings.notes_db = named;
                        this.save_typed("notes_db", named, put, cx)
                    }
                    Err(error) => {
                        log::warn!("settings: notes_db stays: {error:#}");
                        Some(format!("{error:#}").into())
                    }
                };
                cx.notify();
            });
        });
    }

    /// The database's row, and a way back to the data folder's own.
    pub(super) fn notes_section(&self, cx: &Context<Self>) -> SettingsSection {
        let this = cx.entity();
        let word = |key: &str| text(cx, key, &[]);
        let path = PathInput::new("settings-notes-db", &self.notes.path)
            .on_choose(chosen(&this, "notes_db"));
        let clear = (!self.notes.path.read(cx).is_empty()).then(|| {
            let this = this.clone();
            let clear = Button::new("settings-notes-clear", word("et.notes.db_clear"))
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .on_click(move |_, _, cx| {
                    this.update(cx, |this, cx| {
                        this.notes
                            .path
                            .update(cx, |input, cx| input.set_text("", cx));
                        this.look_at_notes(cx);
                    })
                });
            div().flex().child(clear)
        });
        let field = path_field(path, self.notes.refused.clone(), cx).children(clear);
        SettingsSection::new(word("et.settings.agents_notes")).row(
            SettingsRow::new(word("et.notes.db"))
                .description(word("et.notes.db_hint"))
                .control(field),
        )
    }
}
