use std::hash::{DefaultHasher, Hash, Hasher};

use crate::catalog::Session;

use super::needs::{Need, Target};
use super::phase::{CHECK, phase};
use super::sessions::{ghost, hidden, listed_need, live};
use super::text::{plain, short_id, short_title};
use super::world::{Work, World};

const PER_GROUP: usize = 3;

pub struct Hit {
    pub group: &'static str,
    pub title: String,
    pub status: String,
    pub badge: String,
    pub avatar: String,
    pub target: Target,
}

fn is_quiet(state: &str) -> bool {
    matches!(state, "done" | "closed" | "parked" | "blocked")
}

impl World {
    pub fn jump(&self, query: &str, needs: &[Need], hands_on: &[String]) -> Vec<Hit> {
        self.jump_counted(query, needs, hands_on, true)
    }

    pub fn jump_counted(&self, query: &str, needs: &[Need], hands_on: &[String], counted: bool) -> Vec<Hit> {
        let q = query.trim().to_lowercase();
        let has = |t: &str| q.is_empty() || t.to_lowercase().contains(&q);
        let cap = if q.is_empty() { PER_GROUP } else { usize::MAX };
        let mut out = Vec::new();
        for p in self.projects.iter().filter(|p| has(&p.name)).take(cap) {
            let waiting = needs.iter().filter(|n| n.project_key == p.key).count();
            let moving = p.sessions.iter().filter_map(|id| self.session(id)).filter(|x| live(x, needs)).count();
            let mut status = Vec::new();
            if waiting > 0 {
                status.push(format!("{waiting} need you{}", if counted { "" } else { " so far" }));
            }
            status.push(if moving > 0 { format!("{moving} moving") } else { "quiet".into() });
            status.push(if p.lead.is_some() { format!("lead {}", p.lead_name) } else { "no lead yet".into() });
            out.push(Hit { group: "Projects", title: p.name.clone(), status: status.join(" · "), badge: self.ago(&p.last_active), avatar: p.name.clone(), target: Target::Project(p.key.clone()) });
        }
        let mut work: Vec<&Work> = self.works().filter(|w| matches!(w.state.as_str(), "in_progress" | "in_review")).filter(|w| has(&w.text) || has(&w.id)).collect();
        let shown = |w: &Work| super::phase::step(&w.phase, &w.state);
        work.sort_by(|a, b| shown(b).cmp(&shown(a)).then(b.last_at().cmp(a.last_at())).then(a.id.cmp(&b.id)));
        for w in work.into_iter().take(cap) {
            let ph = phase(w);
            let whose = if ph == CHECK { "your move".to_string() } else { super::phase::move_of(&short_title(&self.whose_move(w), 24)) };
            let project = self.project_name(&w.project);
            out.push(Hit { group: "Work", title: plain(&w.text), status: format!("{} · {whose} · {project}", super::phase::step_word(&w.phase, &w.state, &w.steps)), badge: short_id(&w.id), avatar: project, target: Target::Work(w.key()) });
        }
        if !q.is_empty() {
            let mut quiet: Vec<&Work> = self.works().filter(|w| is_quiet(&w.state) && (has(&w.text) || has(&w.id))).collect();
            quiet.sort_by(|a, b| b.last_at().cmp(a.last_at()).then(a.id.cmp(&b.id)));
            for w in quiet {
                let project = self.project_name(&w.project);
                out.push(Hit { group: "Work", title: plain(&w.text), status: format!("{} · {project}", super::phase::step_word(&w.phase, &w.state, &w.steps)), badge: short_id(&w.id), avatar: project, target: Target::Work(w.key()) });
            }
        }
        let mut sessions: Vec<&Session> = hands_on.iter().filter_map(|id| self.session(id)).collect();
        let shows = |x: &Session| x.archived || if q.is_empty() { !hidden(x) } else { !ghost(x) };
        let mut rest: Vec<&Session> = self.sessions.iter().filter(|x| shows(x) && !hands_on.contains(&x.id)).collect();
        rest.sort_by(|a, b| b.last_active.cmp(&a.last_active));
        sessions.extend(rest);
        for x in sessions.into_iter().filter(|x| has(&crate::search::one_line(&x.name)) || x.alias.as_deref().is_some_and(has) || has(&x.summary()) || self.matches_query(x, &q)).take(cap) {
            out.push(self.session_hit(x, needs));
        }
        out
    }

    pub fn jump_basis(&self) -> u64 {
        let one = |v: &dyn Fn(&mut DefaultHasher)| {
            let mut h = DefaultHasher::new();
            v(&mut h);
            h.finish()
        };
        let sessions = self.sessions.iter().map(|x| one(&|h| (&x.id, x.archived, &x.name, &x.alias, x.project_key(), x.project_name()).hash(h)));
        let projects = self.projects.iter().map(|p| one(&|h| (&p.key, &p.name).hash(h)));
        sessions.chain(projects).fold(0, u64::wrapping_add)
    }

    pub fn jump_found<'a>(&self, found: &'a [Session], needs: &[Need], listed: impl Fn(&str) -> bool) -> Vec<(Hit, &'a Session)> {
        found.iter().filter(|x| !ghost(x) && !listed(&x.id)).map(|x| (self.session_hit(x, needs), x)).collect()
    }

    fn session_hit(&self, x: &Session, needs: &[Need]) -> Hit {
        let gist = self.gist(x);
        let state = if x.archived {
            "Archived"
        } else if x.state(self.now) == crate::catalog::State::NeedsYou || listed_need(x, needs) {
            "Needs you"
        } else if live(x, needs) {
            "Working"
        } else {
            "Idle"
        };
        let status = if gist == x.display.label { state.to_string() } else { format!("{state} · {}", short_title(&gist, 70)) };
        Hit { group: "Sessions", title: self.title(x), status, badge: x.project_name(), avatar: x.project_name(), target: Target::Session(x.id.clone()) }
    }
}
