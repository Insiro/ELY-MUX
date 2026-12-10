//! What a tab shows: a terminal, a document, a diff Claude Code proposes, or an extension's view.

use gpui::{AnyElement, App, Entity, Focusable, IntoElement, StyleRefinement, Styled as _, Window};

use super::Tab;
use crate::{docs::Document, ext::view::ExtView, ide::diff::DiffTab, sessions::Session};

pub enum Body {
    Term(Box<Session>),
    Doc(Entity<Document>),
    /// Never saved: a proposal lives as long as its client waits.
    Diff(Entity<DiffTab>),
    Ext(Entity<ExtView>),
}

impl Body {
    /// What the main area draws.
    pub fn element(&self) -> AnyElement {
        match self {
            Body::Term(session) => session.terminal.clone().into_any_element(),
            // A document draws again only when it changed, not at each terminal frame.
            Body::Doc(doc) => (doc.clone())
                .cached(StyleRefinement::default().size_full())
                .into_any_element(),
            Body::Diff(diff) => diff.clone().into_any_element(),
            Body::Ext(view) => (view.clone())
                .cached(StyleRefinement::default().size_full())
                .into_any_element(),
        }
    }
}

/// A document's title: its file's name, else its path.
pub fn doc_title(doc: &Document) -> String {
    let path = doc.path();
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().to_string(),
    )
}

impl Tab {
    /// The tab's terminal session, when it shows one.
    pub fn term(&self) -> Option<&Session> {
        match &self.body {
            Body::Term(session) => Some(session),
            _ => None,
        }
    }

    pub fn term_mut(&mut self) -> Option<&mut Session> {
        match &mut self.body {
            Body::Term(session) => Some(session),
            _ => None,
        }
    }

    /// The tab's document, when it shows one.
    pub fn doc(&self) -> Option<&Entity<Document>> {
        match &self.body {
            Body::Doc(doc) => Some(doc),
            _ => None,
        }
    }

    /// The tab `workspace.json` keeps shown in its place: a diff's, which is never saved, is the tab before it.
    pub fn kept_shown(&self, cx: &App) -> Option<crate::projects::TabId> {
        match &self.body {
            Body::Diff(diff) => diff.read(cx).back,
            _ => Some(self.id),
        }
    }

    /// What the strip and the window call it.
    pub fn title(&self, cx: &App) -> String {
        match &self.body {
            Body::Term(session) => session.named().to_string(),
            Body::Doc(doc) if doc.read(cx).dirty() => format!("● {}", doc_title(doc.read(cx))),
            Body::Doc(doc) => doc_title(doc.read(cx)),
            Body::Diff(diff) => diff.read(cx).title(cx),
            Body::Ext(view) => view.read(cx).label.clone(),
        }
    }

    /// Gives the tab the keys.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = match &self.body {
            Body::Term(session) => session.terminal.focus_handle(cx),
            Body::Doc(doc) => doc.focus_handle(cx),
            Body::Diff(diff) => diff.focus_handle(cx),
            Body::Ext(view) => view.focus_handle(cx),
        };
        window.focus(&handle, cx);
    }

    /// Steps the tab out of view: a terminal ends its gestures, a document stops polling.
    pub fn hide(&self, window: &mut Window, cx: &mut App) {
        match &self.body {
            Body::Term(session) => session.terminal.update(cx, |view, cx| {
                view.let_go(cx);
                view.set_front(false, window);
            }),
            Body::Doc(doc) => doc.update(cx, |doc, cx| doc.set_visible(false, window, cx)),
            Body::Ext(view) => view.update(cx, |view, cx| view.set_visible(false, cx)),
            Body::Diff(_) => {}
        }
    }
}
