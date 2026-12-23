use std::collections::HashSet;

use crate::catalog::{Session, parse_time};
use crate::decisions::{Decision, Inbox, owner};

use super::asks::Ask;
use super::sessions::busy;
use super::text::{plain, preview, short_id};
use super::world::{Work, WorkKey, World};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum NeedKind {
    Question,
    Waiting,
    Approval,
    Stopped,
    Check,
    CiFailing,
    Parked,
}

impl NeedKind {
    pub fn label(self) -> &'static str {
        match self {
            NeedKind::Question => "Question",
            NeedKind::Waiting => "Waiting on you",
            NeedKind::Approval => "Approval",
            NeedKind::Stopped => "Stopped",
            NeedKind::Check => "Check the proof",
            NeedKind::CiFailing => "CI failing",
            NeedKind::Parked => "Parked",
        }
    }

    pub fn waits_for_reply(self) -> bool {
        matches!(self, NeedKind::Question | NeedKind::Waiting)
    }

    pub fn rank(self) -> u8 {
        match self {
            NeedKind::Stopped => 0,
            NeedKind::Question | NeedKind::Waiting => 1,
            NeedKind::Approval | NeedKind::Check => 2,
            NeedKind::CiFailing | NeedKind::Parked => 3,
        }
    }

    pub fn wanted(self) -> &'static str {
        match self {
            NeedKind::Question => "Answer one question",
            NeedKind::Waiting => "Waiting on you",
            NeedKind::Approval => "Give the go-ahead",
            NeedKind::Stopped => "See why it stopped",
            NeedKind::Check => "Check the proof",
            NeedKind::CiFailing => "Fix or rerun CI",
            NeedKind::Parked => "Say when to pick it up",
        }
    }

    pub fn ask(self) -> &'static str {
        match self {
            NeedKind::Question => "Wants your answer",
            NeedKind::Waiting => "Waiting on you",
            NeedKind::Approval => "Wants your go-ahead",
            NeedKind::Stopped => "Stopped; open it to see why",
            NeedKind::Check => "Does this do what was asked?",
            NeedKind::CiFailing => "Checks are failing on the PR",
            NeedKind::Parked => "Set aside until you reply",
        }
    }

    pub fn primary(self) -> &'static str {
        match self {
            NeedKind::Question | NeedKind::Approval | NeedKind::Waiting | NeedKind::Parked => "Reply",
            NeedKind::Check => "Approve",
            NeedKind::CiFailing => "See the failure",
            NeedKind::Stopped => "Open",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Group {
    Holding,
    Waiting,
}

pub const GROUPS: [Group; 2] = [Group::Holding, Group::Waiting];

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Group::Holding => "Holding up work",
            Group::Waiting => "Waiting",
        }
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Target {
    Session(String),
    Work(WorkKey),
    Project(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Need {
    pub kind: NeedKind,
    pub group: Group,
    pub project: String,
    pub project_key: String,
    pub title: String,
    pub who: String,
    pub at: String,
    pub target: Target,
    pub host: String,
    pub label: Option<String>,
    pub questions: usize,
    pub full: String,
}

impl Need {
    pub fn wanted(&self) -> String {
        match (self.kind, self.questions) {
            (NeedKind::Question, n) if n > 1 => format!("Answer {n} questions"),
            (kind, _) => kind.wanted().to_string(),
        }
    }

    pub fn avatar_name(&self) -> &str {
        if self.project.is_empty() || self.project_key.is_empty() { &self.who } else { &self.project }
    }

    pub fn who_on(&self) -> String {
        on_host(&self.who, &self.host)
    }
}

pub fn on_host(who: &str, host: &str) -> String {
    if host.is_empty() { who.to_string() } else { format!("{who} on {host}") }
}

fn host_of(s: &Session) -> String {
    if s.local() { String::new() } else { s.host.name.clone() }
}

pub const REVIEW_WINDOW_HOURS: f64 = 48.0;

pub fn headline(s: &Session) -> Option<(String, String)> {
    [&s.turn_completion, &s.end_turn]
        .into_iter()
        .flatten()
        .filter(|h| !h.headline.trim().is_empty())
        .map(|h| (h.headline.clone(), h.when().unwrap_or(&s.last_active).to_string()))
        .max_by(|a, b| parse_time(&a.1).cmp(&parse_time(&b.1)).then_with(|| a.1.cmp(&b.1)))
}

pub fn flagged(s: &Session) -> bool {
    s.attention.as_ref().is_some_and(|a| a.kind != "replacedRequest")
}

fn asks_answer(s: &Session) -> bool {
    s.attention.as_ref().is_some_and(|a| a.kind == "request" || a.kind == "ask")
}

fn live(s: &Session) -> bool {
    !s.archived && s.display.kind != "unavailable"
}

fn waiting_person(s: &Session) -> bool {
    s.turn_state.as_ref().is_some_and(|t| t.state == "waiting_person")
}

fn since(s: &Session) -> String {
    let waited = s.waiting_on.as_ref().and_then(|w| w["since"].as_str());
    let asked = s.ask.as_ref().and_then(|a| a["askedAt"].as_str());
    waited.or(asked).filter(|t| !t.is_empty()).map_or_else(|| s.last_active.clone(), String::from)
}

pub fn is_new(at: &str, looked: Option<&str>) -> bool {
    match (parse_time(at), looked.and_then(parse_time)) {
        (Some(at), Some(looked)) => at > looked,
        _ => false,
    }
}

pub fn arrange(needs: &mut [Need], looked: Option<&str>) {
    needs.sort_by(|a, b| {
        a.group
            .cmp(&b.group)
            .then(is_new(&b.at, looked).cmp(&is_new(&a.at, looked)))
            .then(a.kind.rank().cmp(&b.kind.rank()))
            .then(a.at.cmp(&b.at))
            .then(a.title.cmp(&b.title))
            .then(a.target.cmp(&b.target))
    });
}

pub fn need_of<'a>(needs: &'a [Need], session: &str, replayed: Option<&str>) -> Option<&'a Need> {
    needs.iter().find(|n| n.target == Target::Session(session.to_string()) && !(n.kind.waits_for_reply() && replayed == Some(session)))
}

