use serde::Deserialize;

use crate::action::Dismiss;
use crate::catalog::{Client, OpenRequest, Pr, RespondError, enc};

pub const GROUPS: [(&str, &str); 4] = [("stopped", "Stopped on you"), ("holding", "Holding up work"), ("waiting", "Waiting on you"), ("review", "Waiting for your review")];
const HOST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(6);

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
    pub project_id: String,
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

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
pub struct ProofCounts {
    #[serde(default)]
    pub pass: usize,
    #[serde(default)]
    pub fail: usize,
    #[serde(default)]
    pub pending: usize,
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
    pub failed: bool,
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

    pub fn is_parked(&self) -> bool {
        self.kind == "parked" || !self.work_item.is_empty() && !self.is_review()
    }

    pub fn is_review(&self) -> bool {
        self.group == "review" || self.kind == "review" || self.key.starts_with("review:")
    }

    pub fn proof_line(&self) -> Option<String> {
        let p = self.proof?;
        let parts: Vec<String> = [(p.pass, "passed"), (p.fail, "failed"), (p.pending, "pending")].iter().filter(|(n, _)| *n > 0).map(|(n, w)| format!("{n} {w}")).collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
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
}

fn older(status: u16, code: &str) -> bool {
    status == 404 && matches!(code, "unknown_route" | "")
}

fn unread(name: &str, error: Unread) -> String {
    if error == Unread::Older {
        format!("{name} runs an older Agenthail without the Inbox.")
    } else {
        format!("{name}'s decisions couldn't be read, so they aren't shown.")
    }
}

pub fn parked_hold(host: &str, work_item: &str) -> String {
    format!("parked|{host}|{work_item}")
}

pub fn request_hold(session: &str, request: &str) -> String {
    format!("{session}|{request}")
}

pub fn gone(error: &RespondError) -> bool {
    error.code == "stale" || error.code == "not_found" || (error.status == 404 && error.code.is_empty())
}

pub fn qualify(id: &str, host: &str, own: &str) -> String {
    let id = if host.is_empty() || id.is_empty() || id.contains("::") { id.to_string() } else { format!("{host}::{id}") };
    let mine = format!("{own}::");
    match id.strip_prefix(mine.as_str()) {
        Some(local) if !own.is_empty() => local.to_string(),
        _ => id,
    }
}

pub fn owner(id: &str) -> &str {
    id.split_once("::").map(|(h, _)| h).unwrap_or_default()
}

impl Inbox {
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

    pub fn settled(&mut self, id: &str, answered: Option<&str>, covered: &[(String, String)]) {
        if let Some(request) = answered {
            self.decisions.iter_mut().filter(|d| d.id() == id).for_each(|d| d.requests.retain(|r| r.id != request));
        }
        let acted = |d: &Decision| if covered.is_empty() { d.id() == id && (answered.is_none() || d.requests.is_empty()) } else { covered.iter().any(|(c, since)| *c == d.id() && *since == d.since) };
        self.decisions.retain(|d| !acted(d));
    }

