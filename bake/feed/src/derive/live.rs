use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::catalog::{Client, Session, parse_time};
use crate::menu::Patch;
use crate::derive::phase::Steps;
use crate::derive::tails::{self, Tail, Tails};
use crate::derive::world::{Actor, Parts, Recorded, Rows, Work, WorkKey, World, prepared};
use crate::shared::own;
use crate::item::Item;

const LEDGER_WINDOW_H: f64 = 72.0;
const DONE_KEPT: usize = 40;
const RECENT_DAYS: i64 = 4;
pub const EXPECT_HOLD: std::time::Duration = std::time::Duration::from_secs(15);

pub struct Fetched {
    pub recorded: Recorded,
    pub sessions: Arc<Vec<Session>>,
    pub ledgers: HashMap<String, (Instant, Result<Vec<Arc<Work>>, String>)>,
    pub held: Vec<String>,
    pub asked: Vec<String>,
    pub actors_at: Instant,
    pub usage: Option<(Instant, Option<Vec<Value>>)>,
    pub moved: Vec<String>,
}

pub const RETRY: std::time::Duration = std::time::Duration::from_secs(60);
pub const USAGE_EVERY: std::time::Duration = std::time::Duration::from_secs(120);
pub const STRANGER_AGAIN: std::time::Duration = std::time::Duration::from_secs(60);
pub const STRANGERS_HELD: usize = 64;

struct Held {
    read_at: Instant,
    retry: Option<Instant>,
}

#[derive(Debug, PartialEq)]
pub enum Change {
    Read(String),
    Overview,
    Nothing,
}

#[derive(Default)]
pub struct Known {
    ledgers: HashMap<String, Held>,
    keys: HashMap<String, String>,
    current: HashMap<String, String>,
    usage: Option<(Instant, Vec<Value>)>,
    wanted: HashSet<String>,
    opened: HashSet<String>,
    changed: HashMap<String, Instant>,
    actors: HashMap<String, Option<Instant>>,
    candidates: BTreeSet<String>,
    sessions: Arc<Vec<Session>>,
    rows: HashMap<String, Vec<Arc<Work>>>,
    listed: Option<(HashMap<String, String>, HashSet<String>)>,
    stranger_at: Option<Instant>,
    stranger_waits: bool,
    strangers: HashMap<String, bool>,
    strangers_overflowed: bool,
    failed: crate::watch::Reconnect,
    again_at: Option<Instant>,
}

pub fn shared_rows(before: Option<&Vec<Arc<Work>>>, project: &str, ledger_key: &str, steps: &Steps, rows: Vec<Work>) -> Vec<Arc<Work>> {
    let before: HashMap<&str, &Arc<Work>> = before.into_iter().flatten().map(|w| (w.id.as_str(), w)).collect();
    rows.into_iter()
        .map(|w| {
            let w = prepared(w, project, ledger_key, steps);
            match before.get(w.id.as_str()) {
                Some(old) if ***old == w => Arc::clone(old),
                _ => Arc::new(w),
            }
        })
        .collect()
}

pub fn shared_sessions(before: &Arc<Vec<Session>>, sessions: Vec<Session>) -> Arc<Vec<Session>> {
    if **before == sessions { before.clone() } else { Arc::new(sessions) }
}

impl Known {
    pub fn learn(&mut self, fetched: &Fetched) -> bool {
        let key_of = |id: &str| fetched.recorded.projects.iter().find(|p| p.id == id && !p.ledger_key.is_empty()).map_or(id.to_string(), |p| p.ledger_key.clone());
        let mut again = false;
        for (id, (read_at, result)) in &fetched.ledgers {
            if let Ok(rows) = result {
                self.rows.insert(id.clone(), rows.clone());
            }
            let key = key_of(id);
            self.keys.insert(key.clone(), id.clone());
            if [key.as_str(), id.as_str()].iter().any(|k| self.changed.get(*k).is_some_and(|at| at > read_at)) {
                self.ledgers.remove(id);
                again = true;
                continue;
            }
            self.hold(id, *read_at, result.as_ref().ok());
        }
        if let Some((at, read)) = &fetched.usage {
            let meters = read.clone().or_else(|| self.usage.take().map(|(_, m)| m)).unwrap_or_default();
            self.usage = Some((*at, meters));
        }
        for id in &fetched.moved {
            if !fetched.ledgers.contains_key(id) {
                self.ledgers.remove(id);
                self.rows.remove(id);
            }
        }
        self.current = fetched.recorded.projects.iter().filter(|p| !p.ledger_key.is_empty()).map(|p| (p.id.clone(), p.ledger_key.clone())).collect();
        for p in &fetched.recorded.projects {
            self.keys.insert(if p.ledger_key.is_empty() { p.id.clone() } else { p.ledger_key.clone() }, p.id.clone());
        }
        let ids: HashMap<String, String> = fetched.recorded.projects.iter().map(|p| (p.id.clone(), if p.ledger_key.is_empty() { p.id.clone() } else { p.ledger_key.clone() })).collect();
        let listed: HashSet<String> = ids.values().cloned().collect();
        self.changed.retain(|key, _| listed.contains(key));
        self.strangers.retain(|key, retried| !*retried && !listed.contains(key));
        self.strangers.values_mut().for_each(|retried| *retried = true);
        self.listed = Some((ids, listed));
        let more = std::mem::take(&mut self.strangers_overflowed);
        let waited = std::mem::replace(&mut self.stranger_waits, more || !self.strangers.is_empty());
        if waited || self.stranger_waits {
            self.stranger_at = Some(Instant::now());
        }
        self.wanted = fetched.ledgers.keys().chain(&fetched.held).cloned().collect();
        let listed: HashSet<&str> = fetched.recorded.projects.iter().filter(|p| !p.archived).map(|p| p.id.as_str()).collect();
        self.rows.retain(|id, _| listed.contains(id.as_str()) && (self.wanted.contains(id) || self.opened.contains(id)));
        self.sessions = fetched.sessions.clone();
        self.actors.retain(|_, until| until.is_none_or(|at| at > fetched.actors_at));
        self.asked(&fetched.asked, &fetched.recorded.actors, fetched.actors_at);
        self.failed.reset();
        self.again_at = None;
        again
    }

