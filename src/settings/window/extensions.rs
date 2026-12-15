//! Settings › Extensions: each extension found, its state and switch, Reload, Open folder and Remove, its own settings, Add extension… and Install from archive….

use anyhow::Context as _;
use ely_gpui_component::{
    buttons::{Button, ButtonVariant},
    feedback::InlineMessage,
    forms::Switch,
    i18n::text,
    overlays::ConfirmDialog,
    primitives::{IconName, Severity},
    settings::{SettingsRow, SettingsSection},
    theme::ControlSize,
    typography::Caption,
};
use gpui::{
    AnyElement, App, Context, Div, Entity, IntoElement, ParentElement, PathPromptOptions,
    SharedString, Styled, Window, div,
};

use super::SettingsWindow;
use crate::ext::{
    control::{self, Status},
    install,
    manifest::Manifest,
};

mod archive;
pub mod fields;
mod list;
mod rows;

/// Opens the settings on this page, extension `id` first, as its entry asks.
pub fn open(id: &str, cx: &mut App) {
    super::open_window(cx);
    let open = (cx.windows().into_iter()).find_map(|window| window.downcast::<SettingsWindow>());
    let turned = open.map(|window| {
        window.update(cx, |this, _, cx| {
            log::info!("settings: open extensions at {id}");
            this.section = "extensions".into();
            this.extensions.first = Some(id.to_string());
            cx.notify();
        })
    });
    match turned {
        Some(Ok(())) => {}
        Some(Err(error)) => log::error!("settings: extensions did not open: {error:#}"),
        None => log::error!("settings: no window opened for extensions"),
    }
}

/// The page's own state: the settings' fields, the extension or list entry asked to be removed, the entries open, the field to focus, what last failed, and an update waiting.
#[derive(Default)]
pub struct Page {
    fields: fields::ByExtension,
    removing: Option<String>,
    removing_entry: Option<list::Removing>,
    open: std::collections::HashSet<String>,
    focus: Option<(String, String)>,
    trouble: Option<SharedString>,
    /// An archive unpacked that waits on the question before it replaces its extension.
    updating: Option<archive::Waiting>,
    /// The extension an entry's menu asked for, drawn first.
    first: Option<String>,
}

impl SettingsWindow {
    /// Add extension… and Install from archive…, what failed, then each extension under its name.
    pub(super) fn extensions_page(&self, cx: &Context<Self>) -> Div {
        let this = cx.entity();
        let add = Button::new("ext-add", text(cx, "et.ext.add", &[]))
            .icon(IconName::Plus)
            .size(ControlSize::Sm)
            .on_click(move |_, window, cx| add(&this, window, cx));
        let list = crate::ext::list(cx);
        let none = list
            .is_empty()
            .then(|| Caption::new(text(cx, "et.ext.none", &[])));
        let trouble =
            (self.extensions.trouble.clone()).map(|why| InlineMessage::new(Severity::Danger, why));
        let first = self.extensions.first.as_deref();
        let (asked, rest): (Vec<_>, Vec<_>) =
            list.iter().partition(|m| Some(m.id.as_str()) == first);
        let sections = (asked.into_iter().chain(rest)).map(|manifest| self.extension(manifest, cx));
        div()
            .flex()
            .flex_col()
            .gap_6()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(add)
                    .child(self.archive_button(cx)),
            )
            .children(trouble)
            .children(none)
            .children(sections)
            .children(lingering(cx))
    }

    /// One extension: where it lies, its state, its switch, its buttons, and its settings.
    fn extension(&self, manifest: &Manifest, cx: &Context<Self>) -> SettingsSection {
        let this = cx.entity();
        let id = manifest.id.clone();
        let word = |key: &str| text(cx, key, &[]);
        let folder = manifest.link.as_ref().unwrap_or(&manifest.folder);
        let state = match control::status(&id, cx) {
            Status::NotStarted => word("et.ext.status_idle"),
            Status::Running => word("et.ext.status_running"),
            Status::Stopped => word("et.ext.status_stopped"),
            Status::Failed(why) => text(cx, "et.ext.status_failed", &[("why", &why)]),
        };
        let on = control::enabled(&id, cx);
        let switch = Switch::new(SharedString::from(format!("ext-on-{id}")), on).on_change({
            let (this, id) = (this.clone(), id.clone());
            move |on, _, cx| {
                let trouble = control::set_enabled(&id, on, cx)
                    .err()
                    .map(|error| format!("{error:#}").into());
                this.update(cx, |this, cx| {
                    this.extensions.trouble = trouble;
                    cx.notify();
                });
            }
        });
        let reload = button(
            ("ext-reload", &id),
            word("et.ext.restart"),
            IconName::RotateCw,
        )
        .disabled(!on)
        .on_click({
            let id = id.clone();
            move |_, _, cx| control::restart(&id, cx)
        });
        let open = button(("ext-open", &id), word("et.ext.open"), IconName::FolderOpen).on_click({
            let folder = folder.clone();
            move |_, _, cx| cx.open_with_system(&folder)
        });
        let linked = manifest.link.is_some() || manifest.archived;
        let remove =
            button(("ext-remove", &id), word("et.ext.remove"), IconName::Trash2).on_click({
                let (id, folder) = (id.clone(), manifest.folder.display().to_string());
                move |_, _, cx| {
                    this.update(cx, |this, cx| {
                        match linked {
                            true => this.extensions.removing = Some(id.clone()),
                            false => {
                                log::warn!("settings: {id} is a folder of its own; it stays");
                                let why = text(cx, "et.ext.remove_real", &[("path", &folder)]);
                                this.extensions.trouble = Some(why);
                            }
                        }
                        cx.notify();
                    })
                }
            });
        let about = format!("{id} · {}", manifest.version);
        let mut section = SettingsSection::new(manifest.name.clone())
            .description(about)
            .row(
                SettingsRow::new(word("et.ext.folder"))
                    .control(Caption::new(folder.display().to_string())),
            )
            .row(SettingsRow::new(word("et.ext.status")).control(Caption::new(state)))
            .row(SettingsRow::new(word("et.ext.enabled")).control(switch))
            .row(div().flex().gap_2().child(reload).child(open).child(remove));
        for row in self.setting_rows(manifest, cx) {
            section = section.row(row);
        }
        section
    }

    /// The question before a link, an archive's folder or a list entry is removed, or an archive replaces its extension.
    pub(super) fn extension_dialog(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if let Some(removing) = &self.extensions.removing_entry {
            return Some(self.entry_dialog(removing, cx));
        }
        if let Some(update) = self.update_dialog(cx) {
            return Some(update);
        }
        let id = self.extensions.removing.clone()?;
        let this = cx.entity();
        let closed = {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| {
                    this.extensions.removing = None;
                    cx.notify();
                })
            }
        };
        let title = text(cx, "et.ext.remove_title", &[("id", &id)]);
        let archived = crate::ext::find(&id, cx).is_some_and(|m| m.archived);
        let body = if archived {
            "et.ext.remove_archive_body"
        } else {
            "et.ext.remove_body"
        };
        let message = text(cx, body, &[("id", &id)]);
        Some(
            ConfirmDialog::new("ext-remove-confirm", title, message, closed)
                .confirm(text(cx, "et.ext.remove", &[]))
                .destructive()
                .on_confirm(move |_, cx| remove(&this, id.clone(), cx))
                .into_any_element(),
        )
    }
}

