//! Which session a Codex no turn named is on, and whether its folder's last may be another's.

use std::path::{Path, PathBuf};

use gpui::App;

use super::super::super::{Workspace, tabs::Body};
use super::{held, job_of};
use crate::{
    agents::{
        Agent,
        ended::{Again, Try},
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
    /// `again` on the session its tab `id` holds by now, else the one it kept, if that is sure as the next try starts `from`; an Enter at the prompt its agent left tells nothing.
    pub(super) fn settled(&self, id: TabId, again: Again, from: Try, cx: &App) -> Again {
        let Some(session) = self.index(id).and_then(|at| self.tabs[at].term()) else {
            return again;
        };
        let (agent, group) = (again.agent, again.group);
        let own = works_in(&again.kept, &again.folder);
        let entered = match from {
            Try::End(_) => session.terminal.read(cx).entered(),
            Try::Look => Vec::new(),
        };
        again.known(
            held(session, agent),
            session.stray,
            || agent == Agent::Codex && self.shared(id, &own, cx),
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