    pub fn overview_again(&self) -> Option<Instant> {
        self.again_at
    }

    pub fn overview_overdue(&self, now: Instant) -> bool {
        self.again_at.is_some_and(|at| at <= now)
    }

    pub fn unread(&mut self, at: Instant) {
        self.again_at = Some(at + self.failed.next());
        if self.stranger_waits || !self.strangers.is_empty() {
            self.stranger_at = Some(at);
            self.stranger_waits = true;
        }
        let later = at + RETRY;
        for until in self.actors.values_mut().flatten().filter(|u| **u <= at) {
            *until = later;
        }
        for held in self.ledgers.values_mut() {
            if let Some(until) = held.retry.as_mut().filter(|u| **u <= at) {
                *until = later;
            }
        }
    }

    pub fn read(&mut self, id: &str, started: Instant, result: &Result<Ledger, String>) {
        self.opened.insert(id.to_string());
        if let Ok(l) = result {
            self.rows.insert(id.to_string(), l.rows.clone());
        }
        self.hold(id, started, result.as_ref().ok().map(|l| &l.rows));
        if let Ok(l) = result {
            self.asked(&l.asked, &l.actors, l.actors_at);
        }
    }

    fn hold(&mut self, id: &str, read_at: Instant, rows: Option<&Vec<Arc<Work>>>) {
        self.ledgers.insert(id.to_string(), Held { read_at, retry: rows.is_none().then(|| read_at + RETRY) });
        self.candidates.extend(rows.into_iter().flatten().flat_map(|w| &w.timeline).map(|t| t.actor.clone()));
    }

    fn asked(&mut self, asked: &[String], found: &HashMap<String, Actor>, now: Instant) {
        for id in asked {
            self.actors.insert(id.clone(), (!found.contains_key(id)).then(|| now + RETRY));
        }
    }

    pub fn usage_last(&self) -> Option<Vec<Value>> {
        self.usage.as_ref().map(|(_, u)| u.clone())
    }

    pub fn usage_kept(&self, now: Instant) -> Option<Vec<Value>> {
        self.usage.as_ref().filter(|(at, _)| now.saturating_duration_since(*at) < USAGE_EVERY).map(|(_, u)| u.clone())
    }

    pub fn moved(&self, keys: &HashMap<String, String>) -> Vec<String> {
        keys.iter().filter(|(id, key)| self.current.get(*id).is_some_and(|was| was != *key)).map(|(id, _)| id.clone()).collect()
    }

    fn stored_key(&self, id: &str) -> &str {
        self.current.get(id).map_or("", String::as_str)
    }

    pub fn ledger_key_of(&self, id: &str) -> String {
        self.current.get(id).map_or(id, String::as_str).to_string()
    }

    pub fn changed(&mut self, key: &str, at: Instant) -> Change {
        let id = self.keys.get(key).map_or(key, String::as_str).to_string();
        let listed_as = self.listed.as_ref().and_then(|(ids, _)| ids.get(&id));
        let followed = (self.wanted.contains(&id) || self.opened.contains(&id)) && listed_as.is_none_or(|now| now == key);
        match &self.listed {
            Some((_, listed)) if !followed && !listed.contains(key) => return self.stranger(key, Instant::now()),
            Some(_) => {}
            None => self.changed.retain(|_, heard| at.saturating_duration_since(*heard) < RETRY),
        }
        self.changed.insert(key.to_string(), at);
        if !followed {
            return Change::Nothing;
        }
        match self.ledgers.get(&id) {
            None if !self.wanted.contains(&id) => Change::Read(id),
            None => Change::Overview,
            Some(h) if h.retry.is_some_and(|until| Instant::now() < until) => Change::Nothing,
            Some(h) if h.retry.is_some() || h.read_at < at => Change::Read(id),
            Some(_) => Change::Nothing,
        }
    }

    fn stranger(&mut self, key: &str, now: Instant) -> Change {
        if self.strangers.len() < STRANGERS_HELD || self.strangers.contains_key(key) {
            self.strangers.insert(key.to_string(), false);
        } else {
            self.strangers_overflowed = true;
        }
        if self.stranger_at.is_some_and(|asked| now.saturating_duration_since(asked) < STRANGER_AGAIN) {
            self.stranger_waits = true;
            return Change::Nothing;
        }
        self.stranger_at = Some(now);
        Change::Overview
    }

    fn stranger_retry(&self) -> Option<Instant> {
        self.stranger_at.filter(|_| self.stranger_waits).map(|asked| asked + STRANGER_AGAIN)
    }

    pub fn strangers_due(&self, now: Instant) -> bool {
        self.stranger_retry().is_some_and(|at| at <= now)
    }

    fn opened_retries(&self) -> impl Iterator<Item = (&String, Instant)> {
        self.opened.iter().filter(|id| !self.wanted.contains(*id)).filter_map(|id| Some((id, self.ledgers.get(id)?.retry?)))
    }

    pub fn open(&mut self, id: &str) -> bool {
        self.opened.insert(id.to_string());
        !self.ledgers.contains_key(id)
    }

    pub fn carry(&mut self) -> Known {
        Known { opened: std::mem::take(&mut self.opened), wanted: std::mem::take(&mut self.wanted), usage: self.usage.take(), ..Known::default() }
    }

    pub fn orphans(&self) -> Vec<String> {
        self.opened.iter().filter(|id| !self.wanted.contains(*id) && !self.ledgers.contains_key(*id)).cloned().collect()
    }

    pub fn opened(&self) -> Vec<String> {
        self.opened.iter().filter(|id| !self.wanted.contains(*id)).cloned().collect()
    }