    pub fn keep_unread(&mut self, was: &Inbox) {
        for h in &was.lead_handling {
            let unread: Vec<String> = h.hosts.iter().filter(|x| !self.read.contains(x)).cloned().collect();
            if unread.is_empty() {
                continue;
            }
            match self.lead_handling.iter_mut().find(|n| n.row_key() == h.row_key()) {
                Some(now) => now.hosts.extend(unread.into_iter().filter(|x| !now.hosts.contains(x)).collect::<Vec<_>>()),
                None => self.lead_handling.push(LeadHandled { hosts: unread, ..h.clone() }),
            }
        }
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

    pub fn inbox(&self) -> Inbox {
        let quick = self.timed(HOST_TIMEOUT);
        let (local, hosts) = std::thread::scope(|scope| {
            let local = scope.spawn(|| quick.decisions(None));
            let hosts = quick.get_json("/api/v1/hosts");
            (local.join().unwrap_or(Err(Unread::Failed)), hosts)
        });
        let mut inbox = Inbox::default();
        let listed = hosts.is_ok();
        let hosts = hosts.unwrap_or_default();
        let own = hosts["host"]["id"].as_str().unwrap_or_default().to_string();
        match local {
            Ok(page) => inbox.add(page, "", "", &own),
            Err(e) => {
                inbox.failed |= e == Unread::Failed;
                inbox.notes.push(unread("This computer", e));
            }
        }
        inbox.failed |= !listed;
        if !listed {
            inbox.notes.push("Couldn't list the paired computers, so their decisions aren't shown.".into());
        }
        let mut paired: Vec<(String, String)> = Vec::new();
        for h in hosts["hosts"].as_array().into_iter().flatten() {
            let (Some(id), name) = (h["id"].as_str(), h["name"].as_str().unwrap_or_default().to_string()) else { continue };
            match h["state"].as_str().unwrap_or_default() {
                "connected" => paired.push((id.to_string(), name)),
                "incompatible" => inbox.notes.push(format!("{name} runs an older Agenthail without the Inbox.")),
                _ => inbox.notes.push(format!("{name} isn't answering, so its decisions aren't shown.")),
            }
        }
        let pages: Vec<(String, String, Result<Page, Unread>)> = std::thread::scope(|scope| {
            let jobs: Vec<_> = paired.iter().map(|(id, name)| (id.clone(), name.clone(), scope.spawn(|| quick.decisions(Some(id))))).collect();
            jobs.into_iter().map(|(id, name, job)| (id, name, job.join().unwrap_or(Err(Unread::Failed)))).collect()
        });
        for (id, name, page) in pages {
            match page {
                Ok(page) => inbox.add(page, &id, &name, &own),
                Err(e) => {
                    inbox.failed |= e == Unread::Failed;
                    inbox.notes.push(unread(&name, e));
                }
            }
        }
        inbox.settle();
        inbox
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
    fn not_now_dismisses_what_the_item_is() {
        let parked = Decision { work_item: "p-W1".into(), session_id: "s".into(), host: "h2".into(), ..Default::default() };
        assert_eq!(parked.dismissals(), [Dismiss::Parked { work_item: "p-W1", host: "h2" }]);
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
                if path.contains("host=slow") {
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
        let inbox = Client::new(&base, "t").inbox();
        let rows: Vec<(&str, &str, &str)> = inbox.decisions.iter().map(|d| (d.session_id.as_str(), d.project_id.as_str(), d.host.as_str())).collect();
        assert_eq!(rows, [("h2::remote", "h2::p", "h2"), ("local", "", "")]);
        assert_eq!(inbox.decisions[0].holds_up, ["h2::w"]);
        assert_eq!(inbox.decisions[0].reason, "pick a bucket");
        assert_eq!(inbox.decisions[0].dismissals(), [Dismiss::Parked { work_item: "p-W2", host: "h2" }, Dismiss::Parked { work_item: "p-W3", host: "h2" }]);
        assert_eq!(inbox.decisions[0].not_now_label(&Default::default()), "Not now for all 2");
        assert_eq!(inbox.lead_handling[0].session_id, "h2::crew");
        assert_eq!(inbox.lead_handling[0].held_by, "h2::lead");
        assert_eq!(inbox.notes, ["off isn't answering, so its decisions aren't shown.", "legacy runs an older Agenthail without the Inbox.", "old runs an older Agenthail without the Inbox."]);
        assert!(!inbox.failed, "an older or unanswering computer isn't read again at once");
    }

    #[test]
    fn a_computer_that_did_not_answer_keeps_the_work_its_lead_holds() {
        let held = |session: &str, hosts: &[&str]| LeadHandled { session_id: session.into(), held_by: "lead".into(), work_item: format!("W-{session}"), hosts: hosts.iter().map(|h| h.to_string()).collect(), ..Default::default() };
        let rows = |i: &Inbox| -> Vec<(String, Vec<String>)> { i.lead_handling.iter().map(|h| (h.session_id.clone(), h.hosts.clone())).collect() };
        let was = Inbox { lead_handling: vec![held("here", &[""]), held("h2::crew", &["h2"]), held("", &["h2"]), held("h3::other", &[""])], read: vec![String::new(), "h2".into()], ..Default::default() };
        let mut now = Inbox { lead_handling: vec![held("h3::other", &[""])], read: vec![String::new()], ..Default::default() };
        for _ in 0..3 {
            now.keep_unread(&was);
            assert_eq!(rows(&now), [("h3::other".to_string(), vec![String::new()]), ("h2::crew".into(), vec!["h2".into()]), (String::new(), vec!["h2".into()])], "kept by the computer that reported it, once");
        }
        let mut back = Inbox { read: vec![String::new(), "h2".into()], ..Default::default() };
        back.keep_unread(&now);
        assert!(back.lead_handling.is_empty(), "a computer that answers again says what its lead holds now");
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
        sent_back.settled(&w6, None, &w6_only);
        assert_eq!(items(&sent_back), ["p-W4", "p-W5", "p-W7", "p-W8", "p-W9"], "sending a feature back leaves its items to review");
        let mut inner = inbox.clone();
        inner.settled(&w8, None, &inbox.covered(&w8));
        assert_eq!(items(&inner), ["p-W4", "p-W5", "p-W6", "p-W7"], "approving a feature inside another approves only what is under it");
        let mut approved = inbox.clone();
        let covered = inbox.covered(&w6);
        approved.decisions.iter_mut().filter(|d| d.work_item == "p-W9").for_each(|d| d.since = "2026-11-28T13:00:00Z".into());
        approved.settled(&w6, None, &covered);
        assert_eq!(items(&approved), ["p-W4", "p-W5", "p-W9"], "approving a feature approves what was under it when you pressed, not an item resubmitted since");
        let mut relisted = inbox.clone();
        let acted = relisted.covered("review:project:p-1:p-W4");
        relisted.decisions.iter_mut().filter(|d| d.work_item == "p-W4").for_each(|d| d.since = "2026-11-28T14:00:00Z".into());
        relisted.settled("review:project:p-1:p-W4", None, &acted);
        assert_eq!(items(&relisted)[0], "p-W4", "a confirmation for an earlier submit leaves the newer one listed");
        let mut plain = inbox.clone();
        plain.settled("review:project:p-1:p-W5", None, &[]);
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
        let mut both = Inbox::default();
        let page = |json: &str| serde_json::from_str::<Page>(json).unwrap();
        let row = r#"{"decisions":[],"leadHandling":[{"sessionId":"h2::crew","heldBy":"h2::lead","workItem":"W1","ledgerKey":"k"}]}"#;
        both.add(page(row), "", "", "h1");
        both.add(page(row), "h2", "forge", "h1");
        both.settle();
        assert_eq!(both.lead_handling.len(), 1);
        assert_eq!(both.lead_handling[0].hosts, ["", "h2"]);
        let mut local_cleared = Inbox { read: vec![String::new()], ..Default::default() };
        local_cleared.keep_unread(&both);
        assert_eq!(local_cleared.lead_handling.iter().map(|h| h.hosts.clone()).collect::<Vec<_>>(), [vec!["h2".to_string()]], "forge still reports it while unread");
        let mut both_cleared = Inbox { read: vec![String::new(), "h2".into()], ..Default::default() };
        both_cleared.keep_unread(&local_cleared);
        assert!(both_cleared.lead_handling.is_empty());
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
        let inbox = Client::new(&base, "t").inbox();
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
        let inbox = Client::new(&base, "t").inbox();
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
