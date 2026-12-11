//! Extension tabs: a view opened once in its extension's home, the entries kept in step with the extensions found, and their ⋯ menu.

use std::path::PathBuf;

use ely_gpui_component::{
    buttons::{Button, ButtonVariant},
    feedback::EmptyState,
    i18n::text,
    menus::{Menu, MenuItem},
    primitives::IconName,
};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, IntoElement, ParentElement, Styled, Window, div,
};

use super::{
    Workspace,
    projects::{Ext, Listing, Project, Trees, notice},
    tabs::{Body, Tab},
};
use crate::{
    ext::view::{ExtEvent, ExtView},
    projects::{Home, TabId},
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

impl Workspace {
    /// Shows view `view` of `ext` as a tab of the extension's own home, selected: its tab there, else a new one after the shown tab.
    pub fn open_ext(
        &mut self,
        (ext, view, label): (String, String, String),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let home = Home::Ext(ext.clone());
        if self.selected != home {
            self.select_home(home.clone(), window, cx);
        }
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
        let after = self.current_id().filter(|_| self.selected == home);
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

    /// Keeps the entries in step with the extensions read: each found gets one, last, and shows while enabled; one missing or disabled hides, its tabs kept, and stops being selected.
    pub(super) fn sync_exts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !crate::ext::discovered(cx) {
            return;
        }
        let found: Vec<(String, String, PathBuf, bool)> = (crate::ext::list(cx).iter())
            .map(|m| {
                let on = crate::ext::control::enabled(&m.id, cx);
                (m.id.clone(), m.name.clone(), m.folder.clone(), on)
            })
            .collect();
        let mut added = false;
        for (id, name, folder, _) in &found {
            let known = (self.projects.iter()).any(|p| p.ext.as_ref().is_some_and(|e| e.id == *id));
            if known {
                continue;
            }
            log::info!("app: extension {id} gets an entry in the left column");
            let ext = Ext {
                id: id.clone(),
                name: name.clone(),
                live: false,
            };
            self.projects.push(Project {
                id: self.next_project,
                folder: folder.clone(),
                name: None,
                open: true,
                trees: Trees::Plain,
                listing: Listing::default(),
                group: None,
                parent: None,
                show_trees: false,
                ext: Some(ext),
            });
            self.next_project += 1;
            added = true;
        }
        let mut turned = false;
        for ext in self.projects.iter_mut().filter_map(|p| p.ext.as_mut()) {
            let now = found.iter().find(|(id, ..)| *id == ext.id);
            if let Some((_, name, ..)) = now {
                ext.name.clone_from(name);
            }
            let live = now.is_some_and(|(.., on)| *on);
            if ext.live != live {
                log::info!("app: extension {}'s entry shows: {live}", ext.id);
                ext.live = live;
                turned = true;
            }
        }
        let selected = &self.selected;
        let hidden = |p: &Project| p.home() == *selected && p.ext.as_ref().is_some_and(|e| !e.live);
        if self.projects.iter().any(hidden) {
            log::info!("app: the selected extension hides; Others is selected");
            self.select_home(Home::Others, window, cx);
        }
        if added {
            self.dirty(cx);
        }
        if added || turned {
            cx.notify();
        }
    }
}

impl Workspace {
    /// What extension `id`'s home shows with no tab: a button for each of its views, and a terminal.
    pub(super) fn ext_empty(&self, id: &str, cx: &Context<Self>) -> AnyElement {
        let manifest = crate::ext::find(id, cx);
        let name = manifest.map_or(id, |manifest| manifest.name.as_str());
        let items = manifest
            .into_iter()
            .flat_map(|m| &m.sections)
            .flat_map(|s| &s.items);
        let views = items.map(|item| {
            let (opener, chosen) = (
                cx.entity(),
                (id.to_string(), item.view.clone(), item.label.clone()),
            );
            let key = format!("empty-view-{}", item.view);
            Button::new(gpui::ElementId::Name(key.into()), item.label.clone())
                .icon(item.icon)
                .variant(ButtonVariant::Ghost)
                .on_click(move |_, window, cx| {
                    opener.update(cx, |this, cx| this.open_ext(chosen.clone(), window, cx))
                })
        });
        let terminal = cx.entity();
        let new = Button::new("empty-ext-terminal", text(cx, "et.session.new", &[]))
            .icon(IconName::Plus)
            .on_click(move |_, window, cx| {
                terminal.update(cx, |this, cx| this.new_session(window, cx))
            });
        let actions = div()
            .flex()
            .flex_wrap()
            .justify_center()
            .gap_2()
            .children(views)
            .child(new);
        let icon = manifest.map_or(IconName::Puzzle, |manifest| manifest.icon);
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                EmptyState::new(
                    "ext-no-tab",
                    icon,
                    text(cx, "et.ext.empty", &[("name", name)]),
                )
                .body(text(cx, "et.ext.empty_hint", &[]))
                .action(actions),
            )
            .into_any_element()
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
    }
}
