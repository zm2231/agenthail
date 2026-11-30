use crate::catalog::{Session, parse_time};
use crate::derive::needs::{Need, headline};
use crate::derive::World;
use crate::derive::sessions::{busy, hidden, listed_need, live};
use crate::derive::text::{first_sentence, preview, short_title};
use crate::item::Item;
use crate::summary::is_call;

pub const LEADS: &str = "Project leads";
pub const SESSIONS: &str = "Sessions";
pub const SHOWN: usize = 6;

#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub group: &'static str,
    pub id: String,
    pub title: String,
    pub status: String,
    alias: String,
}

impl Pick {
    pub fn label(&self) -> String {
        if self.group == LEADS { format!("{}'s lead", self.title) } else { self.title.clone() }
    }

    fn has(&self, q: &str) -> bool {
        [&self.title, &self.status, &self.alias, &self.id].iter().any(|t| t.to_lowercase().contains(q))
    }
}

fn step(call: &Item, running: bool) -> String {
    let args: Option<serde_json::Value> = serde_json::from_str(&call.text).ok();
    let command = args.as_ref().and_then(|a| ["cmd", "command"].iter().find_map(|k| a.get(*k).and_then(|v| v.as_str())));
    let what = command.map(|c| preview(c.lines().find(|l| !l.trim().is_empty()).unwrap_or_default())).filter(|c| !c.is_empty()).unwrap_or_else(|| call.title.clone());
    let verb = if running { "Running" } else { "Ran" };
    format!("{verb} {what}")
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Activity {
    pub busy: bool,
    pub state: Option<String>,
    pub latest: Option<String>,
}

fn reachable(x: &Session) -> bool {
    x.callable() && x.local() && !x.read_only && !x.archived && x.subagent.is_none()
}

impl World {
    pub fn voice_picks(&self, needs: &[Need]) -> Vec<Pick> {
        let mut out: Vec<Pick> = Vec::new();
        for p in &self.projects {
            let single = self.records.iter().find(|r| r.id == p.key).is_some_and(|r| r.coordinators.len() == 1);
            let Some(x) = p.lead.as_deref().filter(|_| single).and_then(|id| self.session(id)).filter(|x| reachable(x)) else { continue };
            out.push(Pick { group: LEADS, id: x.id.clone(), title: p.name.clone(), status: p.lead_name.clone(), alias: x.alias.clone().unwrap_or_default() });
        }
        let mut rest: Vec<&Session> = self.sessions.iter().filter(|x| reachable(x) && !hidden(x) && !out.iter().any(|p| p.id == x.id)).collect();
        rest.sort_by(|a, b| b.last_active.cmp(&a.last_active));
        for x in rest {
            let state = if x.state(self.now) == crate::catalog::State::NeedsYou || listed_need(x, needs) {
                "Needs you"
            } else if live(x, needs) {
                "Working"
            } else {
                "Idle"
            };
            let project = x.project_name();
            let status = if project.is_empty() { state.to_string() } else { format!("{state} · {project}") };
            out.push(Pick { group: SESSIONS, id: x.id.clone(), title: self.title(x), status, alias: x.alias.clone().unwrap_or_default() });
        }
        out
    }

    pub fn voice_activity(&self, id: &str, needs: &[Need]) -> Option<Activity> {
        let x = self.session(id)?;
        let waiting = x.state(self.now) == crate::catalog::State::NeedsYou || listed_need(x, needs);
        let state = if waiting { Some("Needs you".to_string()) } else { (x.display.kind != "idle" && !x.display.label.is_empty()).then(|| x.display.label.clone()) };
        let said = self.transcripts.get(id).and_then(|t| t.iter().rev().find(|i| (i.kind == "message" && i.role_is("assistant")) || is_call(i)));
        let when = |at: Option<&str>| at.and_then(parse_time);
        let some = |t: String| Some(t).filter(|t| !t.is_empty());
        let newer = headline(x).filter(|(_, at)| said.is_none_or(|m| when(Some(at)) > when(m.timestamp.as_deref())));
        let gist = newer
            .and_then(|(h, _)| some(preview(&h)))
            .or_else(|| said.and_then(|m| some(if is_call(m) { step(m, busy(x)) } else { first_sentence(&preview(&m.text), 160) })))
            .unwrap_or_else(|| self.gist(x));
        let latest = (!gist.is_empty() && gist != x.display.label).then(|| short_title(&gist, 160));
        Some(Activity { busy: busy(x), state, latest })
    }
}

pub fn matching<'a>(picks: &'a [Pick], query: &str, skip: &[&str]) -> Vec<&'a Pick> {
    let q = query.trim().to_lowercase();
    picks.iter().filter(|p| !skip.contains(&p.id.as_str()) && (q.is_empty() || p.has(&q))).take(SHOWN).collect()
}
