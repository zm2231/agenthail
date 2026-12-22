use std::collections::{HashMap, VecDeque};
use std::io::BufRead;
use std::time::Duration;

use anyhow::{Result, anyhow};
use serde_json::Value;

use crate::catalog::{Client, Session, enc};

pub const SAFETY: Duration = Duration::from_secs(30);
pub const OVERVIEW_EVERY: Duration = Duration::from_secs(120);
pub const SETTLE: Duration = Duration::from_millis(180);
pub const OVERVIEW_GAP: Duration = Duration::from_secs(5);
pub const DECISIONS_GAP: Duration = Duration::from_secs(10);
pub const ACTED_GAP: Duration = Duration::from_millis(500);
pub const ACTED_FOR: Duration = Duration::from_secs(30);
pub const LEDGERS_FIRST: Duration = Duration::from_secs(5);
pub const LEDGERS_SETTLE: Duration = Duration::from_secs(1);
const KEEP: usize = 2000;
const IDLE: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub id: u64,
    pub kind: String,
    pub data: Value,
}

pub fn read(reader: impl BufRead, on: impl FnMut(Event) -> bool) -> std::io::Result<()> {
    read_while(reader, || true, on)
}

pub fn read_while(reader: impl BufRead, wanted: impl Fn() -> bool, mut on: impl FnMut(Event) -> bool) -> std::io::Result<()> {
    let (mut kind, mut id, mut data) = (String::new(), 0u64, String::new());
    for line in reader.lines() {
        let line = line?;
        if !wanted() {
            return Ok(());
        }
        if let Some(v) = line.strip_prefix("event:") {
            kind = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("id:") {
            id = v.trim().parse().unwrap_or(id);
        } else if let Some(v) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(v.strip_prefix(' ').unwrap_or(v));
        } else if line.is_empty() {
            if !kind.is_empty() && !on(Event { id, kind: std::mem::take(&mut kind), data: serde_json::from_str(&data).unwrap_or(Value::Null) }) {
                return Ok(());
            }
            kind.clear();
            data.clear();
        }
    }
    Ok(())
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Wants {
    pub snapshot: bool,
    pub overview: bool,
    pub hosts: bool,
    pub extensions: bool,
    pub reset: bool,
    pub session: Option<String>,
    pub native_queue: Option<String>,
    pub scoped: bool,
}

impl Wants {
    pub fn merge(&mut self, other: Wants) {
        if *self == Wants::default() {
            *self = other;
            return;
        }
        self.scoped = self.scoped && other.scoped && self.session == other.session;
        self.snapshot |= other.snapshot;
        self.overview |= other.overview;
        self.hosts |= other.hosts;
        self.extensions |= other.extensions;
        self.reset |= other.reset;
        if other.session.is_some() {
            self.session = other.session;
        }
        if other.native_queue.is_some() {
            self.native_queue = other.native_queue;
        }
    }

    pub fn overview_unless(&self, known: impl Fn(&str) -> bool) -> bool {
        self.overview && !(self.scoped && self.session.as_deref().is_some_and(known))
    }
}

pub fn wants(event: &Event) -> Wants {
    let kind = event.kind.as_str();
    let reset = kind == "stream.reset";
    let hosts = matches!(kind, "host.paired" | "host.removed" | "host.state");
    let snapshot = reset || hosts || matches!(kind, "state.changed" | "settings.updated" | "signin.changed");
    let extensions = reset || hosts || matches!(kind, "extension.changed" | "extension.badge");
    let entity = event.data["entityId"].as_str().filter(|e| !e.is_empty()).map(String::from);
    let (session, native_queue) = if kind == "native.queue.changed" { (None, entity) } else { (entity, None) };
    let scoped = kind == "state.changed" && session.is_some();
    Wants { snapshot, overview: snapshot, hosts, extensions, reset, session, native_queue, scoped }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CatalogEvent {
    pub seq: u64,
    pub kind: String,
    pub data: Value,
}

impl CatalogEvent {
    pub fn of(event: &Event) -> Option<CatalogEvent> {
        let d = &event.data;
        if d["stream"] != "catalog" {
            return None;
        }
        Some(CatalogEvent { seq: d["seq"].as_u64().unwrap_or(event.id), kind: d["type"].as_str().unwrap_or(&event.kind).to_string(), data: d["data"].clone() })
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Applied {
    pub changed: bool,
    pub reread: bool,
    pub news: bool,
    pub placed: bool,
    pub rev: Option<String>,
    pub touched: Vec<String>,
    pub restart: bool,
    pub removed: Vec<Removal>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Removal {
    pub id: String,
    pub unlisted: bool,
    pub rekeyed_to: Option<String>,
}

#[derive(Default)]
pub struct Catalog {
    sessions: Vec<Session>,
    epoch: String,
    seq: u64,
    adopted: bool,
    recent: VecDeque<CatalogEvent>,
}

impl Catalog {
    pub fn sessions(&self) -> &[Session] {
        &self.sessions
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn epoch(&self) -> &str {
        &self.epoch
    }

    pub fn forget(&mut self) {
        self.recent.clear();
    }

    pub fn adopt(&mut self, sessions: Vec<Session>, epoch: &str, seq: u64) -> Applied {
        let restart = epoch != self.epoch && !self.epoch.is_empty();
        if restart {
            self.recent.clear();
        }
        self.epoch = epoch.to_string();
        self.sessions = sessions;
        self.seq = seq;
        self.adopted = true;
        self.recent.retain(|e| e.seq > seq);
        let later: Vec<CatalogEvent> = self.recent.iter().cloned().collect();
        let mut out = Applied::default();
        for e in later {
            self.step(e, &mut out);
        }
        out.changed = true;
        out.restart = restart;
        out
    }

    pub fn apply(&mut self, events: Vec<CatalogEvent>) -> Applied {
        let mut out = Applied::default();
        for e in events {
            if self.recent.iter().any(|r| r.seq == e.seq) {
                continue;
            }
            self.recent.push_back(e.clone());
            if self.recent.len() > KEEP {
                self.recent.pop_front();
                out.reread = true;
            }
            if self.adopted {
                self.step(e, &mut out);
            }
        }
        out
    }

    fn step(&mut self, e: CatalogEvent, out: &mut Applied) {
        if e.seq <= self.seq {
            return;
        }
        self.seq = e.seq;
        let d = &e.data;
        let id = d["sessionId"].as_str().unwrap_or_default().to_string();
        match e.kind.as_str() {
            "session.upserted" => match crate::reply::parse::<Session>(d["session"].clone()) {
                Ok(row) if !row.id.is_empty() => {
                    out.touched.push(row.id.clone());
                    match self.sessions.iter_mut().find(|x| x.id == row.id) {
                        Some(x) if *x == row => {}
                        Some(x) => {
                            out.placed |= row.placement.is_none() || x.placement != row.placement;
                            *x = row;
                            out.changed = true;
                        }
                        None => {
                            self.sessions.push(row);
                            out.news = true;
                            out.changed = true;
                        }
                    }
                }
                _ => out.reread = true,
            },
            "session.queue" => {
                if let (Some(x), Some(n)) = (self.sessions.iter_mut().find(|x| x.id == id), d["queueCount"].as_i64()) {
                    x.queue_count = n;
                    out.changed = true;
                    out.touched.push(id);
                }
                out.placed = true;
            }
            "session.removed" => {
                if id.is_empty() {
                    out.reread = true;
                    return;
                }
                let before = self.sessions.len();
                self.sessions.retain(|x| x.id != id);
                out.changed |= self.sessions.len() != before;
                out.news = true;
                let rekeyed_to = d["rekeyedTo"].as_str().filter(|r| !r.is_empty()).map(String::from);
                out.reread |= rekeyed_to.is_some();
                out.removed.push(Removal { id: id.clone(), unlisted: d["reason"] == "unlisted", rekeyed_to });
                out.touched.push(id);
            }
            "decisions.changed" => out.rev = d["rev"].as_str().map(String::from).or(out.rev.take()),
            kind if kind.starts_with("coordinator.") => out.news = true,
            _ => {}
        }
    }
}

#[derive(Default)]
pub struct Ledgers {
    versions: HashMap<String, String>,
}

impl Ledgers {
    pub fn changed(&mut self, event: &Event, settled: bool) -> Option<String> {
        let key = event.data["projectKey"].as_str()?.to_string();
        let version = event.data["version"].as_str().unwrap_or_default().to_string();
        match self.versions.insert(key.clone(), version.clone()) {
            Some(was) if was == version => None,
            None if !settled => None,
            _ => Some(key),
        }
    }
}

#[derive(Clone, Default)]
pub struct Stream(std::sync::Arc<std::sync::Mutex<Option<std::time::Instant>>>);

impl Stream {
    pub fn open(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now() + LEDGERS_SETTLE);
    }

    pub fn close(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn settles_at(&self) -> Option<std::time::Instant> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn settled(&self) -> bool {
        self.settles_at().is_some_and(|at| std::time::Instant::now() >= at)
    }
}

pub enum Opened {
    Stream,
    Gap,
}

impl Client {
    fn stream(&self, path: &str, after: Option<u64>) -> std::result::Result<impl BufRead + use<>, (u16, String)> {
        let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(5)).timeout_read(IDLE).build();
        let mut request = agent.get(&format!("{}{path}", self.base())).set("Authorization", &self.bearer()).set("Accept", "text/event-stream");
        if let Some(after) = after {
            request = request.set("Last-Event-ID", &after.to_string());
        }
        match request.call() {
            Ok(response) => Ok(std::io::BufReader::new(response.into_reader())),
            Err(ureq::Error::Status(code, response)) => {
                let body: Value = response.into_json().unwrap_or(Value::Null);
                Err((code, body["error"]["code"].as_str().unwrap_or_default().to_string()))
            }
            Err(e) => Err((0, e.to_string())),
        }
    }

    pub fn follow(&self, after: u64, opened: impl FnOnce(), wanted: impl Fn() -> bool, on: impl FnMut(Event) -> bool) -> Result<()> {
        let reader = self.stream(&format!("/api/v1/events?after={after}"), Some(after)).map_err(|(_, e)| anyhow!(e))?;
        opened();
        Ok(read_while(reader, wanted, on)?)
    }

    pub fn follow_catalog(&self, after: u64, wanted: impl Fn() -> bool, on: impl FnMut(Event) -> bool) -> Result<Opened> {
        let reader = match self.stream(&format!("/api/v1/catalog-events?after={}", enc(&after.to_string())), Some(after)) {
            Err((409, _)) => return Ok(Opened::Gap),
            Err((_, e)) => return Err(anyhow!(e)),
            Ok(r) => r,
        };
        read_while(reader, wanted, on)?;
        Ok(Opened::Stream)
    }

    pub fn follow_ledgers(&self, opened: impl FnOnce(), wanted: impl Fn() -> bool, on: impl FnMut(Event) -> bool) -> Result<()> {
        let reader = self.stream("/api/v1/ledger/events", None).map_err(|(_, e)| anyhow!(e))?;
        opened();
        Ok(read_while(reader, wanted, on)?)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ask {
    Changed,
    Now,
    Acted,
    Settled,
}

#[derive(Default)]
pub struct Pace {
    last: Option<std::time::Instant>,
    soon: bool,
    now: bool,
    acted: Option<std::time::Instant>,
}

impl Pace {
    fn gap(&self, at: std::time::Instant) -> Duration {
        if self.acted.is_some_and(|acted| at < acted + ACTED_FOR) { ACTED_GAP } else { DECISIONS_GAP }
    }

    pub fn wait(&self, now: std::time::Instant) -> Option<Duration> {
        let last = self.last?;
        self.soon.then(|| (last + self.gap(now)).saturating_duration_since(now))
    }

    pub fn ask(&mut self, ask: Ask, at: std::time::Instant) {
        match ask {
            Ask::Settled => {
                self.acted = None;
                return;
            }
            Ask::Acted => self.acted = Some(at),
            Ask::Now => self.now = true,
            Ask::Changed => {}
        }
        self.soon = true;
    }

    pub fn due(&self, at: std::time::Instant) -> bool {
        let gap = self.gap(at);
        self.soon && ((self.now && gap == DECISIONS_GAP) || self.last.is_none_or(|last| at >= last + gap))
    }

    pub fn read(&mut self, at: std::time::Instant) {
        self.last = Some(at);
        self.soon = false;
        self.now = false;
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum OnNeed {
    Session(String),
    Decision(String),
}

impl OnNeed {
    fn is(&self, d: &crate::decisions::Decision) -> bool {
        match self {
            OnNeed::Session(id) => d.session_id == *id,
            OnNeed::Decision(id) => d.id() == *id,
        }
    }

    fn listed(&self, inbox: &crate::decisions::Inbox) -> bool {
        inbox.decisions.iter().any(|d| self.is(d))
    }

    pub fn host(&self, shown: Option<&crate::decisions::Inbox>) -> String {
        match self {
            OnNeed::Session(id) => crate::decisions::owner(id).to_string(),
            OnNeed::Decision(_) => shown.and_then(|i| i.decisions.iter().find(|d| self.is(d))).map(|d| d.host.clone()).unwrap_or_default(),
        }
    }
}

#[derive(Default)]
pub struct Hurried(Vec<(OnNeed, String, std::time::Instant)>);

impl Hurried {
    pub fn waiting(&self) -> bool {
        !self.0.is_empty()
    }

    pub fn add(&mut self, on: OnNeed, host: String, at: std::time::Instant) {
        self.0.retain(|(was, ..)| *was != on);
        self.0.push((on, host, at));
    }

    pub fn read(&mut self, started: std::time::Instant, inbox: &crate::decisions::Inbox, from: &str, answered: bool) -> Option<bool> {
        if self.0.is_empty() {
            return None;
        }
        self.0.retain(|(on, host, at)| started < *at + ACTED_FOR && (host != from || !answered || started < *at || on.listed(inbox)));
        Some(self.0.is_empty())
    }
}

pub fn stamp() -> String {
    time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
}

pub struct Reconnect {
    delay: u64,
}

impl Default for Reconnect {
    fn default() -> Reconnect {
        Reconnect { delay: 1 }
    }
}

impl Reconnect {
    pub fn next(&mut self) -> Duration {
        let now = self.delay;
        self.delay = (self.delay * 2).min(20);
        Duration::from_secs(now)
    }

    pub fn reset(&mut self) {
        self.delay = 1;
    }
}

pub fn backoff(failures: u32) -> Duration {
    Duration::from_secs(1u64 << failures.min(3)).min(Duration::from_secs(5))
}

#[cfg(test)]
#[path = "watch_tests.rs"]
mod tests;
