//! Which session a Codex no turn named is on, and whether its folder's last may be another's.

use std::path::{Path, PathBuf};

use gpui::App;

use super::super::super::{Workspace, tabs::Body};
use super::{args::codex_on, job_of};
use crate::{
    agents::{
        Agent,
        ended::{On, sure},
        pair::{same_folder, works_in},
        untold::Untold,
    },
    projects::TabId,
    sessions::Job,
};

/// Whether one of the folders `others` is `own`; none is home.
fn among(own: &Path, others: impl IntoIterator<Item = Option<PathBuf>>) -> bool {
    others
        .into_iter()
        .filter_map(|other| other.or_else(dirs::home_dir))
        .any(|other| same_folder(&other, own))
}

impl Workspace {
    /// The session tab `id`'s Codex, process `group` started with `args`, is on, if it is sure: the one the tab holds, else as its arguments say.
    pub(super) fn codex_on(
        &self,
        id: TabId,
        group: Option<i32>,
        args: &[String],
        cx: &App,
    ) -> Option<On> {
        let session = self.tabs[self.index(id)?].term()?;
        let on = session.codex.clone().map(On::Id).or_else(|| codex_on(args));
        let stray = (session.stray.and_then(|pid| i32::try_from(pid).ok()))
            .is_some_and(|pid| group == Some(pid));
        let own = works_in(args, &session.folder);
        let entered = session.terminal.read(cx).entered();
        sure(
            on,
            stray,
            || self.shared(id, &own, cx),
            || Untold::quiet(session.untold, group, &entered),
        )
    }

    /// Whether Codex's `resume --last` in `own`, where tab `id`'s Codex works, may resume a session not its own: another tab there runs Codex or holds a session of it, asleep and closed ones too.
    fn shared(&self, id: TabId, own: &Path, cx: &App) -> bool {
        let tabs = self.tabs.iter().filter(|tab| tab.id != id);
        let tabs = tabs.flat_map(|tab| match &tab.body {
            Body::Term(other) => {
                let view = other.terminal.read(cx);
                let job = view.job();
                let runs = job_of(view.busy(), job.as_ref()) == Job::Agent(Agent::Codex);
                if other.codex.is_none() && !runs {
                    return Vec::new();
                }
                let args = job.filter(|_| runs).map(|(_, args)| args);
                let now = || works_in(&args.unwrap_or_default(), &other.folder);
                vec![Some(other.agent_folder.clone().unwrap_or_else(now))]
            }
            Body::Asleep(saved) if saved.codex.is_some() => vec![saved.folder.clone()],
            _ => Vec::new(),
        });
        let parked = self.parked.iter().filter(|parked| parked.codex.is_some());
        among(own, tabs.chain(parked.map(|parked| parked.folder.clone())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_codex_in_the_folder_shares_its_last_session() {
        let own = Path::new("/dev/x");
        let at = |folder: &str| Some(PathBuf::from(folder));
        assert!(!among(own, []), "the only tab there");
        assert!(!among(own, [at("/dev/y"), at("/dev")]));
        assert!(among(own, [at("/dev/y"), at("/dev/x")]));
        let home = dirs::home_dir().expect("a home");
        assert!(among(&home, [None]), "one saved at home");
    }
}
