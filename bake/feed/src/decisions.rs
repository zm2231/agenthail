use serde::Deserialize;

use crate::action::Dismiss;
pub use crate::derive::proof::ProofCounts;
use crate::catalog::{Client, OpenRequest, Pr, RespondError, enc};

pub const GROUPS: [(&str, &str); 4] = [("stopped", "Stopped on you"), ("holding", "Holding up work"), ("waiting", "Waiting on you"), ("review", "Waiting for your review")];
const HOST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(6);
const LISTING: &str = "#paired";
const CLEARED_KEPT: usize = 256;

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Decision {
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub session_alias: String,
    #[serde(default)]
    pub session_name: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub project_name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub since: String,
    #[serde(default)]
    pub answerable: bool,
    #[serde(default)]
    pub requests: Vec<OpenRequest>,
    #[serde(default)]
    pub request_error: String,
    #[serde(default)]
    pub holds_up: Vec<String>,
    #[serde(default)]
    pub work_item: String,
    #[serde(default)]
    pub work_title: String,
    #[serde(default)]
    pub ledger_key: String,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub proof: Option<ProofCounts>,
    #[serde(default)]
    pub prs: Vec<Pr>,
    #[serde(default)]
    pub reviews: Vec<Review>,
    #[serde(default)]
    pub submit: Option<u64>,
    #[serde(skip)]
    pub submits: std::collections::BTreeMap<String, u64>,
    #[serde(skip)]
    pub host: String,
    #[serde(skip)]
    pub host_name: String,
    #[serde(skip)]
    pub covers: Vec<Decision>,
    #[serde(skip)]
    pub under: Vec<String>,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    #[serde(default)]
    pub work_item: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub holder: String,
    #[serde(default)]
    pub holder_alias: String,
    #[serde(default)]
    pub holder_name: String,
    #[serde(default)]
    pub since: String,
    #[serde(default)]
    pub passed: String,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub proof: Option<ProofCounts>,
    #[serde(default)]
    pub prs: Vec<Pr>,
    #[serde(default)]
    pub parent: String,
    #[serde(default)]
    pub items: Vec<Review>,
    #[serde(default)]
    pub submit: Option<u64>,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LeadHandled {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub held_by: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub since: String,
    #[serde(default)]
    pub work_item: String,
    #[serde(default)]
    pub ledger_key: String,
    #[serde(skip)]
    pub hosts: Vec<String>,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    #[serde(default)]
    pub decisions: Vec<Decision>,
    #[serde(default)]
    pub lead_handling: Vec<LeadHandled>,
}

#[derive(Clone, Debug, Default)]
pub struct Inbox {
    pub decisions: Vec<Decision>,
    pub lead_handling: Vec<LeadHandled>,
    pub notes: Vec<String>,
    pub read: Vec<String>,
    pub decided: Vec<String>,
    pub failed: bool,
    pub parts: Vec<Part>,
    pub paired: Option<Vec<String>>,
    pub unlisted: bool,
    pub pending: bool,
    pub cleared: Vec<Cleared>,
}

#[derive(Clone, Debug)]
pub struct Cleared {
    id: String,
    since: String,
    requests: Vec<String>,
    at: std::time::Instant,
}

impl Cleared {
    fn keep(cleared: &[Cleared], mut d: Decision, started: Option<std::time::Instant>) -> Option<Decision> {
        let (id, since) = (d.id(), d.since.clone());
        let before = |c: &Cleared| started.is_none_or(|s| s < c.at);
        let mut matched = false;
        for c in cleared.iter().filter(|c| c.id == id && no_later(&since, &c.since) && before(c)) {
            matched = true;
            d.requests.retain(|r| !c.requests.contains(&r.id));
        }
        (!matched || !d.requests.is_empty()).then_some(d)
    }
}

#[derive(Default)]
pub struct Fresh(std::collections::HashMap<String, std::time::Instant>);

impl Fresh {
    pub fn admit(&mut self, read: &Read, started: std::time::Instant) -> bool {
        if self.0.get(read.key()).is_some_and(|newest| *newest > started) {
            return false;
        }
        if !matches!(read, Read::Part(p) if matches!(p.unread, Some(Unread::Away | Unread::Older))) {
            self.0.insert(read.key().to_string(), started);
        }
        true
    }

    pub fn mark(&mut self, key: &str, at: std::time::Instant) {
        self.0.insert(key.to_string(), at);
    }
}

#[derive(Clone, Debug)]
pub enum Read {
    Part(Part),
    Paired(Option<Vec<String>>),
}

impl Read {
    pub fn key(&self) -> &str {
        match self {
            Read::Part(p) => &p.host,
            Read::Paired(_) => LISTING,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Part {
    pub host: String,
    pub name: String,
    pub decisions: Vec<Decision>,
    pub lead_handling: Vec<LeadHandled>,
    pub notes: Vec<String>,
    pub read: bool,
    pub decided: bool,
    pub failed: bool,
    pub unread: Option<Unread>,
    pub started: Option<std::time::Instant>,
}

#[derive(Default)]
struct Held {
    hosts: std::collections::HashSet<String>,
    own: Option<String>,
    connected: Vec<(String, String)>,
    listed: (u64, u64),
    missed: std::collections::HashSet<String>,
}

#[derive(Clone, Default)]
pub struct Reading(std::sync::Arc<std::sync::Mutex<Held>>);

impl Reading {
    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn take(&self, host: &str) -> bool {
        let mut held = self.held();
        let taken = held.hosts.insert(host.to_string());
        if !taken {
            held.missed.insert(host.to_string());
        }
        taken
    }

    pub fn missed(&self, key: &str) -> bool {
        self.held().missed.remove(key)
    }

    fn done(&self, host: &str) {
        self.held().hosts.remove(host);
    }

    fn own(&self) -> Option<String> {
        self.held().own.clone()
    }

    fn know(&self, own: &str) {
        self.held().own = Some(own.to_string());
    }

    fn connected(&self) -> Vec<(String, String)> {
        self.held().connected.clone()
    }

    fn list_started(&self) -> u64 {
        let mut held = self.held();
        held.listed.0 += 1;
        held.listed.0
    }

    fn connect(&self, connected: &[(String, String)], listing: u64) {
        let mut held = self.held();
        if listing >= held.listed.1 {
            held.listed.1 = listing;
            held.connected = connected.to_vec();
        }
    }
}

struct Taken(Reading, String);

impl Drop for Taken {
    fn drop(&mut self) {
        self.0.done(&self.1);
    }
}

fn no_later(a: &str, b: &str) -> bool {
    match (crate::catalog::parse_time(a), crate::catalog::parse_time(b)) {
        (Some(a), Some(b)) => a <= b,
        _ => a <= b,
    }
}

impl Decision {
    fn per_item(mut self) -> Vec<Decision> {
        let mut next = std::mem::take(&mut self.reviews);
        if next.is_empty() {
            return vec![self];
        }
        let ledger_key = if self.ledger_key.is_empty() { self.key.strip_prefix("review:").unwrap_or_default().to_string() } else { self.ledger_key.clone() };
        let mut all = Vec::new();
        while !next.is_empty() {
            let under: Vec<Review> = next.iter_mut().flat_map(|r| std::mem::take(&mut r.items)).collect();
            all.extend(next.into_iter().filter(|r| !r.work_item.is_empty()));
            next = under;
        }
        let parents: std::collections::HashMap<String, String> = all.iter().map(|r| (r.work_item.clone(), r.parent.clone())).collect();
        let under = |id: &str| -> Vec<String> {
            let mut chain = Vec::new();
            let mut at = parents.get(id);
            while let Some(p) = at.filter(|p| parents.contains_key(p.as_str()) && chain.len() < parents.len()) {
                chain.push(crate::review::key(&ledger_key, p));
                at = parents.get(p.as_str());
            }
            chain
        };
        let mut out: Vec<Decision> = all
            .into_iter()
            .map(|r| Decision {
                key: crate::review::key(&ledger_key, &r.work_item),
                under: under(&r.work_item),
                session_id: r.holder,
                session_alias: r.holder_alias,
                session_name: r.holder_name,
                reason: if r.passed.is_empty() { "Ready for review".into() } else { r.passed },
                since: r.since,
                work_item: r.work_item,
                work_title: r.title,
                ledger_key: ledger_key.clone(),
                phase: r.phase,
                proof: r.proof,
                prs: r.prs,
                submit: r.submit,
                ..self.clone()
            })
            .collect();
        let submits: Vec<(String, Vec<String>, String, Option<u64>)> = out.iter().map(|d| (d.key.clone(), d.under.clone(), d.work_item.clone(), d.submit)).collect();
        for d in out.iter_mut().filter(|d| d.submit.is_some()) {
            d.submits = submits.iter().filter(|(key, under, ..)| *key == d.key || under.contains(&d.key)).filter_map(|(_, _, item, submit)| Some((item.clone(), (*submit)?))).collect();
        }
        out.sort_by_key(|d| d.under.len());
        out
    }

    pub fn seen_for(&self, held: &std::collections::HashSet<String>) -> Vec<(String, String, Vec<String>)> {
        self.seen_of(held, None)
    }

    pub fn seen_of(&self, held: &std::collections::HashSet<String>, request: Option<&str>) -> Vec<(String, String, Vec<String>)> {
        let open = self.dismissals_of(held, request);
        if self.is_parked() {
            let sent = |c: &Decision| open.iter().any(|t| matches!(t, Dismiss::Parked { work_item, host } if *work_item == c.work_item.as_str() && *host == c.host.as_str()));
            return std::iter::once(self).chain(&self.covers).filter(|c| sent(c)).map(|c| (c.id(), c.since.clone(), Vec::new())).collect();
        }
        if self.answerable && !self.requests.is_empty() {
            let requests = open.iter().filter_map(|t| if let Dismiss::Request { request, .. } = t { Some(request.to_string()) } else { None }).collect();
            return vec![(self.id(), self.since.clone(), requests)];
        }
        self.seen()
    }

    pub fn seen(&self) -> Vec<(String, String, Vec<String>)> {
        std::iter::once(self).chain(&self.covers).map(|d| (d.id(), d.since.clone(), d.requests.iter().map(|r| r.id.clone()).collect())).collect()
    }

    pub fn id(&self) -> String {
        if !self.key.is_empty() {
            return self.key.clone();
        }
        match (self.session_id.is_empty(), self.work_item.is_empty()) {
            (_, true) => self.session_id.clone(),
            (true, false) => format!("{}#{}", self.host, self.work_item),
            (false, false) => format!("{}#{}", self.session_id, self.work_item),
        }
    }

    pub fn hold_key(&self) -> String {
        if self.is_review() {
            return self.review_hold();
        }
        match self.requests.first() {
            Some(r) => request_hold(&self.session_id, &r.id),
            None if self.is_parked() => parked_hold(&self.host, &self.work_item),
            None => self.state_hold(),
        }
    }

    fn review_hold(&self) -> String {
        format!("review|{}|{}|{}|{}", self.host, self.key, self.work_item, self.since)
    }

    fn state_hold(&self) -> String {
        format!("state|{}|{}|{}|{}", self.session_id, self.kind, self.reason, self.since)
    }

    pub fn holds(&self, key: &str) -> bool {
        self.state_hold() == key
            || self.is_review() && self.review_hold() == key
            || self.requests.iter().any(|r| request_hold(&self.session_id, &r.id) == key)
            || std::iter::once(self).chain(&self.covers).any(|c| !c.work_item.is_empty() && parked_hold(&c.host, &c.work_item) == key)
    }

    pub fn named(&self) -> Option<String> {
        let alias = crate::search::one_line(&self.session_alias);
        if !alias.is_empty() {
            return Some(format!("@{alias}"));
        }
        Some(crate::search::one_line(&self.session_name)).filter(|n| !n.is_empty() && !n.starts_with('<'))
    }

    pub fn unnamed(&self) -> String {
        if self.host_name.is_empty() { "A chat".into() } else { format!("A chat on {}", self.host_name) }
    }

    pub fn is_parked(&self) -> bool {
        self.kind == "parked" || self.kind.is_empty() && !self.work_item.is_empty() && !self.is_review()
    }

    pub fn is_review(&self) -> bool {
        self.group == "review" || self.kind == "review" || self.key.starts_with("review:")
    }

    pub fn proof_line(&self) -> Option<String> {
        self.proof?.line()
    }

    pub fn group_title(&self) -> &'static str {
        GROUPS.iter().find(|(g, _)| *g == self.group).map(|(_, t)| *t).unwrap_or(if self.is_review() { GROUPS[3].1 } else { GROUPS[0].1 })
    }

    pub fn rank(&self) -> usize {
        GROUPS.iter().position(|(g, _)| *g == self.group).unwrap_or(if self.is_review() { 3 } else { 0 })
    }

    pub fn reason_text(&self) -> String {
        let prefix = format!("{} waits on you: ", self.work_item);
        self.reason.strip_prefix(prefix.as_str()).unwrap_or(&self.reason).to_string()
    }

    pub fn recommended(&self) -> Option<(String, Vec<String>)> {
        if self.is_review() || !self.answerable {
            return None;
        }
        let request = self.requests.first()?;
        if request.basis().is_some_and(|b| b.open_comments() > 0) {
            return None;
        }
        let questions = request.questions.as_ref().filter(|q| !q.is_empty())?;
        let choices = questions.iter().map(|q| q.suggested.and_then(|i| q.options.get(i)).map(|o| o.id.clone())).collect::<Option<Vec<String>>>()?;
        Some((request.id.clone(), choices))
    }

    pub fn recommended_lines(&self) -> Vec<(String, String)> {
        if self.recommended().is_none() {
            return Vec::new();
        }
        let questions = self.requests.first().and_then(|r| r.questions.as_ref()).cloned().unwrap_or_default();
        questions.iter().filter_map(|q| q.suggested.and_then(|i| q.options.get(i)).map(|o| (q.question.clone(), o.label.clone()))).collect()
    }

    pub fn dismissals(&self) -> Vec<Dismiss<'_>> {
        if self.is_parked() {
            if self.covers.is_empty() {
                return vec![Dismiss::Parked { work_item: &self.work_item, host: &self.host }];
            }
            return self.covers.iter().map(|c| Dismiss::Parked { work_item: &c.work_item, host: &c.host }).collect();
        }
        if self.answerable && !self.requests.is_empty() {
            return self.requests.iter().map(|r| Dismiss::Request { session: &self.session_id, request: &r.id }).collect();
        }
        vec![Dismiss::Stopped { session: &self.session_id }]
    }

    pub fn hold_of(&self, target: &Dismiss) -> String {
        match target {
            Dismiss::Request { session, request } => request_hold(session, request),
            Dismiss::Parked { work_item, host } => parked_hold(host, work_item),
            Dismiss::Stopped { .. } => self.state_hold(),
        }
    }

    pub fn open_dismissals(&self, held: &std::collections::HashSet<String>) -> Vec<Dismiss<'_>> {
        self.dismissals().into_iter().filter(|t| !held.contains(&self.hold_of(t))).collect()
    }

    pub fn is_session_wait(&self) -> bool {
        self.kind == "turn" || self.group == "stopped" && self.work_item.is_empty()
    }

    pub fn dismissals_of(&self, held: &std::collections::HashSet<String>, request: Option<&str>) -> Vec<Dismiss<'_>> {
        self.open_dismissals(held)
            .into_iter()
            .filter(|t| match (t, request) {
                (Dismiss::Request { request: id, .. }, Some(want)) => *id == want,
                (_, Some(_)) => false,
                (_, None) => true,
            })
            .collect()
    }

    pub fn not_now_label(&self, held: &std::collections::HashSet<String>) -> String {
        match self.open_dismissals(held).len() {
            n if n > 1 => format!("Not now for all {n}"),
            _ => "Not now".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Unread {
    Older,
    Failed,
    Away,
}

fn older(status: u16, code: &str) -> bool {
    status == 404 && matches!(code, "unknown_route" | "")
}

const OWN_NAME: &str = "This computer";

fn unread(name: &str, error: Unread) -> String {
    match error {
        Unread::Older => format!("{name} runs an older Agenthail without the Inbox."),
        Unread::Failed => format!("{name}'s decisions couldn't be read, so they aren't shown."),
        Unread::Away => format!("{name} isn't answering, so its decisions aren't shown."),
    }
}

pub fn parked_hold(host: &str, work_item: &str) -> String {
    format!("parked|{host}|{work_item}")
}

pub fn request_hold(session: &str, request: &str) -> String {
    format!("{session}|{request}")
}

pub fn hold_host(hold: &str) -> &str {
    match hold.split('|').collect::<Vec<_>>().as_slice() {
        ["parked" | "review", host, ..] => host,
        ["state", session, ..] | [session, _] => owner(session),
        _ => "",
    }
}

pub fn gone(error: &RespondError) -> bool {
    error.code == "stale" || error.code == "not_found" || (error.status == 404 && error.code.is_empty())
}

fn project_key(id: &str) -> bool {
    ["repo:", "shared:"].iter().any(|p| id.len() > p.len() && id.starts_with(p))
}

pub fn qualify(id: &str, host: &str, own: &str) -> String {
    let id = if host.is_empty() || id.is_empty() || id.contains("::") || project_key(id) { id.to_string() } else { format!("{host}::{id}") };
    let mine = format!("{own}::");
    match id.strip_prefix(mine.as_str()) {
        Some(local) if !own.is_empty() => local.to_string(),
        _ => id,
    }
}

pub fn owner(id: &str) -> &str {
    id.split_once("::").map(|(h, _)| h).unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Own {
    Looking,
    Failed,
    Heard,
}

pub fn own(inbox: Option<&Inbox>) -> Own {
    let Some(inbox) = inbox else { return Own::Looking };
    if inbox.decided.iter().any(String::is_empty) || inbox.older("") {
        return Own::Heard;
    }
    if inbox.parts.iter().any(|p| p.host.is_empty()) { Own::Failed } else { Own::Looking }
}

pub fn needs_count(inbox: Option<&Inbox>, shown: usize) -> Option<usize> {
    (own(inbox) == Own::Heard).then_some(shown)
}

impl Inbox {
    pub fn older(&self, host: &str) -> bool {
        self.parts.iter().any(|p| p.host == host && p.unread == Some(Unread::Older))
    }

    pub fn guesses(&self, host: &str) -> bool {
        !self.decided.iter().any(|h| h == host) && (host.is_empty() || own(Some(self)) != Own::Heard || self.older(host))
    }

    pub fn notes_beside(&self, own_said: bool, here: Option<&str>) -> Vec<String> {
        let own = self.parts.iter().filter(|p| p.host.is_empty()).flat_map(|p| &p.notes).collect::<Vec<_>>();
        let named = |n: &String| match here.filter(|_| own.contains(&n)) {
            Some(here) => n.replacen(OWN_NAME, here, 1),
            None => n.clone(),
        };
        self.notes.iter().filter(|n| !(own_said && own.contains(n))).map(named).collect()
    }

    pub fn guesses_reviews(&self) -> bool {
        self.guesses("") || self.parts.iter().any(|p| self.guesses(&p.host))
    }

    pub fn shows_same(&self, other: &Inbox) -> bool {
        let Inbox { decisions, lead_handling, notes, read, decided, failed, parts, paired, unlisted, pending, cleared } = self;
        let part = |a: &Part, b: &Part| {
            let Part { host, name, decisions, lead_handling, notes, read, decided, failed, unread, started: _ } = a;
            (host, name, decisions, lead_handling, notes, read, decided, failed, unread) == (&b.host, &b.name, &b.decisions, &b.lead_handling, &b.notes, &b.read, &b.decided, &b.failed, &b.unread)
        };
        let gone = |a: &Cleared, b: &Cleared| {
            let Cleared { id, since, requests, at: _ } = a;
            (id, since, requests) == (&b.id, &b.since, &b.requests)
        };
        (decisions, lead_handling, notes, read, decided, failed, paired, unlisted, pending) == (&other.decisions, &other.lead_handling, &other.notes, &other.read, &other.decided, &other.failed, &other.paired, &other.unlisted, &other.pending)
            && parts.len() == other.parts.len()
            && parts.iter().zip(&other.parts).all(|(a, b)| part(a, b))
            && cleared.len() == other.cleared.len()
            && cleared.iter().zip(&other.cleared).all(|(a, b)| gone(a, b))
    }

    pub fn add(&mut self, page: Page, host: &str, host_name: &str, own: &str) {
        let q = |id: &str| qualify(id, host, own);
        self.read.push(host.to_string());
        for d in page.decisions.into_iter().flat_map(Decision::per_item) {
            let mut d = Decision { host: host.into(), host_name: host_name.into(), session_id: q(&d.session_id), project_id: q(&d.project_id), ..d };
            d.holds_up = d.holds_up.iter().map(|x| q(x)).collect();
            d.reason = d.reason_text();
            self.decisions.push(d);
        }
        for h in page.lead_handling {
            self.lead_handling.push(LeadHandled { session_id: q(&h.session_id), project_id: q(&h.project_id), held_by: q(&h.held_by), hosts: vec![host.into()], ..h });
        }
    }

    pub fn covered(&self, id: &str) -> Vec<(String, String)> {
        self.decisions.iter().filter(|d| d.id() == id || d.under.iter().any(|u| u == id)).map(|d| (d.id(), d.since.clone())).collect()
    }

    /// Takes out the decisions whose every question `gone` names. Whether there were any.
    pub fn drop_closed(&mut self, gone: impl Fn(&str, &str) -> bool) -> bool {
        let over = |d: &Decision| !d.is_review() && !d.requests.is_empty() && d.requests.iter().all(|r| gone(&d.session_id, &r.id));
        let before = self.decisions.len();
        self.decisions.retain(|d| !over(d));
        self.parts.iter_mut().for_each(|p| p.decisions.retain(|d| !over(d)));
        self.decisions.len() != before
    }

    pub fn settled(&mut self, id: &str, answered: Option<&str>, covered: &[(String, String)], shown: &[(String, String, Vec<String>)]) {
        if let Some(request) = answered {
            self.decisions.iter_mut().filter(|d| d.id() == id).for_each(|d| d.requests.retain(|r| r.id != request));
        }
        let acted = |d: &Decision| if covered.is_empty() { d.id() == id && (answered.is_none() || d.requests.is_empty()) } else { covered.iter().any(|(c, since)| *c == d.id() && *since == d.since) };
        let gone = self.decisions.iter().filter(|d| shown.is_empty() && acted(d)).flat_map(Decision::seen);
        let covered_rows = covered.iter().map(|(row, since)| (row.clone(), since.clone(), Vec::new()));
        let rows: Vec<(String, String, Vec<String>)> = gone.chain(covered_rows).chain(shown.iter().cloned()).collect();
        let at = std::time::Instant::now();
        self.cleared.extend(rows.into_iter().map(|(row, since, requests)| Cleared { requests: match answered.filter(|_| row == id) { Some(request) => vec![request.to_string()], None => requests }, id: row, since, at }));
        let cleared = &self.cleared;
        let mut regroup = false;
        let mut kept = Vec::new();
        for d in std::mem::take(&mut self.decisions) {
            if !acted(&d) {
                kept.push(d);
                continue;
            }
            regroup |= !d.covers.is_empty();
            let items = if d.covers.is_empty() { vec![d] } else { d.covers };
            kept.extend(items.into_iter().filter_map(|c| Cleared::keep(cleared, c, None)));
        }
        self.decisions = kept;
        for p in &mut self.parts {
            p.decisions = std::mem::take(&mut p.decisions).into_iter().filter_map(|d| Cleared::keep(&self.cleared, d, None)).collect();
            if let Some(why) = p.unread.filter(|_| p.decisions.is_empty() && p.lead_handling.is_empty()) {
                p.notes = vec![unread(&p.name, why)];
            }
        }
        if !self.parts.is_empty() {
            self.notes = Self::notes_of(&self.parts, self.unlisted);
        }
        if regroup {
            self.settle();
        }
    }

    pub fn merged(was: Option<&Inbox>, read: Read, started: std::time::Instant) -> Inbox {
        let mut parts = was.map(|w| w.parts.clone()).unwrap_or_default();
        let (mut paired, mut unlisted) = was.map(|w| (w.paired.clone(), w.unlisted)).unwrap_or_default();
        let mut cleared = was.map(|w| w.cleared.clone()).unwrap_or_default();
        cleared.drain(..cleared.len().saturating_sub(CLEARED_KEPT));
        match read {
            Read::Paired(Some(list)) => {
                paired = Some(list);
                unlisted = false;
            }
            Read::Paired(None) => unlisted = true,
            Read::Part(mut part) => {
                part.started = Some(started);
                part.decisions = std::mem::take(&mut part.decisions).into_iter().filter_map(|d| Cleared::keep(&cleared, d, Some(started))).collect();
                let at = parts.iter().position(|p| p.host == part.host);
                if let (Some(old), Some(why)) = (at.map(|i| &parts[i]).filter(|old| old.decided), part.unread) {
                    part.decisions = old.decisions.clone();
                    part.lead_handling = old.lead_handling.clone();
                    part.decided = true;
                    if !(part.decisions.is_empty() && part.lead_handling.is_empty()) {
                        let name = if part.host.is_empty() { OWN_NAME } else { part.name.as_str() };
                        part.notes = vec![match why {
                            Unread::Older => format!("{name} runs an older Agenthail without the Inbox, so what it last sent is shown."),
                            Unread::Failed | Unread::Away => format!("{name} didn't answer this time, so what it last sent is shown."),
                        }];
                    }
                }
                if let Some(old) = at.map(|i| &parts[i]).filter(|old| part.unread.is_none() && matches!(old.unread, Some(Unread::Away | Unread::Older)) && old.started >= part.started) {
                    let notes = match old.unread {
                        Some(why) if part.decisions.is_empty() && part.lead_handling.is_empty() => vec![unread(&part.name, why)],
                        Some(Unread::Older) => vec![format!("{} runs an older Agenthail without the Inbox, so what it last sent is shown.", part.name)],
                        _ => vec![format!("{} isn't answering now, so what it last sent is shown.", part.name)],
                    };
                    (part.unread, part.notes, part.read) = (old.unread, notes, false);
                }
                match at {
                    Some(i) => parts[i] = part,
                    None => parts.push(part),
                }
            }
        }
        if let Some(list) = &paired {
            parts.retain(|p| p.host.is_empty() || list.contains(&p.host));
            parts.sort_by_key(|p| if p.host.is_empty() { 0 } else { 1 + list.iter().position(|h| *h == p.host).unwrap_or_default() });
        } else {
            parts.sort_by_key(|p| !p.host.is_empty());
        }
        let mut inbox = Inbox { failed: unlisted || parts.iter().any(|p| p.failed), ..Default::default() };
        inbox.notes = Self::notes_of(&parts, unlisted);
        for p in &parts {
            inbox.decisions.extend(p.decisions.iter().cloned());
            inbox.lead_handling.extend(p.lead_handling.iter().cloned());
            if p.read {
                inbox.read.push(p.host.clone());
            }
            if p.decided {
                inbox.decided.push(p.host.clone());
            }
        }
        inbox.settle();
        inbox.pending = !parts.iter().any(|p| p.host.is_empty()) || !unlisted && paired.as_ref().is_none_or(|list| list.iter().any(|h| !parts.iter().any(|p| p.host == *h)));
        (inbox.parts, inbox.paired, inbox.unlisted, inbox.cleared) = (parts, paired, unlisted, cleared);
        inbox
    }

    fn notes_of(parts: &[Part], unlisted: bool) -> Vec<String> {
        let others = parts.iter().any(|p| !p.host.is_empty() && !(p.decisions.is_empty() && p.lead_handling.is_empty()));
        let mut notes = Vec::new();
        if unlisted && !parts.iter().any(|p| p.host.is_empty()) {
            notes.push(Self::unlisted_note(others));
        }
        for p in parts {
            notes.extend(p.notes.iter().cloned());
            if p.host.is_empty() && unlisted {
                notes.push(Self::unlisted_note(others));
            }
        }
        notes
    }

    fn unlisted_note(others: bool) -> String {
        if others { "Couldn't list the paired computers just now, so what they last sent is shown." } else { "Couldn't list the paired computers, so their decisions aren't shown." }.into()
    }

    pub fn settle(&mut self) {
        let mut all: Vec<Decision> = std::mem::take(&mut self.decisions).into_iter().flat_map(|d| if d.covers.is_empty() { vec![d] } else { d.covers }).collect();
        order(&mut all);
        let mut kept: Vec<Decision> = Vec::new();
        for d in all {
            match kept.iter().position(|k| k.id() == d.id()) {
                Some(i) if d.host == owner(&d.session_id) && kept[i].host != owner(&kept[i].session_id) => kept[i] = d,
                Some(_) => {}
                None => kept.push(d),
            }
        }
        order(&mut kept);
        let mut out: Vec<Decision> = Vec::new();
        for d in kept {
            match out.iter_mut().find(|o| d.is_parked() && o.is_parked() && !d.session_id.is_empty() && o.session_id == d.session_id && o.reason == d.reason) {
                Some(lead) => {
                    if lead.covers.is_empty() {
                        lead.covers.push(lead.clone());
                    }
                    lead.covers.push(d);
                }
                None => out.push(d),
            }
        }
        self.decisions = out;
        let mut kept: Vec<LeadHandled> = Vec::new();
        for h in std::mem::take(&mut self.lead_handling) {
            match kept.iter_mut().find(|k| k.row_key() == h.row_key()) {
                Some(k) => k.hosts.extend(h.hosts.into_iter().filter(|x| !k.hosts.contains(x)).collect::<Vec<_>>()),
                None => kept.push(h),
            }
        }
        self.lead_handling = kept;
    }
}

impl LeadHandled {
    pub fn row_key(&self) -> String {
        format!("{}|{}|{}", self.ledger_key, self.work_item, self.session_id)
    }
}

pub fn order(decisions: &mut [Decision]) {
    decisions.sort_by(|a, b| a.rank().cmp(&b.rank()).then(a.since.cmp(&b.since)).then(a.session_id.cmp(&b.session_id)).then(a.work_item.cmp(&b.work_item)));
}

pub fn rev_moved(seen: &mut Option<String>, rev: &str) -> bool {
    if rev.is_empty() || seen.as_deref() == Some(rev) {
        return false;
    }
    *seen = Some(rev.to_string());
    true
}

impl Client {
    pub fn decisions(&self, host: Option<&str>) -> Result<Page, Unread> {
        let path = match host {
            Some(h) => format!("/api/v1/decisions?host={}", enc(h)),
            None => "/api/v1/decisions".into(),
        };
        let value = self.get_coded(&path).map_err(|(status, code)| if older(status, &code) { Unread::Older } else { Unread::Failed })?;
        crate::reply::parse(value).map_err(|_| Unread::Failed)
    }

    pub fn inbox(&self, reading: &Reading, send: impl Fn(Read) -> bool + Clone + Send + 'static) {
        let quick = self.timed(HOST_TIMEOUT);
        let own = reading.own().unwrap_or_default();
        let launched: Vec<String> = reading.connected().into_iter().filter(|(id, _)| reading.take(id)).map(|(id, name)| quick.read_host(id, name, &own, reading, &send)).collect();
        if reading.take(LISTING) {
            let listing = reading.list_started();
            let (quick, taken, reading, send) = (quick.clone(), Taken(reading.clone(), LISTING.into()), reading.clone(), send.clone());
            std::thread::spawn(move || {
                let hosts = quick.get_json("/api/v1/hosts");
                drop(taken);
                quick.paired(hosts, &reading, send, &launched, listing);
            });
        }
        if reading.take("") {
            let taken = Taken(reading.clone(), String::new());
            std::thread::spawn(move || {
                let page = quick.decisions(None);
                drop(taken);
                send(Read::Part(Part::of("", "", &own, page)));
            });
        }
    }

    fn read_host(&self, id: String, name: String, own: &str, reading: &Reading, send: &(impl Fn(Read) -> bool + Clone + Send + 'static)) -> String {
        let (quick, taken, send, own, host) = (self.clone(), Taken(reading.clone(), id.clone()), send.clone(), own.to_string(), id.clone());
        std::thread::spawn(move || {
            let page = quick.decisions(Some(&id));
            drop(taken);
            send(Read::Part(Part::of(&id, &name, &own, page)));
        });
        host
    }

    fn paired(&self, hosts: anyhow::Result<serde_json::Value>, reading: &Reading, send: impl Fn(Read) -> bool + Clone + Send + 'static, launched: &[String], listing: u64) -> bool {
        let Ok(hosts) = hosts else { return send(Read::Paired(None)) };
        let own = hosts["host"]["id"].as_str().unwrap_or_default().to_string();
        reading.know(&own);
        let listed: Vec<&serde_json::Value> = hosts["hosts"].as_array().into_iter().flatten().filter(|h| h["id"].is_string()).collect();
        let mut reads = vec![Read::Paired(Some(listed.iter().filter_map(|h| h["id"].as_str().map(String::from)).collect()))];
        let mut paired: Vec<(String, String)> = Vec::new();
        for h in listed {
            let (id, name) = (h["id"].as_str().unwrap_or_default().to_string(), h["name"].as_str().unwrap_or_default().to_string());
            match h["state"].as_str().unwrap_or_default() {
                "connected" => paired.push((id, name)),
                "incompatible" => reads.push(Read::Part(Part::of(&id, &name, &own, Err(Unread::Older)))),
                _ => reads.push(Read::Part(Part::of(&id, &name, &own, Err(Unread::Away)))),
            }
        }
        reading.connect(&paired, listing);
        if !reads.into_iter().all(&send) {
            return false;
        }
        for (id, name) in paired.into_iter().filter(|(id, _)| !launched.contains(id) && reading.take(id)) {
            self.read_host(id, name, &own, reading, &send);
        }
        true
    }
}

impl Part {
    pub fn of(host: &str, name: &str, own: &str, page: Result<Page, Unread>) -> Part {
        let mut part = Part { host: host.into(), name: name.into(), ..Default::default() };
        match page {
            Ok(page) => {
                let mut rows = Inbox::default();
                rows.add(page, host, name, own);
                (part.decisions, part.lead_handling, part.read, part.decided) = (rows.decisions, rows.lead_handling, true, true);
            }
            Err(e) => {
                part.failed = e == Unread::Failed;
                part.unread = Some(e);
                part.notes.push(unread(if host.is_empty() { OWN_NAME } else { name }, e));
            }
        }
        part
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decision(json: &str) -> Decision {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn accept_recommended_needs_a_suggestion_for_every_question() {
        let d = decision(r#"{"group":"waiting","sessionId":"s","answerable":true,"requests":[{"id":"r1","questions":[
            {"question":"Colour?","suggested":1,"options":[{"id":"red","label":"Red"},{"id":"blue","label":"Blue"}]},
            {"question":"Size?","suggested":0,"options":[{"id":"s","label":"Small"}]}]}]}"#);
        assert_eq!(d.recommended(), Some(("r1".into(), vec!["blue".into(), "s".into()])));
        assert_eq!(d.recommended_lines(), [("Colour?".to_string(), "Blue".to_string()), ("Size?".to_string(), "Small".to_string())]);
        let partial = decision(r#"{"group":"waiting","sessionId":"s","answerable":true,"requests":[{"id":"r1","questions":[
            {"question":"Colour?","suggested":1,"options":[{"id":"red","label":"Red"},{"id":"blue","label":"Blue"}]},
            {"question":"Size?","options":[{"id":"s","label":"Small"}]}]}]}"#);
        assert_eq!(partial.recommended(), None);
        let unanswerable = decision(r#"{"group":"stopped","sessionId":"s","requests":[{"id":"r1","questions":[{"question":"Q","suggested":0,"options":[{"id":"a","label":"A"}]}]}]}"#);
        assert_eq!(unanswerable.recommended(), None);
    }

    #[test]
    fn a_card_dismisses_its_own_question_or_the_whole_wait() {
        let asks = decision(r#"{"sessionId":"s","answerable":true,"requests":[{"id":"a"},{"id":"b"}]}"#);
        let none = Default::default();
        assert_eq!(asks.dismissals_of(&none, Some("b")), [Dismiss::Request { session: "s", request: "b" }]);
        assert!(asks.dismissals_of(&none, Some("gone")).is_empty());
        assert_eq!(asks.dismissals_of(&none, None).len(), 2);
        let held: std::collections::HashSet<String> = [asks.hold_of(&Dismiss::Request { session: "s", request: "b" })].into();
        assert!(asks.dismissals_of(&held, Some("b")).is_empty(), "a dismissal already on its way is not sent twice");
        let wait = Decision { kind: "turn".into(), session_id: "s".into(), ..Default::default() };
        assert_eq!(wait.dismissals_of(&none, None), [Dismiss::Stopped { session: "s" }]);
        assert!(wait.dismissals_of(&none, Some("a")).is_empty());
        assert_eq!(asks.seen_of(&none, Some("b")), [(asks.id(), asks.since.clone(), vec!["b".to_string()])], "dismissing one question settles only that one");
        assert!(wait.is_session_wait() && !asks.is_session_wait());
        let parked = Decision { kind: "parked".into(), work_item: "p-W1".into(), session_id: "s".into(), ..Default::default() };
        assert!(!parked.is_session_wait(), "a parked item is not the chat's wait");
        let stopped = decision(r#"{"group":"stopped","sessionId":"s"}"#);
        assert_eq!(stopped.dismissals_of(&none, None), [Dismiss::Stopped { session: "s" }]);
    }

    #[test]
    fn not_now_dismisses_what_the_item_is() {
        let parked = Decision { work_item: "p-W1".into(), session_id: "s".into(), host: "h2".into(), ..Default::default() };
        assert_eq!(parked.dismissals(), [Dismiss::Parked { work_item: "p-W1", host: "h2" }]);
        let wait = Decision { kind: "turn".into(), work_item: "p-W1".into(), session_id: "s".into(), host: "h2".into(), ..Default::default() };
        assert!(!wait.is_parked(), "a turn that ended waiting on you while holding an item is a wait, not a parked item");
        assert_eq!(wait.dismissals(), [Dismiss::Stopped { session: "s" }]);
        let held_ask = decision(r#"{"key":"ask:ask-1","group":"waiting","sessionId":"s","kind":"ask","answerable":true,"requests":[{"id":"ask-1","kind":"ask"}],"workItem":"p-W1","ledgerKey":"p"}"#);
        assert!(!held_ask.is_parked(), "a question from a session that holds an item is still that session's question");
        assert_eq!(held_ask.dismissals_of(&Default::default(), Some("ask-1")), [Dismiss::Request { session: "s", request: "ask-1" }]);
        let asks = decision(r#"{"sessionId":"s","answerable":true,"requests":[{"id":"a"},{"id":"b"}]}"#);
        assert_eq!(asks.dismissals(), [Dismiss::Request { session: "s", request: "a" }, Dismiss::Request { session: "s", request: "b" }]);
        assert_eq!(asks.not_now_label(&Default::default()), "Not now for all 2");
        let next = decision(r#"{"sessionId":"s","answerable":true,"requests":[{"id":"b"}]}"#);
        assert_eq!(asks.id(), next.id());
        assert_ne!(asks.hold_key(), next.hold_key());
        let grown = decision(r#"{"sessionId":"s","answerable":true,"requests":[{"id":"a"},{"id":"c"}]}"#);
        assert_eq!(asks.hold_key(), grown.hold_key());
        assert!(grown.holds(&asks.hold_key()));
        assert!(!next.holds(&asks.hold_key()));
        let held: std::collections::HashSet<String> = [request_hold("s", "b")].into();
        assert_eq!(asks.open_dismissals(&held), [Dismiss::Request { session: "s", request: "a" }]);
        let stopped = decision(r#"{"group":"stopped","sessionId":"s"}"#);
        assert_eq!(stopped.dismissals(), [Dismiss::Stopped { session: "s" }]);
        assert_eq!(stopped.not_now_label(&Default::default()), "Not now");
        let held: std::collections::HashSet<String> = [stopped.hold_key()].into();
        assert!(stopped.open_dismissals(&held).is_empty());
        let later = decision(r#"{"group":"stopped","sessionId":"s","kind":"stopped","reason":"stopped again","since":"2026-11-24T11:00:00Z"}"#);
        assert_eq!(later.id(), stopped.id());
        assert!(!later.holds(&stopped.hold_key()));
        assert_eq!(later.open_dismissals(&held).len(), 1);
        let a = Decision { kind: "parked".into(), session_id: "s".into(), work_item: "p-A".into(), host: "h2".into(), reason: "pick".into(), ..Default::default() };
        let b = Decision { work_item: "p-B".into(), ..a.clone() };
        let group = Decision { covers: vec![a.clone(), b.clone()], ..a.clone() };
        let doubtful = group.hold_of(&group.dismissals()[1]);
        assert_eq!(doubtful, parked_hold("h2", "p-B"));
        let held: std::collections::HashSet<String> = [doubtful.clone()].into();
        assert_eq!(group.open_dismissals(&held), [Dismiss::Parked { work_item: "p-A", host: "h2" }]);
        assert!(b.holds(&doubtful) && group.holds(&doubtful) && !a.holds(&doubtful));
        assert!(b.open_dismissals(&held).is_empty());
    }

    #[test]
    fn a_review_item_is_shown_but_never_answered_here() {
        let d = decision(r#"{"group":"review","key":"review:p:p-W3","sessionId":"s","answerable":true,"requests":[{"id":"r","questions":[{"question":"Q","suggested":0,"options":[{"id":"a","label":"A"}]}]}]}"#);
        assert!(d.is_review());
        assert_eq!(d.group_title(), "Waiting for your review");
        assert_eq!(d.recommended(), None);
        assert_eq!(d.id(), "review:p:p-W3");
        assert!(decision(r#"{"group":"waiting","key":"review:p:p-W4"}"#).is_review());
        let other = decision(r#"{"group":"review","key":"review:p:p-W5","sessionId":"s","workItem":"p-W5"}"#);
        let mine = decision(r#"{"group":"review","key":"review:p:p-W3","sessionId":"s","workItem":"p-W3"}"#);
        assert_ne!(mine.hold_key(), other.hold_key());
        assert!(mine.holds(&mine.hold_key()) && !other.holds(&mine.hold_key()));
        let elsewhere = Decision { host: "h2".into(), ..mine.clone() };
        assert!(!elsewhere.holds(&mine.hold_key()));
    }

    #[test]
    fn decisions_are_grouped_then_oldest_first_and_reasons_lose_the_item_prefix() {
        let mut list = vec![
            decision(r#"{"group":"waiting","sessionId":"b","since":"2026-11-24T10:00:00Z"}"#),
            decision(r#"{"group":"review","sessionId":"r","since":"2026-11-24T08:00:00Z"}"#),
            decision(r#"{"group":"waiting","sessionId":"a","since":"2026-11-24T09:00:00Z"}"#),
            decision(r#"{"group":"stopped","sessionId":"c","since":"2026-11-24T11:00:00Z"}"#),
        ];
        order(&mut list);
        let ids: Vec<&str> = list.iter().map(|d| d.session_id.as_str()).collect();
        assert_eq!(ids, ["c", "a", "b", "r"]);
        let d = decision(r#"{"workItem":"p-W1","reason":"p-W1 waits on you: pick a name"}"#);
        assert_eq!(d.reason_text(), "pick a name");
    }

    fn serve(routes: Vec<(&'static str, u16, &'static str)>) -> String {
        serve_on(std::net::TcpListener::bind("127.0.0.1:0").unwrap(), routes)
    }

    fn listener_on_a_404_port() -> std::net::TcpListener {
        (1024..=u16::MAX).filter(|port| port.to_string().contains("404")).find_map(|port| std::net::TcpListener::bind(("127.0.0.1", port)).ok()).expect("a free port with 404 in it")
    }

    fn serve_on(listener: std::net::TcpListener, routes: Vec<(&'static str, u16, &'static str)>) -> String {
        serve_with(listener, routes, |path| path.contains("host=slow"))
    }

    fn serve_with(listener: std::net::TcpListener, routes: Vec<(&'static str, u16, &'static str)>, slow: fn(&str) -> bool) -> String {
        use std::io::{BufRead, BufReader, Write};
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let stream = stream.unwrap();
                let routes = routes.clone();
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    loop {
                        let mut h = String::new();
                        reader.read_line(&mut h).unwrap();
                        if h.trim().is_empty() {
                            break;
                        }
                    }
                    let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
                    let (status, body) = routes.iter().find(|r| r.0 == path).map(|r| (r.1, r.2)).unwrap_or((404, r#"{"error":{"code":"unknown_route","message":"no"}}"#));
                    if slow(&path) {
                        std::thread::sleep(std::time::Duration::from_secs(9));
                    }
                    let mut stream = stream;
                    let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                });
            }
        });
        base
    }

    #[test]
    fn the_inbox_reads_this_computer_and_each_connected_one_by_its_own_ids() {
        let base = serve(vec![
            ("/api/v1/decisions", 200, r#"{"decisions":[{"group":"waiting","sessionId":"local","since":"2026-11-24T10:00:00Z"}],"leadHandling":[]}"#),
            ("/api/v1/hosts", 200, r#"{"host":{"id":"h1","name":"studio"},"hosts":[{"id":"h2","name":"forge","state":"connected"},{"id":"h3","name":"old","state":"connected"},{"id":"h4","name":"off","state":"unreachable"},{"id":"h5","name":"legacy","state":"incompatible"}]}"#),
            (
                "/api/v1/decisions?host=h2",
                200,
                r#"{"decisions":[
                    {"group":"stopped","kind":"parked","sessionId":"remote","projectId":"p","workItem":"p-W2","reason":"p-W2 waits on you: pick a bucket","holdsUp":["w"]},
                    {"group":"stopped","kind":"parked","sessionId":"remote","projectId":"p","workItem":"p-W3","reason":"p-W3 waits on you: pick a bucket"},
                    {"group":"waiting","sessionId":"h1::local","since":"2026-11-24T10:00:00Z"}],
                  "leadHandling":[{"sessionId":"crew","heldBy":"lead","reason":"run tests"}]}"#,
            ),
        ]);
        let inbox = read_all(&Client::new(&base, "t"));
        let rows: Vec<(&str, &str, &str)> = inbox.decisions.iter().map(|d| (d.session_id.as_str(), d.project_id.as_str(), d.host.as_str())).collect();
        assert_eq!(rows, [("h2::remote", "h2::p", "h2"), ("local", "", "")]);
        assert_eq!(inbox.decisions[0].holds_up, ["h2::w"]);
        assert_eq!(inbox.decisions[0].reason, "pick a bucket");
        assert_eq!(inbox.decisions[0].dismissals(), [Dismiss::Parked { work_item: "p-W2", host: "h2" }, Dismiss::Parked { work_item: "p-W3", host: "h2" }]);
        assert_eq!(inbox.decisions[0].not_now_label(&Default::default()), "Not now for all 2");
        assert_eq!(inbox.lead_handling[0].session_id, "h2::crew");
        assert_eq!(inbox.lead_handling[0].held_by, "h2::lead");
        assert_eq!(inbox.notes, ["old runs an older Agenthail without the Inbox.", "off isn't answering, so its decisions aren't shown.", "legacy runs an older Agenthail without the Inbox."]);
        assert!(!inbox.failed, "an older or unanswering computer isn't read again at once");
    }

    fn read_all(client: &Client) -> Inbox {
        let (tx, rx) = std::sync::mpsc::channel();
        client.inbox(&Reading::default(), move |r| tx.send(r).is_ok());
        rx.iter().fold(None, |was: Option<Inbox>, r| Some(Inbox::merged(was.as_ref(), r, std::time::Instant::now()))).unwrap_or_default()
    }

    fn part(host: &str, page: &str) -> Read {
        Read::Part(Part::of(host, &format!("{host}-name"), "h1", Ok(serde_json::from_str(page).unwrap())))
    }

    fn unread(host: &str, why: Unread) -> Read {
        Read::Part(Part::of(host, &format!("{host}-name"), "h1", Err(why)))
    }

    fn listed(hosts: &[&str]) -> Read {
        Read::Paired(Some(hosts.iter().map(|h| h.to_string()).collect()))
    }

    fn merge(shown: Inbox, reads: impl IntoIterator<Item = Read>) -> Inbox {
        reads.into_iter().fold(shown, |was, r| Inbox::merged(Some(&was), r, std::time::Instant::now()))
    }

    fn earlier() -> std::time::Instant {
        std::time::Instant::now().checked_sub(std::time::Duration::from_millis(1)).unwrap()
    }

    fn stale(shown: Inbox, started: std::time::Instant, reads: impl IntoIterator<Item = Read>) -> Inbox {
        reads.into_iter().fold(shown, |was, r| Inbox::merged(Some(&was), r, started))
    }

    fn ids(inbox: &Inbox) -> Vec<&str> {
        inbox.decisions.iter().map(|d| d.session_id.as_str()).collect()
    }

    #[test]
    fn a_computer_that_did_not_answer_keeps_the_work_its_lead_holds() {
        let rows = |i: &Inbox| -> Vec<(String, Vec<String>)> { i.lead_handling.iter().map(|h| (h.session_id.clone(), h.hosts.clone())).collect() };
        let held = r#"{"leadHandling":[{"sessionId":"crew","heldBy":"lead","workItem":"W-crew"},{"sessionId":"","heldBy":"lead","workItem":"W-none"}]}"#;
        let mut shown = merge(Inbox::default(), [part("", r#"{"leadHandling":[{"sessionId":"here","heldBy":"lead","workItem":"W-here"}]}"#), listed(&["h2"]), part("h2", held)]);
        let both = [("here".to_string(), vec![String::new()]), ("h2::crew".into(), vec!["h2".into()]), (String::new(), vec!["h2".into()])];
        assert_eq!(rows(&shown), both);
        for why in [Unread::Failed, Unread::Away, Unread::Older] {
            shown = merge(shown, [unread("h2", why)]);
            assert_eq!(rows(&shown), both, "kept by the computer that reported it, once");
            assert!(!shown.read.contains(&"h2".to_string()));
        }
        shown = merge(shown, [part("h2", "{}")]);
        assert_eq!(rows(&shown), [("here".to_string(), vec![String::new()])], "a computer that answers again says what its lead holds now");
        assert!(!shown.failed);
    }

    #[test]
    fn needs_you_has_no_count_until_this_computer_answers() {
        assert_eq!(needs_count(None, 0), None, "nothing read yet");
        let answered = merge(Inbox::default(), [listed(&["h2"]), part("h2", "{}")]);
        assert_eq!(needs_count(Some(&answered), 0), None, "a paired computer answering first doesn't say nothing needs you");
        assert_eq!(needs_count(Some(&merge(answered.clone(), [part("", "{}")])), 1), Some(1));
        for why in [Unread::Failed, Unread::Away] {
            let failed = merge(answered.clone(), [unread("", why)]);
            assert_eq!((own(Some(&failed)), needs_count(Some(&failed), 3)), (Own::Failed, None), "a failed first read gives no number");
            let good = merge(failed, [part("", "{}")]);
            assert_eq!(needs_count(Some(&good), 2), Some(2));
            assert_eq!(needs_count(Some(&merge(good, [unread("", why)])), 2), Some(2), "a failed read after a good one keeps the last good number");
        }
        assert_eq!(needs_count(Some(&merge(answered, [unread("", Unread::Older)])), 3), Some(3), "a version without decisions counts what its chats say");
    }

    #[test]
    fn a_computer_that_has_not_answered_is_only_guessed_at_before_this_one_answers_or_when_it_never_can() {
        let guesses = |i: &Inbox| (i.guesses(""), i.guesses("h2"));
        let first = merge(Inbox::default(), [listed(&["h2"])]);
        assert_eq!(guesses(&first), (true, true), "nothing read yet");
        assert_eq!(guesses(&merge(first.clone(), [unread("", Unread::Failed)])), (true, true));
        let here = merge(first, [part("", "{}")]);
        assert_eq!(guesses(&here), (false, false), "it has not answered yet");
        for why in [Unread::Failed, Unread::Away] {
            assert_eq!(guesses(&merge(here.clone(), [unread("h2", why)])), (false, false));
        }
        assert_eq!(guesses(&merge(here.clone(), [unread("h2", Unread::Older)])), (false, true), "its version has no decisions to send");
        assert_eq!(guesses(&merge(here.clone(), [part("h2", "{}")])), (false, false));
        assert_eq!(guesses(&merge(here, [part("h2", "{}"), unread("h2", Unread::Older)])), (false, false), "what it last sent still stands");
    }

    #[test]
    fn each_computer_lands_on_its_own_and_one_still_being_read_keeps_what_it_last_sent() {
        let mut shown = merge(Inbox::default(), [part("", r#"{"decisions":[{"group":"waiting","sessionId":"here","since":"2026-11-24T10:00:00Z"}]}"#)]);
        assert_eq!(ids(&shown), ["here"], "this computer shows before the computer list or the others answer");
        assert!(shown.notes.is_empty() && !shown.failed, "a computer still being read is not a failure");
        assert!(shown.pending, "but the inbox isn't whole yet");
        shown = merge(shown, [listed(&["h2", "h3"]), part("h3", r#"{"decisions":[{"group":"waiting","sessionId":"far","since":"2026-11-24T09:00:00Z"}]}"#)]);
        assert!(shown.pending, "until every listed computer has answered once");
        shown = merge(shown, [part("h2", r#"{"decisions":[{"group":"waiting","sessionId":"near","since":"2026-11-24T08:00:00Z"}]}"#)]);
        assert!(!shown.pending);
        assert_eq!(ids(&shown), ["h2::near", "h3::far", "here"]);
        assert_eq!(shown.read, ["", "h2", "h3"]);

        shown = merge(shown, [part("", "{}")]);
        assert_eq!(ids(&shown), ["h2::near", "h3::far"], "a need this computer cleared leaves while the others are still out");

        shown = merge(shown, [unread("h2", Unread::Failed)]);
        assert_eq!(ids(&shown), ["h2::near", "h3::far"], "a computer that didn't answer keeps what it last sent");
        assert_eq!(shown.notes, ["h2-name didn't answer this time, so what it last sent is shown."]);
        assert_eq!(shown.read, ["", "h3"]);
        assert!(shown.failed, "and it's read again soon");
        assert_eq!(merge(shown.clone(), [unread("h4", Unread::Failed), listed(&["h2", "h3"])]).notes, ["h2-name didn't answer this time, so what it last sent is shown."], "a computer not in the list isn't shown");

        shown = merge(shown, [unread("h3", Unread::Away)]);
        assert_eq!(ids(&shown), ["h2::near", "h3::far"], "a computer listed as not answering keeps what it last sent");
        assert_eq!(shown.notes[1], "h3-name didn't answer this time, so what it last sent is shown.");
        shown = merge(shown, [unread("h3", Unread::Older)]);
        assert_eq!(ids(&shown), ["h2::near", "h3::far"], "so does one that now runs an older Agenthail");
        assert_eq!(shown.notes[1], "h3-name runs an older Agenthail without the Inbox, so what it last sent is shown.");
        assert_eq!(merge(Inbox::default(), [listed(&["h3"]), unread("h3", Unread::Older)]).notes, ["h3-name runs an older Agenthail without the Inbox."]);

        shown = merge(shown, [Read::Paired(None)]);
        assert_eq!(ids(&shown), ["h2::near", "h3::far"], "a computer list that couldn't be read unpairs nothing");
        assert!(!shown.pending, "and says so in a note instead");
        assert_eq!(shown.notes[0], "Couldn't list the paired computers just now, so what they last sent is shown.");
        assert!(shown.failed);
        assert_eq!(merge(Inbox::default(), [part("", "{}"), Read::Paired(None)]).notes, ["Couldn't list the paired computers, so their decisions aren't shown."]);
        assert_eq!(merge(Inbox::default(), [part("", "{}"), listed(&["h2"]), part("h2", "{}"), Read::Paired(None)]).notes, ["Couldn't list the paired computers, so their decisions aren't shown."], "a paired computer with nothing kept isn't said to be shown");
        assert!(merge(Inbox::default(), [listed(&[])]).pending, "this computer not read yet is still pending");

        shown.settled("h2::near", None, &[], &[]);
        shown = merge(shown, [listed(&["h2"])]);
        assert_eq!(ids(&shown), Vec::<&str>::new(), "what you acted on stays off, and a computer no longer paired goes");
        assert_eq!(shown.notes, ["h2-name's decisions couldn't be read, so they aren't shown."], "with nothing of it left to show, its note says so");
        assert_eq!(shown.parts.iter().map(|p| p.host.as_str()).collect::<Vec<_>>(), ["", "h2"]);
        assert!(!merge(shown.clone(), [part("h2", "{}")]).failed, "a list read again clears the failure");

        shown = merge(shown, [listed(&[])]);
        assert_eq!(shown.parts.len(), 1, "no paired computers listed shows none of theirs");
    }

    #[test]
    fn a_slow_computer_does_not_hold_back_this_ones_decisions() {
        use std::time::{Duration, Instant};
        let base = serve(vec![
            ("/api/v1/decisions", 200, r#"{"decisions":[{"group":"waiting","sessionId":"here"}]}"#),
            ("/api/v1/hosts", 200, r#"{"host":{"id":"h1","name":"studio"},"hosts":[{"id":"slow","name":"stuck","state":"connected"},{"id":"h2","name":"forge","state":"connected"}]}"#),
            ("/api/v1/decisions?host=slow", 200, r#"{"decisions":[{"group":"waiting","sessionId":"late"}]}"#),
            ("/api/v1/decisions?host=h2", 200, r#"{"decisions":[{"group":"waiting","sessionId":"remote"}]}"#),
        ]);
        let client = Client::new(&base, "t");
        let reading = Reading::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let send = move |r: Read| tx.send(r).is_ok();
        let started = Instant::now();
        client.inbox(&reading, send.clone());
        assert!(started.elapsed() < Duration::from_millis(100), "a read hands its work to its own threads, took {:?}", started.elapsed());
        let mut first: Vec<Read> = (0..3).map(|_| rx.recv_timeout(Duration::from_secs(2)).unwrap()).collect();
        assert!(started.elapsed() < Duration::from_secs(2), "this computer, the list and the quick paired computer all land without the slow one, took {:?}", started.elapsed());
        first.sort_by(|a, b| a.key().cmp(b.key()));
        assert_eq!(first.iter().map(Read::key).collect::<Vec<_>>(), ["", "#paired", "h2"]);
        let shown = first.into_iter().fold(Inbox::default(), |was, r| Inbox::merged(Some(&was), r, Instant::now()));
        assert_eq!(shown.paired, Some(vec!["slow".to_string(), "h2".into()]));
        assert_eq!(ids(&shown), ["h2::remote", "here"], "a computer lands as soon as it answers");
        assert!(shown.pending, "while the slow one hasn't answered yet");

        let again = Instant::now();
        client.inbox(&reading, send.clone());
        let mut next: Vec<String> = (0..3).map(|_| rx.recv_timeout(Duration::from_secs(2)).unwrap().key().to_string()).collect();
        next.sort();
        assert!(again.elapsed() < Duration::from_secs(2));
        assert_eq!(next, ["", "#paired", "h2"], "the next read doesn't ask the slow computer again while it's still being read");
        drop(send);
        let Read::Part(late) = rx.recv_timeout(Duration::from_secs(8)).unwrap() else { panic!("a computer's part") };
        assert_eq!((late.host.as_str(), late.failed), ("slow", true));
        assert!(rx.recv_timeout(Duration::from_secs(1)).is_err(), "the slow computer was read once");
        assert!(reading.missed("slow") && !reading.missed("slow"), "a read that skipped it is owed once it lands");
        assert!(reading.take("slow"), "and is read again on the next read");
    }

    #[test]
    fn a_project_batch_of_reviews_is_one_decision_per_item() {
        let page: Page = serde_json::from_str(
            r#"{"decisions":[{"key":"review:project:p-1","group":"review","sessionId":"","projectId":"p-1","kind":"review","reason":"2 to review","since":"2026-11-28T10:00:00Z","ledgerKey":"project:p-1",
                "reviews":[{"workItem":"p-W4","title":"Export rows","holder":"worker","since":"2026-11-28T10:00:00Z","passed":"Checked live; over to you","phase":"check","proof":{"pass":2},"prs":[{"number":7,"url":"https://github.com/o/r/pull/7"}],"brief":{"changed":"x"}},
                           {"workItem":"p-W5","title":"Import rows","since":"2026-11-28T11:00:00Z","brief":null},
                           {"workItem":"p-W6","title":"Rows","since":"2026-11-28T12:00:00Z","feature":true,"items":[
                               {"workItem":"p-W7","title":"Sort rows","holder":"sorter","since":"2026-11-28T12:30:00Z","parent":"p-W6"},
                               {"workItem":"p-W8","title":"Row tools","since":"2026-11-28T12:40:00Z","parent":"p-W6","feature":true},
                               {"workItem":"p-W9","title":"Filter rows","since":"2026-11-28T12:50:00Z","parent":"p-W8"}]}]}],"leadHandling":[]}"#,
        )
        .unwrap();
        let mut inbox = Inbox::default();
        inbox.add(page, "h2", "forge", "h1");
        inbox.settle();
        let rows: Vec<(String, String, String, String, String, String)> = inbox.decisions.iter().map(|d| (d.key.clone(), d.work_item.clone(), d.ledger_key.clone(), d.session_id.clone(), d.reason.clone(), d.work_title.clone())).collect();
        assert_eq!(
            rows,
            [
                ("review:project:p-1:p-W4".into(), "p-W4".into(), "project:p-1".into(), "h2::worker".into(), "Checked live; over to you".into(), "Export rows".into()),
                ("review:project:p-1:p-W5".into(), "p-W5".into(), "project:p-1".into(), String::new(), "Ready for review".into(), "Import rows".into()),
                ("review:project:p-1:p-W6".into(), "p-W6".into(), "project:p-1".into(), String::new(), "Ready for review".into(), "Rows".into()),
                ("review:project:p-1:p-W7".into(), "p-W7".into(), "project:p-1".into(), "h2::sorter".into(), "Ready for review".into(), "Sort rows".into()),
                ("review:project:p-1:p-W8".into(), "p-W8".into(), "project:p-1".into(), String::new(), "Ready for review".into(), "Row tools".into()),
                ("review:project:p-1:p-W9".into(), "p-W9".into(), "project:p-1".into(), String::new(), "Ready for review".into(), "Filter rows".into()),
            ],
            "an item under a feature is yours to review on its own too"
        );
        let (w6, w8) = ("review:project:p-1:p-W6".to_string(), "review:project:p-1:p-W8".to_string());
        assert_eq!(inbox.decisions.iter().map(|d| d.under.clone()).collect::<Vec<_>>(), [vec![], vec![], vec![], vec![w6.clone()], vec![w6.clone()], vec![w8.clone(), w6.clone()]]);
        let items = |i: &Inbox| i.decisions.iter().map(|d| d.work_item.clone()).collect::<Vec<_>>();
        let mut sent_back = inbox.clone();
        let w6_only: Vec<(String, String)> = inbox.covered(&w6).into_iter().filter(|(c, _)| *c == w6).collect();
        sent_back.settled(&w6, None, &w6_only, &[]);
        assert_eq!(items(&sent_back), ["p-W4", "p-W5", "p-W7", "p-W8", "p-W9"], "sending a feature back leaves its items to review");
        let mut inner = inbox.clone();
        inner.settled(&w8, None, &inbox.covered(&w8), &[]);
        assert_eq!(items(&inner), ["p-W4", "p-W5", "p-W6", "p-W7"], "approving a feature inside another approves only what is under it");
        let mut approved = inbox.clone();
        let covered = inbox.covered(&w6);
        approved.decisions.iter_mut().filter(|d| d.work_item == "p-W9").for_each(|d| d.since = "2026-11-28T13:00:00Z".into());
        approved.settled(&w6, None, &covered, &[]);
        assert_eq!(items(&approved), ["p-W4", "p-W5", "p-W9"], "approving a feature approves what was under it when you pressed, not an item resubmitted since");
        let mut relisted = inbox.clone();
        let acted = relisted.covered("review:project:p-1:p-W4");
        relisted.decisions.iter_mut().filter(|d| d.work_item == "p-W4").for_each(|d| d.since = "2026-11-28T14:00:00Z".into());
        relisted.settled("review:project:p-1:p-W4", None, &acted, &[]);
        assert_eq!(items(&relisted)[0], "p-W4", "a confirmation for an earlier submit leaves the newer one listed");
        let mut plain = inbox.clone();
        plain.settled("review:project:p-1:p-W5", None, &[], &[]);
        assert!(!items(&plain).contains(&"p-W5".to_string()));
        let w4 = &inbox.decisions[0];
        assert!(w4.is_review() && w4.reviews.is_empty());
        assert_eq!((w4.host.as_str(), w4.project_id.as_str(), w4.since.as_str(), w4.phase.as_str()), ("h2", "h2::p-1", "2026-11-28T10:00:00Z", "check"));
        assert_eq!((w4.proof_line().as_deref(), w4.prs.len()), (Some("2 passed"), 1));
        let t = crate::review::target(w4).unwrap();
        assert_eq!((t.ledger_key.as_str(), t.work_item.as_str(), t.host.as_str()), ("project:p-1", "p-W4", "h2"));
        let work = crate::derive::Work { id: "p-W4".into(), project: "p-1".into(), ledger_key: "project:p-1".into(), ..Default::default() };
        assert_eq!(crate::review::find_of_work(&inbox.decisions, &work).map(|d| d.key.as_str()), Some("review:project:p-1:p-W4"));
    }

    #[test]
    fn a_row_both_computers_reported_stays_while_either_still_reports_it() {
        let row = r#"{"decisions":[],"leadHandling":[{"sessionId":"h2::crew","heldBy":"h2::lead","workItem":"W1","ledgerKey":"k"}]}"#;
        let both = merge(Inbox::default(), [part("", row), listed(&["h2"]), part("h2", row)]);
        assert_eq!(both.lead_handling.len(), 1);
        assert_eq!(both.lead_handling[0].hosts, ["", "h2"]);
        let local_cleared = merge(both, [part("", "{}")]);
        assert_eq!(local_cleared.lead_handling.iter().map(|h| h.hosts.clone()).collect::<Vec<_>>(), [vec!["h2".to_string()]], "forge still reports it while unread");
        let both_cleared = merge(local_cleared, [part("h2", "{}")]);
        assert!(both_cleared.lead_handling.is_empty());
    }

    #[test]
    fn this_computers_decisions_land_before_a_slow_computer_list() {
        use std::time::{Duration, Instant};
        let base = serve_with(
            std::net::TcpListener::bind("127.0.0.1:0").unwrap(),
            vec![("/api/v1/decisions", 200, r#"{"decisions":[{"group":"waiting","sessionId":"here"}]}"#), ("/api/v1/hosts", 200, r#"{"host":{"id":"h1","name":"studio"},"hosts":[]}"#)],
            |path| path == "/api/v1/hosts",
        );
        let (client, reading) = (Client::new(&base, "t"), Reading::default());
        reading.know("h1");
        let (tx, rx) = std::sync::mpsc::channel();
        let started = Instant::now();
        std::thread::spawn(move || client.inbox(&reading, move |r| tx.send((r, Instant::now())).is_ok()));
        let (here, at) = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(here.key(), "");
        assert!(at - started < Duration::from_secs(1), "this computer's decisions don't wait for the computer list, took {:?}", at - started);
        let (list, _) = rx.recv_timeout(Duration::from_secs(8)).unwrap();
        assert!(matches!(list, Read::Paired(None)), "the list that timed out comes after: {list:?}");
    }

    #[test]
    fn the_first_read_of_this_computer_and_the_list_land_on_their_own() {
        use std::time::{Duration, Instant};
        for slow in ["/api/v1/hosts", "/api/v1/decisions"] {
            let routes = vec![("/api/v1/decisions", 200, r#"{"decisions":[{"group":"waiting","sessionId":"here"}]}"#), ("/api/v1/hosts", 200, r#"{"host":{"id":"h1","name":"studio"},"hosts":[]}"#)];
            let base = if slow == "/api/v1/hosts" { serve_with(std::net::TcpListener::bind("127.0.0.1:0").unwrap(), routes, |p| p == "/api/v1/hosts") } else { serve_with(std::net::TcpListener::bind("127.0.0.1:0").unwrap(), routes, |p| p == "/api/v1/decisions") };
            let (tx, rx) = std::sync::mpsc::channel();
            let started = Instant::now();
            Client::new(&base, "t").inbox(&Reading::default(), move |r| tx.send(r.key().to_string()).is_ok());
            let first = rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(first, if slow == "/api/v1/hosts" { "" } else { "#paired" }, "with {slow} slow the other lands first");
            assert!(started.elapsed() < Duration::from_secs(1), "with {slow} slow, took {:?}", started.elapsed());
        }
    }

    #[test]
    fn a_known_paired_computer_is_read_while_the_computer_list_is_slow() {
        use std::time::{Duration, Instant};
        let base = serve_with(
            std::net::TcpListener::bind("127.0.0.1:0").unwrap(),
            vec![
                ("/api/v1/decisions", 200, r#"{"decisions":[]}"#),
                ("/api/v1/hosts", 200, r#"{"host":{"id":"h1","name":"studio"},"hosts":[{"id":"h2","name":"forge","state":"connected"}]}"#),
                ("/api/v1/decisions?host=h2", 200, r#"{"decisions":[{"group":"waiting","sessionId":"remote"}]}"#),
            ],
            |path| path == "/api/v1/hosts",
        );
        let (client, reading) = (Client::new(&base, "t"), Reading::default());
        reading.know("h1");
        reading.connect(&[("h2".into(), "forge".into())], 0);
        let (older, newer) = (reading.list_started(), reading.list_started());
        reading.connect(&[("h2".into(), "forge".into())], newer);
        reading.connect(&[], older);
        assert_eq!(reading.connected().len(), 1, "an older list landing late doesn't replace a newer one");
        let (tx, rx) = std::sync::mpsc::channel();
        let started = Instant::now();
        client.inbox(&reading, move |r| tx.send((r.key().to_string(), Instant::now())).is_ok());
        let mut first: Vec<(String, Instant)> = (0..2).map(|_| rx.recv_timeout(Duration::from_secs(2)).unwrap()).collect();
        first.sort();
        assert_eq!(first.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["", "h2"]);
        assert!(first.iter().all(|(_, at)| *at - started < Duration::from_secs(1)), "a computer the last list named is read without waiting for this list");
        assert_eq!(rx.recv_timeout(Duration::from_secs(8)).unwrap().0, "#paired");
        assert!(rx.recv_timeout(Duration::from_secs(1)).is_err(), "and the list doesn't read it a second time");
    }

    #[test]
    fn paired_computers_land_while_this_computers_read_is_slow() {
        use std::time::{Duration, Instant};
        let base = serve_with(
            std::net::TcpListener::bind("127.0.0.1:0").unwrap(),
            vec![
                ("/api/v1/decisions", 200, r#"{"decisions":[{"group":"waiting","sessionId":"here"}]}"#),
                ("/api/v1/hosts", 200, r#"{"host":{"id":"h1","name":"studio"},"hosts":[{"id":"h2","name":"forge","state":"connected"}]}"#),
                ("/api/v1/decisions?host=h2", 200, r#"{"decisions":[{"group":"waiting","sessionId":"remote"}]}"#),
            ],
            |path| path == "/api/v1/decisions",
        );
        let (client, reading) = (Client::new(&base, "t"), Reading::default());
        reading.know("h1");
        let (tx, rx) = std::sync::mpsc::channel();
        let started = Instant::now();
        std::thread::spawn(move || client.inbox(&reading, move |r| tx.send((r.key().to_string(), Instant::now())).is_ok()));
        let first: Vec<(String, Instant)> = (0..2).map(|_| rx.recv_timeout(Duration::from_secs(2)).unwrap()).collect();
        assert_eq!(first.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["#paired", "h2"]);
        assert!(first.iter().all(|(_, at)| *at - started < Duration::from_secs(1)), "the paired computers don't wait for this one");
        assert_eq!(rx.recv_timeout(Duration::from_secs(8)).unwrap().0, "", "this computer's read lands when it ends");
    }

    #[test]
    fn a_need_both_computers_report_stays_until_both_clear_it() {
        let at = |since: &str| format!(r#"{{"decisions":[{{"group":"waiting","sessionId":"h2::crew","since":"{since}"}}]}}"#);
        let mut shown = merge(Inbox::default(), [part("", &at("2026-11-24T10:00:00Z")), listed(&["h2"]), part("h2", &at("2026-11-24T10:00:00Z"))]);
        assert_eq!(ids(&shown), ["h2::crew"]);
        shown = merge(shown, [part("h2", "{}")]);
        assert_eq!(ids(&shown), ["h2::crew"], "this computer still reports it");

        shown = merge(shown, [part("", &at("2026-11-24T09:59:59Z")), part("h2", &at("2026-11-24T10:00:00.5Z"))]);
        assert_eq!(shown.decisions.iter().map(|d| d.since.as_str()).collect::<Vec<_>>(), ["2026-11-24T10:00:00.5Z"], "the copy from its own computer shows");
        let before = earlier();
        shown.settled("h2::crew", None, &[], &[]);
        assert!(shown.parts.iter().all(|p| p.decisions.is_empty()), "acting on it clears every copy no newer than the one shown");
        shown = merge(shown, [unread("h2", Unread::Failed)]);
        assert!(shown.decisions.is_empty(), "and a later read of the other computer doesn't bring one back");
        shown = stale(shown, before, [part("", r#"{"decisions":[{"group":"waiting","sessionId":"h2::crew","since":"2026-11-24T09:59:59Z"},{"group":"waiting","sessionId":"other","since":"2026-11-24T10:01:00Z"}]}"#)]);
        assert_eq!(ids(&shown), ["other"], "nor does a read that started before the action, while what else it says lands");
        shown = merge(shown, [part("", &at("2026-11-24T10:05:00Z"))]);
        assert_eq!(ids(&shown), ["h2::crew"], "a newer need for it shows again");
    }

    #[test]
    fn what_you_acted_on_stays_off_even_when_it_left_before_the_confirmation() {
        let need = r#"{"decisions":[{"key":"turn:crew","group":"waiting","sessionId":"h2::crew","since":"2026-11-24T10:00:00Z"}]}"#;
        let mut shown = merge(Inbox::default(), [part("", need), listed(&["h2"]), part("h2", need)]);
        let acted: Vec<_> = shown.decisions.iter().flat_map(Decision::seen).collect();
        shown = merge(shown, [part("h2", "{}"), part("", "{}")]);
        let before = earlier();
        shown.settled("turn:crew", None, &[], &acted);
        shown = stale(shown, before, [part("", r#"{"decisions":[{"key":"turn:crew","group":"waiting","sessionId":"h2::crew","since":"2026-11-24T10:00:00Z"},{"group":"waiting","sessionId":"other","since":"2026-11-24T10:01:00Z"}]}"#)]);
        assert_eq!(ids(&shown), ["other"], "an older read can't bring it back, and what else it says lands");
        shown = merge(shown, [part("h2", r#"{"decisions":[{"key":"turn:crew","group":"waiting","sessionId":"h2::crew","since":"2026-11-24T10:02:00Z"}]}"#)]);
        assert_eq!(ids(&shown), ["other", "h2::crew"], "a newer need for it shows");
    }

    #[test]
    fn answering_one_question_leaves_a_new_one_from_the_same_session() {
        let asking = |requests: &str| format!(r#"{{"decisions":[{{"key":"turn:s","group":"waiting","sessionId":"s","since":"2026-11-24T10:00:00Z","requests":[{requests}]}}]}}"#);
        let mut shown = merge(Inbox::default(), [part("", &asking(r#"{"id":"A"}"#))]);
        let acted: Vec<_> = shown.decisions.iter().flat_map(Decision::seen).collect();
        let mut not_now = merge(shown.clone(), [part("", &asking(r#"{"id":"A"},{"id":"B"}"#))]);
        let before = earlier();
        not_now.settled("turn:s", None, &[], &acted);
        assert_eq!(not_now.decisions.iter().flat_map(|d| d.requests.iter().map(|r| r.id.as_str())).collect::<Vec<_>>(), ["B"], "setting aside one question leaves a new one that came in meanwhile");
        let not_now = stale(not_now, before, [part("", &asking(r#"{"id":"A"},{"id":"B"}"#))]);
        assert_eq!(not_now.decisions.iter().flat_map(|d| d.requests.iter().map(|r| r.id.as_str())).collect::<Vec<_>>(), ["B"], "and on later reads");
        shown.settled("turn:s", Some("A"), &[], &acted);
        assert!(shown.decisions.is_empty());
        assert!(stale(shown.clone(), before, [part("", &asking(r#"{"id":"A"}"#))]).decisions.is_empty(), "an older read still listing the answered question doesn't bring it back");
        let next = stale(shown, before, [part("", &asking(r#"{"id":"A"},{"id":"B"}"#))]);
        assert_eq!(next.decisions.iter().flat_map(|d| d.requests.iter().map(|r| r.id.as_str())).collect::<Vec<_>>(), ["B"], "a new question shows on its own");
    }

    #[test]
    fn a_read_from_before_the_action_stays_set_aside_however_late_it_lands() {
        use std::time::{Duration, Instant};
        let need = r#"{"decisions":[{"key":"turn:crew","group":"waiting","sessionId":"h2::crew","since":"2026-11-24T10:00:00Z"}]}"#;
        let mut shown = merge(Inbox::default(), [part("", need), listed(&["h2"])]);
        let before = Instant::now();
        let acted: Vec<_> = shown.decisions.iter().flat_map(Decision::seen).collect();
        shown.settled("turn:crew", None, &[], &acted);
        let long_ago = Instant::now().checked_sub(Duration::from_secs(40)).unwrap();
        shown.cleared.iter_mut().for_each(|c| c.at = long_ago);
        let late = Inbox::merged(Some(&shown), part("", need), long_ago.checked_sub(Duration::from_secs(1)).unwrap());
        assert!(late.decisions.is_empty(), "a read that started before the action can't bring it back, even past the quick window");
        let now = Inbox::merged(Some(&shown), part("", need), before.max(Instant::now()));
        assert_eq!(ids(&now), ["h2::crew"], "a read started well after the action that still lists it shows it");
    }

    #[test]
    fn a_computer_listed_as_away_keeps_saying_so_when_an_earlier_read_lands_late() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let mut shown = Inbox::default();
        for (read, at) in [(part("", "{}"), t0), (listed(&["h2"]), t0), (unread("h2", Unread::Away), t0), (part("h2", r#"{"decisions":[{"group":"waiting","sessionId":"remote"}]}"#), t0)] {
            shown = Inbox::merged(Some(&shown), read, at);
        }
        assert_eq!(ids(&shown), ["h2::remote"], "what it answered lands");
        assert_eq!(shown.notes, ["h2-name isn't answering now, so what it last sent is shown."]);
        assert!(!shown.read.contains(&"h2".to_string()) && !shown.pending);
        shown = Inbox::merged(Some(&shown), part("h2", "{}"), t0 + Duration::from_millis(500));
        assert!(shown.notes.is_empty() && shown.read.contains(&"h2".to_string()), "a read that started after the list is the computer's own answer");
    }

    #[test]
    fn an_away_computers_late_read_lands_its_new_rows_with_the_note() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let mut shown = Inbox::default();
        for (read, at) in [
            (part("", "{}"), t0),
            (listed(&["h2"]), t0),
            (part("h2", r#"{"decisions":[{"group":"waiting","sessionId":"old"}]}"#), t0),
            (unread("h2", Unread::Away), t0 + Duration::from_secs(1)),
            (part("h2", r#"{"decisions":[{"group":"waiting","sessionId":"new"}]}"#), t0 + Duration::from_secs(1)),
        ] {
            shown = Inbox::merged(Some(&shown), read, at);
        }
        assert_eq!(ids(&shown), ["h2::new"], "what it answered replaces what it sent before");
        assert_eq!(shown.notes, ["h2-name isn't answering now, so what it last sent is shown."], "and the away note stays");
        let emptied = Inbox::merged(Some(&shown), part("h2", "{}"), t0 + Duration::from_secs(1));
        assert!(emptied.decisions.is_empty());
        assert_eq!(emptied.notes, ["h2-name isn't answering, so its decisions aren't shown."], "an empty late answer says nothing is shown");
    }

    #[test]
    fn a_late_answer_from_a_computer_the_list_calls_away_still_lands() {
        use std::time::{Duration, Instant};
        let (t0, t1) = (Instant::now(), Instant::now() + Duration::from_secs(1));
        let mut fresh = Fresh::default();
        let mut shown = Inbox::default();
        for (read, at) in [(part("", "{}"), t1), (listed(&["h2"]), t1), (unread("h2", Unread::Away), t1), (part("h2", r#"{"decisions":[{"group":"waiting","sessionId":"new"}]}"#), t0)] {
            if fresh.admit(&read, at) {
                shown = Inbox::merged(Some(&shown), read, at);
            }
        }
        assert_eq!(ids(&shown), ["h2::new"], "the answer of a read started before the list lands");
        assert_eq!(shown.notes, ["h2-name isn't answering now, so what it last sent is shown."]);
        fresh.mark("h2", t1 + Duration::from_secs(1));
        assert!(!fresh.admit(&part("h2", "{}"), t1), "a read started before an action on that computer is set aside");
        assert!(fresh.admit(&unread("h2", Unread::Away), t1 + Duration::from_secs(2)));
    }

    #[test]
    fn a_paired_computers_shared_project_keys_stay_as_they_are() {
        assert_eq!(qualify("repo:github.com/acme/web", "h2", "h1"), "repo:github.com/acme/web");
        assert_eq!(qualify("shared:abc", "h2", "h1"), "shared:abc");
        assert_eq!(qualify("p-1", "h2", "h1"), "h2::p-1");
        assert_eq!(qualify("repo:", "h2", "h1"), "h2::repo:");
        assert_eq!(qualify("h1::s", "h2", "h1"), "s");
    }

    #[test]
    fn a_hold_names_the_computer_that_can_confirm_it() {
        let d = |json: &str| decision(json);
        let local = d(r#"{"group":"waiting","sessionId":"s","kind":"turn","since":"t"}"#);
        let remote = d(r#"{"group":"waiting","sessionId":"h2::s","kind":"turn","since":"t"}"#);
        assert_eq!(hold_host(&local.hold_key()), "");
        assert_eq!(hold_host(&remote.hold_key()), "h2");
        assert_eq!(hold_host(&request_hold("h3::s", "r1")), "h3");
        assert_eq!(hold_host(&request_hold("s", "r1")), "");
        assert_eq!(hold_host(&parked_hold("h2", "p-W1")), "h2");
        assert_eq!(hold_host(&parked_hold("", "p-W1")), "");
        let review = Decision { group: "review".into(), key: "review:p:p-W1".into(), host: "h4".into(), ..Default::default() };
        assert_eq!(hold_host(&review.hold_key()), "h4");
    }

    #[test]
    fn not_now_sets_aside_only_what_it_sends() {
        let parked = r#"{"decisions":[{"group":"stopped","kind":"parked","sessionId":"s","workItem":"W1","reason":"pick","since":"2026-11-24T10:00:00Z"},{"group":"stopped","kind":"parked","sessionId":"s","workItem":"W2","reason":"pick","since":"2026-11-24T10:00:00Z"}]}"#;
        let mut shown = merge(Inbox::default(), [part("", parked)]);
        let held: std::collections::HashSet<String> = [parked_hold("", "W2")].into();
        let pressed = shown.decisions[0].clone();
        shown.settled(&pressed.id(), None, &[], &pressed.seen_for(&held));
        assert_eq!(shown.decisions.iter().map(|d| d.work_item.as_str()).collect::<Vec<_>>(), ["W2"], "an item held back from Not now stays");
        let asking = r#"{"decisions":[{"key":"turn:q","group":"waiting","sessionId":"q","answerable":true,"since":"2026-11-24T10:00:00Z","requests":[{"id":"A"},{"id":"B"}]}]}"#;
        let mut shown = merge(Inbox::default(), [part("", asking)]);
        let held: std::collections::HashSet<String> = [request_hold("q", "B")].into();
        let pressed = shown.decisions[0].clone();
        let before = earlier();
        shown.settled(&pressed.id(), None, &[], &pressed.seen_for(&held));
        let shown = stale(shown, before, [part("", asking)]);
        assert_eq!(shown.decisions.iter().flat_map(|d| d.requests.iter().map(|r| r.id.as_str())).collect::<Vec<_>>(), ["B"], "and so does a question held back");
    }

    #[test]
    fn not_now_on_a_group_leaves_an_item_that_joined_after_the_press() {
        let parked = |items: &[&str]| format!(r#"{{"decisions":[{}]}}"#, items.iter().map(|w| format!(r#"{{"group":"stopped","kind":"parked","sessionId":"s","workItem":"{w}","reason":"pick a bucket","since":"2026-11-24T10:00:00Z"}}"#)).collect::<Vec<_>>().join(","));
        let shown = merge(Inbox::default(), [part("", &parked(&["W1", "W2"]))]);
        assert_eq!(shown.decisions.len(), 1);
        let pressed = shown.decisions[0].clone();
        let mut later = merge(shown, [part("", &parked(&["W1", "W2", "W3"]))]);
        assert_eq!(later.decisions[0].covers.len(), 3);
        let before = earlier();
        later.settled(&pressed.id(), None, &[], &pressed.seen());
        assert_eq!(later.decisions.iter().map(|d| d.work_item.as_str()).collect::<Vec<_>>(), ["W3"], "only what you set aside leaves");
        let again = stale(later, before, [part("", &parked(&["W1", "W2", "W3"]))]);
        assert_eq!(again.decisions.iter().map(|d| d.work_item.as_str()).collect::<Vec<_>>(), ["W3"], "and stays off on the next read");
    }

    #[test]
    fn the_copy_kept_from_two_computers_takes_its_place_by_age() {
        let shown = merge(Inbox::default(), [
            part("", r#"{"decisions":[{"group":"waiting","sessionId":"h2::crew","since":"2026-11-24T09:00:00Z"},{"group":"waiting","sessionId":"mid","since":"2026-11-24T10:00:00Z"}]}"#),
            listed(&["h2"]),
            part("h2", r#"{"decisions":[{"group":"waiting","sessionId":"h2::crew","since":"2026-11-24T11:00:00Z"}]}"#),
        ]);
        assert_eq!(shown.decisions.iter().map(|d| (d.session_id.as_str(), d.host.as_str())).collect::<Vec<_>>(), [("mid", ""), ("h2::crew", "h2")]);
    }

    #[test]
    fn a_new_decisions_revision_asks_again_but_a_repeat_does_not() {
        let mut seen = None;
        assert!(rev_moved(&mut seen, "r1"));
        assert!(!rev_moved(&mut seen, "r1"));
        assert!(!rev_moved(&mut seen, ""));
        assert!(rev_moved(&mut seen, "r2"));
        assert_eq!(seen.as_deref(), Some("r2"));
        let snap: crate::catalog::Snapshot = serde_json::from_str(r#"{"decisionsRev":"r3","ownDecisionsRev":"o"}"#).unwrap();
        assert!(rev_moved(&mut seen, &snap.decisions_rev));
        let older: crate::catalog::Snapshot = serde_json::from_str("{}").unwrap();
        assert!(!rev_moved(&mut seen, &older.decisions_rev));
    }

    #[test]
    fn a_missing_computer_list_is_said_not_hidden() {
        let base = serve(vec![("/api/v1/decisions", 200, r#"{"decisions":[],"leadHandling":[]}"#), ("/api/v1/hosts", 500, r#"{"error":{"code":"internal_error","message":"boom"}}"#)]);
        let inbox = read_all(&Client::new(&base, "t"));
        assert!(inbox.decisions.is_empty());
        assert_eq!(inbox.notes, ["Couldn't list the paired computers, so their decisions aren't shown."]);
    }

    #[test]
    fn parked_items_without_a_session_stay_apart_across_computers() {
        let mut inbox = Inbox::default();
        let page = |json: &str| serde_json::from_str::<Page>(json).unwrap();
        inbox.add(page(r#"{"decisions":[{"group":"stopped","kind":"parked","sessionId":"","workItem":"p-W1","reason":"pick"}]}"#), "", "", "h1");
        inbox.add(page(r#"{"decisions":[{"group":"stopped","kind":"parked","sessionId":"","workItem":"p-W1","reason":"pick"}]}"#), "h2", "forge", "h1");
        inbox.settle();
        let hosts: Vec<&str> = inbox.decisions.iter().map(|d| d.host.as_str()).collect();
        assert_eq!(hosts, ["", "h2"]);
        assert!(!inbox.failed, "an older or offline computer is not a failed read");
    }

    #[test]
    fn a_lead_handled_row_two_computers_report_shows_once() {
        let mut inbox = Inbox::default();
        let page = |json: &str| serde_json::from_str::<Page>(json).unwrap();
        let row = r#"{"leadHandling":[{"sessionId":"h2::crew","heldBy":"h2::lead","reason":"run tests","workItem":"p-W1","ledgerKey":"p"}]}"#;
        inbox.add(page(row), "", "", "h1");
        inbox.add(page(row), "h2", "forge", "h1");
        inbox.add(page(r#"{"leadHandling":[{"sessionId":"h2::crew","heldBy":"h2::lead","reason":"run tests","workItem":"p-W2","ledgerKey":"p"}]}"#), "h2", "forge", "h1");
        inbox.settle();
        let rows: Vec<String> = inbox.lead_handling.iter().map(LeadHandled::row_key).collect();
        assert_eq!(rows, ["p|p-W1|h2::crew", "p|p-W2|h2::crew"]);
    }

    #[test]
    fn other_computers_still_show_when_this_one_fails_or_one_stalls() {
        let base = serve_on(listener_on_a_404_port(), vec![
            ("/api/v1/decisions", 500, r#"{"error":{"code":"internal_error","message":"boom"}}"#),
            ("/api/v1/hosts", 200, r#"{"host":{"id":"h1","name":"studio"},"hosts":[{"id":"h2","name":"forge","state":"connected"},{"id":"slow404","name":"stuck","state":"connected"},{"id":"h404","name":"unpaired","state":"connected"}]}"#),
            ("/api/v1/decisions?host=h2", 200, r#"{"decisions":[{"group":"waiting","sessionId":"remote"}],"leadHandling":[]}"#),
            ("/api/v1/decisions?host=slow404", 200, r#"{"decisions":[{"group":"waiting","sessionId":"late"}],"leadHandling":[]}"#),
            ("/api/v1/decisions?host=h404", 404, r#"{"error":{"code":"host_not_found","message":"No paired host is named \"h404\"."}}"#),
        ]);
        assert!(base.rsplit(':').next().unwrap().contains("404"), "every reply names a port with 404 in it, which is no version");
        let started = std::time::Instant::now();
        let inbox = read_all(&Client::new(&base, "t"));
        assert!(started.elapsed() < std::time::Duration::from_secs(8));
        let ids: Vec<&str> = inbox.decisions.iter().map(|d| d.session_id.as_str()).collect();
        assert_eq!(ids, ["h2::remote"]);
        assert_eq!(
            inbox.notes,
            ["This computer's decisions couldn't be read, so they aren't shown.", "stuck's decisions couldn't be read, so they aren't shown.", "unpaired's decisions couldn't be read, so they aren't shown."]
        );
        assert!(inbox.failed, "a failed read is tried again");
    }

    #[test]
    fn only_a_missing_route_reads_as_an_older_agenthail() {
        let base = serve_on(listener_on_a_404_port(), vec![
            ("/api/v1/decisions", 200, r#"{"decisions":[],"leadHandling":[]}"#),
            ("/api/v1/decisions?host=plain404", 404, "404 page not found"),
            ("/api/v1/decisions?host=gone404", 404, r#"{"error":{"code":"host_not_found","message":"No paired host is named \"gone404\"."}}"#),
            ("/api/v1/decisions?host=down404", 502, r#"{"error":{"code":"bad_gateway","message":"404 bytes lost"}}"#),
            ("/api/v1/decisions?host=bad404", 200, "[404]"),
            ("/api/v1/decisions?host=torn404", 200, "{404"),
        ]);
        let client = Client::new(&base, "t");
        assert!(client.decisions(None).is_ok());
        let read = |host: &str| client.decisions(Some(host)).err();
        assert_eq!(read("old404"), Some(Unread::Older), "a daemon without the route");
        assert_eq!(read("plain404"), Some(Unread::Older), "a 404 with no error code");
        assert_eq!(read("gone404"), Some(Unread::Failed), "a computer unpaired since the list");
        assert_eq!(read("down404"), Some(Unread::Failed));
        assert_eq!(read("bad404"), Some(Unread::Failed), "a reply that isn't a page");
        assert_eq!(read("torn404"), Some(Unread::Failed), "a reply that isn't JSON");
        assert_eq!(Client::new("http://127.0.0.1:0/404", "t").decisions(None).err(), Some(Unread::Failed), "nothing listening");
    }

    #[test]
    fn a_dismissal_is_gone_only_when_the_daemon_says_so() {
        let error = |status: u16, code: &str, message: &str| RespondError { message: message.into(), code: code.into(), maybe_delivered: false, reply: serde_json::Value::Null, answered: true, status };
        assert!(gone(&error(404, "", "status code 404")));
        assert!(gone(&error(409, "stale", "p-W1 moved on")));
        assert!(gone(&error(404, "not_found", "No ask p-W2.")));
        assert!(!gone(&error(409, "conflict", "p-W404 isn't parked any more")));
        assert!(!gone(&error(0, "", "http://127.0.0.1:40404/api/v1/actions: Connection Failed: timed out")));
        assert!(!gone(&error(404, "host_not_found", "No paired host is named \"forge\".")));
    }

    #[test]
    fn ids_from_another_computer_carry_its_name_unless_they_are_ours() {
        assert_eq!(qualify("s", "h2", "h1"), "h2::s");
        assert_eq!(qualify("h1::s", "h2", "h1"), "s");
        assert_eq!(qualify("h3::s", "h2", "h1"), "h3::s");
        assert_eq!(qualify("s", "", "h1"), "s");
        assert_eq!(qualify("", "h2", "h1"), "");
    }
}
