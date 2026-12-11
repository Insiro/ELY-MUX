use ely_gpui_component::{
    buttons::{Button, ButtonVariant, SegmentedControl},
    i18n::text,
    layout::Collapsible,
    primitives::IconName,
    theme::ControlSize,
};
use gpui::{Context, Focusable, ParentElement, Styled, Window, div};

use super::Workspace;
use crate::{
    projects::Home,
    settings::{PanelTab, SettingsStore},
};

/// The right column's switch: each segment's value, its word's key and its tab.
pub(super) const TABS: [(&str, &str, PanelTab); 2] = [
    ("git", "et.panel.git", PanelTab::Git),
    ("files", "et.panel.files", PanelTab::Files),
];

impl Workspace {
    /// The right column's tab as it shows: Files in an extension's home, else the home's own.
    pub(super) fn shown_tab(&self) -> PanelTab {
        match self.selected {
            Home::Ext(_) => PanelTab::Files,
            _ => self.tab,
        }
    }

    pub(super) fn panel_tabs(&self, cx: &Context<Self>) -> SegmentedControl {
        let chosen = TABS
            .iter()
            .find(|(_, _, tab)| *tab == self.shown_tab())
            .map_or("git", |(value, _, _)| *value);
        let (workspace, shown) = (cx.entity(), cx.entity());
        // An extension's home runs no Git, so it offers Files alone.
        let plain = matches!(self.selected, Home::Ext(_));
        (TABS
            .iter()
            .filter(|(_, _, tab)| !plain || *tab == PanelTab::Files))
        .fold(
            SegmentedControl::new("panel-tab", chosen),
            |control, (value, key, _)| control.segment(*value, text(cx, key, &[]), None),
        )
        .size(ControlSize::Sm)
        .on_change(move |value, window, cx| {
            shown.update(cx, |this, cx| this.show_tab(value, window, cx))
        })
        .on_context(move |value, _, window, cx| {
            if value == "files" && SettingsStore::get(cx).files_menu {
                workspace.update(cx, |this, cx| this.flip_folder_actions(window, cx));
            }
        })
    }

    /// Shows Files, then shows or hides its folder row.
    fn flip_folder_actions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_tab(&"files".into(), window, cx);
        if self.shown_tab() != PanelTab::Files {
            return;
        }
        self.folder_actions = !self.folder_actions;
        let shown = if self.folder_actions {
            "shown"
        } else {
            "hidden"
        };
        log::info!("files: folder actions {shown}");
        cx.notify();
    }

    pub(super) fn folder_actions(&self, cx: &Context<Self>) -> Collapsible {
        let settings = SettingsStore::get(cx);
        let shown =
            self.folder_actions && settings.files_menu && self.shown_tab() == PanelTab::Files;
        let workspace = cx.entity();
        let choose = Button::new(
            "choose-session-folder",
            text(cx, "et.files.choose_folder", &[]),
        )
        .variant(ButtonVariant::Ghost)
        .size(ControlSize::Sm)
        .icon(IconName::Folder)
        .full_width()
        .disabled(self.choosing_folder)
        .on_click(move |_, window, cx| {
            workspace.update(cx, |this, cx| {
                this.folder_actions = false;
                log::info!("files: folder actions hidden for chooser");
                if let Some(session) = this.current().and_then(|tab| tab.term()) {
                    window.focus(&session.terminal.focus_handle(cx), cx);
                }
                cx.notify();
                this.choose_folder(window, cx);
            });
        });
        Collapsible::new("files-folder-actions", shown).child(div().px_2().pt_2().child(choose))
    }
}
