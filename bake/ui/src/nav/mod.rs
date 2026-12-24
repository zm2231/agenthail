mod facts;
mod link;
mod step;

pub use facts::{Facts, ProjectFacts};
pub use feed::derive::WorkKey;
pub use link::Link;
pub use rune::machine::{Attempt, Effects, Seq};
pub use step::{LINK_WAIT, step};

pub type ProjectKey = String;
/// A session id as the catalog lists it, host-qualified for a session on a paired computer.
pub type SessionRef = String;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SlotId {
    pub host: String,
    pub ext: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub status: Option<String>,
    pub surface: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Home,
    Project { key: ProjectKey, view: ProjectView },
    Session { id: SessionRef },
    Work { key: WorkKey },
    Sessions { filter: Filter, project: Option<ProjectKey> },
    Apps,
    Page { slot: SlotId },
    NewSession { project: Option<ProjectKey> },
}

/// The pages of a project. Its lead's chat is not one of them: that is `Route::Session` for the lead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectView {
    Overview,
    Decisions,
    Work,
    Page(SlotId),
}

impl Route {
    pub fn project(key: impl Into<ProjectKey>) -> Route {
        Route::Project { key: key.into(), view: ProjectView::Overview }
    }

    pub fn session(id: impl Into<SessionRef>) -> Route {
        Route::Session { id: id.into() }
    }

    /// The chat the route's composer writes to: the session itself, or on a project's Overview its live lead.
    pub fn composer_target(&self, facts: &Facts) -> Option<SessionRef> {
        match self {
            Route::Session { id } => Some(id.clone()),
            Route::Project { key, view: ProjectView::Overview } => facts.lead(key).cloned(),
            _ => None,
        }
    }

    pub fn page(&self) -> Option<&SlotId> {
        match self {
            Route::Page { slot } | Route::Project { view: ProjectView::Page(slot), .. } => Some(slot),
            _ => None,
        }
    }

    fn rekey(&mut self, from: &str, to: &str) {
        if let Route::Session { id } = self
            && id == from
        {
            *id = to.to_string();
        }
    }

    fn move_ledger(&mut self, from: &str, to: &str) {
        if let Route::Work { key } = self
            && key.ledger == from
        {
            *key = WorkKey::new(to, &key.id);
        }
    }
}

/// A session panel tab a link can open with its chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Decisions,
}

/// A link target that needs the catalog before it is a route.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Want {
    Lead { project: ProjectKey },
    Session { reference: String, panel: Option<Panel> },
}

impl Want {
    fn rekey(&mut self, from: &str, to: &str) {
        if let Want::Session { reference, .. } = self
            && reference == from
        {
            *reference = to.to_string();
        }
    }

