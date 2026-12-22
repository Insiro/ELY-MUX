//! An extension's entry in the left column: its row and menu, and its sections' views beneath while open.

use std::time::Instant;

use ely_gpui_component::{
    i18n::text,
    layout::Collapsible,
    lists::ListItem,
    menus::ContextMenu,
    primitives::{Disclosure, Icon, IconName},
    theme::ActiveTheme,
};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div,
};

use super::{
    super::{
        projects::{Ext, Project},
        tabs::Body,
    },
    Workspace, menu, slot,
};
use crate::settings::SettingsStore;

impl Workspace {
    /// Extension `ext`'s entry: a row that selects its home, and its views under each section's heading.
    pub(super) fn ext_block(
        &self,
        project: &Project,
        ext: &Ext,
        now: Instant,
        cx: &Context<Self>,
    ) -> AnyElement {
        let workspace = cx.entity();
        let (id, home) = (project.id, project.home());
        let manifest = crate::ext::find(&ext.id, cx);
        let sections = manifest.map_or(&[][..], |manifest| manifest.sections.as_slice());
        let toggle = workspace.clone();
        let disclosure = (!sections.is_empty()).then(|| {
            div()
                .id(("ext-disclose", id as usize))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    toggle.update(cx, |this, cx| this.toggle_project(id, cx))
                })
                .child(Disclosure::new(("ext-open", id as usize), project.open))
        });
        let icon = manifest.map_or(IconName::Puzzle, |manifest| manifest.icon);
        let muted = cx.theme().colors.fg_muted;
        // Shown while it holds tabs though gone or disabled: muted, saying why.
        let note = (!ext.live).then(|| match manifest {
            Some(_) => text(cx, "et.ext.off", &[]),
            None => text(cx, "et.ext.gone", &[]),
        });
        let icon = match note {
            Some(_) => Icon::new(icon).color(muted),
            None => Icon::new(icon),
        };
        let leading = div()
            .flex()
            .items_center()
            .gap_1()
            .child(slot(disclosure, cx))
            .child(icon);
        let (select, chosen) = (workspace.clone(), home.clone());
        let mut item = ListItem::new(("ext", id as usize), project.label())
            .leading(leading)
            .selected(self.selected == home)
            .on_click(move |_, window, cx| {
                select.update(cx, |this, cx| this.select_home(chosen.clone(), window, cx))
            });
        if let Some(note) = note {
            item = item.description(note.to_string());
        }
        if let Some(mark) = self.marks(&project.row(false), now, cx) {
            item = item.trailing(mark);
        }
        let awake = self.awake(&home, cx);
        let menu = menu::ext(
            &workspace,
            (project, &self.groups),
            (&ext.id, sections),
            awake,
            cx,
        );
        let head = ContextMenu::new(("ext-menu", id as usize), menu).child(item);
        let head = match SettingsStore::get(cx).drag_sessions {
            true => self.draggable(id, project.label().into(), head, cx),
            false => head.into_any_element(),
        };
        let shown =
            (self.current().filter(|tab| tab.home == home)).and_then(|tab| match &tab.body {
                Body::Ext(view) => Some(view.read(cx).view.clone()),
                _ => None,
            });
        let rows = sections.iter().enumerate().map(|(at, section)| {
            let title = div()
                .px_2()
                .pt_1()
                .text_xs()
                .text_color(muted)
                .child(section.title.clone());
            let items = section.items.iter().map(|item| {
                let chosen = (ext.id.clone(), item.view.clone(), item.label.clone());
                let opener = workspace.clone();
                let key = format!("ext:{id}:{at}:{}", item.view);
                ListItem::new(gpui::ElementId::Name(key.into()), item.label.clone())
                    .leading(Icon::new(item.icon))
                    .selected(shown.as_deref() == Some(item.view.as_str()))
                    .on_click(move |_, window, cx| {
                        opener.update(cx, |this, cx| this.open_ext(chosen.clone(), window, cx))
                    })
            });
            div().flex().flex_col().child(title).children(items)
        });
        div()
            .flex()
            .flex_col()
            .child(head)
            .child(
                Collapsible::new(("ext-sections", id as usize), project.open)
                    .child(div().pl_4().children(rows)),
            )
            .into_any_element()
    }
}
