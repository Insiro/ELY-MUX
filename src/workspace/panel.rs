use ely_gpui_component::{
    buttons::{Button, ButtonVariant, SegmentedControl},
    i18n::text,
    layout::Collapsible,
    primitives::IconName,
    theme::ControlSize,
};
use gpui::{Context, Focusable, ParentElement, Styled, Window, div};

use super::Workspace;
use crate::settings::{PanelTab, SettingsStore};

/// The right column's switch: each segment's value, its word's key and its tab.
pub(super) const TABS: [(&str, &str, PanelTab); 2] = [
    ("git", "et.panel.git", PanelTab::Git),
    ("files", "et.panel.files", PanelTab::Files),
];

impl Workspace {
    pub(super) fn panel_tabs(&self, cx: &Context<Self>) -> SegmentedControl {
        let chosen = TABS
            .iter()
            .find(|(_, _, tab)| *tab == self.tab)
            .map_or("git", |(value, _, _)| *value);
        let (workspace, shown) = (cx.entity(), cx.entity());
        TABS.iter()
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
        if self.tab != PanelTab::Files {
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
        let shown = self.folder_actions && settings.files_menu && self.tab == PanelTab::Files;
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

#[cfg(test)]
mod tests {
    use super::TABS;
    use crate::settings::PanelTab;

    #[test]
    fn the_switch_holds_git_and_files_alone() {
        let values: Vec<_> = TABS.iter().map(|(value, _, tab)| (*value, *tab)).collect();
        assert_eq!(values, [("git", PanelTab::Git), ("files", PanelTab::Files)]);
    }
}