pub fn needy(needs: &[Need], replayed: Option<&str>) -> HashSet<String> {
    needs
        .iter()
        .filter_map(|n| match &n.target {
            Target::Session(id) if !(n.kind.waits_for_reply() && replayed == Some(id.as_str())) => Some(id.clone()),
            _ => None,
        })
        .collect()
}

pub fn moved_on(w: &Work, listed_since: &str) -> bool {
    let changed = w.timeline.iter().rev().find(|t| t.kind == "state").and_then(|t| parse_time(&t.at));
    w.state != "in_review" && changed.zip(parse_time(listed_since)).is_none_or(|(changed, since)| changed >= since)
}

impl World {
    pub fn is_waiting_on_you(&self, w: &Work) -> bool {
        w.state == "in_review" && self.reviewed_by_you(w)
    }

    pub fn group(&self, s: &Session) -> Group {
        let stopped = s.attention.as_ref().is_some_and(|a| a.kind != "replacedRequest" && a.kind != "ask") || s.turn_state.as_ref().is_some_and(|t| t.state == "waiting_person");
        let worker = self.started_by.contains_key(&s.id) && !s.archived;
        let in_progress = s.held_work.iter().any(|h| self.work.get(&h.key()).map_or(h.state.as_str(), |w| w.state.as_str()) == "in_progress");
        if busy(s) || stopped || worker || in_progress || s.queue_count > 0 { Group::Holding } else { Group::Waiting }
    }

    fn said_by(&self, s: &Session) -> String {
        let label = preview(&s.display.label);
        headline(s).map(|h| preview(&h.0)).filter(|h| !h.is_empty()).or_else(|| Some(label).filter(|l| !l.is_empty())).unwrap_or_else(|| self.title(s))
    }

    fn holds(&self, lead: &str) -> bool {
        self.session(lead).is_some_and(|l| live(l) && !waiting_person(l) && !asks_answer(l))
    }

