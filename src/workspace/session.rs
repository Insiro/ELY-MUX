use std::path::PathBuf;

use gpui::{App, AppContext, Context, Window};

use super::{
    Body, Tab, Workspace,
    claude::{ready, watch_claude},
    folder::said,
    projects::notice,
};
use crate::{
    projects::{
        Home, TabId,
        claude::{self, Mode},
    },
    sessions::Session,
    settings::{SettingsStore, StartIn},
    term::{
        Events, Launch, Pty, TerminalView, config,
        shell::{ShellIntegration, Start, folder_or_home, launch, shell_or_default},
        spawn,
    },
};

/// Why a new session runs another shell or folder than the settings name, each under its title's key.
pub(super) type Gone = Vec<(&'static str, anyhow::Error)>;

/// The Shell setting's program, or the default shell's empty one, with why in `gone`, where it names none.
pub(super) fn set_shell(gone: &mut Gone, cx: &App) -> String {
    let (shell, why) = shell_or_default(&SettingsStore::get(cx).shell);
    gone.extend(why.map(|why| ("et.start.shell_gone", why)));
    shell.to_string()
}

impl Workspace {
    /// A tab of the set shell in the selected home, where Start in says.
    pub(super) fn new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.new_tab(window, cx) {
            said(vec![("et.session.failed", error)], window, cx);
        }
    }

    /// `new_session`, its failure given back; a project folder the user was told is missing opens nothing.
    pub(super) fn new_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let mut gone = Gone::new();
        let Some(start) = self.start_in(&mut gone, window, cx) else {
            return Ok(());
        };
        let shell = set_shell(&mut gone, cx);
        let place = (self.selected.clone(), None);
        let opened = self.open((&shell, Vec::new()), start, place, None, window, cx);
        said(gone, window, cx);
        opened
    }

    /// A profile's session: `shell` with `args`, in `folder` or where Start in says.
    pub fn profile(
        &mut self,
        (shell, args): (String, Vec<String>),
        folder: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut gone = Gone::new();
        let start = match folder {
            Some(folder) => Start::In(folder),
            None => match self.start_in(&mut gone, window, cx) {
                Some(start) => start,
                None => return,
            },
        };
        log::info!("app: a profile opens {shell} with {} arguments", args.len());
        let place = (self.selected.clone(), None);
        if let Err(error) = self.open((&shell, args), start, place, None, window, cx) {
            gone.push(("et.profile.failed", error));
        }
        said(gone, window, cx);
    }

    /// Where a new session starts: a project's home in its folder, an extension's at home, Others where Start in says; none, told, when a project's folder is gone, and home, with why in `gone`, when Start in's is.
    pub(super) fn start_in(
        &self,
        gone: &mut Gone,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Start> {
        if let Home::Ext(_) = &self.selected {
            return Some(Start::Home);
        }
        if let Home::Tree { path, .. } = &self.selected {
            if path.is_dir() {
                return Some(Start::In(path.clone()));
            }
            let error = anyhow::anyhow!("{} is not a folder", path.display());
            notice("et.projects.folder_missing", error, window, cx);
            return None;
        }
        let settings = SettingsStore::get(cx);
        match settings.start_in {
            StartIn::Home => Some(Start::Home),
            StartIn::Session => Some(
                self.current()
                    .and_then(Tab::folder)
                    .map_or(Start::Home, |folder| Start::In(folder.to_path_buf())),
            ),
            StartIn::Folder => {
                let (start, why) = folder_or_home(&settings.start_folder);
                gone.extend(why.map(|why| ("et.start.folder_gone", why)));
                Some(start)
            }
        }
    }

    /// Tab `id` again: the shell it runs, in the folder it last reported, right after it.
    pub fn duplicate(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.index(id).map(|index| &self.tabs[index]);
        let Some((session, home)) = tab.and_then(|tab| Some((tab.term()?, tab.home.clone())))
        else {
            log::error!("app: there is no terminal tab {} to duplicate", id.0);
            return;
        };
        let (shell, args, folder) = (
            session.shell.clone(),
            session.args.clone(),
            session.folder.clone(),
        );
        // An agent's tab's duplicate starts a session of its own.
        let claude = match (&session.claude, &session.codex) {
            (Some(_), _) => Some((claude::new_id(), Mode::New)),
            (None, Some(_)) => Some((String::new(), Mode::CodexNew)),
            (None, None) => None,
        };
        log::info!("app: tab {} duplicates into {}", id.0, folder.display());
        let place = (home, Some(id));
        let failed = match &claude {
            Some((_, Mode::CodexNew)) => "et.codex.failed",
            _ => "et.claude.failed",
        };
        let (program, asked) = ((shell.as_str(), args), claude.is_some());
        match self.open(program, Start::In(folder), place, claude, window, cx) {
            Err(error) if asked => notice(failed, error, window, cx),
            Err(error) => log::error!("app: no duplicate tab: {error:#}"),
            Ok(()) => {}
        }
    }

    /// The shown tab's shell in `folder`, in the home that holds it, or the shown extension's, after the shown tab when it is that home's; the set shell while no tab shows.
    pub fn here(
        &mut self,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let mut gone = Gone::new();
        let (shell, args) = match self.current().and_then(|tab| tab.term()) {
            Some(session) => (session.shell.clone(), session.args.clone()),
            None => (set_shell(&mut gone, cx), Vec::new()),
        };
        said(gone, window, cx);
        let home = self.home_for(&folder);
        log::info!("app: tab here {} in {home:?}", folder.display());
        let after = (home == self.selected).then(|| self.current_id()).flatten();
        let program = (shell.as_str(), args);
        self.open(program, Start::In(folder), (home, after), None, window, cx)
    }

    /// Shows a `shell` tab with `args` from `start` in `home`, after tab `after` or last, running `claude` if given; the home changes only once it started.
    pub(super) fn open(
        &mut self,
        program: (&str, Vec<String>),
        start: Start,
        place: (Home, Option<TabId>),
        claude: Option<(String, Mode)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let id = self.begin(program, start, place, claude, window, cx)?;
        self.show(id, window, cx);
        Ok(())
    }

    /// A `shell` tab with `args` from `start` in `home`, after tab `after` or last, running `claude` if given, not shown.
    pub(super) fn begin(
        &mut self,
        (shell, args): (&str, Vec<String>),
        start: Start,
        (home, after): (Home, Option<TabId>),
        claude: Option<(String, Mode)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<TabId> {
        // A saved home's tabs come before this one, asleep.
        if self.dormant.contains_key(&home) {
            self.wake(&home, window, cx);
        }
        let session = self.session((shell, args), start, &home, claude, window, cx)?;
        let id = self.add(session, home, cx);
        if let Some(at) = after.and_then(|after| self.index(after)) {
            let tab = self.tabs.pop().expect("the tab just added");
            self.tabs.insert(at + 1, tab);
        }
        self.dirty(cx);
        Ok(id)
    }

    /// A session of `shell` with `args` from `start`, for a tab of `home`, running `claude` if given, in no tab yet.
    pub(super) fn session(
        &self,
        (shell, args): (&str, Vec<String>),
        start: Start,
        home: &Home,
        claude: Option<(String, Mode)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<Session> {
        let settings = SettingsStore::get(cx);
        let started = match &start {
            Start::Home => None,
            Start::In(folder) => Some(folder.clone()),
        };
        let mut launch = launch(shell, &args, start, &cx.global::<ShellIntegration>().0)?;
        crate::agents::pane(&mut launch, cx);
        crate::notes::agents::env(&mut launch, super::panels::tree_root(home).as_deref())?;
        let hearing = match &claude {
            Some((id, mode)) => Some(ready(&mut launch, id, *mode, &settings.claude_prelude, cx)?),
            None => None,
        };
        let (pty, events) = spawn(&launch, (80, 24), (8, 16), config(settings))?;
        let mut session = Self::hold(pty, events, launch, (args, started), window, cx);
        if let (Some((claude, mode)), Some(hearing)) = (claude, hearing) {
            watch_claude(&mut session, claude, mode, hearing, cx);
        }
        Ok(session)
    }

    /// The next tab's id.
    pub(super) fn mint(&mut self) -> TabId {
        let id = TabId(self.next_tab);
        self.next_tab += 1;
        id
    }

    /// A tab of `session` in `home`, last in the list.
    pub(super) fn add(&mut self, session: Session, home: Home, cx: &App) -> TabId {
        let id = self.mint();
        session.opens(id, &home, cx);
        self.tabs.push(Tab {
            id,
            home,
            body: Body::Term(Box::new(session)),
        });
        id
    }

    /// The session of `pty`, its terminal heard, out of view.
    pub(super) fn hold(
        pty: Pty,
        events: Events,
        launch: Launch,
        (args, start): (Vec<String>, Option<PathBuf>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Session {
        let terminal = cx.new(|cx| TerminalView::new(pty, events, window, cx));
        // WSL started at its own home stands where Windows' home is not; its OSC 7 says where.
        let wsl_home = (launch.program.as_ref())
            .is_some_and(|(_, args)| args.windows(2).any(|pair| pair == ["--cd", "~"]));
        if !wsl_home {
            terminal.update(cx, |view, _| view.set_folder(launch.cwd.clone()));
        }
        let id = terminal.entity_id();
        let events = cx.subscribe_in(&terminal, window, move |this, _, event, window, cx| {
            this.session_event(id, event, window, cx)
        });
        let shell = launch
            .program
            .as_ref()
            .map_or_else(String::new, |(program, _)| program.clone());
        let pane = launch
            .env
            .iter()
            .find(|(name, _)| name == crate::agents::PANE);
        let pane = pane.map(|(_, pane)| pane.clone()).unwrap_or_default();
        Session {
            terminal,
            title: String::new(),
            name: String::new(),
            folder: launch.cwd,
            viewed: None,
            start,
            claude: None,
            codex: None,
            pane,
            hooked: Default::default(),
            source: Default::default(),
            restored: None,
            agent_folder: None,
            watch: crate::projects::claude::Watch::Off,
            keyed: false,
            shell,
            args,
            reports: launch.reports,
            integrated: launch.reports,
            bell: false,
            waiting: false,
            look: None,
            stray: None,
            untold: None,
            restarting: false,
            again: None,
            job: Default::default(),
            _events: events,
        }
    }
}
