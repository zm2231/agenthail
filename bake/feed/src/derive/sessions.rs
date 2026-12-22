use std::cmp::Reverse;
use std::collections::HashSet;

use crate::catalog::Session;

use super::needs::{Need, Target};
use super::world::{Project, World};

pub const FILTERS: [&str; 5] = ["All", "Working", "Needs you", "Idle", "Archived"];
pub const ARCHIVED: usize = 4;
const CREW_HOURS: f64 = 24.0;

pub fn busy(x: &Session) -> bool {
    x.status == "busy" || matches!(x.display.kind.as_str(), "working" | "finishing" | "starting")
}

pub fn blocked(x: &Session) -> bool {
    x.waits_on_person() || x.display.kind == "waiting" || x.turn_state.as_ref().is_some_and(|t| t.state == "waiting_person")
}

pub fn moving(x: &Session) -> bool {
    busy(x) && !blocked(x)
}

pub fn working(x: &Session) -> bool {
    (busy(x) || x.observed_subagents.as_ref().is_some_and(|r| r.working > 0)) && !blocked(x)
}

pub fn counted_working(x: &Session, needy: &HashSet<String>) -> bool {
    !x.archived && !hidden(x) && working(x) && !needs(x, needy) && x.waiting_on.as_ref().is_none_or(|w| w.is_null())
}

pub fn listed_need(x: &Session, needs: &[Need]) -> bool {
    needs.iter().any(|n| matches!(&n.target, Target::Session(id) if *id == x.id))
}

pub fn live(x: &Session, needs: &[Need]) -> bool {
    !x.archived && moving(x) && !listed_need(x, needs)
}

pub fn ghost(x: &Session) -> bool {
    x.name.trim_start().starts_with('<') && x.alias.is_none()
}

pub fn hidden(x: &Session) -> bool {
    ghost(x) || x.display.label == "Closed" && !busy(x)
}

pub fn needs(x: &Session, needy: &HashSet<String>) -> bool {
    !x.archived && (needy.contains(&x.id) || x.waits_on_person())
}

pub fn rank(x: &Session, needy: &HashSet<String>) -> u8 {
    if needs(x, needy) {
        0
    } else if working(x) {
        1
    } else {
        2
    }
}

pub fn in_filter(filter: usize, x: &Session, needy: &HashSet<String>) -> bool {
    match filter {
        ARCHIVED => x.archived,
        _ if x.archived || hidden(x) => false,
        1 => counted_working(x, needy),
        2 => needs(x, needy),
        3 => !counted_working(x, needy) && !needs(x, needy),
        _ => true,
    }
}

pub struct Group<'a> {
    pub name: String,
    pub key: Option<String>,
    pub sessions: Vec<&'a Session>,
}

pub fn group_name(x: &Session) -> String {
    if x.project.is_some() { x.project_name() } else { "No project".into() }
}

pub fn groups<'a>(list: &[&'a Session], needy: &HashSet<String>) -> Vec<Group<'a>> {
    let mut out: Vec<Group> = Vec::new();
    for x in list {
        let name = group_name(x);
        match out.iter_mut().find(|g| g.name == name) {
            Some(g) => g.sessions.push(x),
            None => out.push(Group { name, key: x.project.as_ref().map(|_| x.project_key()), sessions: vec![*x] }),
        }
    }
    out.sort_by_key(|g| {
        let last = g.sessions.iter().map(|x| x.last_active.clone()).max().unwrap_or_default();
        (g.key.is_none(), g.sessions.iter().map(|x| rank(x, needy)).min().unwrap_or(9), Reverse(last))
    });
    out
}

pub fn busy_by_group(sessions: &[Session], needy: &HashSet<String>) -> Vec<(String, usize)> {
    let mut by: Vec<(String, usize)> = Vec::new();
    for (_, name, n) in busy_by_project(sessions, needy) {
        match by.iter_mut().find(|b| b.0 == name) {
            Some(b) => b.1 += n,
            None => by.push((name, n)),
        }
    }
    by.sort_by_key(|b| Reverse(b.1));
    by
}

pub fn busy_by_project(sessions: &[Session], needy: &HashSet<String>) -> Vec<(String, String, usize)> {
    let mut by: Vec<(String, String, usize)> = Vec::new();
    for x in sessions.iter().filter(|x| counted_working(x, needy)) {
        let key = x.project_key();
        match by.iter_mut().find(|b| b.0 == key) {
            Some(b) => b.2 += 1,
            None => by.push((key, group_name(x), 1)),
        }
    }
    by.sort_by_key(|b| Reverse(b.2));
    by
}