    fn waits_on_you(&self, s: &Session) -> Option<(NeedKind, String, String)> {
        if let Some(a) = s.attention.as_ref().filter(|_| flagged(s)) {
            let kind = match a.kind.as_str() {
                "request" if s.waiting_on.as_ref().is_some_and(|w| w["kind"] == "approval") => NeedKind::Approval,
                "request" | "ask" => NeedKind::Question,
                "turn" => NeedKind::Waiting,
                _ => NeedKind::Stopped,
            };
            if kind != NeedKind::Stopped && self.started_by.get(&s.id).is_some_and(|lead| a.kind == "request" && self.holds(lead)) {
                return None;
            }
            return Some((kind, a.reason.clone(), since(s)));
        }
        let state = s.turn_state.as_ref().filter(|_| !s.archived)?;
        if state.escalated && state.source != "endTurn" {
            return Some((NeedKind::Waiting, state.reason.clone(), since(s)));
        }
        let end = s.end_turn.as_ref().filter(|e| !e.waiting_on.is_empty() && state.source == "endTurn")?;
        let to_you = match state.state.as_str() {
            "waiting_person" => true,
            "waiting_work" => self.project(&s.project_key()).and_then(|p| p.lead.as_deref()).is_some_and(|lead| !self.holds(lead)),
            _ => false,
        };
        to_you.then(|| (NeedKind::Waiting, end.waiting_on.clone(), end.when().unwrap_or(&s.last_active).to_string()))
    }

    pub fn needs(&self) -> Vec<Need> {
        self.needs_with(None)
    }

    pub fn decision_project(&self, d: &Decision) -> String {
        self.session(&d.session_id).filter(|x| x.project.is_some()).map(Session::project_key).unwrap_or_else(|| d.project_id.clone())
    }

    fn decided(&self, d: &Decision) -> Need {
        let x = self.session(&d.session_id);
        let kind = match d.group.as_str() {
            _ if d.is_parked() => NeedKind::Parked,
            "stopped" => NeedKind::Stopped,
            _ if d.requests.iter().any(|r| r.kind == "approval") => NeedKind::Approval,
            _ if !d.requests.is_empty() || matches!(d.kind.as_str(), "ask" | "request") => NeedKind::Question,
            _ => NeedKind::Waiting,
        };
        let questions = if kind == NeedKind::Question { d.requests.iter().map(|r| r.questions.as_ref().map_or(1, |q| q.len().max(1))).sum::<usize>().max(1) } else { 0 };
        let group = if matches!(d.group.as_str(), "stopped" | "holding") { Group::Holding } else { Group::Waiting };
        let title = Some(d.reason_text()).filter(|r| !preview(r).is_empty()).or_else(|| x.map(|x| self.said_by(x))).or_else(|| self.shown_who(d)).unwrap_or_else(|| "A chat".into());
        let (title, full) = shortened(title);
        Need {
            kind,
            group,
            project: x.filter(|x| x.project.is_some()).map(Session::project_name).or_else(|| self.project(&d.project_id).map(|p| p.name.clone())).or_else(|| Some(d.project_name.clone()).filter(|n| !n.is_empty())).unwrap_or_default(),
            project_key: self.decision_project(d),
            title: plain(&title),
            who: self.shown_who(d).unwrap_or_else(|| "A chat".into()),
            at: Some(d.since.clone()).filter(|t| !t.is_empty()).or_else(|| x.map(|x| x.last_active.clone())).unwrap_or_default(),
            target: Target::Session(d.session_id.clone()),
            host: self.shown_host(d),
            label: None,
            questions,
            full,
        }
    }

    pub fn needs_with(&self, inbox: Option<&Inbox>) -> Vec<Need> {
        let mut out: Vec<Need> = Vec::new();
        let guessed = |id: &str| inbox.is_none_or(|i| i.guesses(owner(id)));
        let archived = |id: &str| self.session(id).is_some_and(|x| x.archived);
        for d in inbox.iter().flat_map(|i| &i.decisions).filter(|d| !d.is_review() && !d.session_id.is_empty() && !archived(&d.session_id)) {
            if !out.iter().any(|n| n.target == Target::Session(d.session_id.clone())) {
                out.push(self.decided(d));
            }
        }
        for s in self.sessions.iter().filter(|s| guessed(&s.id) && !s.archived && s.set_aside.is_empty()) {
            if out.iter().any(|n| n.target == Target::Session(s.id.clone())) {
                continue;
            }
            let Some((kind, title, at)) = self.waits_on_you(s) else { continue };
            let title = if preview(&title).is_empty() { self.said_by(s) } else { title };
            let questions = usize::from(kind == NeedKind::Question);
            let (title, full) = shortened(title);
            out.push(Need { kind, group: self.group(s), project: s.project_name(), project_key: s.project_key(), title: plain(&title), who: self.title(s), at, target: Target::Session(s.id.clone()), host: host_of(s), label: None, questions, full });
        }
        for d in inbox.iter().flat_map(|i| &i.decisions).filter(|d| d.is_review()) {
            let Some(t) = crate::review::target(d) else { continue };
            let key = WorkKey::new(&t.ledger_key, &t.work_item);
            let w = self.work_item(&key);
            if w.is_some_and(|w| moved_on(w, &d.since)) || out.iter().any(|n| n.target == Target::Work(key.clone())) {
                continue;
            }
            out.push(self.reviewed(d, key, w));
        }
        let unread = |w: &Work| inbox.is_none_or(|i| i.guesses_reviews() && !crate::review::answers_for(i, w));
        let lead_holds = |w: &Work| inbox.is_some_and(|i| crate::review::lead_of(&i.lead_handling, w).is_some());
        for w in self.works().filter(|w| unread(w) && self.is_waiting_on_you(w) && !lead_holds(w)) {
            if out.iter().any(|n| n.target == Target::Work(w.key())) {
                continue;
            }
            let d = Decision { session_id: w.assignee.clone().unwrap_or_default(), project_id: w.project.clone(), work_item: w.id.clone(), work_title: w.text.clone(), since: w.submitted_at(), ..Default::default() };
            out.push(self.reviewed(&d, w.key(), Some(w)));
        }
        arrange(&mut out, None);
        out
    }

