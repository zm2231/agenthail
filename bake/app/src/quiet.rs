use time::OffsetDateTime;

use crate::App;

#[derive(PartialEq)]
pub struct Outside {
    sessions: *const Vec<feed::catalog::Session>,
    nav: agenthail_ui::nav::Nav,
    problem: Option<String>,
    status: String,
    activity_missing: bool,
    closed: bool,
    ready: Vec<String>,
}

pub fn outside(s: &App) -> Outside {
    Outside {
        sessions: std::sync::Arc::as_ptr(&s.sessions),
        nav: s.nav.clone(),
        problem: s.link.problem.as_ref().map(|p| p.detail()),
        status: s.status.clone(),
        activity_missing: s.earlier.activity_missing,
        closed: s.tabs.closed.is_some(),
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