    /// The route a `Gone` page names when the want can't be met.
    pub fn route(&self) -> Route {
        match self {
            Want::Lead { project } => Route::project(project.clone()),
            Want::Session { reference, .. } => Route::session(reference.clone()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoneWhy {
    ProjectMissing,
    ProjectArchived,
    SessionRemoved,
    SlotMissing,
    NoLead,
    NotFound,
}

impl GoneWhy {
    /// Whether the route's own subject is missing, so the route comes back when the subject does.
    fn of_subject(self) -> bool {
        matches!(self, GoneWhy::ProjectMissing | GoneWhy::ProjectArchived | GoneWhy::SessionRemoved | GoneWhy::SlotMissing)
    }
}

/// What a tab is doing. Each variant carries only data valid in it.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Showing { route: Route, back: Vec<Route>, fwd: Vec<Route> },
    /// A link whose target isn't in the catalog yet.
    Resolving { want: Want, attempt: Attempt, due: f64, back: Vec<Route>, fwd: Vec<Route> },
    /// A route whose subject vanished or never existed.
    Gone { route: Route, why: GoneWhy, back: Vec<Route>, fwd: Vec<Route> },
}

impl State {
    pub fn showing(route: Route) -> State {
        State::Showing { route, back: Vec::new(), fwd: Vec::new() }
    }

    /// The route on screen, when the tab is showing one.
    pub fn route(&self) -> Option<&Route> {
        match self {
            State::Showing { route, .. } => Some(route),
            _ => None,
        }
    }

    pub fn back(&self) -> &[Route] {
        match self {
            State::Showing { back, .. } | State::Resolving { back, .. } | State::Gone { back, .. } => back,
        }
    }

    pub fn fwd(&self) -> &[Route] {
        match self {
            State::Showing { fwd, .. } | State::Resolving { fwd, .. } | State::Gone { fwd, .. } => fwd,
        }
    }

    pub fn can_back(&self, facts: &Facts) -> bool {
        self.back().iter().any(|r| facts.gone(r).is_none())
    }

    pub fn can_forward(&self, facts: &Facts) -> bool {
        self.fwd().iter().any(|r| facts.gone(r).is_none())
    }
}

/// Every tab's navigation. The desktop keeps one per window with a tab each; the phone keeps one per bottom tab.
#[derive(Clone, Debug, PartialEq)]
pub struct Nav {
    tabs: Vec<State>,
    ids: Vec<TabId>,
    next_id: TabId,
    active: usize,
    seq: Seq,
}

pub type TabId = u64;

impl Nav {
    pub fn new(route: Route) -> Nav {
        Nav::restore(vec![route], 0)
    }

    pub fn restore(routes: Vec<Route>, active: usize) -> Nav {
        let mut routes = routes;
        if routes.is_empty() {
            routes.push(Route::Home);
        }
        let n = routes.len() as TabId;
        Nav { active: active.min(routes.len() - 1), tabs: routes.into_iter().map(State::showing).collect(), ids: (0..n).collect(), next_id: n, seq: Seq::new() }
    }

    pub fn tabs(&self) -> &[State] {
        &self.tabs
    }

    pub fn ids(&self) -> &[TabId] {
        &self.ids
    }

    pub fn index_of(&self, id: TabId) -> Option<usize> {
        self.ids.iter().position(|x| *x == id)
    }

    /// One tab on its own, with its way back.
    pub fn of(tab: State) -> Nav {
        Nav { active: 0, tabs: vec![tab], ids: vec![0], next_id: 1, seq: Seq::new() }
    }

    /// Takes a tab out to go in another set. Home takes the place of the only one.
    pub fn take(&mut self, id: TabId) -> Option<State> {
        let i = self.index_of(id)?;
        self.ids.remove(i);
        let taken = self.tabs.remove(i);
        if self.tabs.is_empty() {
            self.tabs.push(State::showing(Route::Home));
            let id = self.push_id();
            self.ids.push(id);
        }
        if i < self.active || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        Some(taken)
    }

    /// Adds a tab taken from another set and shows it.
    pub fn put(&mut self, tab: State) {
        let id = self.push_id();
        self.tabs.push(tab);
        self.ids.push(id);
        self.active = self.tabs.len() - 1;
    }

    fn push_id(&mut self) -> TabId {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn active(&self) -> usize {
        self.active
    }

    pub fn state(&self) -> &State {
        &self.tabs[self.active]
    }

    pub fn route(&self) -> Option<&Route> {
        self.state().route()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Go(Route),
    /// The active tab moves on without remembering where it was, as when a form turns into what it made.
    Replace(Route),
    /// A project's row in the sidebar or the phone's project list.
    ProjectRow(ProjectKey),
    Back,
    Forward,
    NewTab(Route),
    /// A tab beside the active one that opens without taking focus.
    OpenBehind(Route),
    CloseTab(usize),
    ActivateTab(usize),
    MoveTab(usize, usize),
    Link { link: Link, now: f64 },
    Rekeyed { from: SessionRef, to: SessionRef },
    LedgerMoved { from: String, to: String },
    /// The catalog `Facts` changed: links may resolve and routes may vanish or come back.
    Catalog,
    Due { attempt: Attempt, now: f64 },
    /// What a tab waited for opened in another tab, so it goes back to what it showed before.
    Abandon { attempt: Attempt },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Leave(Route),
    Arrive(Route),
    SwitchComposer { from: Option<SessionRef>, to: Option<SessionRef> },
    MountPage(SlotId),
    UnmountPage(SlotId),
    SelectPanel { session: SessionRef, panel: Panel },
    Resolve(Want),
    WakeAt(f64),
    Persist,
}

#[cfg(test)]
#[path = "step_tests.rs"]
mod step_tests;

#[cfg(test)]
#[path = "link_tests.rs"]
mod link_tests;