    fn actor_retries(&self) -> impl Iterator<Item = Instant> + '_ {
        self.actors.values().filter_map(|until| *until)
    }

    pub fn next_retry(&self) -> Option<Instant> {
        self.opened_retries().map(|(_, at)| at).chain(self.actor_retries()).chain(self.stranger_retry()).min()
    }

    pub fn actors_due(&self, now: Instant) -> bool {
        self.actor_retries().any(|at| at <= now)
    }

    pub fn retries_due(&self, now: Instant) -> Vec<String> {
        self.opened_retries().filter(|(_, at)| *at <= now).map(|(id, _)| id.clone()).collect()
    }

    pub fn sessions(&self) -> &[Session] {
        &self.sessions
    }

    #[cfg(test)]
    pub(crate) fn rows_held(&self) -> BTreeSet<&str> {
        self.rows.keys().map(String::as_str).collect()
    }

    pub fn skips_ledger(&self, key: &str, settled: Option<Instant>) -> bool {
        match self.ledgers.get(key) {
            Some(Held { retry: Some(until), .. }) => Instant::now() < *until,
            Some(Held { read_at, .. }) => settled.is_some_and(|at| *read_at >= at),
            None => false,
        }
    }

    pub fn holds(&self, id: &str, key: &str, settled: Option<Instant>) -> bool {
        self.skips_ledger(id, settled) && self.ledger_key_of(id) == key
    }

    pub fn skips_actor(&self, id: &str) -> bool {
        match self.actors.get(id) {
            Some(None) => true,
            Some(Some(until)) => Instant::now() < *until,
            None => false,
        }
    }
}

pub struct Ledger {
    pub rows: Vec<Arc<Work>>,
    pub actors: HashMap<String, Actor>,
    pub asked: Vec<String>,
    pub actors_at: Instant,
    pub steps: Steps,
}

pub fn fetch(client: &Client, known: &Known, settled: Option<Instant>) -> Result<Fetched> {
    let started = Instant::now();
    let snap = client.get_json("/api/v1/snapshot")?;
    let now = snap["updatedAt"].as_str().and_then(parse_time).unwrap_or_else(OffsetDateTime::now_utc);
    let sessions: Vec<Session> = crate::reply::parse(snap["sessions"].clone()).unwrap_or_default();
    let recent: BTreeSet<String> = sessions.iter().filter(|s| hours(now, &s.last_active) < LEDGER_WINDOW_H).map(|s| s.project_key()).collect();
    let key_of: HashMap<String, String> = snap["projects"].as_array().into_iter().flatten().filter_map(|p| Some((p["id"].as_str()?.to_string(), p["ledgerKey"].as_str().filter(|k| !k.is_empty())?.to_string()))).collect();
    let moved = known.moved(&key_of);
    let (held, keys): (Vec<String>, Vec<String>) = snap["projects"].as_array().into_iter().flatten().filter(|p| p["archived"] != json!(true)).filter_map(|p| p["id"].as_str()).filter(|k| recent.contains(*k)).map(String::from).partition(|k| known.holds(k, key_of.get(k).unwrap_or(k), settled));
    let read: HashMap<String, (Instant, Result<(Vec<Work>, Steps), String>)> = std::thread::scope(|scope| {
        let jobs: Vec<_> = keys.iter().map(|k| (k.clone(), scope.spawn(|| (Instant::now(), rows(client, key_of.get(k).unwrap_or(k), now))))).collect();
        jobs.into_iter().map(|(k, h)| (k, h.join().unwrap_or_else(|_| (Instant::now(), Err("the fetch stopped".into()))))).collect()
    });
    let mut steps = HashMap::new();
    let ledgers: HashMap<String, (Instant, Result<Vec<Arc<Work>>, String>)> = read
        .into_iter()
        .map(|(k, (at, r))| {
            let rows = r.map(|(rows, s)| {
                let rows = shared_rows(known.rows.get(&k), &k, key_of.get(&k).map_or("", String::as_str), &s, rows);
                steps.insert(k.clone(), s);
                rows
            });
            (k, (at, rows))
        })
        .collect();
    let kept = known.usage_kept(started);
    let fresh: Option<(Instant, Option<Vec<Value>>)> = kept.is_none().then(|| {
        let read = client.get_json("/api/v1/usage").ok().map(|u| {
            u["sets"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|st| st["meters"].as_array().cloned().unwrap_or_default().into_iter().map(move |m| meter_row(&m, &st["name"])))
                .collect::<Vec<Value>>()
        });
        (Instant::now(), read)
    });
    let usage = kept.or_else(|| fresh.as_ref().and_then(|(_, read)| read.clone())).or_else(|| known.usage_last()).unwrap_or_default();
    let hosts: Vec<Value> = client
        .get_json("/api/v1/hosts")
        .ok()
        .map(|hv| std::iter::once(json!({"id": hv["host"]["id"], "name": hv["host"]["name"], "state": hv["host"]["state"]})).chain(hv["hosts"].as_array().cloned().unwrap_or_default().into_iter().map(|x| json!({"id": x["id"], "name": x["name"], "state": x["state"]}))).collect())
        .unwrap_or_default();
    let activity = client.project_activity().ok();
    let activity_missing = activity.is_none();
    let projects = with_activity(snap["projects"].clone(), activity.unwrap_or_default());
    let mut raw = json!({"projects": projects, "usage": usage, "hosts": hosts});
    for key in ["updatedAt", "hostEpoch", "catalogSeq", "tileOrder", "rekeyed"] {
        if let Some(value) = snap.get(key) {
            raw[key] = value.clone();
        }
    }
    let mut recorded: Recorded = crate::reply::parse(raw)?;
    let pool: BTreeSet<String> = ledgers.values().filter_map(|(_, r)| r.as_ref().ok()).flatten().flat_map(|w| &w.timeline).map(|t| t.actor.clone()).chain(known.candidates.iter().cloned()).collect();
    let actors_at = Instant::now();
    let (found, asked) = actors(client, &sessions, |a| known.skips_actor(a), pool);
    recorded.actors = found;
    let sessions = shared_sessions(&known.sessions, sessions);
    recorded.activity_missing = activity_missing;
    recorded.steps = steps;
    Ok(Fetched { recorded, sessions, ledgers, held, asked, actors_at, usage: fresh, moved })
}

