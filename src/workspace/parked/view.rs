//! The tab strip's button of the selected home's saved tabs, the popover it opens, and their dialogs.

use std::rc::Rc;

use ely_gpui_component::{
    buttons::{ButtonVariant, IconButton},
    i18n::text,
    lists::ListItem,
    overlays::{ConfirmDialog, Dialog, Popover, PromptDialog},
    primitives::{Icon, IconName},
    theme::{ActiveTheme, ControlSize, Radius},
};
use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div,
};

use super::super::{Asking, Workspace};
use crate::{
    projects::store::Parked,
    term::MONO,
    usage::time::{self, Age},
};

/// How long ago `saved` was, in words.
pub(super) fn ago(saved: u64, cx: &App) -> String {
    let n = |n: i64| n.to_string();
    match time::age(time::now(), saved as i64) {
        Age::Now => text(cx, "et.parked.age_now", &[]),
        Age::Minutes(m) => text(cx, "et.parked.age_minutes", &[("n", &n(m))]),
        Age::Hours(h) => text(cx, "et.parked.age_hours", &[("n", &n(h))]),
        Age::Days(d) => text(cx, "et.parked.age_days", &[("n", &n(d))]),
    }
    .to_string()
}

type Close = Rc<dyn Fn(&mut Window, &mut App)>;

impl Workspace {
    /// The button that lists the selected home's saved tabs, while it has any.
    pub(in crate::workspace) fn saved_button(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let home = self.selected.clone();
        let listed: Vec<Parked> = super::of_home(&self.parked, &home)
            .into_iter()
            .cloned()
            .collect();
        if listed.is_empty() {
            return None;
        }
        let count = listed.len();
        let tooltip = text(cx, "et.parked.list", &[]);
        let muted = cx.theme().colors.fg_muted;
        let workspace = cx.entity();
        let opener = move |toggle: Close| {
            let refocus = workspace.clone();
            div()
                .id("saved-tabs-open")
                .flex()
                .items_center()
                .pr_1()
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    // The popover hands focus back to what held it as it opened.
                    refocus.update(cx, |this, cx| this.refocus(window, cx));
                    log::info!("app: saved tabs of {home:?} listed, {count} of them");
                    toggle(window, cx);
                })
                .child(
                    IconButton::new("saved-tabs-icon", IconName::Archive)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .tooltip(tooltip),
                )
                .child(div().text_xs().text_color(muted).child(count.to_string()))
        };
        let workspace = cx.entity();
        let content = move |close: Close, _: &mut Window, cx: &mut App| {
            let rows = listed
                .into_iter()
                .enumerate()
                .map(|(ix, parked)| row(&workspace, ix, parked, &close, cx));
            div()
                .id("saved-tabs-list")
                .w_80()
                .max_h_96()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(rows)
        };
        Some(Popover::with_opener("saved-tabs", opener, content).into_any_element())
    }

    /// The dialogs saved tabs ask: a busy tab's save, a delete, a rename and a last screen.
    pub(in crate::workspace) fn parked_dialog(
        &self,
        asking: &Asking,
        closed: impl Fn(&mut Window, &mut App) + 'static,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let submit = cx.entity();
        Some(match asking {
            Asking::Park { id } => {
                let id = *id;
                let title = text(cx, "et.parked.busy_title", &[]);
                let message = text(cx, "et.parked.busy_body", &[]);
                ConfirmDialog::new("park-busy", title, message, closed)
                    .confirm(text(cx, "et.parked.save", &[]))
                    .destructive()
                    .on_confirm(move |window, cx| {
                        submit.update(cx, |this, cx| this.park(id, window, cx))
                    })
                    .into_any_element()
            }
            Asking::DeleteParked(parked) => {
                let kept = parked.clone();
                let title = text(cx, "et.parked.delete_title", &[("name", &parked.name)]);
                let message = text(cx, "et.parked.delete_body", &[]);
                ConfirmDialog::new("delete-parked", title, message, closed)
                    .confirm(text(cx, "et.parked.delete_confirm", &[]))
                    .destructive()
                    .on_confirm(move |_, cx| {
                        submit.update(cx, |this, cx| this.forget_parked(&kept, cx))
                    })
                    .into_any_element()
            }
            Asking::RenameParked { parked, field } => {
                let kept = parked.clone();
                let title = text(cx, "et.parked.rename_title", &[]);
                PromptDialog::new("rename-parked", title, field, closed)
                    .submit(text(cx, "et.tab.rename_submit", &[]))
                    .on_submit(move |name, window, cx| {
                        submit.update(cx, |this, cx| {
                            this.name_parked(&kept, name, cx);
                            this.refocus(window, cx);
                        })
                    })
                    .into_any_element()
            }
            Asking::ParkedScreen(parked) => {
                let screen = if parked.screen.is_empty() {
                    text(cx, "et.parked.no_screen", &[]).to_string()
                } else {
                    parked.screen.clone()
                };
                let body = div()
                    .id("parked-screen")
                    .size_full()
                    .overflow_scroll()
                    .p_3()
                    .rounded(cx.theme().radius(Radius::Md))
                    .bg(cx.theme().colors.sunken)
                    .font_family(MONO)
                    .text_sm()
                    .whitespace_nowrap()
                    .child(screen);
                Dialog::new("parked-screen-dialog", parked.name.clone(), closed)
                    .detail(ago(parked.saved, cx))
                    .fullscreen()
                    .child(body)
                    .into_any_element()
            }
            _ => return None,
        })
    }
}

/// Saved tab `parked`'s row: a press resumes it; its buttons rename it, show its last screen or delete it.
fn row(
    workspace: &Entity<Workspace>,
    ix: usize,
    parked: Parked,
    close: &Close,
    cx: &App,
) -> AnyElement {
    let icon = match parked.claude.is_some() || parked.codex.is_some() {
        true => IconName::Bot,
        false => IconName::Terminal,
    };
    let action = |name: &'static str, icon: IconName, key: &str, ask: fn(Parked) -> Asking| {
        let (workspace, close, parked) = (workspace.clone(), close.clone(), parked.clone());
        IconButton::new((name, ix), icon)
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .tooltip(text(cx, key, &[]))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                close(window, cx);
                workspace.update(cx, |this, cx| {
                    this.asking = Some(ask(parked.clone()));
                    cx.notify();
                })
            })
    };
    let rename = {
        let (workspace, close, parked) = (workspace.clone(), close.clone(), parked.clone());
        IconButton::new(("saved-rename", ix), IconName::Pencil)
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .tooltip(text(cx, "et.tab.rename", &[]))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                close(window, cx);
                let parked = parked.clone();
                workspace.update(cx, |this, cx| this.ask_rename_parked(parked, window, cx))
            })
    };
    let screen = action(
        "saved-screen",
        IconName::FileText,
        "et.parked.show_screen",
        Asking::ParkedScreen,
    );
    let delete = action(
        "saved-delete",
        IconName::Trash2,
        "et.parked.delete",
        Asking::DeleteParked,
    );
    let buttons = div()
        .flex()
        .items_center()
        .child(rename)
        .child(screen)
        .child(delete);
    let (resume, close) = (workspace.clone(), close.clone());
    ListItem::new(("saved-tab", ix), parked.name.clone())
        .leading(Icon::new(icon).color(cx.theme().colors.fg_muted))
        .description(ago(parked.saved, cx))
        .trailing(buttons)
        .on_click(move |_, window, cx| {
            close(window, cx);
            resume.update(cx, |this, cx| this.unpark(&parked, window, cx))
        })
        .into_any_element()
}