impl World {
    pub fn working(&self, needy: &HashSet<String>) -> usize {
        self.sessions.iter().filter(|x| counted_working(x, needy)).count()
    }

    pub fn listed(&self) -> usize {
        self.sessions.iter().filter(|x| !x.archived && !hidden(x)).count()
    }

    pub fn filter_counts(&self, needy: &HashSet<String>) -> [usize; 5] {
        std::array::from_fn(|f| self.sessions.iter().filter(|x| in_filter(f, x, needy)).count())
    }

    pub fn matches_query(&self, x: &Session, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        q.is_empty() || self.title(x).to_lowercase().contains(&q) || x.project_name().to_lowercase().contains(&q) || self.gist(x).to_lowercase().contains(&q) || self.said(x).into_iter().chain([&x.end_turn, &x.turn_completion].into_iter().flatten().map(|h| h.headline.as_str())).chain(x.held_work.iter().map(|w| w.text.as_str())).any(|t| crate::search::one_line(t).to_lowercase().contains(&q))
    }

    pub fn is_lead(&self, id: &str) -> bool {
        self.projects.iter().any(|p| p.lead.as_deref() == Some(id))
    }

    pub fn role(&self, x: &Session) -> &'static str {
        if self.is_lead(&x.id) {
            "Lead"
        } else if self.title(x).to_lowercase().contains("review") {
            "Reviewer"
        } else if self.started_by.contains_key(&x.id) {
            "Worker"
        } else {
            "Chat"
        }
    }

    pub fn started(&self, lead: &str) -> Vec<&Session> {
        self.sessions.iter().filter(|s| self.started_by.get(&s.id).map(String::as_str) == Some(lead) && !s.archived).collect()
    }

    pub fn crew(&self, lead: &str) -> Vec<&Session> {
        let mut list = self.started(lead);
        list.retain(|s| self.hours(&s.last_active) < CREW_HOURS);
        list.sort_by(|a, b| b.last_active.cmp(&a.last_active));
        list
    }

    pub fn crew_fold(&self, lead: &str, needs: &[Need]) -> (Vec<&Session>, Vec<&Session>) {
        self.crew(lead).into_iter().partition(|x| !self.finished(x, needs))
    }

    pub fn finished(&self, x: &Session, needs: &[Need]) -> bool {
        let asks_you = !self.asks(&x.id).iter().all(|a| a.answer.is_some()) || listed_need(x, needs);
        !live(x, needs) && super::turn_end::turn_end(x, asks_you).label == "Done"
    }

    pub fn moving(&self, skip: &[String], needs: &[Need]) -> Vec<&Session> {
        let mut list: Vec<&Session> = self.sessions.iter().filter(|s| !s.archived && !skip.contains(&s.id) && s.project.is_some() && live(s, needs)).collect();
        list.sort_by(|a, b| b.last_active.cmp(&a.last_active));
        list
    }

    pub fn ordered_with_crew<'a>(&self, mut list: Vec<&'a Session>, needy: &HashSet<String>) -> Vec<(&'a Session, u8)> {
        list.sort_by(|a, b| rank(a, needy).cmp(&rank(b, needy)).then(b.last_active.cmp(&a.last_active)));
        let ids: HashSet<&str> = list.iter().map(|x| x.id.as_str()).collect();
        let parent = |x: &Session| self.started_by.get(&x.id).map(String::as_str).filter(|p| ids.contains(p) && *p != x.id);
        let mut out = Vec::new();
        let mut placed = HashSet::new();
        let mut stack: Vec<(&Session, u8)> = list.iter().rev().filter(|x| parent(x).is_none()).map(|x| (*x, 0)).collect();
        while let Some((x, depth)) = stack.pop() {
            if !placed.insert(x.id.as_str()) {
                continue;
            }
            out.push((x, depth));
            stack.extend(list.iter().rev().filter(|c| parent(c) == Some(x.id.as_str())).map(|c| (*c, depth.saturating_add(1))));
        }
        out.extend(list.iter().filter(|x| !placed.contains(x.id.as_str())).map(|x| (*x, 0)));
        out
    }

    pub fn project_rows(&self, p: &Project) -> Vec<(String, u8)> {
        let mut rows: Vec<(String, u8)> = Vec::new();
        if let Some(lead) = &p.lead {
            rows.push((lead.clone(), 0));
            rows.extend(self.crew(lead).into_iter().map(|c| (c.id.clone(), 1)));
        }
        for id in &p.sessions {
            if !rows.iter().any(|(x, _)| x == id) {
                rows.push((id.clone(), 0));
            }
        }
        rows
    }
}
