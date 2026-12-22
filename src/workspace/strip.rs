//! The strip of the selected home's tabs over the terminal, and what shows with none.

use ely_gpui_component::{
    buttons::{Button, ButtonVariant, IconButton},
    feedback::EmptyState,
    i18n::text,
    lists::TreeDrag,
    menus::{Menu, OverflowMenu},
    primitives::IconName,
    theme::ControlSize,
};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, div,
};

use super::{Workspace, doctabs, tabs::Body};

mod row;

use crate::{
    agents::Agent,
    projects::{Home, TabId},
    sessions::{Need, menu},
    settings::SettingsStore,
};
pub(super) use row::TabHold;

/// A tab's icon: the shape of its need, as the strip draws every icon in one color.
fn icon(need: Need) -> IconName {
    match need {
        Need::Error => IconName::CircleX,
        Need::Waiting => IconName::Hourglass,
        Need::Bell => IconName::Bell,
        Need::Working => IconName::LoaderCircle,
        Need::Done => IconName::CircleCheck,
        Need::Calm => IconName::Terminal,
    }
}

fn key(id: TabId) -> SharedString {
    id.0.to_string().into()
}

/// The tab a strip key names.
fn tab_of(key: &SharedString) -> Option<TabId> {
    match key.parse() {
        Ok(id) => Some(TabId(id)),
        Err(error) => {
            log::error!("app: the strip names no tab {key:?}: {error}");
            None
        }
    }
}

impl Workspace {
    /// What ⋯ and a right press offer for tab `id`, by its body.
    fn tab_menu(&self, id: TabId, cx: &Context<Self>) -> Option<Menu> {
        let tab = &self.tabs[self.index(id)?];
        let workspace = cx.entity();
        Some(match &tab.body {
            Body::Term(session) => {
                let claude = session.claude.clone();
                let full = SettingsStore::get(cx).session_menu;
                let restart = self.restartable(id, cx);
                let menu = menu::tab(&workspace, id, (full, claude, restart), true, cx);
                match self.view_menu(id, cx) {
                    Some(view) => menu.separator().item(view),
                    None => menu,
                }
            }
            Body::Asleep(saved) => {
                let full = SettingsStore::get(cx).session_menu;
                menu::tab(
                    &workspace,
                    id,
                    (full, saved.claude.clone(), None),
                    false,
                    cx,
                )
            }
            Body::Doc(doc) => doctabs::menu(&workspace, id, doc.read(cx), cx),
            Body::Diff(diff) => crate::ide::diff::menu(diff.read(cx).serial, cx),
            Body::Ext(view) => super::exttabs::menu(&workspace, id, view, cx),
        })
    }

    pub(super) fn tab_strip(&self, cx: &Context<Self>) -> impl IntoElement {
        let settings = SettingsStore::get(cx);
        let workspace = cx.entity();
        let tabs = self.strip().into_iter().filter_map(|id| {
            let tab = &self.tabs[self.index(id)?];
            let icon = match &tab.body {
                Body::Term(session) => match session.need() {
                    Need::Calm if session.agent() => IconName::Bot,
                    need => icon(need),
                },
                Body::Asleep(saved) if saved.claude.is_some() || saved.codex.is_some() => {
                    IconName::Bot
                }
                Body::Asleep(_) => IconName::Terminal,
                Body::Doc(doc) if doc.read(cx).missing() => IconName::CircleX,
                Body::Doc(doc) => doc.read(cx).kind().icon(),
                Body::Diff(diff) if !diff.read(cx).seen => IconName::Bell,
                Body::Diff(_) => IconName::GitPullRequest,
                Body::Ext(view) => super::exttabs::icon(view.read(cx), cx),
            };
            Some(row::Shown {
                id,
                title: tab.title(cx).into(),
                icon,
                asleep: tab.asleep(),
                menu: self.tab_menu(id, cx),
            })
        });
        let strip = self.tab_row(
            tabs.collect(),
            self.current_id(),
            settings.drag_sessions,
            cx,
        );
        // An empty home shows the start screen already.
        let start = (!self.strip().is_empty()).then(|| {
            let start = workspace.clone();
            let variant = match self.current_id() {
                Some(_) => ButtonVariant::Ghost,
                None => ButtonVariant::Secondary,
            };
            IconButton::new("start-screen", IconName::House)
                .variant(variant)
                .size(ControlSize::Sm)
                .tooltip(text(cx, "et.tip.start", &[]))
                .on_click(move |_, window, cx| {
                    start.update(cx, |this, cx| this.show_start(window, cx))
                })
        });
        let new = workspace.clone();
        let plus = IconButton::new("new-tab", IconName::Plus)
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .tooltip(text(cx, "et.session.new", &[]))
            .on_click(move |_, window, cx| new.update(cx, |this, cx| this.new_session(window, cx)));
        let more = self
            .current_id()
            .and_then(|id| self.tab_menu(id, cx))
            .map(|menu| OverflowMenu::new("tab-menu", menu).tooltip(text(cx, "et.tab.more", &[])));
        let dropped = workspace.clone();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .pl_1()
            .pr_2()
            .on_drop(move |drag: &TreeDrag, window, cx| {
                dropped.update(cx, |this, cx| this.dropped_on_strip(drag, window, cx))
            })
            .children(start)
            .child(div().flex_1().min_w_0().child(strip))
            .child(plus)
            .child(crate::profiles::button(&workspace, &self.found, cx))
            .children(self.saved_button(cx))
            .children(more)
    }

    /// What the terminal's place shows while the home shows no tab, whether it holds some or none; an extension's offers its views.
    pub(super) fn empty(&self, cx: &Context<Self>) -> AnyElement {
        if let Home::Ext(id) = &self.selected {
            return self.ext_empty(id, cx);
        }
        let (workspace, adding, claude, codex) =
            (cx.entity(), cx.entity(), cx.entity(), cx.entity());
        let new = Button::new("empty-new-tab", text(cx, "et.session.new", &[]))
            .icon(IconName::Plus)
            .on_click(move |_, window, cx| {
                workspace.update(cx, |this, cx| this.new_session(window, cx))
            });
        let new_claude = Button::new("empty-new-claude", text(cx, "et.claude.new", &[]))
            .icon(IconName::Bot)
            .variant(ButtonVariant::Ghost)
            .on_click(move |_, window, cx| {
                claude.update(cx, |this, cx| {
                    this.new_agent(Agent::Claude, None, window, cx)
                })
            });
        let new_codex = Button::new("empty-new-codex", text(cx, "et.codex.new", &[]))
            .icon(IconName::Bot)
            .variant(ButtonVariant::Ghost)
            .on_click(move |_, window, cx| {
                codex.update(cx, |this, cx| {
                    this.new_agent(Agent::Codex, None, window, cx)
                })
            });
        let add = Button::new("empty-add-project", text(cx, "et.projects.add", &[]))
            .icon(IconName::FolderPlus)
            .variant(ButtonVariant::Ghost)
            .on_click(move |_, window, cx| {
                adding.update(cx, |this, cx| this.choose_project(window, cx))
            });
        let new = div().flex().gap_2().child(new).child(new_claude);
        let new = new.child(new_codex).child(add);
        let (title, hint) = match self.strip().is_empty() {
            true => ("et.tab.empty", "et.tab.empty_hint"),
            false => ("et.tab.none", "et.tab.none_hint"),
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                EmptyState::new("no-tab", IconName::Terminal, text(cx, title, &[]))
                    .body(text(cx, hint, &[]))
                    .action(new),
            )
            .into_any_element()
    }
}
