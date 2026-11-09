//! What a window shows of usage, and the watch that keeps it read while shown.

use gpui::{App, AppContext, Context, Entity, Subscription};

use super::Workspace;
use crate::{
    settings::SettingsStore,
    usage::{Usage, Watch, view::UsageView},
};

/// The window's watch: the projects column's summary, whose popup holds the Usage view.
pub(super) struct Shown {
    pub(super) view: Entity<UsageView>,
    summary: Option<Watch>,
    _usage: Subscription,
}

impl Shown {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        let usage = Usage::entity(cx);
        // Only the summary draws in the workspace itself.
        let observed = cx.observe(&usage, |this, _, cx| {
            if this.usage.summary.is_some() {
                cx.notify();
            }
        });
        Self {
            view: cx.new(UsageView::new),
            summary: None,
            _usage: observed,
        }
    }

    /// Holds a watch while the summary shows; its popup opens only from it.
    pub(super) fn follow(&mut self, cx: &App) {
        let settings = SettingsStore::get(cx);
        let summary = settings.show_sessions && settings.usage_summary;
        if summary != self.summary.is_some() {
            self.summary = summary.then(|| Usage::watch(cx));
        }
    }
}
