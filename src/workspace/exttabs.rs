//! Extension tabs: a view opened once per home, the left column's extensions and sections that list them, and their ⋯ menu.

use ely_gpui_component::{
    i18n::text,
    layout::Collapsible,
    lists::ListItem,
    menus::{Menu, MenuItem},
    primitives::{Disclosure, Icon, IconName},
};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, IntoElement, ParentElement, Styled, Window, div,
};

use super::{
    Workspace,
    projects::notice,
    tabs::{Body, Tab},
};
use crate::{
    ext::view::{ExtEvent, ExtView},
    projects::{Home, TabId, store::State},
};

/// The tab of `home` that shows view `view` of `ext` already, among each extension tab's home, extension, view and id.
pub fn twin<'a>(
    tabs: impl IntoIterator<Item = (&'a Home, &'a str, &'a str, TabId)>,
    (home, ext, view): (&Home, &str, &str),
) -> Option<TabId> {
    tabs.into_iter()
        .find(|(of, e, v, _)| *of == home && *e == ext && *v == view)
        .map(|(.., id)| id)
}

/// A section's key in the shut set: its extension and place.
pub fn section_key(ext: &str, at: usize) -> String {
    format!("{ext}#{at}")
}

impl Workspace {
    /// Shows view `view` of `ext` as a tab of the selected home: its tab there, else a new one after the shown tab.
    pub fn open_ext(
        &mut self,
        (ext, view, label): (String, String, String),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let home = self.selected.clone();
        let tabs: Vec<(Home, String, String, TabId)> = (self.tabs.iter())
            .filter_map(|tab| match &tab.body {
                Body::Ext(shown) => {
                    let shown = shown.read(cx);
                    Some((
                        tab.home.clone(),
                        shown.ext.clone(),
                        shown.view.clone(),
                        tab.id,
                    ))
                }
                _ => None,
            })
            .collect();
        let listed = tabs
            .iter()
            .map(|(h, e, v, id)| (h, e.as_str(), v.as_str(), *id));
        if let Some(id) = twin(listed, (&home, &ext, &view)) {
            log::info!("app: view {view} of {ext} shows in tab {} already", id.0);
            return self.show(id, window, cx);
        }
        let after = self.current_id();
        let id = self.add_ext((ext, view, label), home, cx);
        if let Some(at) = after.and_then(|after| self.index(after)) {
            let tab = self.tabs.pop().expect("the tab just added");
            self.tabs.insert(at + 1, tab);
        }
        self.show(id, window, cx);
        self.dirty(cx);
    }

    /// An extension tab in `home`, last in the list, shut until shown.
    pub(super) fn add_ext(
        &mut self,
        (ext, view, label): (String, String, String),
        home: Home,
        cx: &mut Context<Self>,
    ) -> TabId {
        let id = TabId(self.next_tab);
        self.next_tab += 1;
        log::info!("app: tab {} holds view {view} of {ext} in {home:?}", id.0);
        let shown = cx.new(|cx| ExtView::new(ext, view, label, cx));
        cx.subscribe(&shown, |_, _, ExtEvent::Changed, cx| cx.notify())
            .detach();
        self.tabs.push(Tab {
            id,
            home,
            body: Body::Ext(shown),
        });
        id
    }

    /// Opens or shuts the left column's extension or section `key`.
    fn toggle_section(&mut self, key: String, cx: &mut Context<Self>) {
        match self.shut.remove(&key) {
            true => log::info!("app: extension row {key} opens"),
            false => {
                log::info!("app: extension row {key} shuts");
                self.shut.insert(key);
            }
        }
        self.dirty(cx);
        cx.notify();
    }

    /// The shut extensions and sections `workspace.json` keeps.
    pub(super) fn save_sections(&self, state: &mut State) {
        let mut shut: Vec<String> = self.shut.iter().cloned().collect();
        shut.sort();
        state.shut_sections = shut;
    }

