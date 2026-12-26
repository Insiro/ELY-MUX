//! Documents: a file shown as Markdown, a tree, an image or text, read again as it changes.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use ely_gpui_component::{
    editor::{CodeEditor, EditorEvent},
    forms::TextInput,
    i18n::text,
};
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, ImageAssetLoader,
    Resource, ScrollHandle, SharedString, Subscription, Task, Window,
};

mod bar;
mod code;
pub mod edit;
pub mod kind;
pub mod links;
pub mod read;
#[cfg(test)]
mod tests;
pub(crate) mod tree;
mod view;
#[cfg(any(target_os = "macos", windows, test))]
mod web;

pub(crate) use code::Block;
use kind::{Kind, language};
use read::{Found, Read, Stamp, look};

/// How often a shown document looks at its file.
const POLL: Duration = Duration::from_secs(1);

/// Where a document shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The right column's preview.
    Panel,
    /// A tab of the main area.
    Tab,
}

/// What a document shows of its file.
pub enum Shown {
    Loading,
    /// Markdown, JSON, YAML or XML, drawn from the text.
    Text(SharedString),
    /// Any other text, and HTML's source, in a read-only editor.
    Code(Entity<CodeEditor>),
    Image(Resource),
    Binary,
    TooLarge(u64),
    Failed(String),
}

/// What a document asks of its owner.
pub enum DocEvent {
    /// A link leads to another file.
    Open(PathBuf),
}

/// A file shown as its kind shows, read off the main thread while visible, each second it changed.
pub struct Document {
    path: PathBuf,
    kind: Kind,
    place: Place,
    shown: Shown,
    /// The stamp last read; none while the file is missing.
    stamp: Option<Stamp>,
    /// The file went: the last shown stays, under a banner.
    missing: bool,
    focus: FocusHandle,
    /// Markdown's scroll, kept across reads.
    scroll: ScrollHandle,
    /// The tree's find field, for JSON and YAML.
    search: Option<Entity<TextInput>>,
    visible: bool,
    /// A look under way, so a poll waits for it.
    busy: bool,
    /// Counts the reads shown.
    version: u64,
    /// The poll, while visible.
    polling: Option<Task<()>>,
    reading: Task<()>,
    /// Whether the owner lets a web view lie over the window now: no dialog asks.
    web: bool,
    /// Edits, while the editor shows or they are unsaved.
    edit: Option<edit::Editing>,
    saving: Task<()>,
    _hooks: Vec<Subscription>,
}

impl EventEmitter<DocEvent> for Document {}

impl Focusable for Document {
    /// The editor's, so its keys work; else, and while a web view may show, the document's own.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if let Some(edit) = self.edit.as_ref().filter(|edit| edit.open) {
            return edit.editor.focus_handle(cx);
        }
        match &self.shown {
            Shown::Code(editor) if !self.webby() => editor.focus_handle(cx),
            _ => self.focus.clone(),
        }
    }
}

impl Document {
    /// Opens `path` in `place`, read once it is visible and each second it stays so.
    pub fn new(
        path: PathBuf,
        place: Place,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let kind = Kind::of(&path);
        log::info!(
            "docs: {} opens as {kind:?} in the {place:?}",
            path.display()
        );
        let search = matches!(kind, Kind::Json | Kind::Yaml).then(|| {
            let placeholder = text(cx, "et.doc.search", &[]);
            cx.new(|cx| TextInput::new(window, cx).placeholder(placeholder))
        });
        // An image leaves the cache and the atlas with its document.
        let mut hooks = vec![cx.on_release(|doc, cx| doc.forget_image(cx))];
        let focus = cx.focus_handle();
        // A web view draws over everything, so it shows only while the document holds the keys.
        if cfg!(any(target_os = "macos", windows)) && kind == Kind::Html && place == Place::Tab {
            hooks.push(cx.on_focus_in(&focus, window, |_, _, cx| cx.notify()));
            hooks.push(cx.on_focus_out(&focus, window, |_, _, _, cx| cx.notify()));
        }
        let mut doc = Self {
            path,
            kind,
            place,
            shown: Shown::Loading,
            stamp: None,
            missing: false,
            focus,
            scroll: ScrollHandle::new(),
            search,
            visible: false,
            busy: false,
            version: 0,
            polling: None,
            reading: Task::ready(()),
            web: false,
            edit: None,
            saving: Task::ready(()),
            _hooks: hooks,
        };
        doc.set_visible(visible, window, cx);
        doc
    }