pub fn with_activity(mut projects: Value, activity: Vec<crate::activity::ProjectActivity>) -> Value {
    for p in projects.as_array_mut().into_iter().flatten() {
        let Some(a) = activity.iter().find(|a| p["id"].as_str() == Some(a.id.as_str())) else { continue };
        p["sessionCount"] = json!(a.session_count);
        if !a.last_active.is_empty() {
            p["lastActive"] = json!(a.last_active);
        }
    }
    projects
}

fn keep_activity(projects: &mut [crate::derive::world::ProjectRecord], before: &[crate::derive::world::ProjectRecord]) {
    for p in projects {
        if let Some(old) = before.iter().find(|o| o.id == p.id) {
            p.session_count = old.session_count;
            if p.last_active.is_empty() {
                p.last_active = old.last_active.clone();
            }
        }
    }
}

pub const NO_LEDGER: &str = "Agenthail has no ledger for this project";

pub fn ledger(client: &Client, project: &str, known: &Known) -> Result<Ledger, String> {
    let (rows, steps) = rows(client, &known.ledger_key_of(project), OffsetDateTime::now_utc())?;
    let rows = shared_rows(known.rows.get(project), project, known.stored_key(project), &steps, rows);
    let actors_at = Instant::now();
    let (actors, asked) = actors(client, known.sessions(), |a| known.skips_actor(a), rows.iter().flat_map(|w| &w.timeline).map(|t| t.actor.clone()).collect());
    Ok(Ledger { rows, actors, asked, actors_at, steps })
}

fn hours(now: OffsetDateTime, at: &str) -> f64 {
    parse_time(at).map(|t| (now - t).as_seconds_f64() / 3600.0).unwrap_or(1e9)
}

fn rows(client: &Client, project: &str, now: OffsetDateTime) -> Result<(Vec<Work>, Steps), String> {
    let (rows, steps) = client.ledger_rows(project).map_err(|e| e.to_string())?.ok_or(NO_LEDGER)?;
    let rows = trim(rows, now - time::Duration::days(RECENT_DAYS)).into_iter().map(|r| crate::reply::parse(r).map_err(|e| e.to_string())).collect::<Result<_, _>>()?;
    Ok((rows, steps))
}

fn trim(rows: Vec<Value>, cutoff: OffsetDateTime) -> Vec<Value> {
    let last_at = |r: &Value| r["timeline"].as_array().and_then(|t| t.last()).and_then(|e| e["at"].as_str()).map(String::from).unwrap_or_default();
    let recent = |r: &Value| parse_time(&last_at(r)).is_some_and(|t| t >= cutoff);
    let mut done: Vec<&Value> = rows.iter().filter(|r| r["state"] == "done").collect();
    done.sort_by_key(|r| last_at(r));
    let kept: BTreeSet<String> = done.iter().rev().take(DONE_KEPT).filter_map(|r| r["id"].as_str().map(String::from)).collect();
    rows.into_iter().filter(|r| !matches!(r["state"].as_str(), Some("done" | "deleted")) || r["id"].as_str().is_some_and(|id| kept.contains(id)) || recent(r)).collect()
}

fn actors(client: &Client, sessions: &[Session], skip: impl Fn(&str) -> bool, pool: BTreeSet<String>) -> (HashMap<String, Actor>, Vec<String>) {
    let listed: BTreeSet<&str> = sessions.iter().map(|s| s.id.as_str()).collect();
    let wanted: BTreeSet<String> = pool.into_iter().filter(|a| !a.is_empty() && !listed.contains(a.as_str()) && !skip(a) && !a.contains(' ') && !a.starts_with("td:")).collect();
    let found = std::thread::scope(|scope| {
        let jobs: Vec<_> = wanted.iter().map(|a| (a.clone(), scope.spawn(|| client.get_json(&format!("/api/v1/session?id={}", crate::catalog::enc(a)))))).collect();
        jobs.into_iter()
            .filter_map(|(a, h)| {
                let v = h.join().ok()?.ok()?;
                let x = &v["session"];
                Some((a, Actor { alias: v["alias"].as_str().map(String::from), name: x["name"].as_str().map(String::from), surface: x["surface"].as_str().map(String::from) }))
            })
            .collect()
    });
    (found, wanted.into_iter().collect())
}

// Sessions only move forward in time, a project's rows survive a failed fetch,
// and neither a project's rows nor an actor from one read replace ones from a read that started after it.
#[derive(Default)]
pub struct Overview {
    base: Recorded,
    sessions: Arc<Vec<Session>>,
    transcripts: HashMap<String, Arc<[Item]>>,
    transcripts_at: String,
    ledgers: HashMap<String, Vec<Arc<Work>>>,
    steps: HashMap<String, Steps>,
    ledger_at: HashMap<String, Instant>,
    actor_at: HashMap<String, Instant>,
    stale: bool,
    reads: u64,
    failed: HashSet<String>,
    covered: HashSet<String>,
    pending: HashSet<String>,
    tails: Tails,
    expected: Vec<Expected>,
    items_read: HashMap<WorkKey, (String, Instant, Arc<Work>)>,
    rows_at: HashMap<String, Instant>,
    kept: bool,
    kept_at: Option<OffsetDateTime>,
    sessions_kept: bool,
    overview_at: Option<OffsetDateTime>,
    kept_epoch: String,
    read_while_kept: HashSet<String>,
    named_while_kept: HashSet<String>,
    said: HashMap<String, String>,
}

struct Shown {
    minute: Option<i64>,
    sessions: Arc<Vec<Session>>,
    ledgers: HashMap<String, Vec<Arc<Work>>>,
    steps: HashMap<String, Steps>,
    failed: HashSet<String>,
    pending: HashSet<String>,
}