    fn reviewed(&self, d: &Decision, key: WorkKey, w: Option<&Work>) -> Need {
        let named = self.named_with_host(d, w);
        let project = w.map_or(d.project_id.as_str(), |w| w.project.as_str());
        Need {
            kind: if w.is_some_and(|w| self.ci_failing(w)) { NeedKind::CiFailing } else { NeedKind::Check },
            group: Group::Waiting,
            project: self.project(project).map(|p| p.name.clone()).or_else(|| Some(d.project_name.clone()).filter(|n| !n.is_empty())).unwrap_or_default(),
            project_key: project.to_string(),
            title: Some(plain(w.map_or(d.work_title.as_str(), |w| w.text.as_str()))).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| format!("Work item {}", short_id(&key.id))),
            who: named.0.unwrap_or_else(|| if d.session_id.is_empty() && w.is_none_or(|w| self.worker(w) == "Someone") { "Someone".into() } else { "A chat".into() }),
            at: Some(d.since.clone()).filter(|t| !t.is_empty()).or_else(|| w.map(Work::submitted_at)).unwrap_or_default(),
            host: named.1,
            label: Some(short_id(&key.id)),
            questions: 0,
            target: Target::Work(key),
            full: String::new(),
        }
    }

    pub fn request_need(&self, session: &str, open: &[&crate::catalog::OpenRequest]) -> Option<Need> {
        let x = self.session(session).filter(|x| live(x))?;
        let asks: Vec<&&crate::catalog::OpenRequest> = open.iter().filter(|r| r.kind != "approval" && r.replaced_by.is_empty()).collect();
        let first = asks.first()?;
        let questions = asks.iter().map(|r| r.questions.as_ref().map_or(1, |q| q.len().max(1))).sum();
        let asked = first.questions.as_ref().and_then(|q| q.first()).map(|q| q.question.as_str());
        let said = [first.title.as_deref(), asked, first.description.as_deref(), first.reason.as_deref(), x.attention.as_ref().map(|a| a.reason.as_str())].into_iter().flatten().find(|t| !preview(t).is_empty()).map(String::from);
        let (title, full) = shortened(said.unwrap_or_else(|| self.said_by(x)));
        Some(Need { kind: NeedKind::Question, group: self.group(x), project: x.project_name(), project_key: x.project_key(), title: plain(&title), who: self.title(x), at: since(x), target: Target::Session(x.id.clone()), host: host_of(x), label: None, questions, full })
    }

    pub fn ask_need(&self, a: &Ask) -> Option<Need> {
        let x = self.session(&a.session).filter(|x| !x.archived)?;
        Some(Need { kind: NeedKind::Question, group: self.group(x), project: x.project_name(), project_key: x.project_key(), title: Some(a.question.clone()).filter(|q| !q.trim().is_empty()).unwrap_or_else(|| self.said_by(x)), who: self.title(x), at: a.at.clone(), target: Target::Session(a.session.clone()), host: host_of(x), label: None, questions: 1, full: String::new() })
    }
}

fn shortened(title: String) -> (String, String) {
    match super::stopped::title(&title) {
        Some(short) => (short, title),
        None => (title, String::new()),
    }
}