    /// Looks at the file each second while visible.
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.polling = Some(cx.spawn_in(window, async move |doc, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let ticked = doc.update_in(cx, |doc, window, cx| doc.check(window, cx));
                if ticked.is_err() {
                    break;
                }
            }
        }));
    }

    /// Drops a shown image's decoded picture from the cache and every window's atlas, so it decodes afresh.
    fn forget_image(&self, cx: &mut App) {
        let Shown::Image(source) = &self.shown else {
            return;
        };
        if let Some(Ok(image)) = cx.fetch_asset::<ImageAssetLoader>(source) {
            cx.drop_image(image, None);
        }
        cx.remove_asset::<ImageAssetLoader>(source);
    }

    /// Whether its file was read.
    pub fn loaded(&self) -> bool {
        !matches!(self.shown, Shown::Loading)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub fn place(&self) -> Place {
        self.place
    }

    /// Whether HTML shows as a page: in a tab, on macOS and Windows.
    fn webby(&self) -> bool {
        cfg!(any(target_os = "macos", windows))
            && self.kind == Kind::Html
            && self.place == Place::Tab
    }

    /// Lets a web view lie over the window, or not while a dialog asks.
    pub fn allow_web(&mut self, allowed: bool, cx: &mut Context<Self>) {
        if self.web != allowed && self.webby() {
            log::debug!(
                "docs: {} {} its page",
                self.path.display(),
                if allowed { "may show" } else { "hides" }
            );
            self.web = allowed;
            cx.notify();
        }
    }

    /// Whether the file went since it was read.
    pub fn missing(&self) -> bool {
        self.missing
    }

    /// Polls only while shown; shown again, it looks at once.
    pub fn set_visible(&mut self, visible: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        log::debug!(
            "docs: {} {}",
            self.path.display(),
            if visible { "shows" } else { "hides" }
        );
        self.visible = visible;
        if visible {
            self.check(window, cx);
            self.poll(window, cx);
        } else {
            self.polling = None;
        }
    }

    /// Looks at the file off the main thread, reading it when its stamp changed.
    fn check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let (path, kind, known) = (self.path.clone(), self.kind, self.stamp);
        let found = cx.background_spawn(async move { look(&path, kind, known) });
        self.reading = cx.spawn_in(window, async move |doc, cx| {
            let found = found.await;
            doc.update_in(cx, |doc, window, cx| {
                doc.busy = false;
                doc.take(found, window, cx);
            })
            .ok();
        });
    }

    /// Shows what a look found, drawing again only when it changed.
    fn take(&mut self, found: Found, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.path.display();
        match found {
            Found::Same => {}
            Found::Gone => {
                self.stamp = None;
                if let Some(edit) = self.edit.as_mut().filter(|edit| edit.dirty) {
                    edit.changed = true;
                }
                if !self.missing {
                    log::warn!("docs: {path} is missing; its last read stays");
                    self.missing = true;
                    cx.notify();
                }
            }
            Found::Failed(why) => {
                // Tried again at the next poll.
                self.stamp = None;
                if !matches!(&self.shown, Shown::Failed(was) if *was == why) {
                    log::error!("docs: {path} does not read: {why}");
                    self.shown = Shown::Failed(why);
                    cx.notify();
                }
            }
            Found::Changed(stamp, read) => {
                if std::mem::take(&mut self.missing) {
                    log::info!("docs: {path} is back");
                }
                if self.stamp.is_none() && self.version == 0 {
                    log::info!("docs: {path} read");
                } else {
                    log::debug!("docs: {path} changed; read again");
                }
                // A failed read is tried again at the next poll.
                self.stamp = (!matches!(read, Read::Failed(_))).then_some(stamp);
                let body = match &read {
                    Read::Text(body) => Some(body.as_str()),
                    _ => None,
                };
                if !self.reread(body, Some(stamp), cx) {
                    return;
                }
                self.version += 1;
                self.show(read, window, cx);
                cx.notify();
            }
        }
    }

    /// Wears a read: text into its view, an image decoded afresh, or why it cannot show.
    fn show(&mut self, read: Read, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = match read {
            Read::Text(body) => match self.kind {
                Kind::Text | Kind::Html => match &self.shown {
                    Shown::Code(editor) => {
                        let editor = editor.clone();
                        editor.update(cx, |editor, cx| {
                            if editor.text() != body {
                                editor.set_text(body, cx);
                            }
                        });
                        Shown::Code(editor)
                    }
                    _ => {
                        let name = language(&self.path);
                        // Ely's banner offers Make editable: a tab edits; the preview, read-only, hides it.
                        let tab = self.place == Place::Tab;
                        let editor = cx.new(|cx| {
                            CodeEditor::new(body, window, cx)
                                .language(name)
                                .read_only()
                                .read_only_notice(tab)
                        });
                        if tab {
                            self._hooks.push(cx.subscribe_in(
                                &editor,
                                window,
                                |doc, editor, event, window, cx| {
                                    if *event != EditorEvent::Unlock {
                                        return;
                                    }
                                    if doc.editable() {
                                        doc.set_editing(true, window, cx);
                                    } else {
                                        log::info!("docs: Make editable refused");
                                        editor.update(cx, |editor, cx| {
                                            editor.set_read_only(true, cx)
                                        });
                                    }
                                },
                            ));
                        }
                        // Keys given before the first read go on to the editor.
                        if self.focus.is_focused(window) {
                            window.focus(&editor.focus_handle(cx), cx);
                        }
                        Shown::Code(editor)
                    }
                },
                _ => match &self.shown {
                    Shown::Text(was) if **was == *body => return,
                    _ => Shown::Text(body.into()),
                },
            },
            Read::Image => {
                let source = Resource::Path(self.path.clone().into());
                // A picture cached before, here or by another view, decodes afresh.
                self.forget_image(cx);
                cx.remove_asset::<ImageAssetLoader>(&source);
                Shown::Image(source)
            }
            Read::Binary => Shown::Binary,
            Read::TooLarge(size) => Shown::TooLarge(size),
            Read::Failed(why) => {
                log::error!("docs: {} does not read: {why}", self.path.display());
                Shown::Failed(why)
            }
        };
    }
}
