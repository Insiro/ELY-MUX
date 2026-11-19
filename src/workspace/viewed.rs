//! A tab's worktree picked in the sidebar: its panels show it, and its shell stays where it is.

use std::path::PathBuf;

use gpui::Context;

use super::Workspace;
use crate::projects::TabId;

impl Workspace {
    /// Tab `id`'s panels view worktree `pick`, its shell left alone; none follows its shell again.
    pub(super) fn view_tree(&mut self, id: TabId, pick: Option<PathBuf>, cx: &mut Context<Self>) {
        let shown = self.current_id() == Some(id);
        let Some(session) = self.index(id).and_then(|at| self.tabs[at].term_mut()) else {
            return;
        };
        if session.viewed == pick {
            return;
        }
        match &pick {
            Some(path) => log::info!("app: tab {}'s panels view {}", id.0, path.display()),
            None => log::info!("app: tab {}'s panels follow its shell's folder again", id.0),
        }
        session.viewed = pick;
        let folder = session.viewing().to_path_buf();
        if shown {
            self.follow(&folder, cx);
        }
        self.dirty(cx);
        cx.notify();
    }
}