fn same_rows(a: &HashMap<String, Vec<Arc<Work>>>, b: &HashMap<String, Vec<Arc<Work>>>) -> bool {
    a.len() == b.len() && a.iter().all(|(key, x)| b.get(key).is_some_and(|y| x.len() == y.len() && x.iter().zip(y).all(|(p, q)| Arc::ptr_eq(p, q) || p == q)))
}

struct Expected {
    id: String,
    patch: Patch,
    at: Instant,
    daemon: Session,
}

fn minute(at: &str) -> Option<i64> {
    parse_time(at).map(|t| t.unix_timestamp().div_euclid(60))
}

fn newer(at: &str, than: &str) -> bool {
    match (parse_time(at), parse_time(than)) {
        (Some(a), Some(b)) => a > b,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

fn later(at: &str, epoch: &str, seq: u64, base: &Recorded, follows_catalog: bool) -> bool {
    if epoch.is_empty() || base.host_epoch.is_empty() {
        return newer(at, &base.updated_at);
    }
    if epoch != base.host_epoch {
        return follows_catalog;
    }
    seq > base.catalog_seq || seq == base.catalog_seq && newer(at, &base.updated_at)
}

impl Overview {
    pub fn recorded(mut raw: Recorded) -> Overview {
        let ledgers = std::mem::take(&mut raw.ledgers);
        let steps = std::mem::take(&mut raw.steps);
        let sessions = Arc::new(std::mem::take(&mut raw.sessions));
        let transcripts = std::mem::take(&mut raw.transcripts).into_iter().map(|(id, items)| (id, items.into())).collect();
        let covered = raw.projects.iter().map(|p| p.id.clone()).collect();
        let transcripts_at = raw.updated_at.clone();
        let mut ov = Overview { base: raw, sessions, transcripts, transcripts_at, steps, covered, ..Overview::default() };
        for (key, rows) in ledgers {
            let steps = ov.steps.get(&key).cloned().unwrap_or_default();
            let rows = shared_rows(None, &key, ov.ledger_key(&key), &steps, rows);
            ov.ledgers.insert(key, rows);
        }
        ov
    }

    pub fn sessions(&self) -> &[Session] {
        &self.sessions
    }

    pub fn shared_sessions(&self) -> Arc<Vec<Session>> {
        self.sessions.clone()
    }

    pub fn last_seen(raw: Recorded, at: Option<OffsetDateTime>, said: HashMap<String, String>) -> Overview {
        let mut ov = Overview::recorded(raw);
        ov.said = said;
        ov.covered.clear();
        (ov.kept, ov.sessions_kept, ov.kept_at) = (true, true, at.or(ov.read_at()));
        ov.kept_epoch = ov.base.host_epoch.clone();
        ov
    }

    pub fn kept(&self) -> bool {
        self.kept
    }

    fn hold(&mut self) {
        if self.kept {
            return;
        }
        (self.kept, self.kept_at, self.kept_epoch, self.stale) = (true, self.overview_at, self.base.host_epoch.clone(), true);
        self.rows_at.clear();
    }

    pub fn kept_at(&self) -> Option<OffsetDateTime> {
        self.kept_at.filter(|_| self.kept)
    }

    pub fn keep(&self, daemon: &str, panes: &[(&str, &[Item], Option<u64>)]) -> Option<super::kept::Kept> {
        let shown = self.overview_at.filter(|_| !self.kept)?;
        let (transcripts, prompted_before) = self.shown_transcripts(&self.used_panes(panes));
        let said = self
            .sessions
            .iter()
            .filter_map(|s| {
                let at = super::hands_on::last_person(transcripts.get(&s.id)?, prompted_before.contains(&s.id))?;
                Some((s.id.clone(), at.to_string()))
            })
            .collect();
        let b = &self.base;
        let read = |k: &String| !self.failed.contains(k);
        Some(super::kept::Kept {
            daemon: daemon.to_string(),
            shown,
            at: (b.updated_at.clone(), b.host_epoch.clone(), b.catalog_seq),
            listed: (b.projects.clone(), self.sessions.clone(), b.usage.clone(), b.hosts.clone(), b.tile_order.clone(), b.rekeyed.clone()),
            ledgers: self.ledgers.iter().filter(|(k, _)| read(k)).map(|(k, v)| (k.clone(), v.clone())).collect(),
            steps: self.steps.iter().filter(|(k, _)| read(k)).map(|(k, v)| (k.clone(), v.clone())).collect(),
            actors: b.actors.clone(),
            said,
        })
    }

    fn ledger_key(&self, project: &str) -> &str {
        self.base.projects.iter().find(|p| p.id == project).map_or("", |p| p.ledger_key.as_str())
    }

    fn fit(&self, project: &str, rows: &mut [Arc<Work>]) {
        let ledger_key = self.ledger_key(project);
        let steps = self.steps.get(project).cloned().unwrap_or_default();
        for w in rows.iter_mut().filter(|w| w.project != project || w.ledger_key != ledger_key || w.steps != steps) {
            let w = own(w);
            w.project = project.to_string();
            w.ledger_key = ledger_key.to_string();
            w.steps = steps.clone();
        }
    }

    fn rekey(&mut self) {
        let mut ledgers = std::mem::take(&mut self.ledgers);
        for (id, rows) in ledgers.iter_mut() {
            self.fit(id, rows);
        }
        self.ledgers = ledgers;
        for (_, (project, at, row)) in std::mem::take(&mut self.items_read) {
            let mut row = [row];
            self.fit(&project, &mut row);
            let [row] = row;
            self.items_read.insert(row.key(), (project, at, row));
        }
    }

    pub fn take_sessions(&mut self, at: &str, epoch: &str, seq: u64, sessions: Vec<Session>) -> bool {
        if !std::mem::take(&mut self.sessions_kept) && !later(at, epoch, seq, &self.base, true) {
            return false;
        }
        if !epoch.is_empty() && !self.base.host_epoch.is_empty() && epoch != self.base.host_epoch {
            self.hold();
        }
        let ticked = minute(at) != minute(&self.base.updated_at);
        self.base.updated_at = at.to_string();
        self.base.host_epoch = epoch.to_string();
        self.base.catalog_seq = seq;
        let before = std::mem::replace(&mut self.sessions, Arc::new(sessions));
        self.reconcile();
        let filed = self.follow_archive();
        self.stale |= ticked || filed || *self.sessions != *before;
        true
    }

    fn follow_archive(&mut self) -> bool {
        let active: HashSet<&str> = self.sessions.iter().filter_map(|x| x.project.as_ref()).filter(|p| p.archived == Some(false)).map(|p| p.id.as_str()).collect();
        let mut moved = false;
        for record in self.base.projects.iter_mut().filter(|r| r.archived && active.contains(r.id.as_str())) {
            record.archived = false;
            moved = true;
        }
        moved
    }

    fn shown(&self) -> Shown {
        Shown {
            minute: minute(&self.base.updated_at),
            sessions: self.sessions.clone(),
            ledgers: self.ledgers.clone(),
            steps: self.steps.clone(),
            failed: self.failed.clone(),
            pending: self.pending.clone(),
        }
    }

    fn moved_since(&self, b: &Shown) -> bool {
        minute(&self.base.updated_at) != b.minute
            || !(Arc::ptr_eq(&self.sessions, &b.sessions) || self.sessions == b.sessions)
            || !same_rows(&self.ledgers, &b.ledgers)
            || self.steps != b.steps
            || self.failed != b.failed
            || self.pending != b.pending
    }

    pub fn read_at(&self) -> Option<OffsetDateTime> {
        parse_time(&self.base.updated_at)
    }

    pub fn reads(&self) -> u64 {
        self.reads
    }

    pub fn stale(&self) -> bool {
        self.stale
    }

    pub fn touch(&mut self) {
        self.stale = true;
    }

    /// The daemon can publish a row read before a confirmed change; hold it until shown.
    pub fn patch(&mut self, id: &str, mut patch: Patch, at: Instant) -> bool {
        let Some(row) = self.sessions.iter().position(|x| x.id == id) else { return false };
        let x = &self.sessions[row];
        let held = self.expected.iter().position(|e| e.id == id && e.patch.same_field(&patch));
        let held = held.map(|i| self.expected.remove(i));
        if let Some(e) = &held {
            patch.inherit(&e.patch);
        }
        let daemon = match held {
            Some(e) if e.patch.same_target(&patch) || !patch.shown(x) => e.daemon,
            Some(_) => return false,
            None if patch.shown(x) => return false,
            None => x.clone(),
        };
        if at.elapsed() >= EXPECT_HOLD {
            return false;
        }
        patch.apply(&mut own(&mut self.sessions)[row]);
        self.expected.push(Expected { id: id.to_string(), patch, at, daemon });
        self.stale = true;
        true
    }

    fn reconcile(&mut self) {
        if self.expected.is_empty() {
            return;
        }
        let sessions = own(&mut self.sessions);
        self.expected.retain_mut(|e| {
            let Some(x) = sessions.iter_mut().find(|x| x.id == e.id) else { return false };
            if e.patch.shown(x) || e.at.elapsed() >= EXPECT_HOLD {
                return false;
            }
            e.daemon = x.clone();
            e.patch.apply(x);
            true
        });
    }

    pub fn expire(&mut self) -> bool {
        let mut changed = false;
        if !self.expected.iter().any(|e| e.at.elapsed() >= EXPECT_HOLD) {
            return false;
        }
        let sessions = own(&mut self.sessions);
        self.expected.retain(|e| {
            if e.at.elapsed() < EXPECT_HOLD {
                return true;
            }
            if let Some(x) = sessions.iter_mut().find(|x| x.id == e.id) {
                e.patch.restore(x, &e.daemon);
                changed = true;
            }
            false
        });
        self.stale |= changed;
        changed
    }

    pub fn refresh(&mut self, fetched: Fetched) {
        let before = self.shown();
        self.reads += 1;
        let moved = self.take(fetched);
        self.stale |= moved || self.moved_since(&before);
    }

    fn take(&mut self, fetched: Fetched) -> bool {
        let Fetched { mut recorded, sessions, ledgers, held, actors_at, moved, .. } = fetched;
        for id in &moved {
            self.ledgers.remove(id);
            self.steps.remove(id);
            self.failed.remove(id);
            self.rows_at.remove(id);
            self.items_read.retain(|_, (project, _, _)| project != id);
        }
        let was_kept = self.kept;
        let read_at = parse_time(&recorded.updated_at);
        let other_run = !recorded.host_epoch.is_empty() && !self.base.host_epoch.is_empty() && recorded.host_epoch != self.base.host_epoch;
        let fresh = std::mem::take(&mut self.sessions_kept) || later(&recorded.updated_at, &recorded.host_epoch, recorded.catalog_seq, &self.base, false);
        if !was_kept && other_run && !fresh {
            self.hold();
        }
        let settled = was_kept && (fresh || !other_run);
        let restarted = settled && !self.kept_epoch.is_empty() && !recorded.host_epoch.is_empty() && recorded.host_epoch != self.kept_epoch;
        if settled {
            self.kept = false;
            self.stale |= !self.said.is_empty();
            self.said.clear();
            let (read, named) = (std::mem::take(&mut self.read_while_kept), std::mem::take(&mut self.named_while_kept));
            if restarted {
                for project in read {
                    self.rows_at.remove(&project);
                }
                for id in named {
                    self.actor_at.remove(&id);
                }
            }
        }
        if !self.kept {
            self.overview_at = read_at.or(self.overview_at);
        }
        if fresh {
            self.sessions = sessions;
        } else {
            recorded.updated_at = std::mem::take(&mut self.base.updated_at);
            recorded.host_epoch = std::mem::take(&mut self.base.host_epoch);
            recorded.catalog_seq = self.base.catalog_seq;
        }
        if recorded.activity_missing && !was_kept {
            keep_activity(&mut recorded.projects, &self.base.projects);
        }
        let mut steps = std::mem::take(&mut recorded.steps);
        let mut carried = std::mem::take(&mut self.base.actors);
        if settled {
            carried.retain(|id, _| self.actor_at.contains_key(id));
        }
        let actors = std::mem::replace(&mut recorded.actors, carried);
        let old = std::mem::replace(&mut self.base, recorded);
        self.rekey();
        if fresh {
            self.reconcile();
        }
        self.follow_archive();
        let actors = self.take_actors(actors_at, actors);
        let opened: Vec<String> = self.covered.iter().filter(|k| self.ledgers.contains_key(*k)).cloned().collect();
        self.covered = ledgers.keys().cloned().chain(held).chain(opened).collect();
        for (key, (read_at, result)) in ledgers {
            let own = steps.remove(&key).unwrap_or_default();
            if self.kept {
                self.rows_at.remove(&key);
            }
            self.apply(key.clone(), read_at, result.map(|rows| (rows, own)));
            if self.kept {
                self.rows_at.remove(&key);
            }
        }
        if settled {
            let kept: Vec<String> = self.ledgers.keys().filter(|k| !self.rows_at.contains_key(*k)).cloned().collect();
            for k in kept {
                self.ledgers.remove(&k);
                self.steps.remove(&k);
                self.covered.remove(&k);
            }
        }
        let listed: HashSet<&str> = self.base.projects.iter().filter(|p| !p.archived).map(|p| p.id.as_str()).collect();
        self.ledgers.retain(|k, _| listed.contains(k.as_str()));
        self.steps.retain(|k, _| listed.contains(k.as_str()));
        self.covered.retain(|k| listed.contains(k.as_str()));
        self.failed.retain(|k| listed.contains(k.as_str()));
        self.ledger_at.retain(|k, _| listed.contains(k.as_str()));
        self.rows_at.retain(|k, _| listed.contains(k.as_str()));
        self.items_read.retain(|_, (project, _, _)| listed.contains(project.as_str()));
        let base = &self.base;
        actors || base.projects != old.projects || base.usage != old.usage || base.hosts != old.hosts || base.tile_order != old.tile_order
    }

    pub fn missing_ledgers(&self) -> BTreeSet<String> {
        let now = parse_time(&self.base.updated_at).unwrap_or_else(OffsetDateTime::now_utc);
        let listed = |p: &str| self.base.projects.iter().any(|r| r.id == p && !r.archived);
        self.sessions
            .iter()
            .filter(|x| hours(now, &x.last_active) < LEDGER_WINDOW_H)
            .map(|x| x.project_key())
            .filter(|p| !p.is_empty() && listed(p) && !self.ledgers.contains_key(p) && !self.covered.contains(p) && !self.failed.contains(p) && !self.pending.contains(p))
            .collect()
    }

    pub fn holds_ledger_of(&self, session: &str) -> bool {
        self.sessions.iter().find(|x| x.id == session).is_some_and(|x| {
            let project = x.project_key();
            project.is_empty() || self.ledgers.contains_key(&project) || self.covered.contains(&project)
        })
    }

    pub fn wants(&mut self, project: &str) -> bool {
        if self.covered.contains(project) || self.pending.contains(project) {
            return false;
        }
        self.pending.insert(project.to_string());
        self.stale = true;
        true
    }

    pub fn take_item(&mut self, asked: &WorkKey, project: Option<&str>, started: Instant, w: Work) -> bool {
        let found = self.ledgers.iter().find_map(|(p, rows)| rows.iter().find(|r| r.key() == *asked || r.id == asked.id && (*p == asked.ledger || project == Some(p.as_str()))).map(|r| (p.clone(), r.key())));
        let Some((project, key)) = found else { return false };
        let key = &key;
        if self.rows_at.get(&project).is_some_and(|at| *at > started) || self.items_read.get(key).is_some_and(|(_, at, _)| *at > started) {
            return true;
        }
        let mut row = [Arc::new(w)];
        self.fit(&project, &mut row);
        let [row] = row;
        let rows = self.ledgers.get_mut(&project).expect("found above");
        for r in rows.iter_mut().filter(|r| r.key() == *key) {
            if **r != *row {
                *r = Arc::clone(&row);
                self.stale = true;
            }
        }
        self.items_read.insert(key.clone(), (project, started, row));
        true
    }

    pub fn take_ledger(&mut self, project: &str, started: Instant, result: Result<Ledger, String>) -> bool {
        let before = self.shown();
        self.pending.remove(project);
        let mut covered = false;
        if result.is_ok() || self.no_work(project, &result) {
            covered = self.covered.insert(project.to_string());
        }
        let mut actors = false;
        if self.kept && result.is_ok() {
            self.read_while_kept.insert(project.to_string());
        }
        let rows = result.map(|l| {
            if self.kept {
                self.named_while_kept.extend(l.actors.keys().cloned());
            }
            actors = self.take_actors(l.actors_at, l.actors);
            (l.rows, l.steps)
        });
        self.apply(project.to_string(), started, rows);
        let moved = actors || self.moved_since(&before);
        self.stale |= moved;
        moved || covered
    }

    fn take_actors(&mut self, started: Instant, actors: HashMap<String, Actor>) -> bool {
        let mut moved = false;
        for (id, actor) in actors {
            if self.actor_at.get(&id).is_some_and(|at| *at > started) {
                continue;
            }
            self.actor_at.insert(id.clone(), started);
            moved |= self.base.actors.get(&id) != Some(&actor);
            self.base.actors.insert(id, actor);
        }
        moved
    }

    fn no_work<T>(&self, key: &str, result: &Result<T, String>) -> bool {
        result.as_ref().err().is_some_and(|e| e == NO_LEDGER) && self.ledgers.get(key).is_none_or(|rows| rows.is_empty())
    }

    fn apply(&mut self, key: String, started: Instant, result: Result<(Vec<Arc<Work>>, Steps), String>) {
        if self.ledger_at.get(&key).is_some_and(|at| *at > started) {
            return;
        }
        self.ledger_at.insert(key.clone(), started);
        let result = if self.no_work(&key, &result) { Ok(Default::default()) } else { result };
        match result {
            Ok((rows, steps)) => {
                self.failed.remove(&key);
                self.rows_at.insert(key.clone(), started);
                self.steps.insert(key.clone(), steps);
                let mut rows = rows;
                self.fit(&key, &mut rows);
                self.items_read.retain(|_, (project, at, _)| *project != key || *at > started);
                for row in rows.iter_mut() {
                    if let Some((_, _, read)) = self.items_read.get(&row.key()) {
                        *row = Arc::clone(read);
                    }
                }
                for (item, (project, _, read)) in &self.items_read {
                    if *project == key && !rows.iter().any(|r| r.key() == *item) {
                        rows.push(Arc::clone(read));
                    }
                }
                self.ledgers.insert(key, rows);
            }
            Err(_) => {
                self.failed.insert(key);
            }
        }
    }

    pub fn due_tails(&mut self, open: &HashSet<String>) -> Vec<(String, String, Option<tails::Resume>)> {
        let now = parse_time(&self.base.updated_at).unwrap_or_else(OffsetDateTime::now_utc);
        let due = self.tails.due(&self.sessions, now, open);
        due.into_iter()
            .map(|(id, last_active)| {
                let at = self.tails.resume(&id);
                (id, last_active, at)
            })
            .collect()
    }

    pub fn follow_tail(&mut self, session: Option<String>) -> bool {
        self.tails.follow(session)
    }

    pub fn watch_tails(&mut self, sessions: HashSet<String>) -> bool {
        self.tails.watch(sessions)
    }

    pub fn next_tail_retry(&self) -> Option<Instant> {
        self.tails.next_retry()
    }

    pub fn next_expiry(&self) -> Option<Instant> {
        self.expected.iter().map(|e| e.at + EXPECT_HOLD).min()
    }

    pub fn transcript_read(&mut self, session: &str) {
        self.stale |= self.said.remove(session).is_some();
    }

    pub fn take_tail(&mut self, session: &str, last_active: String, result: Result<Tail, String>, at: Option<tails::Resume>) {
        if let Some(at) = at {
            self.tails.hold(session, at);
        }
        self.stale |= self.tails.take(session, last_active, result);
    }

    fn used_panes<'a>(&self, panes: &'a [(&'a str, &'a [Item], Option<u64>)]) -> Vec<(&'a str, &'a [Item])> {
        let held: HashMap<&str, u64> = self.tails.held().map(|(id, tail)| (id.as_str(), tail.seq)).collect();
        panes
            .iter()
            .filter(|(id, items, read_to)| match read_to {
                Some(seq) => held.get(id).is_none_or(|tail| seq >= tail),
                None => !items.is_empty() && !held.contains_key(id) && !self.transcripts.contains_key(*id),
            })
            .map(|(id, items, _)| (*id, *items))
            .collect()
    }

    fn shown_transcripts(&self, used: &[(&str, &[Item])]) -> (HashMap<String, Arc<[Item]>>, HashSet<String>) {
        let mut transcripts = self.transcripts.clone();
        let mut prompted_before = HashSet::new();
        let panes = used.iter().map(|(id, items)| (id.to_string(), tails::trim(items)));
        for (id, tail) in self.tails.held().map(|(id, tail)| (id.clone(), tail.clone())).chain(panes) {
            if tail.prompted_before {
                prompted_before.insert(id.clone());
            } else {
                prompted_before.remove(&id);
            }
            transcripts.insert(id, tail.items);
        }
        (transcripts, prompted_before)
    }

    pub fn world(&mut self, panes: &[(&str, &[Item], Option<u64>)]) -> World {
        self.stale = false;
        let used = self.used_panes(panes);
        let panes_open: HashSet<&str> = used.iter().map(|(id, _)| *id).collect();
        let (transcripts, prompted_before) = self.shown_transcripts(&used);
        let read: HashSet<&String> = self.transcripts.keys().chain(self.tails.held().map(|(id, _)| id)).collect();
        let open: HashSet<&str> = panes.iter().map(|(id, _, _)| *id).collect();
        self.said.retain(|id, _| open.contains(id.as_str()) || !read.contains(id));
        let mut world = World::shared(Parts {
            updated_at: &self.base.updated_at,
            sessions: self.sessions.clone(),
            work: self.ledgers.values().flatten().cloned().collect(),
            steps: self.steps.clone(),
            transcripts,
            prompted_before,
            actors: &self.base.actors,
            records: self.base.projects.clone(),
            usage: self.base.usage.clone(),
            hosts: self.base.hosts.clone(),
            tile_order: self.base.tile_order.clone(),
        });
        let fetched = self.transcripts.keys().map(|id| (id, &self.transcripts_at));
        world.said = self.said.clone();
        world.tail_read = fetched.chain(self.tails.read_at()).filter(|(id, _)| !panes_open.contains(id.as_str())).map(|(id, at)| (id.clone(), at.clone())).collect();
        for key in &self.failed {
            world.rows.insert(key.clone(), if self.ledgers.contains_key(key) { Rows::Stale } else { Rows::Unavailable });
        }
        for key in self.pending.iter().filter(|k| !self.ledgers.contains_key(*k) && !self.failed.contains(*k)) {
            world.rows.insert(key.clone(), Rows::Loading);
        }
        world
    }
}

fn meter_row(m: &Value, name: &Value) -> Value {
    let mut row = serde_json::Map::new();
    for (key, value) in [("provider", &m["provider"]), ("label", &m["label"]), ("percent", &m["percent"]), ("resetsAt", &m["resetsAt"]), ("name", name), ("kind", &m["kind"]), ("scope", &m["scope"]), ("until", &m["until"]), ("aged", &m["aged"]), ("asOf", &m["asOf"])] {
        if !value.is_null() {
            row.insert(key.into(), value.clone());
        }
    }
    Value::Object(row)
}
