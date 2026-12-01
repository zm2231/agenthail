use time::OffsetDateTime;

use crate::{App, Screen};

#[derive(PartialEq)]
pub struct Outside {
    sessions: *const Vec<feed::catalog::Session>,
    screen: Screen,
    selected: Option<String>,
    problem: Option<String>,
    status: String,
    activity_missing: bool,
    tabs: feed::tabs::Tabs,
    archived: Option<(String, String, bool, bool, bool)>,
    ready: Vec<String>,
}

pub fn outside(s: &App) -> Outside {
    Outside {
        sessions: std::sync::Arc::as_ptr(&s.sessions),
        screen: s.screen.clone(),
        selected: s.selected.clone(),
        problem: s.link.problem.as_ref().map(|p| p.detail()),
        status: s.status.clone(),
        activity_missing: s.earlier.activity_missing,
        tabs: s.tabs.tabs.clone(),
        archived: s.tabs.archived.as_ref().map(|a| (a.id.clone(), a.title.clone(), a.unarchiving, a.failed, a.unsure)),
        ready: crate::ui::ready::counted(s),
    }
}

pub fn wall(s: &App) -> OffsetDateTime {
    if s.fixtures.is_some() { s.ov.live.read_at().unwrap_or(s.ov.d.now) } else { OffsetDateTime::now_utc() }
}

pub fn deadlines(s: &App) -> Vec<OffsetDateTime> {
    let roots = s.limits.roots.values().flat_map(|r| r.iter().flatten()).flat_map(|r| r.deadlines());
    let meters = s.ov.d.usage.iter().filter_map(|m| m.until.as_deref().and_then(feed::catalog::parse_time));
    s.sessions.iter().flat_map(|x| x.deadlines()).chain(roots).chain(meters).collect()
}

pub fn shown_minute(s: &App) -> Option<OffsetDateTime> {
    s.fixtures.is_none().then(|| feed::wake::minute_of(s.now))
}