    /// The left column's extensions, below the projects: each a row that opens and shuts, its sections under it, each a heading that opens and shuts, and its views.
    pub(super) fn ext_sections(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let shown = self.current().and_then(|tab| match &tab.body {
            Body::Ext(view) => Some((view.read(cx).ext.clone(), view.read(cx).view.clone())),
            _ => None,
        });
        let mut drawn = Vec::new();
        let enabled = crate::ext::list(cx)
            .iter()
            .filter(|manifest| crate::ext::control::enabled(&manifest.id, cx));
        for manifest in enabled.filter(|manifest| !manifest.sections.is_empty()) {
            let mut sections = Vec::new();
            for (at, section) in manifest.sections.iter().enumerate() {
                let key = section_key(&manifest.id, at);
                let open = !self.shut.contains(&key);
                let name = format!("ext:{key}");
                let head = self.opener(&name, section.title.clone(), None, open, key, cx);
                let items = section.items.iter().map(|item| {
                    let chosen = (manifest.id.clone(), item.view.clone(), item.label.clone());
                    let lit = shown
                        .as_ref()
                        .is_some_and(|(e, v)| *e == manifest.id && *v == item.view);
                    let opener = cx.entity();
                    let id = format!("{name}:{}", item.view);
                    ListItem::new(gpui::ElementId::Name(id.into()), item.label.clone())
                        .leading(Icon::new(item.icon))
                        .selected(lit)
                        .on_click(move |_, window, cx| {
                            opener.update(cx, |this, cx| this.open_ext(chosen.clone(), window, cx))
                        })
                });
                let body =
                    Collapsible::new(gpui::ElementId::Name(format!("{name}:items").into()), open)
                        .child(div().pl_3().children(items));
                sections.push(div().flex().flex_col().pt_1().child(head).child(body));
            }
            let key = manifest.id.clone();
            let open = !self.shut.contains(&key);
            let name = format!("ext:{key}");
            let (title, icon) = (manifest.name.clone(), Some(manifest.icon));
            let head = self.opener(&name, title, icon, open, key, cx);
            let body = Collapsible::new(
                gpui::ElementId::Name(format!("{name}:sections").into()),
                open,
            )
            .child(div().pl_3().children(sections));
            drawn.push(
                div()
                    .flex()
                    .flex_col()
                    .pt_2()
                    .child(head)
                    .child(body)
                    .into_any_element(),
            );
        }
        drawn
    }

    /// A row named `title` that opens and shuts what `key` names, its icon after the disclosure.
    fn opener(
        &self,
        name: &str,
        title: String,
        icon: Option<IconName>,
        open: bool,
        key: String,
        cx: &Context<Self>,
    ) -> ListItem {
        let toggle = cx.entity();
        let disclosure =
            Disclosure::new(gpui::ElementId::Name(format!("{name}:open").into()), open);
        let leading = div()
            .flex()
            .items_center()
            .gap_1()
            .child(disclosure)
            .children(icon.map(Icon::new));
        ListItem::new(gpui::ElementId::Name(name.to_string().into()), title)
            .leading(leading)
            .on_click(move |_, _, cx| {
                toggle.update(cx, |this, cx| this.toggle_section(key.clone(), cx))
            })
    }
}

/// Shows the manifests skipped in the front window, once its workspace is restored; else `restore` shows them.
pub fn show_ext_problems(cx: &mut App) {
    let order = cx.window_stack().unwrap_or_else(|| cx.windows());
    let Some(main) = order
        .into_iter()
        .find_map(|window| window.downcast::<Workspace>())
    else {
        return;
    };
    let restored = main
        .read(cx)
        .is_ok_and(|workspace| workspace.persist.is_some());
    if restored {
        let _ = main.update(cx, |_, window, cx| tell_problems(window, cx));
    }
}

/// Shows once the manifests skipped.
pub(super) fn tell_problems(window: &mut Window, cx: &mut App) {
    let problems = crate::ext::take_problems(cx);
    if !problems.is_empty() {
        notice(
            "et.ext.bad_manifest",
            anyhow::anyhow!(problems.join("\n")),
            window,
            cx,
        );
    }
}

/// An extension tab's icon: its item's, else a puzzle piece, or a cross while it failed.
pub fn icon(view: &ExtView, cx: &App) -> IconName {
    if view.failed() {
        return IconName::CircleX;
    }
    let item = crate::ext::find(&view.ext, cx).and_then(|manifest| {
        manifest
            .sections
            .iter()
            .flat_map(|s| &s.items)
            .find(|item| item.view == view.view)
    });
    item.map_or(IconName::Puzzle, |item| item.icon)
}

/// An extension tab's ⋯ menu.
pub fn menu(workspace: &Entity<Workspace>, id: TabId, view: &Entity<ExtView>, cx: &App) -> Menu {
    let (reloaded, close) = (view.clone(), workspace.clone());
    Menu::new()
        .item(
            MenuItem::new(text(cx, "et.ext.reload", &[]))
                .icon(IconName::RotateCw)
                .on_click(move |_, cx| reloaded.update(cx, |view, cx| view.reload(cx))),
        )
        .separator()
        .item(
            MenuItem::new(text(cx, "et.session.close", &[]))
                .icon(IconName::X)
                .on_click(move |window, cx| {
                    close.update(cx, |this, cx| this.ask_close(id, window, cx))
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_opens_once_per_home() {
        let (others, tree) = (
            Home::Others,
            Home::Tree {
                project: "/p".into(),
                path: "/p".into(),
            },
        );
        let tabs = [
            (&others, "x", "logs", TabId(1)),
            (&tree, "x", "logs", TabId(2)),
        ];
        assert_eq!(twin(tabs, (&tree, "x", "logs")), Some(TabId(2)));
        assert_eq!(twin(tabs, (&others, "x", "logs")), Some(TabId(1)));
        assert_eq!(twin(tabs, (&others, "x", "other")), None);
        assert_eq!(twin(tabs, (&others, "y", "logs")), None);
        assert_eq!(section_key("x", 2), "x#2");
    }
}
