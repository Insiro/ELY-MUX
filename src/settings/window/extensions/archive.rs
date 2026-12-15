//! Install from archive…: a zip or tar.gz unpacked off the main thread, placed as a new extension, or after a question in place of its earlier archive.

use anyhow::Context as _;
use ely_gpui_component::{
    buttons::{Button, ButtonVariant},
    i18n::text,
    overlays::ConfirmDialog,
    primitives::IconName,
    theme::ControlSize,
};
use gpui::{
    AnyElement, App, Context, Entity, IntoElement, PathPromptOptions, SharedString, Window,
};

use super::super::SettingsWindow;
use crate::ext::{
    control,
    manifest::discover,
    process::Exit,
    unpack::{self, Before, Unpacked},
};

/// An unpacked archive awaiting the question; however it goes, its scratch folder is deleted off the main thread.
pub struct Waiting(Option<Unpacked>);

impl Waiting {
    fn take(mut self) -> Option<Unpacked> {
        self.0.take()
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let Some(left) = self.0.take() else {
            return;
        };
        log::info!("settings: {}'s update is dropped", left.manifest.id);
        let cleaned = std::thread::Builder::new()
            .name("ext-clean".into())
            .spawn(move || drop(left));
        if let Err(error) = cleaned {
            log::error!("settings: no thread to clean an archive's folder: {error}");
        }
    }
}

impl SettingsWindow {
    /// The button beside Add extension….
    pub(super) fn archive_button(&self, cx: &Context<Self>) -> Button {
        let this = cx.entity();
        Button::new("ext-archive", text(cx, "et.ext.archive", &[]))
            .icon(IconName::Package)
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .on_click(move |_, window, cx| choose(&this, window, cx))
    }

    /// The question before an archive replaces the extension it updates.
    pub(super) fn update_dialog(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let unpacked = self.extensions.updating.as_ref()?.0.as_ref()?;
        let this = cx.entity();
        let id = unpacked.manifest.id.clone();
        let old = (crate::ext::find(&id, cx)).map_or_else(String::new, |m| m.version.clone());
        let new = unpacked.manifest.version.clone();
        let closed = {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| {
                    log::info!("settings: an update is declined");
                    this.extensions.updating = None;
                    cx.notify();
                });
            }
        };
        let title = text(cx, "et.ext.update_title", &[("id", &id)]);
        let message = text(cx, "et.ext.update_body", &[("old", &old), ("new", &new)]);
        Some(
            ConfirmDialog::new("ext-update-confirm", title, message, closed)
                .confirm(text(cx, "et.ext.update", &[]))
                .destructive()
                .on_confirm(move |_, cx| {
                    let taken = this.update(cx, |this, _| this.extensions.updating.take());
                    if let Some(unpacked) = taken.and_then(Waiting::take) {
                        let id = unpacked.manifest.id.clone();
                        let (busy, exit) = control::halt_for_folder(&id, "it is updated", cx);
                        place(&this, unpacked, (busy, exit), cx);
                    }
                })
                .into_any_element(),
        )
    }
}

/// Asks for one archive, unpacks and checks it off the main thread, then installs it or asks first.
fn choose(this: &Entity<SettingsWindow>, window: &mut Window, cx: &mut App) {
    let Some(root) = control::root(cx) else {
        return;
    };
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(text(cx, "et.ext.choose_archive", &[])),
    });
    let this = this.clone();
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return log::info!("settings: no extension archive chosen");
            };
            let Some(archive) = paths.into_iter().next() else {
                return;
            };
            let unpacked = cx
                .background_executor()
                .spawn(async move { unpack::unpack(&root, &archive) })
                .await;
            cx.update(|_, cx| unpacked_one(&this, unpacked, cx)).ok();
        })
        .detach();
}

/// A new extension goes in at once; an update waits on the question.
fn unpacked_one(this: &Entity<SettingsWindow>, unpacked: anyhow::Result<Unpacked>, cx: &mut App) {
    match unpacked {
        Ok(unpacked) if unpacked.before == Before::Nothing => {
            place(this, unpacked, (false, None), cx)
        }
        Ok(unpacked) => {
            log::info!("settings: {} asks before its update", unpacked.manifest.id);
            this.update(cx, |this, cx| {
                this.extensions.trouble = None;
                this.extensions.updating = Some(Waiting(Some(unpacked)));
                cx.notify();
            });
        }
        Err(error) => failed(this, error, cx),
    }
}

/// Waits off the main thread for a halted extension to leave, moves the archive's folder into place and reads the extensions folder, then starts a busy extension again.
fn place(
    this: &Entity<SettingsWindow>,
    unpacked: Unpacked,
    (busy, exit): (bool, Option<Exit>),
    cx: &mut App,
) {
    let Some(root) = control::root(cx) else {
        return;
    };
    let id = unpacked.manifest.id.clone();
    let placing = cx.background_executor().spawn(async move {
        let gone = control::left(exit);
        let gone_ok = gone.is_ok();
        let placed = gone
            .context("it stays stopped; Reload starts it once its process is gone")
            .and_then(|()| unpack::place(unpacked));
        (placed, gone_ok, discover(&root))
    });
    let this = this.clone();
    cx.spawn(async move |cx| {
        let (placed, gone, read) = placing.await;
        cx.update(|cx| match placed {
            Ok(_) => {
                control::installed(&id, busy, read, cx);
                this.update(cx, |this, cx| {
                    this.extensions.trouble = None;
                    cx.notify();
                });
            }
            Err(error) => {
                if busy && gone {
                    control::restart(&id, cx);
                }
                failed(&this, error, cx);
            }
        });
    })
    .detach();
}

fn failed(this: &Entity<SettingsWindow>, error: anyhow::Error, cx: &mut App) {
    log::error!("settings: the archive is not installed: {error:#}");
    let why: SharedString = text(
        cx,
        "et.ext.archive_failed",
        &[("why", &format!("{error:#}"))],
    );
    this.update(cx, |this, cx| {
        this.extensions.trouble = Some(why);
        cx.notify();
    });
}