/// The entries left in the sidebar with tabs though their extension went or is off, each with Remove entry, which closes their tabs.
fn lingering(cx: &Context<SettingsWindow>) -> Option<SettingsSection> {
    let left = crate::workspace::lingering(cx);
    if left.is_empty() {
        return None;
    }
    let this = cx.entity();
    let section = SettingsSection::new(text(cx, "et.ext.lingering", &[])).description(text(
        cx,
        "et.ext.lingering_hint",
        &[],
    ));
    let rows = left.into_iter().map(|(id, name)| {
        let this = this.clone();
        let remove = button(
            ("ext-entry-remove", &id),
            text(cx, "et.ext.remove_entry_tabs", &[]),
            IconName::Trash2,
        )
        .on_click(move |_, _, cx| {
            log::info!("settings: {id}'s entry is removed");
            crate::workspace::drop_entry(&id, cx);
            this.update(cx, |_, cx| cx.notify());
        });
        SettingsRow::new(name).control(remove)
    });
    Some(rows.fold(section, SettingsSection::row))
}

fn button(id: (&'static str, &str), label: SharedString, icon: IconName) -> Button {
    Button::new(SharedString::from(format!("{}-{}", id.0, id.1)), label)
        .icon(icon)
        .variant(ButtonVariant::Ghost)
        .size(ControlSize::Sm)
}

/// Asks for a folder, links it off the main thread, then reads the extensions again; a refusal shows at the top.
fn add(this: &Entity<SettingsWindow>, window: &mut Window, cx: &mut App) {
    let Some(root) = control::root(cx) else {
        return;
    };
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some(text(cx, "et.ext.choose", &[])),
    });
    let this = this.clone();
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return log::info!("settings: no extension folder chosen");
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            let added = cx
                .background_executor()
                .spawn(async move { install::add(&root, &folder) })
                .await;
            cx.update(|_, cx| settled(&this, added.map(|_| ()), cx))
                .ok();
        })
        .detach();
}

/// Stops `id`, waits off the main thread for it to leave, removes its link or archive's folder, then its passwords and choices, then reads the extensions again.
fn remove(this: &Entity<SettingsWindow>, id: String, cx: &mut App) {
    let (Some(root), Some(manifest)) = (control::root(cx), crate::ext::find(&id, cx).cloned())
    else {
        return;
    };
    let this = this.clone();
    let (_, exit) = control::halt_for_folder(&id, "it is removed", cx);
    let removing = cx.background_executor().spawn(async move {
        control::left(exit).context("it stays stopped; Reload starts it")?;
        install::remove(&root, &id)
    });
    cx.spawn(async move |cx| {
        let removed = removing.await;
        cx.update(|cx| {
            if removed.is_ok() {
                control::forget(&manifest, cx);
            }
            settled(&this, removed.map(|_| ()), cx)
        });
    })
    .detach();
}

/// After an add or a remove: the folder read again, or why not.
fn settled(this: &Entity<SettingsWindow>, done: anyhow::Result<()>, cx: &mut App) {
    let trouble = match done {
        Ok(()) => {
            control::rediscover(cx);
            None
        }
        Err(error) => {
            log::error!("settings: {error:#}");
            Some(format!("{error:#}").into())
        }
    };
    this.update(cx, |this, cx| {
        this.extensions.trouble = trouble;
        cx.notify();
    });
}
