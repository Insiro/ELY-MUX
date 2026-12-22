//! What a tab shows: a terminal, asleep until first shown, a document, a diff Claude Code proposes, or an extension's view.

use std::path::Path;

use gpui::{
    AnyElement, App, Entity, FocusHandle, Focusable, IntoElement, StyleRefinement, Styled as _,
    Window,
};

use super::Tab;
use crate::{
    docs::Document, ext::view::ExtView, ide::diff::DiffTab, projects::store::SavedTerm,
    sessions::Session,
};

pub enum Body {
    Term(Box<Session>),
    /// A saved terminal no one opened since the app started, kept as it was saved.
    Asleep(Box<SavedTerm>),
    Doc(Entity<Document>),
    /// Never saved: a proposal lives as long as its client waits.
    Diff(Entity<DiffTab>),
    Ext(Entity<ExtView>),
}

impl Body {
    /// What the main area draws; none for a tab asleep.
    pub fn element(&self) -> Option<AnyElement> {
        Some(match self {
            Body::Term(session) => session.terminal.clone().into_any_element(),
            Body::Asleep(_) => return None,
            // A document draws again only when it changed, not at each terminal frame.
            Body::Doc(doc) => (doc.clone())
                .cached(StyleRefinement::default().size_full())
                .into_any_element(),
            Body::Diff(diff) => diff.clone().into_any_element(),
            Body::Ext(view) => (view.clone())
                .cached(StyleRefinement::default().size_full())
                .into_any_element(),
        })
    }
}

/// What a tab asleep is called: the user's name, else the title it last showed, else its agent, else its folder, else the app's name.
pub fn sleeper_title(saved: &SavedTerm) -> String {
    if let Some(kept) = [&saved.name, &saved.title]
        .into_iter()
        .find(|title| !title.is_empty())
    {
        return kept.clone();
    }
    if saved.claude.is_some() {
        return "Claude".into();
    }
    if saved.codex.is_some() {
        return "Codex".into();
    }
    let folder = saved.folder.as_deref().and_then(Path::file_name);
    folder.map_or_else(
        || crate::identity::name().to_string(),
        |name| name.to_string_lossy().to_string(),
    )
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

    /// The user's name for the tab's terminal, awake or not.
    pub fn name_mut(&mut self) -> Option<&mut String> {
        match &mut self.body {
            Body::Term(session) => Some(&mut session.name),
            Body::Asleep(saved) => Some(&mut saved.name),
            _ => None,
        }
    }

    /// The Claude session its terminal runs, or will resume.
    pub fn claude(&self) -> Option<&String> {
        match &self.body {
            Body::Term(session) => session.claude.as_ref(),
            Body::Asleep(saved) => saved.claude.as_ref(),
            _ => None,
        }
    }

    /// The folder its terminal reports, or will start in.
    pub fn folder(&self) -> Option<&Path> {
        match &self.body {
            Body::Term(session) => Some(&session.folder),
            Body::Asleep(saved) => saved.folder.as_deref(),
            _ => None,
        }
    }

    pub fn asleep(&self) -> bool {
        matches!(self.body, Body::Asleep(_))
    }

    /// Whether `workspace.json` keeps it, as it does all but a diff.
    pub fn kept(&self) -> bool {
        !matches!(self.body, Body::Diff(_))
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
            Body::Asleep(saved) => sleeper_title(saved),
            Body::Doc(doc) if doc.read(cx).dirty() => format!("● {}", doc_title(doc.read(cx))),
            Body::Doc(doc) => doc_title(doc.read(cx)),
            Body::Diff(diff) => diff.read(cx).title(cx),
            Body::Ext(view) => view.read(cx).label.clone(),
        }
    }

    /// What takes the keys while it shows; none for a tab asleep.
    pub fn handle(&self, cx: &App) -> Option<FocusHandle> {
        Some(match &self.body {
            Body::Term(session) => session.terminal.focus_handle(cx),
            Body::Asleep(_) => return None,
            Body::Doc(doc) => doc.focus_handle(cx),
            Body::Diff(diff) => diff.focus_handle(cx),
            Body::Ext(view) => view.focus_handle(cx),
        })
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
            Body::Asleep(_) | Body::Diff(_) => {}
        }
    }
}
