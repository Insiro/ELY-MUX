//! Amend's message read into the fields, its warning once pushed, and the last commit undone.

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use ely_gpui_component::{
    buttons::{ButtonVariant, IconButton},
    feedback::Alert,
    i18n::text,
    overlays::ConfirmDialog,
    primitives::{IconName, Severity},
    theme::ControlSize,
};
use gpui::{App, AppContext, Context, Div, ParentElement, Styled, Task, Window, div};

use super::{GitPanel, view::heading};
use crate::git::{self, Repo};

impl GitPanel {
    /// Puts `subject` and `body` in the fields while both are empty; gives whether it did.
    pub(super) fn fill(&mut self, subject: &str, body: &str, cx: &mut Context<Self>) -> bool {
        let empty = |panel: &Self, cx: &Context<Self>| {
            panel.subject.read(cx).text().is_empty() && panel.body.read(cx).text().is_empty()
        };
        if !empty(self, cx) {
            return false;
        }
        for (input, text) in [(&self.subject, subject), (&self.body, body)] {
            input.update(cx, |input, cx| input.set_text(text, cx));
        }
        true
    }

    /// Forgets the message put in the fields, emptying them while they still hold just it.
    pub(super) fn unfill(&mut self, cx: &mut Context<Self>) {
        if let Some((subject, body)) = self.prefilled.take()
            && self.subject.read(cx).text() == subject
            && self.body.read(cx).text() == body
        {
            for input in [self.subject.clone(), self.body.clone()] {
                input.update(cx, |input, cx| input.set_text("", cx));
            }
        }
    }

    /// Amend on reads HEAD's message into empty fields; off clears what it put there, untouched.
    pub(super) fn set_amend(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(repo) = self.current() else {
            return self.waits("Amend");
        };
        let (top, committed) = (repo.top.clone(), repo.commit.is_some());
        if on && self.busy_here() {
            log::info!("git panel: amend refused while a network call runs");
            return cx.notify();
        }
        if on && !committed {
            log::info!("git panel: amend refused: no commit yet");
            return cx.notify();
        }
        log::debug!("git panel: amend {on}");
        self.amend = on;
        cx.notify();
        if !on {
            self.prefilling = Task::ready(());
            return self.unfill(cx);
        }
        let read = cx.background_spawn(async move { git::last_message(&top) });
        self.prefilling = cx.spawn(async move |panel, cx| {
            let read = read.await;
            let filled = |panel: &mut Self, cx: &mut Context<Self>| match read {
                Ok(message) if panel.amend => {
                    let (subject, body) = git::split_message(&message);
                    if panel.fill(&subject, &body, cx) {
                        panel.prefilled = Some((subject, body));
                    }
                }
                Ok(_) => {}
                Err(error) => log::error!("git panel: HEAD's message did not read: {error:#}"),
            };
            panel.update(cx, filled).ok();
        });
    }

    /// The warning over the commit box while amend would rewrite a pushed commit.
    pub(super) fn amend_warning(&self, repo: &Repo, cx: &Context<Self>) -> Option<Alert> {
        (self.amend && repo.pushed).then(|| {
            let said = text(cx, "et.git.amend_pushed", &[]);
            Alert::new("git-amend-pushed", Severity::Warning, said)
        })
    }

    /// The commits' heading, and the button that undoes the last.
    pub(super) fn commits_heading(&self, repo: &Repo, cx: &Context<Self>) -> Div {
        let ask = cx.entity();
        let undo = IconButton::new("git-undo", IconName::Undo2)
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .disabled(!repo.parent || self.busy_here())
            .tooltip(text(cx, "et.git.undo", &[]))
            .on_click(move |_, _, cx| {
                ask.update(cx, |panel, cx| {
                    panel.undoing = true;
                    cx.notify();
                })
            });
        div()
            .flex()
            .items_center()
            .justify_between()
            .pr_2()
            .child(heading(text(cx, "et.git.commits", &[]), cx))
            .child(undo)
    }

    /// Undoes HEAD, its changes staged, its message into empty fields.
    fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(repo) = self.current() else {
            return self.waits("Undo commit");
        };
        if self.busy_here() {
            return log::info!("git panel: undo refused while a network call runs");
        }
        log::info!("git panel: undoing the last commit confirmed");
        let kept = Arc::new(Mutex::new(None));
        let message = kept.clone();
        let work = move |top: &Path| {
            let undone = git::undo(top)?;
            *message.lock().expect("the undone message's lock") = Some(undone);
            Ok(())
        };
        let then = move |panel: &mut Self, cx: &mut Context<Self>| {
            (panel.amend, panel.prefilled) = (false, None);
            let undone = kept.lock().expect("the undone message's lock").take();
            if let Some(message) = undone {
                let (subject, body) = git::split_message(&message);
                panel.fill(&subject, &body, cx);
            }
        };
        self.act("et.git.undo_failed", repo.top.clone(), work, then, cx);
    }

    /// The question before the last commit is undone, warning when a remote holds it.
    pub(super) fn undo_dialog(&self, cx: &Context<Self>) -> Option<ConfirmDialog> {
        let repo = self.current().filter(|_| self.undoing)?;
        let words = match repo.pushed {
            true => "et.git.undo_pushed",
            false => "et.git.undo_body",
        };
        let (close, confirm) = (cx.entity(), cx.entity());
        let title = text(cx, "et.git.undo_title", &[]);
        let dialog = ConfirmDialog::new("git-undo", title, text(cx, words, &[]), move |_, cx| {
            close.update(cx, |panel, cx| {
                panel.undoing = false;
                cx.notify();
            })
        });
        let confirmed =
            move |_: &mut Window, cx: &mut App| confirm.update(cx, |panel, cx| panel.undo(cx));
        Some(
            dialog
                .confirm(text(cx, "et.git.undo", &[]))
                .destructive()
                .on_confirm(confirmed),
        )
    }
}
