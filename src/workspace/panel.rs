use ely_gpui_component::{
    buttons::{Button, ButtonVariant, IconButton, SegmentedControl},
    i18n::text,
    layout::Collapsible,
    primitives::IconName,
    theme::ControlSize,
    typography::Caption,
};
use gpui::{
    App, Context, Div, Focusable, ParentElement, StyleRefinement, Styled, Window, div,
    prelude::FluentBuilder,
};

use super::Workspace;
use crate::{
    interface::Scaled,
    projects::Home,
    settings::{PanelTab, SettingsStore},
};

/// The right column's switch: each segment's value, its word's key and its tab.
pub(super) const TABS: [(&str, &str, PanelTab); 3] = [
    ("git", "et.panel.git", PanelTab::Git),
    ("files", "et.panel.files", PanelTab::Files),
    ("notes", "et.panel.notes", PanelTab::Notes),
];

/// Whether `home` has a right column while the settings want one: an extension's has none.
pub(super) fn panel_shows(home: &Home, wanted: bool) -> bool {
    wanted && !matches!(home, Home::Ext(_))
}

impl Workspace {
    /// The right column shows: wanted by the settings, and not in an extension's home, which has none.
    pub(super) fn panel_shown(&self, cx: &App) -> bool {
        panel_shows(&self.selected, SettingsStore::get(cx).show_panel)
    }

    /// The switch in the middle, and at the end the button that reads each tab again.
    fn panel_switch(&self, cx: &Context<Self>) -> Div {
        let workspace = cx.entity();
        // Fetch, just below, wears the two arrows.
        let refresh = IconButton::new("panel-refresh", IconName::RotateCw)
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .tooltip(text(cx, "et.panel.refresh", &[]))
            .on_click(move |_, _, cx| workspace.update(cx, |this, cx| this.refresh_panel(cx)));
        div()
            .flex()
            .items_center()
            .px_2()
            .pt_2()
            .child(div().flex_1())
            .child(self.panel_tabs(cx))
            .child(div().flex_1().flex().justify_end().pl_1().child(refresh))
    }

    /// Reads Git, Files and Notes again, and the worktrees of the selected home's project.
    fn refresh_panel(&mut self, cx: &mut Context<Self>) {
        self.git.update(cx, |git, cx| git.refresh(cx));
        self.files.update(cx, |files, cx| files.refresh(cx));
        self.notes.update(cx, |notes, cx| notes.refresh(cx));
        if let Home::Tree { project, .. } = self.selected.clone() {
            self.refresh_folder(&project, cx);
        }
    }

    /// The right column's content: the switch, then each tab's body, hidden, not dropped, so each keeps its state.
    pub(super) fn panel_content(&self, cx: &mut Context<Self>) -> Scaled {
        let quiet = self
            .current()
            .and_then(|tab| tab.term())
            .is_some_and(|s| !s.reports);
        let caption = quiet.then(|| {
            Caption::new(text(cx, "et.panel.no_folder", &[]))
                .px_3()
                .pt_2()
        });
        let body = |tab: PanelTab| {
            div()
                .flex_1()
                .min_h_0()
                .p_2()
                .when(self.tab != tab, |body| body.hidden())
        };
        // Git's and Notes' lists draw every row, so terminal output must not redraw them.
        let fill = || StyleRefinement::default().size_full();
        let files = self.files_body(cx);
        let content = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            // Below the title bar, clear of Windows' caption buttons.
            .child(self.panel_switch(cx))
            .child(div().flex_none().child(self.folder_actions(cx)))
            .children(caption)
            .child(body(PanelTab::Git).child(self.git.clone().cached(fill())))
            .child(body(PanelTab::Files).child(files))
            .child(body(PanelTab::Notes).child(self.notes.clone().cached(fill())));
        crate::interface::panel(content, cx)
    }

    fn panel_tabs(&self, cx: &Context<Self>) -> SegmentedControl {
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

    fn folder_actions(&self, cx: &Context<Self>) -> Collapsible {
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
    use super::*;

    #[test]
    fn an_extension_home_has_no_right_column() {
        let tree = Home::Tree {
            project: "/p".into(),
            path: "/p".into(),
        };
        for home in [tree, Home::Others] {
            assert!(panel_shows(&home, true));
            assert!(!panel_shows(&home, false));
        }
        assert!(!panel_shows(&Home::Ext("acme".into()), true));
    }
}
