use time::OffsetDateTime;

use crate::App;

#[derive(PartialEq)]
pub struct Outside {
    sessions: *const Vec<feed::catalog::Session>,
    navs: Vec<agenthail_ui::nav::Nav>,
    problem: Option<String>,
    status: String,
    activity_missing: bool,
    closed: Vec<bool>,
    ready: Vec<String>,
}

pub fn outside(s: &App) -> Outside {
    Outside {
        sessions: std::sync::Arc::as_ptr(&s.sessions),
        navs: s.chats.iter().map(|p| p.nav.clone()).collect(),
        problem: s.link.problem.as_ref().map(|p| p.detail()),
        status: s.status.clone(),
        activity_missing: s.earlier.activity_missing,
        closed: s.chats.iter().map(|p| p.strip.closed.is_some()).collect(),
        ready: crate::ui::ready::counted(s),
    }
}

pub fn wall(s: &App) -> OffsetDateTime {
    if s.fixtures.is_some() { s.ov.live.read_at().unwrap_or(s.ov.d.now) } else { OffsetDateTime::now_utc() }
}

pub fn deadlines(s: &App) -> Vec<OffsetDateTime> {
    let meters = s.ov.d.usage.iter().filter_map(|m| m.until.as_deref().and_then(feed::catalog::parse_time));
    s.sessions.iter().flat_map(|x| x.deadlines()).chain(meters).collect()
}

pub fn shown_minute(s: &App) -> Option<OffsetDateTime> {
    s.fixtures.is_none().then(|| feed::wake::minute_of(s.now))
}

/// Now, as the looked-at times are saved.
pub fn stamp(s: &App) -> Option<String> {
    wall(s).format(&time::format_description::well_known::Rfc3339).ok()
}
