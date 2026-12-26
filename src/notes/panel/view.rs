//! How the Notes panel draws: the list with its filters, and the open note.

use ely_gpui_component::{
    buttons::{Button, ButtonVariant, IconButton, back_button},
    data_display::Badge,
    feedback::{Alert, EmptyState},
    forms::{Choice, Input, SearchInput, Select, TagInput, TextInput},
    i18n::text,
    layout::ScrollArea,
    lists::ListItem,
    menus::{Menu, MenuItem, OverflowMenu},
    primitives::{IconName, Severity},
    theme::{ActiveTheme, ControlSize, TextSize},
    typography::{Caption, Ellipsis},
};
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, FontWeight, IntoElement, ParentElement,
    Render, SharedString, Styled, Window, canvas, div, px, relative,
};

use super::{NotesPanel, Open, State, View, body::markdown};
use crate::{
    notes::{Note, instructions},
    usage::time::{self, Age},
};

/// The choice that names no branch, which no branch can be called.
const WHOLE: &str = "*";

const VIEWS: [(&str, &str, View); 3] = [
    ("here", "et.notes.view_here", View::Here),
    ("all", "et.notes.view_all", View::All),
    ("deleted", "et.notes.view_deleted", View::Deleted),
];

fn age(at: i64, cx: &App) -> SharedString {
    match time::age(time::now(), at) {
        Age::Now => text(cx, "et.notes.age_now", &[]),
        Age::Minutes(n) => text(cx, "et.notes.age_minutes", &[("n", &n.to_string())]),
        Age::Hours(n) => text(cx, "et.notes.age_hours", &[("n", &n.to_string())]),
        Age::Days(n) => text(cx, "et.notes.age_days", &[("n", &n.to_string())]),
    }
}

/// `line` with its control characters as spaces, since an agent may write any.
fn plain(line: &str) -> SharedString {
    line.replace(char::is_control, " ").into()
}

fn called(title: &str, cx: &App) -> SharedString {
    match title.trim() {
        "" => text(cx, "et.notes.untitled", &[]),
        title => plain(title),
    }
}

fn row(note: &Note, panel: &Entity<NotesPanel>, cx: &App) -> ListItem {
    let place = match &note.branch {
        Some(branch) => plain(branch),
        None => text(cx, "et.notes.project", &[]),
    };
    let tags: Vec<String> = note.tags.iter().map(|tag| format!("#{tag}")).collect();
    let title = called(&note.title, cx);
    let theme = cx.theme();
    let under = div()
        .flex()
        .items_center()
        .gap_2()
        .overflow_hidden()
        .text_size(theme.text_size(TextSize::Xs))
        .text_color(theme.colors.fg_muted)
        .child(
            div()
                .flex_none()
                .max_w(relative(0.5))
                .overflow_hidden()
                .child(Badge::new(place)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(Ellipsis::new(plain(&tags.join(" ")))),
        )
        .child(div().flex_none().child(age(note.updated, cx)));
    let body = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_size(theme.text_size(TextSize::Base))
                .child(Ellipsis::new(title.clone())),
        )
        .child(under);
    let (panel, note) = (panel.clone(), note.id);
    let id = SharedString::from(format!("note-{note}"));
    ListItem::new(id, title)
        .body(body)
        .on_click(move |_, window, cx| panel.update(cx, |panel, cx| panel.pick(note, window, cx)))
}

