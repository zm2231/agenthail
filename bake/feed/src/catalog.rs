use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Named {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub archived: Option<bool>,
    #[serde(default)]
    pub root_path: String,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", from = "SentDisplay")]
pub struct Display {
    pub kind: String,
    pub label: String,
    pub detail: String,
}

#[derive(Deserialize)]
struct SentDisplay {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    detail: String,
}

/// A message resumes a session with no running process, so "offline" reads as idle.
impl From<SentDisplay> for Display {
    fn from(sent: SentDisplay) -> Display {
        match sent.kind.as_str() {
            "offline" => Display { kind: "idle".into(), label: "Idle".into(), detail: sent.detail },
            _ => Display { kind: sent.kind, label: sent.label, detail: sent.detail },
        }
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Attention {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Headline {
    #[serde(default)]
    pub headline: String,
    #[serde(default)]
    pub outcome: String,
    #[serde(default)]
    pub at: Option<String>,
    #[serde(default)]
    pub ended_at: Option<String>,
    #[serde(default)]
    pub turn_id: String,
    #[serde(default)]
    pub waiting_on: String,
}

impl Headline {
    pub fn when(&self) -> Option<&str> {
        self.ended_at.as_deref().or(self.at.as_deref())
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Checkout {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub dirty: bool,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HeldWork {
    #[serde(default)]
    pub item_id: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub project_key: String,
    #[serde(default)]
    pub log: Option<Value>,
}

impl HeldWork {
    pub fn key(&self) -> crate::derive::WorkKey {
        crate::derive::WorkKey::new(&self.project_key, &self.item_id)
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    #[serde(default)]
    pub done: u32,
    #[serde(default)]
    pub total: u32,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Pr {
    #[serde(default)]
    pub number: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub watch: bool,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub checks: String,
    #[serde(default)]
    pub problem: String,
    #[serde(default)]
    pub item: Option<String>,
    #[serde(default)]
    pub item_ledger: Option<String>,
    #[serde(default)]
    pub last_read_at: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TurnState {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub escalated: bool,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    #[serde(default)]
    pub surface: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default, deserialize_with = "known_time")]
    pub last_active: String,
    #[serde(default)]
    pub open: bool,
    #[serde(default)]
    pub current: bool,
    #[serde(default)]
    pub current_reason: Option<String>,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub display: Display,
    #[serde(default)]
    pub attention: Option<Attention>,
    #[serde(default)]
    pub turn_state: Option<TurnState>,
    #[serde(default)]
    pub set_aside: String,
    #[serde(default)]
    pub turn_completion: Option<Headline>,
    #[serde(default)]
    pub end_turn: Option<Headline>,
    #[serde(default)]
    pub project: Option<Named>,
    #[serde(default)]
    pub host: Named,
    #[serde(default)]
    pub checkout: Checkout,
    #[serde(default)]
    pub held_work: Vec<HeldWork>,
    #[serde(default)]
    pub plan: Option<Plan>,
    #[serde(default)]
    pub prs: Vec<Pr>,
    #[serde(default)]
    pub usage_limit: Option<crate::limit::UsageLimit>,
    #[serde(default)]
    pub limit_resume: Option<crate::limit::LimitResume>,
    #[serde(default)]
    pub claude_config_root: Option<crate::limit::SessionRoot>,
    #[serde(default)]
    pub queue_count: i64,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub placement: Option<String>,
    #[serde(default)]
    pub started_by: Option<String>,
    #[serde(default, serialize_with = "identity_keys")]
    pub subagent: Option<Value>,
    #[serde(default)]
    pub subagents: Option<crate::subagents::Rollup>,
    #[serde(default)]
    pub observed_subagents: Option<crate::subagents::Rollup>,
    #[serde(default)]
    pub hidden_subagents: Option<crate::subagents::Rollup>,
    #[serde(default)]
    pub live_hidden_subagents: Option<crate::subagents::Rollup>,
    #[serde(default)]
    pub registered_at: String,
    #[serde(default)]
    pub background_tasks: Option<crate::background::BackgroundTasks>,
    #[serde(default)]
    pub delegated: Option<bool>,
    #[serde(default)]
    pub pinned_at: Option<String>,
    #[serde(default)]
    pub read_state: Option<crate::action::ReadState>,
    #[serde(default)]
    pub runtime: Option<Runtime>,
    #[serde(default)]
    pub runtime_kind: Option<String>,
    #[serde(default, deserialize_with = "capabilities_or_default")]
    pub capabilities: Capabilities,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub read_only_reason: Option<String>,
    #[serde(default)]
    pub unavailable_reason: Option<String>,
    #[serde(default)]
    pub holders: Option<Vec<crate::holders::Holder>>,
    #[serde(default)]
    pub snooze: Option<crate::snooze::Snooze>,
    #[serde(default)]
    pub activity: Option<crate::snooze::Activity>,
    #[serde(default, rename = "move")]
    pub moving: Option<crate::moves::Move>,
    #[serde(default)]
    pub worktree: Option<crate::projects::Worktree>,
    #[serde(default, serialize_with = "waiting_keys")]
    pub waiting_on: Option<Value>,
    #[serde(default, serialize_with = "ask_keys")]
    pub ask: Option<Value>,
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    #[serde(default)]
    pub send: bool,
    #[serde(default)]
    pub interrupt: bool,
    #[serde(default)]
    pub steer: bool,
    #[serde(default)]
    pub model: bool,
    #[serde(default)]
    pub compact: bool,
    #[serde(default)]
    pub commands: bool,
    #[serde(default)]
    pub attach: bool,
    #[serde(default)]
    pub goal: bool,
    #[serde(default)]
    pub goal_set: bool,
    #[serde(default)]
    pub steer_images: Option<bool>,
    #[serde(default)]
    pub lifecycle: Lifecycle,
    #[serde(default, rename = "personMessage", deserialize_with = "is_note", serialize_with = "as_note")]
    pub reaches_as_note: bool,
    #[serde(default)]
    pub remote_control: bool,
    #[serde(default)]
    pub permission_mode: bool,
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, Default, PartialEq)]
pub struct Lifecycle {
    #[serde(default)]
    pub status: bool,
    #[serde(default)]
    pub logs: bool,
    #[serde(default)]
    pub stop: bool,
    #[serde(default)]
    pub resume: bool,
    #[serde(default)]
    pub adopt: bool,
}


fn is_note<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<bool, D::Error> {
    Ok(Option::<String>::deserialize(d)?.as_deref() == Some("note"))
}

fn read_keys<S: serde::Serializer>(value: &Option<Value>, read: &[&str], s: S) -> std::result::Result<S::Ok, S::Error> {
    let only = value.as_ref().map(|v| match v.as_object() {
        Some(fields) => Value::Object(fields.iter().filter(|(k, _)| read.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect()),
        None => v.clone(),
    });
    serde::Serialize::serialize(&only, s)
}

fn identity_keys<S: serde::Serializer>(value: &Option<Value>, s: S) -> std::result::Result<S::Ok, S::Error> {
    read_keys(value, &["parentId", "rootId", "depth", "nickname", "role"], s)
}

fn waiting_keys<S: serde::Serializer>(value: &Option<Value>, s: S) -> std::result::Result<S::Ok, S::Error> {
    read_keys(value, &["kind", "since"], s)
}

fn ask_keys<S: serde::Serializer>(value: &Option<Value>, s: S) -> std::result::Result<S::Ok, S::Error> {
    read_keys(value, &["id", "routedTo", "answeredAt", "askedAt"], s)
}

fn as_note<S: serde::Serializer>(note: &bool, s: S) -> std::result::Result<S::Ok, S::Error> {
    if *note { s.serialize_some("note") } else { s.serialize_none() }
}

pub(crate) fn null_list<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> std::result::Result<Vec<T>, D::Error> {
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

fn capabilities_or_default<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Capabilities, D::Error> {
    Ok(Option::<Capabilities>::deserialize(d)?.unwrap_or_default())
}

impl Default for Capabilities {
    fn default() -> Self {
        Capabilities { send: true, interrupt: true, steer: true, model: false, compact: false, commands: false, attach: false, goal: false, goal_set: false, steer_images: None, lifecycle: Lifecycle::default(), reaches_as_note: false, remote_control: false, permission_mode: false }
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Runtime {
    #[serde(default)]
    pub focusable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum State {
    NeedsYou,
    Working,
    Done,
    Idle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tone {
    NeedsYou,
    Working,
    Done,
    Trouble,
    Quiet,
}

impl Tone {
    pub fn of(state: State) -> Tone {
        match state {
            State::NeedsYou => Tone::NeedsYou,
            State::Working => Tone::Working,
            State::Done => Tone::Done,
            State::Idle => Tone::Quiet,
        }
    }
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::NeedsYou => "Needs you",
            State::Working => "Working",
            State::Done => "Done",
            State::Idle => "Idle",
        }
    }
}

pub fn known_time<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    let ts = String::deserialize(d)?;
    Ok(if !ts.is_empty() && parse_time(&ts).is_none() { String::new() } else { ts })
}

pub fn parse_time(ts: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(ts, &Rfc3339).ok().filter(|t| t.year() > 1970)
}

pub fn ago(ts: &str, now: OffsetDateTime) -> String {
    let Some(at) = parse_time(ts) else { return String::new() };
    let seconds = (now - at).whole_seconds().max(0);
    match seconds {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", seconds / 60),
        3600..=86399 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86400),
    }
}

impl Session {
    pub fn title(&self) -> String {
        match &self.alias {
            Some(alias) if !alias.trim().is_empty() => format!("@{}", crate::search::one_line(alias)),
            _ if self.name.trim_start().starts_with('<') || self.name.trim().is_empty() => "Untitled chat".into(),
            _ => crate::search::one_line(&self.name),
        }
    }

    pub fn project_name(&self) -> String {
        self.project.as_ref().map(|p| if p.display_name.is_empty() { p.name.clone() } else { p.display_name.clone() }).unwrap_or_else(|| "No project".into())
    }

    pub fn primary_work(&self, pick: Option<&crate::derive::WorkKey>) -> Option<&HeldWork> {
        let rank = |w: &HeldWork| match w.state.as_str() {
            "in_progress" => 0,
            "in_review" => 1,
            "blocked" => 2,
            _ => 3,
        };
        pick.and_then(|k| self.held_work.iter().find(|w| w.key() == *k)).or_else(|| self.held_work.iter().min_by_key(|w| rank(w)))
    }

    pub fn checkout_path(&self) -> Option<String> {
        self.checkout.path.clone().or_else(|| self.cwd.clone())
    }

    pub fn project_key(&self) -> String {
        self.project.as_ref().map(|p| p.id.clone()).unwrap_or_default()
    }

    pub fn waits_on_person(&self) -> bool {
        !self.archived && self.attention.as_ref().is_some_and(|a| a.kind != "replacedRequest")
    }

    pub fn status(&self, needs_you: bool, now: OffsetDateTime) -> (String, Tone) {
        if self.archived {
            return ("Archived".into(), Tone::Quiet);
        }
        let state = if needs_you { State::NeedsYou } else { self.state(now) };
        if state == State::NeedsYou || self.display.label.trim().is_empty() {
            return (state.label().to_string(), Tone::of(state));
        }
        let tone = match self.display.kind.as_str() {
            "waiting" => Tone::NeedsYou,
            "working" | "starting" | "finishing" => Tone::Working,
            "limited" | "stopped" | "unavailable" => Tone::Trouble,
            _ => Tone::Quiet,
        };
        (self.display.label.clone(), tone)
    }

    pub fn state(&self, now: OffsetDateTime) -> State {
        if self.archived {
            return State::Idle;
        }
        if self.waits_on_person() || self.set_aside.is_empty() && self.turn_state.as_ref().is_some_and(|t| t.state == "waiting_person") {
            return State::NeedsYou;
        }
        if crate::derive::sessions::moving(self) {
            return State::Working;
        }
        let recent = parse_time(&self.last_active).is_some_and(|t| (now - t).whole_hours() < 3);
        let finished = self.turn_completion.as_ref().or(self.end_turn.as_ref()).is_some();
        if recent && finished { State::Done } else { State::Idle }
    }

    pub fn summary(&self) -> String {
        if let Some(stop) = self.limit(OffsetDateTime::now_utc()) {
            return stop.label;
        }
        if let Some(a) = &self.attention {
            if !a.reason.is_empty() {
                return a.reason.clone();
            }
        }
        if self.status == "busy" && !self.display.detail.is_empty() {
            return self.display.detail.clone();
        }
        for h in [&self.end_turn, &self.turn_completion].into_iter().flatten() {
            if !h.headline.is_empty() {
                return h.headline.clone();
            }
        }
        self.held_work.first().map(|w| w.text.clone()).unwrap_or_else(|| self.display.label.clone())
    }

    pub fn visible(&self, now: OffsetDateTime) -> bool {
        if self.archived {
            return false;
        }
        let state = self.state(now);
        let recent = parse_time(&self.last_active).is_some_and(|t| (now - t).whole_hours() < 24);
        let closed = self.display.label == "Closed";
        self.pinned_at.is_some() || matches!(state, State::NeedsYou | State::Working) || self.display.kind == "waiting" || (recent && !closed && (self.open || self.current || self.alias.is_some()))
    }
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub sessions: Vec<Session>,
    #[serde(default)]
    pub busy_delivery: String,
    #[serde(default)]
    pub rekeyed: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub queue: Vec<QueueRow>,
    #[serde(default)]
    pub decisions_rev: String,
    #[serde(default)]
    pub host_epoch: String,
    #[serde(default)]
    pub catalog_seq: u64,
    #[serde(default)]
    pub event_cursor: u64,
    #[serde(default, deserialize_with = "null_list")]
    pub lead_replacements: Vec<LeadReplacement>,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LeadReplacement {
    pub id: i64,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub previous_session_id: String,
    #[serde(default)]
    pub changed_by: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub at: String,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct QueueRow {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub status: String,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TimelineEntry {
    #[serde(default)]
    pub at: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub priority: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub acceptance: String,
    #[serde(default)]
    pub timeline: Vec<TimelineEntry>,
    #[serde(default, rename = "phaseLabels")]
    pub steps: crate::derive::phase::Steps,
}

pub(crate) fn no_ledger(code: u16, body: &str) -> bool {
    code == 404 && serde_json::from_str::<Value>(body).is_ok_and(|v| v["error"]["code"] == "project_not_found")
}

pub const OUTCOME_UNKNOWN: &str = "action_outcome_unknown";

pub fn unknown_outcome(message: &str) -> String {
    format!("{} The outcome is unknown; check the chat before retrying.", message.trim_end())
}

#[derive(Clone, Debug, PartialEq)]
pub struct RespondError {
    pub message: String,
    pub code: String,
    pub maybe_delivered: bool,
    pub reply: Value,
    pub answered: bool,
    pub status: u16,
}

impl RespondError {
    pub fn from_status(action: &str, status: u16, body: &str) -> Self {
        let reply = serde_json::from_str::<Value>(body).unwrap_or_default();
        let error = reply["error"].clone();
        let code = error["code"].as_str().unwrap_or_default().to_string();
        let message = error["message"].as_str().map(str::to_string).unwrap_or_else(|| status_words(status));
        let released_answer = action == "respond" && code == "bad_gateway" && !message.starts_with("the answer may have reached");
        let maybe_delivered = match status {
            504 => true,
            502 => !released_answer,
            409 => code == OUTCOME_UNKNOWN,
            _ => false,
        };
        RespondError { message, code, maybe_delivered, reply, answered: true, status }
    }

    pub fn outcome_unknown(&self) -> bool {
        self.status == 409 && self.code == OUTCOME_UNKNOWN
    }

    fn from_transport(error: &ureq::Transport) -> Self {
        RespondError { message: transport_words(error).into(), code: String::new(), maybe_delivered: !unsent(error), reply: Value::Null, answered: false, status: 0 }
    }
}

fn unsent(error: &ureq::Transport) -> bool {
    use ureq::ErrorKind::*;
    matches!(error.kind(), InvalidUrl | UnknownScheme | Dns | InsecureRequestHttpsOnly | ConnectionFailed | InvalidProxyUrl | ProxyConnect | ProxyUnauthorized)
}

#[derive(Debug)]
pub struct TimedOut(String);

impl std::fmt::Display for TimedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TimedOut {}

fn failed(words: String, slow: bool) -> anyhow::Error {
    if slow { anyhow::Error::new(TimedOut(words)) } else { anyhow!(words) }
}

const ERROR_BODY_LIMIT: u64 = 1 << 20;

fn get_failure(error: ureq::Error) -> anyhow::Error {
    match error {
        ureq::Error::Status(code, response) => {
            let mut body = String::new();
            match std::io::Read::read_to_string(&mut std::io::Read::take(response.into_reader(), ERROR_BODY_LIMIT), &mut body) {
                Err(e) if body_timed_out(&e) => failed(body_failure(&e), true),
                _ => failed(status_failure(code, &serde_json::from_str(&body).unwrap_or_default()), matches!(code, 408 | 504)),
            }
        }
        ureq::Error::Transport(t) => failed(transport_words(&t).into(), crate::connect::timed_out(&t)),
    }
}

fn body_timed_out(error: &std::io::Error) -> bool {
    matches!(error.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock)
}

pub(crate) fn transport_words(error: &ureq::Transport) -> &'static str {
    if crate::connect::timed_out(error) {
        "Agenthail timed out"
    } else if unsent(error) {
        "Agenthail isn't reachable"
    } else {
        "Agenthail didn't answer"
    }
}

pub(crate) fn body_failure(error: &std::io::Error) -> String {
    match error.kind() {
        _ if body_timed_out(error) => "Agenthail timed out",
        std::io::ErrorKind::InvalidData => "Agenthail sent a reply this app can't read",
        _ => "Agenthail stopped answering partway through",
    }
    .into()
}

pub fn status_words(code: u16) -> String {
    match code {
        401 | 403 => "This app isn't allowed to do that in Agenthail.".into(),
        404 => "This Agenthail doesn't offer that; it may need an update.".into(),
        408 | 504 => "Agenthail took too long to answer.".into(),
        500..=599 => "Agenthail hit a problem answering. Try again in a moment.".into(),
        _ => "Agenthail turned the request down.".into(),
    }
}

pub(crate) fn read_failure(error: ureq::Error) -> String {
    match error {
        ureq::Error::Status(code, response) => status_failure(code, &response.into_json().unwrap_or_default()),
        ureq::Error::Transport(t) => transport_words(&t).into(),
    }
}

fn status_failure(code: u16, reply: &Value) -> String {
    reply["error"]["message"].as_str().map(str::trim).filter(|m| !m.is_empty()).map_or_else(|| status_words(code), str::to_string)
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RequestOption {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RequestQuestion {
    #[serde(default)]
    pub question: String,
    #[serde(default)]
    pub header: String,
    #[serde(default)]
    pub multi_select: bool,
    #[serde(default)]
    pub options: Vec<RequestOption>,
    #[serde(default)]
    pub suggested: Option<usize>,
    #[serde(default)]
    pub links: Vec<RequestLink>,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub secret: Option<bool>,
}

const CODEX_QUESTION_TOOL: &str = "request_user_input";

impl OpenRequest {
    pub fn asks_secret(&self) -> bool {
        self.questions.iter().flatten().any(RequestQuestion::is_secret)
    }

    // Codex can mark a question secret, so one of its questions without the mark may still ask
    // for one; no other agent can mark a question secret.
    pub fn known_ordinary(&self) -> bool {
        !self.asks_secret() && (self.tool != CODEX_QUESTION_TOOL || self.questions.iter().flatten().all(|q| q.secret.is_some()))
    }
}

impl RequestQuestion {
    pub fn is_secret(&self) -> bool {
        self.secret == Some(true)
    }
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub struct RequestLink {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
}

pub fn suggests(suggested: Option<usize>, index: usize, label: &str) -> bool {
    match suggested {
        Some(pick) => pick == index,
        None => {
            let label = label.trim().to_lowercase();
            label.ends_with("(recommended)") || label.ends_with("— recommended") || label.ends_with("- recommended") || label.contains("(recommended)")
        }
    }
}

impl RequestLink {
    pub fn is_web(&self) -> bool {
        self.url.starts_with("https://") || self.url.starts_with("http://")
    }
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RequestAction {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
}

/// A session's open questions. When the agent itself couldn't be read, `whole` is false and one missing from `open` may still be waiting.
pub struct OpenRequests {
    pub open: Vec<OpenRequest>,
    pub whole: bool,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OpenRequest {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub questions: Option<Vec<RequestQuestion>>,
    #[serde(default)]
    pub actions: Vec<RequestAction>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub elicitation: Option<crate::request::Elicitation>,
    #[serde(default)]
    pub deadline: Option<String>,
    #[serde(default)]
    pub replaced_by: String,
    #[serde(default)]
    pub options_only: bool,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub blocked_path: String,
    #[serde(default)]
    pub input: Option<serde_json::Value>,
    #[serde(default)]
    pub ask: Option<crate::basis::RequestAsk>,
}

impl OpenRequest {
    pub fn basis(&self) -> Option<&crate::basis::Basis> {
        self.ask.as_ref().and_then(|a| a.decision.as_ref())
    }

    pub fn is_compound(&self) -> bool {
        self.questions.as_ref().is_some_and(|qs| qs.len() > 1 || qs.iter().any(|q| q.multi_select))
    }
}

pub struct Client {
    pub(crate) base: String,
    pub(crate) token: String,
    pub(crate) agent: ureq::Agent,
    picks: Option<std::collections::HashMap<String, crate::holders::Pin>>,
    until: Option<Instant>,
    /// Where the core beside this app says it is.
    pub(crate) door: Option<std::path::PathBuf>,
}

// A copy keeps the terminal picks of its moment, so work handed to a thread goes where the person pointed.
impl Clone for Client {
    fn clone(&self) -> Self {
        let picks = self.picks.clone().unwrap_or_else(|| crate::holders::pins().all());
        Client { base: self.base.clone(), token: self.token.clone(), agent: self.agent.clone(), picks: Some(picks), until: self.until, door: self.door.clone() }
    }
}

pub(crate) fn enc(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

pub const STREAM_GAP: &str = "the chat stream no longer holds that position";

impl Client {
    pub fn new(base: &str, token: &str) -> Self {
        let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(5)).timeout(Duration::from_secs(30)).build();
        Self { base: base.trim_end_matches('/').into(), token: token.into(), agent, picks: None, until: None, door: None }
    }

    /// Whether the person picked one of several terminals for this chat.
    pub(crate) fn picked(&self, session: &str) -> bool {
        match &self.picks {
            Some(picks) => picks.contains_key(session),
            None => crate::holders::pins().all().contains_key(session),
        }
    }

    pub fn by_way_of(self, door: Option<std::path::PathBuf>) -> Self {
        Self { door, ..self }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub(crate) fn bearer(&self) -> String {
        format!("Bearer {}", self.token)
    }

    pub fn timed(&self, timeout: Duration) -> Client {
        let agent = ureq::AgentBuilder::new().timeout_connect(timeout.min(Duration::from_secs(5))).timeout(timeout).build();
        Client { base: self.base.clone(), token: self.token.clone(), agent, picks: self.picks.clone(), until: None, door: self.door.clone() }
    }

    pub fn until(&self, end: Instant) -> Client {
        Client { until: Some(end), ..self.clone() }
    }

    fn limited(&self, request: ureq::Request) -> ureq::Request {
        match self.until {
            Some(end) => request.timeout(end.saturating_duration_since(Instant::now()).max(Duration::from_millis(1))),
            None => request,
        }
    }

    fn get(&self, path: &str) -> Result<Value> {
        let response = self
            .agent
            .get(&format!("{}{path}", self.base))
            .set("Authorization", &format!("Bearer {}", self.token))
            .set("Accept", "application/json")
            .call()
            .map_err(get_failure)?;
        response.into_json().map_err(|e| failed(body_failure(&e), body_timed_out(&e)))
    }

    pub(crate) fn get_json(&self, path: &str) -> Result<Value> {
        self.get(path)
    }

    pub(crate) fn get_coded(&self, path: &str) -> std::result::Result<Value, (u16, String)> {
        match self.agent.get(&format!("{}{path}", self.base)).set("Authorization", &format!("Bearer {}", self.token)).set("Accept", "application/json").call() {
            Ok(response) => response.into_json().map_err(|e| (0, body_failure(&e))),
            Err(ureq::Error::Status(code, response)) => {
                let body: Value = response.into_json().unwrap_or(Value::Null);
                Err((code, body["error"]["code"].as_str().unwrap_or_default().to_string()))
            }
            Err(ureq::Error::Transport(error)) => Err((0, transport_words(&error).into())),
        }
    }

    pub(crate) fn get_reply(&self, path: &str) -> std::result::Result<Value, (u16, String)> {
        let request = self.agent.get(&format!("{}{path}", self.base)).set("Authorization", &format!("Bearer {}", self.token)).set("Accept", "application/json");
        match self.limited(request).call() {
            Ok(response) => response.into_json().map_err(|e| (0, body_failure(&e))),
            Err(ureq::Error::Status(code, response)) => Err((code, response.into_string().unwrap_or_default())),
            Err(error) => Err((0, read_failure(error))),
        }
    }

    pub(crate) fn event_stream(&self, after: u64, idle: Duration) -> Result<impl std::io::BufRead + use<>> {
        let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(5)).timeout_read(idle).build();
        let response = agent
            .get(&format!("{}/api/v1/events?after={after}", self.base))
            .set("Authorization", &format!("Bearer {}", self.token))
            .set("Accept", "text/event-stream")
            .call()
            .map_err(|e| anyhow!(read_failure(e)))?;
        Ok(std::io::BufReader::new(response.into_reader()))
    }

    pub(crate) fn session_stream(&self, session: &str, after: u64, budget: Duration) -> Result<impl std::io::BufRead + use<>> {
        let agent = ureq::AgentBuilder::new().timeout(budget).build();
        let response = agent
            .get(&format!("{}/api/v1/session-stream?id={}&resultLimit={}&after={after}", self.base, enc(session), crate::body::RESULT_LIMIT))
            .set("Authorization", &format!("Bearer {}", self.token))
            .set("Accept", "text/event-stream")
            .call()
            .map_err(|e| match e {
                ureq::Error::Status(409, _) => anyhow!(STREAM_GAP),
                e => anyhow!(read_failure(e)),
            })?;
        Ok(std::io::BufReader::new(response.into_reader()))
    }

    pub fn upload(&self, session: &str, name: &str, data: &[u8]) -> std::result::Result<crate::attach::Upload, RespondError> {
        let path = format!("/api/v1/uploads?sessionId={}&name={}", enc(session), enc(name));
        let request = self.timed(Duration::from_secs(180)).agent.post(&format!("{}{path}", self.base));
        let reply = match request.set("Authorization", &format!("Bearer {}", self.token)).set("Accept", "application/json").set("Content-Type", "application/octet-stream").send_bytes(data) {
            Ok(response) => response.into_json::<Value>().map_err(|e| RespondError { message: body_failure(&e), code: "unreadable_reply".into(), maybe_delivered: false, answered: true, reply: Value::Null, status: 0 })?,
            Err(ureq::Error::Status(code, response)) => return Err(RespondError::from_status("upload", code, &response.into_string().unwrap_or_default())),
            Err(ureq::Error::Transport(error)) => return Err(RespondError::from_transport(&error)),
        };
        crate::attach::Upload::from_json(&reply["upload"]).ok_or_else(|| RespondError { message: "the daemon didn't say where it kept the file".into(), code: "unreadable_reply".into(), maybe_delivered: false, answered: true, reply, status: 0 })
    }

    pub fn attachment(&self, session: &str, id: &str) -> std::result::Result<Vec<u8>, String> {
        let path = format!("/api/v1/session-attachment?sessionId={}&id={}", enc(session), enc(id));
        let request = self.timed(Duration::from_secs(120)).agent.get(&format!("{}{path}", self.base));
        let response = match request.set("Authorization", &format!("Bearer {}", self.token)).call() {
            Ok(response) => response,
            Err(ureq::Error::Status(code, response)) => return Err(RespondError::from_status("attachment", code, &response.into_string().unwrap_or_default()).message),
            Err(ureq::Error::Transport(error)) => return Err(RespondError::from_transport(&error).message),
        };
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(response.into_reader(), crate::attach::OPEN_LIMIT + 1), &mut data).map_err(|e| body_failure(&e))?;
        if data.len() as u64 > crate::attach::OPEN_LIMIT {
            return Err(format!("Too large to open here, {}.", crate::attach::size_label(data.len() as u64)));
        }
        Ok(data)
    }

    pub fn session_view(&self, session: &str, name: &str) -> std::result::Result<crate::views::Page, String> {
        self.session_view_at(session, name, 0)
    }

    pub fn session_view_at(&self, session: &str, name: &str, version: u64) -> std::result::Result<crate::views::Page, String> {
        let mut path = format!("/api/v1/session-view?sessionId={}&name={}", enc(session), enc(name));
        if version > 0 {
            path.push_str(&format!("&version={version}"));
        }
        let request = self.timed(Duration::from_secs(30)).agent.get(&format!("{}{path}", self.base));
        let response = match request.set("Authorization", &format!("Bearer {}", self.token)).call() {
            Ok(response) => response,
            Err(ureq::Error::Status(code, response)) => return Err(RespondError::from_status("view", code, &response.into_string().unwrap_or_default()).message),
            Err(ureq::Error::Transport(error)) => return Err(RespondError::from_transport(&error).message),
        };
        let header = |name: &str| response.header(name).unwrap_or_default().to_string();
        let (title, version, height) = (header("X-Agenthail-View-Title"), header("X-Agenthail-View-Version"), header("X-Agenthail-View-Height"));
        let mut html = String::new();
        std::io::Read::read_to_string(&mut std::io::Read::take(response.into_reader(), crate::views::MAX_BYTES + 1), &mut html).map_err(|e| body_failure(&e))?;
        Ok(crate::views::Page::new(name, &title, version.parse().unwrap_or_default(), height.parse().unwrap_or_default(), html))
    }

    pub fn session_views(&self, session: &str) -> Result<Vec<crate::views::Listed>> {
        let value = self.get(&format!("/api/v1/session-view?sessionId={}", enc(session)))?;
        Ok(crate::reply::parse(value["views"].clone())?)
    }

    pub fn session_view_call(&self, session: &str, name: &str, version: u64, body: &str) -> std::result::Result<String, String> {
        let mut path = format!("/api/v1/session-view/call?sessionId={}&name={}", enc(session), enc(name));
        if version > 0 {
            path.push_str(&format!("&version={version}"));
        }
        let request = self.timed(Duration::from_secs(30)).agent.post(&format!("{}{path}", self.base));
        match request.set("Authorization", &format!("Bearer {}", self.token)).set("Content-Type", "application/json").send_string(body) {
            Ok(response) => response.into_string().map_err(|e| body_failure(&e)),
            Err(ureq::Error::Status(code, response)) => Err(RespondError::from_status("view call", code, &response.into_string().unwrap_or_default()).message),
            Err(ureq::Error::Transport(error)) => Err(RespondError::from_transport(&error).message),
        }
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        let response = self.agent.get(&format!("{}/api/v1/snapshot", self.base)).set("Authorization", &format!("Bearer {}", self.token)).set("Accept", "application/json").call().map_err(|e| anyhow!(read_failure(e)))?;
        Ok(crate::reply::parse(response.into_json().map_err(|e| anyhow!(body_failure(&e)))?)?)
    }

    pub fn work_item(&self, project: &str, id: &str) -> Result<WorkItem> {
        let value = self.get(&format!("/api/v1/ledger?projectKey={}&view=item&id={}", enc(project), enc(id)))?;
        let item: WorkItem = crate::reply::parse(value["item"]["item"].clone())?;
        Ok(WorkItem { steps: crate::derive::phase::Steps::from_reply(&value), ..item })
    }

    pub fn requests(&self, session: &str) -> Result<OpenRequests> {
        let value = self.get(&format!("/api/v1/requests?sessionId={}", enc(session)))?;
        let open = match &value["requests"] {
            Value::Null => Vec::new(),
            listed => crate::reply::parse(listed.clone())?,
        };
        Ok(OpenRequests { open, whole: value["providerError"].as_str().is_none_or(str::is_empty) })
    }

    pub fn respond(&self, session: &str, request: &str, choices: Vec<String>, answers: std::collections::BTreeMap<String, String>) -> std::result::Result<(), RespondError> {
        self.action("respond", serde_json::json!({"sessionId": session, "requestId": request, "decision": {"choices": choices, "answers": answers}})).and_then(confirmed).map(drop)
    }

    pub fn send(&self, session: &str, message: &str) -> std::result::Result<(), RespondError> {
        self.action("send", serde_json::json!({"sessionId": session, "message": message, "author": "person"})).map(drop)
    }

    pub(crate) fn post_json(&self, path: &str, body: Value) -> std::result::Result<Value, RespondError> {
        let request = self.agent.post(&format!("{}{path}", self.base)).set("Authorization", &format!("Bearer {}", self.token)).set("Accept", "application/json");
        match self.limited(request).send_json(body) {
            Ok(response) => response.into_json().map_err(|e| RespondError { message: body_failure(&e), code: "unreadable_reply".into(), maybe_delivered: true, answered: true, reply: Value::Null, status: 0 }),
            Err(ureq::Error::Status(code, response)) => Err(RespondError::from_status(path, code, &response.into_string().unwrap_or_default())),
            Err(ureq::Error::Transport(error)) => Err(RespondError::from_transport(&error)),
        }
    }

    pub(crate) fn put_json(&self, path: &str, body: Value) -> std::result::Result<Value, RespondError> {
        match self.agent.put(&format!("{}{path}", self.base)).set("Authorization", &format!("Bearer {}", self.token)).set("Accept", "application/json").send_json(body) {
            Ok(response) => response.into_json().map_err(|e| RespondError { message: body_failure(&e), code: "unreadable_reply".into(), maybe_delivered: true, answered: true, reply: Value::Null, status: 0 }),
            Err(ureq::Error::Status(code, response)) => Err(RespondError::from_status(path, code, &response.into_string().unwrap_or_default())),
            Err(ureq::Error::Transport(error)) => Err(RespondError::from_transport(&error)),
        }
    }

    pub(crate) fn delete_json(&self, path: &str, body: Value) -> std::result::Result<Value, RespondError> {
        match self.agent.delete(&format!("{}{path}", self.base)).set("Authorization", &format!("Bearer {}", self.token)).set("Accept", "application/json").send_json(body) {
            Ok(response) => response.into_json().map_err(|e| RespondError { message: body_failure(&e), code: "unreadable_reply".into(), maybe_delivered: true, answered: true, reply: Value::Null, status: 0 }),
            Err(ureq::Error::Status(code, response)) => Err(RespondError::from_status(path, code, &response.into_string().unwrap_or_default())),
            Err(ureq::Error::Transport(error)) => Err(RespondError::from_transport(&error)),
        }
    }

    /// Whether the service takes both for the same one asking, about this chat: the same computer, token and terminal.
    pub fn asks_as(&self, other: &Client, session: &str) -> bool {
        let pin = |client: &Client| client.picks.as_ref().map_or_else(|| crate::holders::pins().get(session), |picks| picks.get(session).copied());
        self.base == other.base && self.token == other.token && pin(self) == pin(other)
    }

    pub fn action(&self, name: &str, payload: Value) -> std::result::Result<Value, RespondError> {
        self.action_keyed(name, payload, &request_key())
    }

    pub fn action_keyed(&self, name: &str, payload: Value, key: &str) -> std::result::Result<Value, RespondError> {
        let mut body = action_body(name, payload)?;
        let key = match body.as_object_mut() {
            Some(fields) => match &self.picks {
                Some(picks) => crate::holders::pin_action(name, fields, key, |id| picks.get(id).copied()),
                None => crate::holders::pins().pinned(name, fields, key),
            },
            None => key.to_string(),
        };
        self.post_action(name, body, &key)
    }

    pub fn action_pinned(&self, name: &str, payload: Value, key: &str, pin: Option<crate::holders::Pin>) -> std::result::Result<Value, RespondError> {
        let mut body = action_body(name, payload)?;
        let key = match (pin, body.as_object_mut()) {
            (Some(pin), Some(fields)) => {
                pin.apply(fields);
                pin.key(key)
            }
            _ => key.to_string(),
        };
        self.post_action(name, body, &key)
    }

    fn post_action(&self, name: &str, body: Value, key: &str) -> std::result::Result<Value, RespondError> {
        match self
            .agent
            .post(&format!("{}/api/v1/actions", self.base))
            .set("Authorization", &format!("Bearer {}", self.token))
            .set("Idempotency-Key", key)
            .send_json(body)
        {
            Ok(response) => response.into_json().map_err(|e| RespondError { message: body_failure(&e), code: "unreadable_reply".into(), maybe_delivered: true, answered: true, reply: Value::Null, status: 0 }),
            Err(ureq::Error::Status(code, response)) => Err(RespondError::from_status(name, code, &response.into_string().unwrap_or_default())),
            Err(ureq::Error::Transport(error)) => Err(RespondError::from_transport(&error)),
        }
    }
}

impl Client {
    pub(crate) fn post_empty(&self, path: &str, name: &str, key: &str) -> std::result::Result<Value, RespondError> {
        match self.agent.post(&format!("{}{path}", self.base)).set("Authorization", &format!("Bearer {}", self.token)).set("Idempotency-Key", key).call() {
            Ok(response) => response.into_json().map_err(|e| RespondError { message: body_failure(&e), code: "unreadable_reply".into(), maybe_delivered: true, answered: true, reply: Value::Null, status: 0 }),
            Err(ureq::Error::Status(code, response)) => Err(RespondError::from_status(name, code, &response.into_string().unwrap_or_default())),
            Err(ureq::Error::Transport(error)) => Err(RespondError::from_transport(&error)),
        }
    }

    pub(crate) fn post_json_keyed(&self, path: &str, name: &str, body: Value, key: &str) -> std::result::Result<Value, RespondError> {
        match self.agent.post(&format!("{}{path}", self.base)).set("Authorization", &format!("Bearer {}", self.token)).set("Accept", "application/json").set("Idempotency-Key", key).send_json(body) {
            Ok(response) => response.into_json().map_err(|e| RespondError { message: body_failure(&e), code: "unreadable_reply".into(), maybe_delivered: true, answered: true, reply: Value::Null, status: 0 }),
            Err(ureq::Error::Status(code, response)) => Err(RespondError::from_status(name, code, &response.into_string().unwrap_or_default())),
            Err(ureq::Error::Transport(error)) => Err(RespondError::from_transport(&error)),
        }
    }
}

pub fn confirmed(reply: Value) -> std::result::Result<Value, RespondError> {
    if reply["status"] == "submitted" {
        return Err(RespondError { message: "the daemon took it but hasn't confirmed it ran".into(), code: "submitted".into(), maybe_delivered: true, answered: true, reply, status: 0 });
    }
    Ok(reply)
}

fn action_body(name: &str, payload: Value) -> std::result::Result<Value, RespondError> {
    let Value::Object(mut fields) = payload else {
        return Err(RespondError { message: format!("the {name} payload is not a JSON object"), code: "invalid_request".into(), maybe_delivered: false, reply: Value::Null, answered: false, status: 0 });
    };
    fields.insert("action".into(), Value::String(name.into()));
    Ok(Value::Object(fields))
}

pub fn request_key() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    format!("bake-{}-{}-{}", std::process::id(), OffsetDateTime::now_utc().unix_timestamp_nanos(), SEQ.fetch_add(1, Ordering::Relaxed))
}

#[cfg(test)]
mod respond_error_tests {
    use super::RespondError;

    #[test]
    fn a_maybe_delivered_answer_is_not_offered_again() {
        let e = RespondError::from_status("respond", 502, r#"{"error":{"code":"bad_gateway","message":"the answer may have reached the session, so it is not sent again: timeout"}}"#);
        assert!(e.maybe_delivered);
        assert!(e.message.starts_with("the answer may have reached"));
    }

    #[test]
    fn a_released_answer_can_be_given_again() {
        let e = RespondError::from_status("respond", 502, r#"{"error":{"code":"bad_gateway","message":"session ended"}}"#);
        assert!(!e.maybe_delivered);
        let stale = RespondError::from_status("respond", 409, r#"{"error":{"code":"stale","message":"this request was already answered or has expired"}}"#);
        assert!(!stale.maybe_delivered);
        assert_eq!(stale.message, "this request was already answered or has expired");
        assert_eq!(stale.code, "stale");
        assert_eq!(RespondError::from_status("respond", 500, "not json").message, "Agenthail hit a problem answering. Try again in a moment.");
    }

    #[test]
    fn only_the_named_suggestion_is_recommended() {
        use super::suggests;
        assert!(suggests(Some(1), 1, "Blue"));
        assert!(!suggests(Some(1), 0, "Red (Recommended)"));
        assert!(suggests(None, 0, "Red (Recommended)"));
        assert!(!suggests(None, 0, "Not recommended"));
        assert!(!suggests(None, 0, "Recommended reading list"));
        assert!(!suggests(None, 0, "No longer recommended"));
        assert!(suggests(None, 0, "Banana (recommended), ripest"));
        assert!(suggests(None, 0, "Banana — recommended"));
    }

    #[test]
    fn a_send_lost_at_the_gateway_is_unconfirmed() {
        assert!(RespondError::from_status("send", 504, "").maybe_delivered);
        assert!(RespondError::from_status("send", 502, "").maybe_delivered);
        assert!(!RespondError::from_status("send", 503, r#"{"error":{"code":"unavailable","message":"down"}}"#).maybe_delivered);
    }

    #[test]
    fn an_interrupted_request_may_have_happened() {
        let e = RespondError::from_status("send", 409, r#"{"error":{"code":"action_outcome_unknown","message":"This request was interrupted before its outcome was recorded, so it may have happened."},"sessionId":"s1"}"#);
        assert!(e.maybe_delivered && e.answered && e.outcome_unknown());
        assert_eq!(e.message, "This request was interrupted before its outcome was recorded, so it may have happened.");
        let conflict = RespondError::from_status("send", 409, r#"{"error":{"code":"read_state_conflict","message":"moved on"}}"#);
        assert!(!conflict.maybe_delivered && !conflict.outcome_unknown());
        assert!(!RespondError::from_status("send", 502, r#"{"error":{"code":"action_outcome_unknown","message":"x"}}"#).outcome_unknown());
    }
}

#[cfg(test)]
mod capabilities_tests {
    use super::Session;

    fn caps(json: &str) -> super::Capabilities {
        serde_json::from_str::<Session>(&format!(r#"{{"id":"s"{json}}}"#)).unwrap().capabilities
    }

    #[test]
    fn a_session_without_capabilities_can_be_stopped_and_steered() {
        for c in [caps(""), caps(r#","capabilities":null"#)] {
            assert!(c.send && c.interrupt && c.steer);
            assert!(!c.model && !c.compact && !c.commands);
        }
    }

    #[test]
    fn a_capability_the_daemon_leaves_out_is_not_offered() {
        let c = caps(r#","capabilities":{}"#);
        assert!(!c.send && !c.interrupt && !c.steer && !c.model && !c.compact && !c.commands);
        let c = caps(r#","capabilities":{"model":true}"#);
        assert!(c.model && !c.interrupt && !c.steer);
        assert!(!c.attach && caps(r#","capabilities":{"attach":true}"#).attach);
        let c = caps(r#","capabilities":{"interrupt":true,"steer":false,"compact":true}"#);
        assert!(c.interrupt && !c.steer && c.compact && !c.commands);
    }
}

#[cfg(test)]
mod time_tests {
    use super::{ago, parse_time};

    #[test]
    fn the_daemons_zero_time_reads_as_no_time() {
        let now = parse_time("2026-11-26T22:00:00Z").unwrap();
        assert_eq!(parse_time("0001-01-01T00:00:00.000000000Z"), None);
        assert_eq!(ago("0001-01-01T00:00:00.000000000Z", now), "");
        assert!(parse_time("2026-11-26T21:00:00Z").is_some());
    }

    #[test]
    fn a_zero_time_arrives_empty_so_it_sorts_with_the_missing_ones() {
        let read = |v: serde_json::Value| crate::reply::parse::<super::Session>(v).unwrap().last_active;
        let base = serde_json::json!({"id": "s1", "surface": "claude", "name": "n"});
        let with = |t: &str| { let mut v = base.clone(); v["lastActive"] = t.into(); v };
        assert_eq!(read(with("0001-01-01T00:00:00.000000000Z")), "");
        assert_eq!(read(base.clone()), "");
        assert_eq!(read(with("2026-11-26T21:00:00Z")), "2026-11-26T21:00:00Z");
    }
}

#[cfg(test)]
mod status_tests {
    use super::{Session, Tone, parse_time};

    fn session(json: &str) -> Session {
        serde_json::from_str(&format!(r#"{{"id":"s","lastActive":"2026-11-26T21:50:00Z","endTurn":{{"headline":"Done with it"}}{json}}}"#)).unwrap()
    }

    #[test]
    fn a_status_looks_like_what_its_words_say() {
        let now = parse_time("2026-11-26T22:00:00Z").unwrap();
        let look = |json: &str, needs: bool| session(json).status(needs, now);
        assert_eq!(look(r#","display":{"kind":"idle","label":"Waiting"}"#, false), ("Waiting".into(), Tone::Quiet), "an idle worker waiting for a message is not finished");
        assert_eq!(look(r#","display":{"kind":"idle","label":"Closed"}"#, false), ("Closed".into(), Tone::Quiet));
        assert_eq!(look(r#","display":{"kind":"waiting","label":"Waiting on you"}"#, false), ("Waiting on you".into(), Tone::NeedsYou));
        assert_eq!(look(r#","status":"busy","display":{"kind":"working","label":"Working"}"#, false), ("Working".into(), Tone::Working));
        assert_eq!(look(r#","display":{"kind":"limited","label":"Usage limit"}"#, false), ("Usage limit".into(), Tone::Trouble));
        assert_eq!(look(r#","display":{"kind":"stopped","label":"Stopped"}"#, false), ("Stopped".into(), Tone::Trouble));
        assert_eq!(look(r#","display":{"kind":"idle","label":"Ready"}"#, true), ("Needs you".into(), Tone::NeedsYou));
        let archived = r#","archived":true,"display":{"kind":"idle","label":"Archived"},"turnState":{"state":"waiting_person","reason":"Say which"},"attention":{"kind":"turn","reason":"Say which"}"#;
        assert_eq!(look(archived, false), ("Archived".into(), Tone::Quiet), "an archived session asks nothing of the person");
        let left_busy = r#","archived":true,"status":"busy","display":{"kind":"idle","label":"Archived"}"#;
        assert_eq!(look(left_busy, false), ("Archived".into(), Tone::Quiet), "an archived session left busy is not working");
        assert_eq!(session(left_busy).state(now), super::State::Idle);
        let patched = r#","archived":true,"display":{"kind":"idle","label":"Waiting"}"#;
        assert_eq!(look(patched, false), ("Archived".into(), Tone::Quiet), "a row archived here before the daemon's row arrives says Archived");
        for (left, word) in [(r#","status":"busy""#, "Working"), (r#","attention":{"kind":"turn","reason":"Say which"}"#, "Needs you"), ("", "Done")] {
            let mut x = session(&format!(r#","archived":true,"display":{{"kind":"idle","label":"Archived"}}{left}"#));
            crate::menu::Patch::Archived(false).apply(&mut x);
            assert_eq!(x.status(false, now).0, word, "unarchiving starts the chat again, so until the daemon's row lands the word comes from what the row shows now");
        }
        let mut x = session(r#","display":{"kind":"idle","label":"Waiting"}"#);
        crate::menu::Patch::Archived(true).apply(&mut x);
        assert_eq!((x.display.label.as_str(), x.status(false, now).0.as_str()), ("Archived", "Archived"));
        assert!(!session(r#","archived":true,"attention":{"kind":"request","reason":"Which port?"}"#).waits_on_person(), "an archived session with leftover attention waits on no one");
        assert_eq!(look("", false), ("Done".into(), Tone::Done), "with no words from the daemon, a finished turn says Done and looks done");
    }

    #[test]
    fn a_wait_the_person_dismissed_no_longer_needs_them() {
        let now = parse_time("2026-11-26T22:00:00Z").unwrap();
        let waiting = r#","turnState":{"state":"waiting_person","reason":"Say which org"}"#;
        assert_eq!(session(waiting).state(now), super::State::NeedsYou);
        let dismissed = session(&format!(r#"{waiting},"setAside":"turn""#));
        assert_ne!(dismissed.state(now), super::State::NeedsYou, "a dismissed wait leaves the chat's card and its Needs you look");
    }
}
