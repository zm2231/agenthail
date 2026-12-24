use std::collections::{HashMap, HashSet};

use super::{GoneWhy, ProjectKey, ProjectView, Route, SessionRef, SlotId, Want};

/// What navigation reads from the catalog: a snapshot the shell rebuilds when the catalog changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    /// The catalog has loaded at least once, so a project or page missing from it is really missing.
    pub listed: bool,
    pub projects: HashMap<ProjectKey, ProjectFacts>,
    /// Listed sessions by id, with their alias. A session missing here may simply be unlisted.
    pub sessions: HashMap<SessionRef, Option<String>>,
    /// Sessions the daemon reported removed.
    pub removed: HashSet<SessionRef>,
    /// Extension slots, once the hosts' extensions have been listed.
    pub slots: Option<HashSet<SlotId>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectFacts {
    pub archived: bool,
    /// The live lead. A pending lead is not one yet.
    pub lead: Option<SessionRef>,
}

pub(super) enum Resolution {
    Landed(Route),
    Missing(Route, GoneWhy),
    Pending,
}

impl Facts {
    /// The page a link opens, when it's known already.
    pub fn landing(&self, link: &super::Link) -> Option<Route> {
        let want = match link {
            super::Link::Route(route) => return Some(route.clone()),
            super::Link::Lead(project) => Want::Lead { project: project.clone() },
            super::Link::Session { reference, panel } => Want::Session { reference: reference.clone(), panel: *panel },
        };
        match self.resolve(&want) {
            Resolution::Landed(route) => Some(route),
            Resolution::Missing(..) | Resolution::Pending => None,
        }
    }

    pub fn lead(&self, project: &str) -> Option<&SessionRef> {
        self.projects.get(project)?.lead.as_ref()
    }

    /// Why the route's subject is gone, if the catalog says it is.
    pub fn gone(&self, route: &Route) -> Option<GoneWhy> {
        if let Some(id) = route.session_id() {
            return self.removed.contains(id).then_some(GoneWhy::SessionRemoved);
        }
        route.project_key().and_then(|key| self.project_gone(key)).or_else(|| self.slot_gone(&route.page()?))
    }

    /// The chat the route's composer writes to: the session itself, or on a project's Overview its live lead.
    pub fn composer(&self, route: &Route) -> Option<SessionRef> {
        match route.view() {
            Some(ProjectView::Overview) => self.lead(route.project_key()?).cloned(),
            _ => route.session_id().map(str::to_string),
        }
    }

    fn project_gone(&self, key: &str) -> Option<GoneWhy> {
        if !self.listed {
            return None;
        }
        match self.projects.get(key) {
            None => Some(GoneWhy::ProjectMissing),
            Some(p) if p.archived => Some(GoneWhy::ProjectArchived),
            Some(_) => None,
        }
    }

    fn slot_gone(&self, slot: &SlotId) -> Option<GoneWhy> {
        self.slots.as_ref().is_some_and(|slots| !slots.contains(slot)).then_some(GoneWhy::SlotMissing)
    }

    /// The session a link names, by id or by alias with or without its `@`.
    pub fn session(&self, reference: &str) -> Option<&SessionRef> {
        if let Some((id, _)) = self.sessions.get_key_value(reference) {
            return Some(id);
        }
        let bare = reference.strip_prefix('@').unwrap_or(reference);
        self.sessions.iter().find(|(_, alias)| alias.as_deref().is_some_and(|a| !a.is_empty() && a == bare)).map(|(id, _)| id)
    }

    pub(super) fn resolve(&self, want: &Want) -> Resolution {
        match want {
            Want::Lead { project } => {
                if let Some(why) = self.project_gone(project) {
                    return Resolution::Missing(want.route(), why);
                }
                match self.projects.get(project) {
                    Some(ProjectFacts { lead: Some(lead), .. }) => Resolution::Landed(Route::session(lead.clone())),
                    Some(_) => Resolution::Missing(want.route(), GoneWhy::NoLead),
                    None => Resolution::Pending,
                }
            }
            Want::Session { reference, .. } => match self.session(reference) {
                Some(id) => Resolution::Landed(Route::session(id.clone())),
                None if self.removed.contains(reference) => Resolution::Missing(want.route(), GoneWhy::SessionRemoved),
                None => Resolution::Pending,
            },
        }
    }
}