/// `field`, its rows as many as the room it is given holds.
fn filling(field: &Entity<TextInput>, cx: &App) -> Div {
    let measured = field.clone();
    div()
        .relative()
        .flex_1()
        .min_h(px(120.))
        // The field's own text size, so its line's height reads here.
        .text_size(cx.theme().text_size(TextSize::Base))
        .child(
            canvas(
                move |bounds, window, cx: &mut App| {
                    let room = bounds.size.height - window.rem_size();
                    let rows = ((room / window.line_height()) as usize).max(3);
                    if measured.read(cx).rows() != Some((rows, rows)) {
                        measured.update(cx, |field, cx| field.set_rows(rows, rows, cx));
                        window.request_animation_frame();
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .child(Input::new(field))
}

impl NotesPanel {
    /// The view chosen, `+` and the menu; the search; the tags, once there are any.
    fn filters(&self, cx: &Context<Self>) -> Div {
        let (chosen, added, tagged) = (cx.entity(), cx.entity(), cx.entity());
        let branch = self
            .known
            .scope
            .as_ref()
            .and_then(|scope| scope.branch.as_ref());
        let views = VIEWS.iter().map(|(value, key, view)| {
            // Outside a branch there is the project alone.
            let key = match (view, branch) {
                (View::Here, None) => "et.notes.whole_project",
                _ => *key,
            };
            Choice::new(*value, text(cx, key, &[]))
        });
        let selected = VIEWS.iter().find(|(_, _, view)| *view == self.view);
        let view = Select::new("notes-view", views)
            .size(ControlSize::Sm)
            .selected(selected.map_or("here", |(value, _, _)| *value))
            .on_change(move |value, _, cx| {
                let Some((_, _, view)) = VIEWS.iter().find(|(name, _, _)| *name == value.as_ref())
                else {
                    return;
                };
                chosen.update(cx, |panel, cx| {
                    (panel.view, panel.tag) = (*view, None);
                    panel.read(cx);
                });
            });
        let add = IconButton::new("note-new", IconName::Plus)
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .disabled(self.known.scope.is_none())
            .tooltip(text(cx, "et.notes.new", &[]))
            .on_click(move |_, window, cx| {
                added.update(cx, |panel, cx| panel.open(None, window, cx))
            });
        let copy = MenuItem::new(text(cx, "et.notes.copy_instructions", &[]))
            .icon(IconName::Copy)
            .on_click(|_, cx| {
                log::info!("notes: the instructions for agents are copied");
                cx.write_to_clipboard(ClipboardItem::new_string(instructions()));
            });
        let more = OverflowMenu::new("notes-more", Menu::new().item(copy)).tooltip(text(
            cx,
            "et.notes.more",
            &[],
        ));
        let top = div()
            .flex()
            .items_center()
            .gap_1()
            .child(div().flex_1().min_w_0().child(view))
            .child(add)
            .child(more);
        let tags = (!self.tags.is_empty() || self.tag.is_some()).then(|| {
            let all = Choice::new("", text(cx, "et.notes.tags_all", &[]));
            // A tag begins with no #, so each differs from all.
            let each = |tag: &SharedString| Choice::new(tag.clone(), plain(&format!("#{tag}")));
            let mut choices = vec![all];
            choices.extend(self.tags.iter().map(each));
            if let Some(tag) = self.tag.as_ref().filter(|tag| !self.tags.contains(tag)) {
                choices.push(each(tag));
            }
            Select::new("notes-tag", choices)
                .size(ControlSize::Sm)
                .selected(self.tag.clone().unwrap_or_default())
                .on_change(move |tag, _, cx| {
                    let tag = Some(tag.clone()).filter(|tag| !tag.is_empty());
                    tagged.update(cx, |panel, cx| {
                        panel.tag = tag;
                        panel.read(cx);
                    });
                })
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(top)
            .child(SearchInput::new("notes-search", &self.search).size(ControlSize::Sm))
            .children(tags)
    }

    fn list(&self, cx: &Context<Self>) -> AnyElement {
        match &self.state {
            State::Reading => return div().flex_1().into_any_element(),
            State::Failed(why) => {
                let again = cx.entity();
                let retry = Button::new("notes-retry", text(cx, "et.notes.retry", &[]))
                    .size(ControlSize::Sm)
                    .on_click(move |_, _, cx| again.update(cx, |panel, cx| panel.refresh(cx)));
                let failed = text(cx, "et.notes.failed", &[]);
                let failed = Alert::new("notes-failed", Severity::Danger, failed);
                return div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(failed.body(why.clone()))
                    .child(div().flex().justify_end().child(retry))
                    .into_any_element();
            }
            State::Read => {}
        }
        if self.notes.is_empty() {
            let filtered = self.tag.is_some() || !self.search.read(cx).text().trim().is_empty();
            let (title, hint) = match (filtered, self.view) {
                (true, _) => ("et.notes.none_found", None),
                (false, View::Deleted) => ("et.notes.none_deleted", None),
                (false, _) => ("et.notes.empty", Some("et.notes.empty_hint")),
            };
            let mut empty =
                EmptyState::new("notes-empty", IconName::StickyNote, text(cx, title, &[]));
            if let Some(hint) = hint {
                empty = empty.body(text(cx, hint, &[]));
            }
            return div().flex_1().child(empty).into_any_element();
        }
        let panel = cx.entity();
        let rows = self.notes.iter().map(|note| row(note, &panel, cx));
        let (listed, total) = (self.notes.len(), self.total);
        let cut = (listed < total).then(|| {
            let (listed, total) = (listed.to_string(), total.to_string());
            let counts = [("listed", listed.as_str()), ("total", total.as_str())];
            Caption::new(text(cx, "et.notes.listed", &counts))
        });
        ScrollArea::new("notes-scroll")
            .vertical()
            .flex_1()
            .min_h_0()
            .child(div().flex().flex_col().children(rows))
            .children(cut.map(|cut| div().p_2().child(cut)))
            .into_any_element()
    }

    /// Back, then Edit or Read, and Delete, or Restore for a deleted note.
    fn note_bar(&self, open: &Open, cx: &Context<Self>) -> Div {
        let token = open.token;
        let (back, flip, mark) = (cx.entity(), cx.entity(), cx.entity());
        let back = back_button("note-back")
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .tooltip(text(cx, "et.notes.back", &[]))
            .on_click(move |_, _, cx| back.update(cx, |panel, cx| panel.leave(token, cx)));
        let bar = div()
            .flex()
            .items_center()
            .gap_1()
            .child(back)
            .child(div().flex_1());
        if open.deleted() {
            let restore = Button::new("note-restore", text(cx, "et.notes.restore", &[]))
                .icon(IconName::Undo2)
                .size(ControlSize::Sm)
                .on_click(move |_, _, cx| mark.update(cx, |panel, cx| panel.mark(token, cx)));
            return bar.child(restore);
        }
        let (key, icon) = match open.editing {
            true => ("et.notes.read", IconName::BookOpen),
            false => ("et.notes.edit", IconName::Pencil),
        };
        let flip = Button::new("note-flip", text(cx, key, &[]))
            .icon(icon)
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .on_click(move |_, window, cx| {
                flip.update(cx, |panel, cx| panel.flip_editing(token, window, cx))
            });
        let delete = IconButton::new("note-delete", IconName::Trash2)
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .tooltip(text(cx, "et.notes.delete", &[]))
            .on_click(move |_, _, cx| mark.update(cx, |panel, cx| panel.mark(token, cx)));
        bar.child(flip).child(delete)
    }

    /// Another's change met by a draft, or a save that failed, and the ways on.
    fn unsettled(&self, open: &Open, cx: &Context<Self>) -> Option<Div> {
        type Act = fn(&mut NotesPanel, u64, &mut Context<NotesPanel>);
        let token = open.token;
        let button = |id: &'static str, key: &str, act: Act| {
            let panel = cx.entity();
            Button::new(id, text(cx, key, &[]))
                .size(ControlSize::Sm)
                .on_click(move |_, _, cx| panel.update(cx, |panel, cx| act(panel, token, cx)))
        };
        let (alert, buttons) = match (&open.theirs, &open.error) {
            (Some(theirs), _) => {
                let key = match theirs.deleted {
                    Some(_) => "et.notes.conflict_deleted",
                    None => "et.notes.conflict",
                };
                (
                    Alert::new("note-conflict", Severity::Warning, text(cx, key, &[])),
                    [
                        button("note-mine", "et.notes.keep_mine", Self::keep_mine),
                        button("note-theirs", "et.notes.take_theirs", Self::take_theirs),
                    ],
                )
            }
            (None, Some(why)) => (
                Alert::new(
                    "note-unsaved",
                    Severity::Danger,
                    text(cx, "et.notes.not_saved", &[]),
                )
                .body(why.clone()),
                [
                    button("note-retry", "et.notes.retry", Self::save),
                    button("note-discard", "et.notes.discard", Self::close),
                ],
            ),
            (None, None) => return None,
        };
        let buttons = div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_1()
            .children(buttons);
        Some(div().flex().flex_col().gap_1().child(alert).child(buttons))
    }

    /// The branch the note belongs to; none where there is no branch to choose.
    fn branch_choice(&self, open: &Open, cx: &Context<Self>) -> Option<Select> {
        let current = self
            .known
            .scope
            .as_ref()
            .and_then(|scope| scope.branch.clone());
        let mut names = open.branches.clone();
        // One not born yet, or gone since, is still the note's.
        for name in [current, open.branch.clone()].into_iter().flatten() {
            if !names.iter().any(|known| *known == name) {
                names.push(name.into());
            }
        }
        if names.is_empty() {
            return None;
        }
        let whole = Choice::new(WHOLE, text(cx, "et.notes.whole_project", &[]));
        let named = names
            .into_iter()
            .map(|name| Choice::new(name.clone(), plain(&name)).icon(IconName::GitBranch));
        let (token, panel) = (open.token, cx.entity());
        let chosen = open.branch.clone().unwrap_or(WHOLE.into());
        Some(
            Select::new("note-branch", std::iter::once(whole).chain(named))
                .size(ControlSize::Sm)
                .selected(chosen)
                .on_change(move |value, _, cx| {
                    let branch = Some(value.to_string()).filter(|value| value != WHOLE);
                    panel.update(cx, |panel, cx| panel.rebranch(token, branch, cx))
                }),
        )
    }

    fn note(&self, open: &Open, cx: &Context<Self>) -> Div {
        let token = open.token;
        let written = open.base.as_ref().map(|note| {
            let (author, age) = (plain(&note.author), age(note.updated, cx));
            Caption::new(text(
                cx,
                "et.notes.by",
                &[("author", &author), ("age", &age)],
            ))
        });
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.note_bar(open, cx))
            .children(self.unsettled(open, cx));
        let source = open.body.read(cx).text();
        let read = |body: &str| {
            ScrollArea::new(("note-scroll", token as usize))
                .vertical()
                .flex_1()
                .min_h_0()
                .child(div().px_1().child(markdown(token, body, cx)))
        };
        if open.deleted() {
            let title = called(open.title.read(cx).text(), cx);
            return root
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .children(written)
                .child(read(source));
        }
        let (retag, half) = (cx.entity(), cx.entity());
        let id = SharedString::from(format!("note-tags-{token}-{}", open.taken));
        let tags = TagInput::new(id, open.tags.clone())
            .placeholder(text(cx, "et.notes.tags", &[]))
            .on_typing(move |typed, _, cx| {
                half.update(cx, |panel, _| panel.half_typed(token, typed.into()))
            })
            .on_change(move |tags, _, cx| {
                retag.update(cx, |panel, cx| panel.retag(token, tags, cx))
            });
        let root = root
            .child(Input::new(&open.title))
            .child(tags)
            .children(self.branch_choice(open, cx))
            .children(written);
        match open.editing {
            true => root.child(filling(&open.body, cx)),
            false => root.child(read(source)),
        }
    }
}

impl Render for NotesPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(open) = self.current() {
            return self.note(open, cx);
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.filters(cx))
            .child(self.list(cx))
    }
}
