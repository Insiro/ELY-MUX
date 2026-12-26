//! A failed restart told, and tried again from how its tab stands then.

use std::path::Path;

use ely_gpui_component::{
    buttons::{Button, ButtonVariant},
    i18n::text,
    overlays::Dialog,
    theme::{ActiveTheme, TextSize},
};
use gpui::{
    AnyElement, App, Context, IntoElement, ParentElement, SharedString, Styled, Window, div,
};

use super::super::super::Workspace;
use super::{Asking, STEP, args::kept, cut, direct, refuse};
use crate::{
    agents::{
        Agent,
        ended::{Again, On},
        procs::agent_at,
    },
    projects::TabId,
};

/// `agent`'s own arguments in `job`'s.
pub(super) fn own(agent: Agent, job: Option<&(i32, Vec<String>)>) -> &[String] {
    let args = job.map_or(&[][..], |(_, args)| args);
    agent_at(args, agent).map_or(&[], |at| &args[at..])
}

/// What a first try carries: the agent `job` runs, or `agent` at its prompt, its flags and the session it is `on`, its shell in `folder`.
pub(super) fn first(
    agent: Agent,
    on: Option<On>,
    folder: &Path,
    job: Option<&(i32, Vec<String>)>,
) -> Again {
    Again {
        agent,
        on,
        kept: kept(own(agent, job), cut(agent)),
        group: job.map(|(group, _)| *group),
        folder: folder.to_path_buf(),
    }
}

impl Workspace {
    /// Marks tab `id` restarting or done.
    pub(super) fn restarting(&mut self, id: TabId, on: bool) {
        if let Some(session) = self.index(id).and_then(|at| self.tabs[at].term_mut()) {
            session.restarting = on;
        }
    }

    /// Keeps `again` for tab `id`'s next try, or none once its line was typed.
    pub(super) fn keep(&mut self, id: TabId, again: Option<Again>) {
        if let Some(session) = self.index(id).and_then(|at| self.tabs[at].term_mut()) {
            session.again = again;
        }
    }

    /// Tab `id`'s restart ends for `why`, told with another try.
    pub(super) fn failed(&mut self, id: TabId, why: anyhow::Error, cx: &mut Context<Self>) {
        log::error!("app: tab {}'s restart failed: {why:#}", id.0);
        self.restarting(id, false);
        let why = SharedString::from(format!("{why:#}"));
        cx.spawn(async move |this, cx| {
            // A question already open keeps its place; this one waits for it.
            while let Ok(false) = this.update(cx, |this, cx| this.told(id, &why, cx)) {
                cx.background_executor().timer(STEP).await;
            }
        })
        .detach();
    }

    /// Shows why tab `id`'s restart failed, unless it went on meanwhile; false while another question is open.
    fn told(&mut self, id: TabId, why: &SharedString, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.index(id).and_then(|at| self.tabs[at].term()) else {
            log::info!(
                "app: tab {} closed before its failed restart was told",
                id.0
            );
            return true;
        };
        if session.restarting || !(direct(session) || session.again.is_some()) {
            return true;
        }
        if self.asking.is_some() {
            return false;
        }
        let why = why.clone();
        self.asking = Some(Asking::RestartFailed { id, why });
        cx.notify();
        true
    }

    /// Tries tab `id`'s failed restart again; one whose tab closed does nothing, and one another agent took the tab from, or whose session went, is refused.
    pub(in crate::workspace) fn retry(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.index(id).and_then(|at| self.tabs[at].term_mut()) else {
            return log::info!("app: tab {} closed before its next try", id.0);
        };
        let job = session.terminal.read(cx).job();
        let stands = (session.again.as_ref())
            .is_some_and(|again| again.next(job.as_ref(), &session.folder).is_some());
        if !direct(session) && !stands {
            log::warn!(
                "app: tab {} no longer stands as its restart failed; it is forgotten",
                id.0
            );
            session.again = None;
            let key = match job {
                Some(_) => "et.claude.restart_other",
                None => "et.claude.restart_none",
            };
            return refuse(key, window, cx);
        }
        self.restart(id, window, cx);
    }

    /// Tells `why` tab `id`'s restart failed, on as many lines as it takes.
    pub(in crate::workspace) fn failed_dialog(
        &self,
        id: TabId,
        why: &SharedString,
        closed: impl Fn(&mut Window, &mut App) + 'static,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let why = div()
            .text_size(theme.text_size(TextSize::Sm))
            .text_color(theme.colors.fg_muted)
            .child(why.clone());
        let title = text(cx, "et.claude.restart_failed", &[]);
        let (dismiss, again) = (
            text(cx, "et.files.dismiss", &[]),
            text(cx, "et.claude.restart_again", &[]),
        );
        let submit = cx.entity();
        Dialog::new("restart-failed", title, closed)
            .child(why)
            .action(move |close| {
                Button::new("restart-failed-close", dismiss)
                    .variant(ButtonVariant::Ghost)
                    .on_click(move |_, window, cx| close(window, cx))
            })
            .action(move |close| {
                Button::new("restart-failed-again", again)
                    .variant(ButtonVariant::Primary)
                    .on_click(move |_, window, cx| {
                        close(window, cx);
                        submit.update(cx, |this, cx| this.retry(id, window, cx));
                    })
            })
            .into_any_element()
    }
}
