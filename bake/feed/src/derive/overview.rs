use crate::catalog::{Session, State, parse_time};

use super::digest::{Happened, Line};
use super::needs::{Group, Need};
use super::sessions::{blocked, listed_need, live};
use super::world::{Project, World};

pub const DIGEST_ORDER: [Happened; 5] = [Happened::Waiting, Happened::Failed, Happened::Shipped, Happened::Moved, Happened::Said];
pub const DIGEST_CAP: usize = 8;
pub const DECISIONS_CAP: usize = 3;
pub const AGENTS_CAP: usize = 6;
pub const STALE_HOURS: f64 = 24.0;
pub const STALE_CHANGES: usize = 20;
const IDLE_HOURS: f64 = 24.0;

pub struct Capped<'a, T> {
    pub shown: Vec<&'a T>,
    pub hidden: usize,
}

fn capped<T>(all: Vec<&T>, cap: usize, open: bool) -> Capped<'_, T> {
    let keep = if open { all.len() } else { all.len().min(cap) };
    let hidden = all.len() - keep;
    Capped { shown: all.into_iter().take(keep).collect(), hidden }
}

fn group_of(kind: Happened) -> usize {
    DIGEST_ORDER.iter().position(|k| *k == kind).unwrap_or(DIGEST_ORDER.len())
}

pub fn digest_rows(lines: &[Line], open: bool) -> Capped<'_, Line> {
    let mut all: Vec<&Line> = lines.iter().collect();
    all.sort_by(|a, b| group_of(a.kind).cmp(&group_of(b.kind)).then_with(|| at_desc(&a.at, &b.at)));
    capped(all, DIGEST_CAP, open)
}

fn at_desc(a: &str, b: &str) -> std::cmp::Ordering {
    parse_time(b).cmp(&parse_time(a))
}

pub fn your_move<'a>(needs: &'a [Need], project: &str) -> Capped<'a, Need> {
    let mut all: Vec<&Need> = needs.iter().filter(|n| n.project_key == project).collect();
    all.sort_by(|a, b| (a.group != Group::Holding).cmp(&(b.group != Group::Holding)).then_with(|| at_desc(&b.at, &a.at)));
    capped(all, DECISIONS_CAP, false)
}

pub fn changes_since(lines: &[Line], at: &str) -> usize {
    let Some(at) = parse_time(at) else { return lines.len() };
    lines.iter().filter(|l| parse_time(&l.at).is_some_and(|t| t > at)).count()
}

pub fn collapsed(written_hours: f64, changes: usize) -> bool {
    written_hours > STALE_HOURS || changes > STALE_CHANGES
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lead<'a> {
    Live(&'a str),
    Pending { surface: &'a str, note: &'a str },
    None,
}

pub fn lead(p: &Project) -> Lead<'_> {
    match (&p.lead, &p.lead_pending) {
        (Some(id), _) => Lead::Live(id),
        (None, Some((surface, note))) => Lead::Pending { surface, note },
        (None, None) => Lead::None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Standing {
    WaitingOnYou,
    Working,
    WaitingOnOthers,
    Queued,
    Idle,
}

pub fn standing(x: &Session, needs: &[Need], now: time::OffsetDateTime) -> Standing {
    if listed_need(x, needs) || x.state(now) == State::NeedsYou {
        Standing::WaitingOnYou
    } else if live(x, needs) {
        Standing::Working
    } else if blocked(x) || x.display.label.starts_with("Waiting on") {
        Standing::WaitingOnOthers
    } else if x.display.kind == "queued" {
        Standing::Queued
    } else {
        Standing::Idle
    }
}

impl World {
    pub fn agents<'a>(&'a self, project: &Project, needs: &[Need]) -> Vec<(&'a Session, Standing)> {
        let own = project
            .sessions
            .iter()
            .filter(|id| project.lead.as_deref() != Some(id.as_str()))
            .filter_map(|id| self.session(id))
            .map(|x| (x, standing(x, needs, self.now)))
            .filter(|(x, st)| *st != Standing::Idle || self.hours(&x.last_active) < IDLE_HOURS);
        let elsewhere = project
            .lead
            .iter()
            .flat_map(|lead| self.started(lead))
            .filter(|x| !project.sessions.contains(&x.id))
            .map(|x| (x, standing(x, needs, self.now)))
            .filter(|(_, st)| *st != Standing::Idle);
        let mut list: Vec<(&Session, Standing)> = own.chain(elsewhere).collect();
        list.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| at_desc(&a.0.last_active, &b.0.last_active)));
        list
    }

    pub fn has_work(&self, project: &str) -> bool {
        self.works().any(|w| w.project == project)
    }

    pub fn last_shipped(&self, project: &str) -> Option<String> {
        self.works()
            .filter(|w| w.project == project)
            .flat_map(|w| w.timeline.iter().filter(|t| t.kind == "state" && t.state.as_deref() == Some("done")))
            .map(|t| t.at.clone())
            .max_by_key(|at| parse_time(at))
    }
}
