//! A page's address: the kind of page and what it shows. It's the same as its link, so a new kind of page needs nothing
//! here. The names below are for the pages that come with the app, for others to link to them.
use std::borrow::Cow;

use super::{ProjectKey, SlotId, WorkKey};

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Route {
    kind: Cow<'static, str>,
    parts: Vec<String>,
}

impl std::fmt::Debug for Route {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}{:?}", self.kind, self.parts)
    }
}

/// The pages of a project. Its lead's chat is not one of them: that is the lead's own page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectView {
    Overview,
    Decisions,
    Work,
    Page(SlotId),
}

pub const HOME: &str = "home";
pub const PROJECT: &str = "project";
pub const SESSION: &str = "session";
pub const WORK: &str = "work";
pub const CHATS: &str = "chats";
pub const APPS: &str = "apps";
pub const PAGE: &str = "page";
pub const NEW: &str = "new";
pub const CHANGES: &str = "changes";
pub const OVERVIEW: &str = "overview";
pub const DECISIONS: &str = "decisions";
pub const VIEW: &str = "view";

/// The pages that start with the chat they're about, so they follow it to a new id.
const OF_A_CHAT: [&str; 5] = [SESSION, CHANGES, VIEW, OVERVIEW, DECISIONS];

impl Route {
    pub fn at(kind: impl Into<Cow<'static, str>>, parts: Vec<String>) -> Route {
        Route { kind: kind.into(), parts }
    }

    pub fn kind(&self) -> &str {
        &self.kind
    }

    pub fn parts(&self) -> &[String] {
        &self.parts
    }

    pub fn is(&self, kind: &str) -> bool {
        self.kind == kind
    }

    pub fn home() -> Route {
        Route::at(HOME, Vec::new())
    }

    pub fn apps() -> Route {
        Route::at(APPS, Vec::new())
    }

    pub fn chats() -> Route {
        Route::at(CHATS, Vec::new())
    }

    pub fn new_chat(project: Option<ProjectKey>) -> Route {
        Route::at(NEW, project.into_iter().collect())
    }

    pub fn session(id: impl Into<String>) -> Route {
        Route::at(SESSION, vec![id.into()])
    }

    /// What a chat edited.
    pub fn changes(chat: impl Into<String>) -> Route {
        Route::at(CHANGES, vec![chat.into()])
    }

    /// A web view a chat's agent made, by its name there.
    pub fn chat_view(chat: impl Into<String>, name: impl Into<String>) -> Route {
        Route::at(VIEW, vec![chat.into(), name.into()])
    }

    /// What a chat is and does.
    pub fn overview(chat: impl Into<String>) -> Route {
        Route::at(OVERVIEW, vec![chat.into()])
    }

    /// What a chat waits on.
    pub fn decisions(chat: impl Into<String>) -> Route {
        Route::at(DECISIONS, vec![chat.into()])
    }

    pub fn work(key: WorkKey) -> Route {
        Route::at(WORK, vec![key.ledger, key.id])
    }

    pub fn app_page(slot: SlotId) -> Route {
        Route::at(PAGE, vec![slot.host, slot.ext, slot.name])
    }

    pub fn project(key: impl Into<ProjectKey>) -> Route {
        Route::project_view(key, ProjectView::Overview)
    }

    pub fn project_view(key: impl Into<ProjectKey>, view: ProjectView) -> Route {
        let mut parts = vec![key.into()];
        match view {
            ProjectView::Overview => {}
            ProjectView::Decisions => parts.push("decisions".into()),
            ProjectView::Work => parts.push("work".into()),
            ProjectView::Page(slot) => parts.extend(["page".into(), slot.host, slot.ext, slot.name]),
        }
        Route::at(PROJECT, parts)
    }

    pub fn session_id(&self) -> Option<&str> {
        self.first(SESSION)
    }

    /// The chat it's about: its own page, or one that shows a part of it.
    pub fn chat(&self) -> Option<&str> {
        OF_A_CHAT.iter().find_map(|kind| self.first(kind))
    }

    pub fn project_key(&self) -> Option<&str> {
        self.first(PROJECT)
    }

    pub fn view(&self) -> Option<ProjectView> {
        self.project_key()?;
        Some(match &self.parts[1..] {
            [] => ProjectView::Overview,
            [view] if view == "decisions" => ProjectView::Decisions,
            [view] if view == "work" => ProjectView::Work,
            [page, host, ext, name] if page == "page" => ProjectView::Page(SlotId { host: host.clone(), ext: ext.clone(), name: name.clone() }),
            _ => return None,
        })
    }

    pub fn work_key(&self) -> Option<WorkKey> {
        match &self.parts[..] {
            [ledger, id] if self.is(WORK) => Some(WorkKey { ledger: ledger.clone(), id: id.clone() }),
            _ => None,
        }
    }

    /// The project a new chat starts in.
    pub fn new_chat_project(&self) -> Option<&str> {
        self.first(NEW)
    }

    /// The app page it shows, on its own or in a project.
    pub fn page(&self) -> Option<SlotId> {
        match &self.parts[..] {
            [host, ext, name] if self.is(PAGE) => Some(SlotId { host: host.clone(), ext: ext.clone(), name: name.clone() }),
            _ => match self.view()? {
                ProjectView::Page(slot) => Some(slot),
                _ => None,
            },
        }
    }

    fn first(&self, kind: &str) -> Option<&str> {
        self.parts.first().filter(|_| self.is(kind)).map(String::as_str)
    }

    pub fn rekey(&mut self, from: &str, to: &str) {
        if self.chat() == Some(from) {
            self.parts[0] = to.to_string();
        }
    }

    pub(super) fn move_ledger(&mut self, from: &str, to: &str) {
        if self.is(WORK) && self.parts.first().is_some_and(|ledger| ledger == from) {
            self.parts[0] = to.to_string();
        }
    }
}
