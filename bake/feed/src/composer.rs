use std::collections::HashMap;

use serde::Deserialize;

use crate::attach::Upload;
use crate::catalog::QueueRow;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    Queue,
    Steer,
}

impl Busy {
    pub fn parse(mode: &str) -> Option<Busy> {
        match mode {
            "queue" => Some(Busy::Queue),
            "steer" => Some(Busy::Steer),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Busy::Queue => "queue",
            Busy::Steer => "steer",
        }
    }

    pub fn other(self) -> Busy {
        match self {
            Busy::Queue => Busy::Steer,
            Busy::Steer => Busy::Queue,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Busy::Queue => "After this turn",
            Busy::Steer => "Steer now",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Busy::Queue => "Return queues this for after the turn",
            Busy::Steer => "Return steers the turn in progress",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stop {
    Stopped,
    Asked,
    Unconfirmed,
}

impl Stop {
    pub fn read(reply: &Value) -> Stop {
        match (Delivered::read(reply), reply["result"]["evidence"].as_str()) {
            (Delivered::Unconfirmed, _) => Stop::Unconfirmed,
            (_, Some("transport_accepted")) => Stop::Asked,
            _ => Stop::Stopped,
        }
    }

    pub fn note(self) -> &'static str {
        match self {
            Stop::Stopped => "Stopped",
            Stop::Asked => "Stop sent; the turn may still be finishing",
            Stop::Unconfirmed => "Stop sent, not confirmed yet",
        }
    }
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub queue_id: Option<i64>,
    #[serde(default)]
    pub not_steered: Option<bool>,
    #[serde(default)]
    pub request_id: String,
    #[serde(default)]
    pub waiting_on: Option<Value>,
    #[serde(default)]
    pub notice: Option<String>,
    #[serde(default)]
    pub delivered_as: Option<String>,
}

pub const DELIVERED_AS_NOTE: &str = "Delivered as a note";

pub fn receipt_line(base: &str, reply: &Value) -> String {
    let receipt: Receipt = crate::reply::parse(reply["result"].clone()).unwrap_or_default();
    let note = (receipt.delivered_as.as_deref() == Some("note")).then_some(DELIVERED_AS_NOTE);
    [Some(base), note, receipt.notice.as_deref().filter(|n| !n.is_empty())].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

#[derive(Clone, Debug, PartialEq)]
pub enum Delivered {
    Sent,
    Steered,
    NotSteered,
    Queued(Option<i64>),
    QueuedUntilAnswer(Option<i64>),
    Unconfirmed,
}

impl Delivered {
    pub fn read(reply: &Value) -> Delivered {
        let result = &reply["result"];
        if result.is_null() {
            return if reply["status"] == "submitted" { Delivered::Unconfirmed } else { Delivered::Sent };
        }
        let receipt: Receipt = crate::reply::parse(result.clone()).unwrap_or_default();
        match (receipt.evidence.as_str(), receipt.not_steered) {
            ("queued", _) if receipt.waiting_on.as_ref().is_some_and(|w| !w.is_null()) => Delivered::QueuedUntilAnswer(receipt.queue_id),
            ("queued", _) => Delivered::Queued(receipt.queue_id),
            ("unknown" | "submitted", _) => Delivered::Unconfirmed,
            (_, Some(true)) => Delivered::NotSteered,
            (_, Some(false)) => Delivered::Steered,
            (_, None) if !receipt.request_id.is_empty() => Delivered::Steered,
            _ => Delivered::Sent,
        }
    }

    pub fn queue_id(&self) -> Option<Option<i64>> {
        match self {
            Delivered::Queued(id) | Delivered::QueuedUntilAnswer(id) => Some(*id),
            _ => None,
        }
    }

    pub fn note(&self, queued: i64) -> String {
        match self {
            Delivered::Sent => "Sent".into(),
            Delivered::Steered => "Steered".into(),
            Delivered::NotSteered => "Sent as a new message; this chat didn't take it as a steer".into(),
            Delivered::Queued(_) => format!("Queued ({})", queued.max(1)),
            Delivered::QueuedUntilAnswer(_) => "Queued until you answer".into(),
            Delivered::Unconfirmed => "Sent, not confirmed yet".into(),
        }
    }
}

pub const STEER_TURN_OPTIONS: &str = "Steer can't carry Fast. Send queues this for next.";

pub const FAST: &str = "fast";

// output_schema comes only from older saved messages, so a resend matches what the daemon may hold.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TurnOptions {
    pub service_tier: String,
    pub output_schema: Option<Value>,
}

impl TurnOptions {
    pub fn fast() -> TurnOptions {
        TurnOptions { service_tier: FAST.into(), output_schema: None }
    }

    pub fn for_new_send(&self) -> Option<TurnOptions> {
        (self.service_tier == FAST).then(TurnOptions::fast)
    }

    pub fn apply(&self, payload: &mut Value) {
        if !self.service_tier.is_empty() {
            payload["serviceTier"] = Value::String(self.service_tier.clone());
        }
        if let Some(schema) = &self.output_schema {
            payload["outputSchema"] = schema.clone();
        }
    }

    fn from_json(value: &Value) -> Option<TurnOptions> {
        let options = TurnOptions { service_tier: value["serviceTier"].as_str().unwrap_or_default().to_string(), output_schema: value.get("outputSchema").filter(|s| s.is_object()).cloned() };
        (!options.service_tier.is_empty() || options.output_schema.is_some()).then_some(options)
    }
}

pub fn turn_label(fast: bool) -> &'static str {
    if fast { "Fast" } else { "Normal" }
}

pub const REDELIVER_FOR: i64 = 60 * 60 * 1000;

pub fn now_ms() -> i64 {
    (time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64
}

static LAST_STAMP: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

pub fn saw_stamp(stamp: i64) {
    LAST_STAMP.fetch_max(stamp, std::sync::atomic::Ordering::Relaxed);
}

pub fn send_stamp(now: i64) -> i64 {
    let mut last = LAST_STAMP.load(std::sync::atomic::Ordering::Relaxed);
    loop {
        let next = now.max(last + 1);
        match LAST_STAMP.compare_exchange_weak(last, next, std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed) {
            Ok(_) => return next,
            Err(seen) => last = seen,
        }
    }
}

pub const REDELIVER_MAX_WAIT: f64 = 20.0;

pub fn redelivers(error: &crate::catalog::RespondError) -> bool {
    !error.answered
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Backoff {
    pub due: f64,
    wait: f64,
}

impl Backoff {
    pub fn starting(now: f64) -> Backoff {
        Backoff { due: now, wait: 1.0 }
    }

    pub fn failed(&mut self, now: f64) {
        self.due = now + self.wait;
        self.wait = (self.wait * 2.0).min(REDELIVER_MAX_WAIT);
    }

    pub fn wake(&mut self, now: f64) {
        self.due = self.due.min(now);
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unsent {
    pub session: String,
    pub text: String,
    pub attachments: Vec<Upload>,
    pub key: String,
    pub busy: Option<Busy>,
    pub maybe_delivered: bool,
    pub error: String,
    pub tries: u32,
    pub pin: Option<crate::holders::Pin>,
    pub draft: Option<String>,
    pub turn: Option<TurnOptions>,
    pub sent_at: i64,
    pub order: i64,
    pub unanswered: bool,
    pub outcome_unknown: bool,
}

impl Unsent {
    pub fn reuses_key(&self) -> bool {
        self.maybe_delivered
    }

    /// The daemon replays a finished reply for a reused id, so after a retry a fresh send is the only way to try again.
    pub fn offers_new_send(&self) -> bool {
        self.maybe_delivered && (self.tries > 0 || self.outcome_unknown)
    }

    pub fn same(&self, text: &str, attachments: &[Upload]) -> bool {
        self.text == text && self.attachments.iter().map(|a| &a.id).eq(attachments.iter().map(|a| &a.id))
    }

    pub fn resend(&self, text: &str, attachments: &[Upload]) -> bool {
        self.reuses_key() && self.same(text, attachments)
    }

    pub fn redelivering(&self, now: i64) -> bool {
        self.unanswered && self.sent_at > 0 && (0..REDELIVER_FOR).contains(&(now - self.sent_at))
    }

    pub fn redelivering_ends(&self, now: i64) -> Option<i64> {
        self.redelivering(now).then_some(self.sent_at + REDELIVER_FOR)
    }

    pub fn ids(&self) -> Vec<String> {
        self.attachments.iter().map(|a| a.id.clone()).collect()
    }

    pub fn to_json(&self) -> Value {
        let attachments: Vec<Value> = self.attachments.iter().map(Upload::to_json).collect();
        let mut out = json!({"session": self.session, "text": self.text, "attachments": attachments, "key": self.key, "busy": self.busy.map(Busy::as_str), "maybeDelivered": self.maybe_delivered, "error": self.error, "tries": self.tries, "pid": self.pin.map(|p| p.pid), "pidStartedAt": self.pin.and_then(|p| p.started_at), "draft": self.draft, "sentAt": self.sent_at, "order": self.order, "unanswered": self.unanswered, "outcomeUnknown": self.outcome_unknown});
        if let Some(turn) = &self.turn {
            turn.apply(&mut out);
        }
        out
    }

    pub fn from_json(id: &str, value: &Value) -> Option<Unsent> {
        let session = value["session"].as_str().filter(|s| !s.is_empty()).unwrap_or(id).to_string();
        let attachments: Vec<Upload> = value["attachments"].as_array().into_iter().flatten().filter_map(Upload::from_json).collect();
        let text = value["text"].as_str().unwrap_or_default().to_string();
        if text.trim().is_empty() && attachments.is_empty() {
            return None;
        }
        let key = value["key"].as_str().filter(|k| !k.is_empty())?.to_string();
        let busy = value["busy"].as_str().and_then(Busy::parse);
        let maybe_delivered = value["maybeDelivered"].as_bool().unwrap_or(true);
        let tries = value["tries"].as_u64().unwrap_or_default() as u32;
        let pin = value["pid"].as_i64().map(|pid| crate::holders::Pin { pid, started_at: value["pidStartedAt"].as_i64() });
        let (turn, sent_at, order, unanswered) = (TurnOptions::from_json(value), value["sentAt"].as_i64().unwrap_or_default(), value["order"].as_i64().unwrap_or_default(), value["unanswered"].as_bool().unwrap_or_default());
        let outcome_unknown = value["outcomeUnknown"].as_bool().unwrap_or_default();
        Some(Unsent { session, text, attachments, key, busy, maybe_delivered, error: value["error"].as_str().unwrap_or_default().to_string(), tries, pin, draft: value["draft"].as_str().map(str::to_string), turn, sent_at, order, unanswered, outcome_unknown })
    }

    pub fn failed(self, retry: bool, maybe_delivered: bool, answered: bool, error: String) -> Unsent {
        if !retry {
            return Unsent { maybe_delivered, error, ..self };
        }
        let tries = self.tries + u32::from(answered);
        Unsent { maybe_delivered: true, tries, error, ..self }
    }

    pub fn quoted(&self) -> String {
        if self.text.trim().is_empty() {
            return match self.attachments.as_slice() {
                [one] => format!("“{}”", one.name),
                many => format!("{} attachments", many.len()),
            };
        }
        let line = self.text.lines().next().unwrap_or_default();
        let short: String = line.chars().take(48).collect();
        if short.len() < self.text.len() { format!("“{short}…”") } else { format!("“{short}”") }
    }

    pub fn note(&self) -> String {
        if self.maybe_delivered && self.outcome_unknown {
            crate::catalog::unknown_outcome(&self.error)
        } else if self.maybe_delivered && self.tries > 0 {
            format!("Still not confirmed after a retry: {}", self.error)
        } else if self.maybe_delivered { format!("Not confirmed: {}. Retry is safe: it won't send twice.", self.error) } else { format!("Not sent: {}", self.error) }
    }
}

pub fn put_back(draft: &str, text: &str) -> String {
    let draft = draft.trim_end();
    if draft.is_empty() || draft == text { text.to_string() } else { format!("{text}\n\n{draft}") }
}

pub fn queued_note(rows: &[QueueRow], rekeyed: &HashMap<String, String>, id: &str, receipt: &Delivered, seen_since: bool) -> Option<String> {
    let queue_id = receipt.queue_id()?;
    let pending: Vec<&QueueRow> = rows.iter().filter(|r| r.status == "pending" && current(rekeyed, &r.session_id) == id).collect();
    let ours = match queue_id {
        Some(q) => pending.iter().any(|r| r.id == q),
        None => !pending.is_empty(),
    };
    (!seen_since || ours).then(|| receipt.note(pending.len() as i64))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GoalWait {
    Waiting,
    Stuck,
    Done,
}

pub fn goal_wait(rows: &[QueueRow], rekeyed: &HashMap<String, String>, id: &str, queue_id: i64, seen_since: bool) -> GoalWait {
    goal_row(rows.iter().find(|r| r.id == queue_id && current(rekeyed, &r.session_id) == id).map(|r| r.status.as_str()), seen_since)
}

pub fn goal_wait_on(rows: &[crate::queue::Queued], host: &str, queue_id: i64, seen_since: bool) -> GoalWait {
    goal_row(rows.iter().find(|r| r.host == host && r.id == queue_id).map(|r| r.status.as_str()), seen_since)
}

fn goal_row(status: Option<&str>, seen_since: bool) -> GoalWait {
    match status {
        Some("dead") => GoalWait::Stuck,
        Some("delivered" | "canceled") => GoalWait::Done,
        Some(_) => GoalWait::Waiting,
        None if seen_since => GoalWait::Done,
        None => GoalWait::Waiting,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unconfirmed(HashMap<String, Vec<Unsent>>);

impl Unconfirmed {
    pub fn latest(&self, id: &str) -> Option<&Unsent> {
        self.0.get(id).and_then(|list| list.last())
    }

    pub fn has(&self, id: &str) -> bool {
        self.latest(id).is_some()
    }

    pub fn list(&self, id: &str) -> &[Unsent] {
        self.0.get(id).map(Vec::as_slice).unwrap_or_default()
    }

    pub fn take_same(&mut self, id: &str, text: &str, attachments: &[Upload]) -> Option<Unsent> {
        let list = self.0.get(id)?;
        let at = list.iter().rposition(|u| u.resend(text, attachments)).or_else(|| list.iter().rposition(|u| u.same(text, attachments)))?;
        let unsent = self.0.get_mut(id)?.remove(at);
        if self.0.get(id).is_some_and(|l| l.is_empty()) {
            self.0.remove(id);
        }
        Some(unsent)
    }

    pub fn add(&mut self, id: &str, unsent: Unsent) {
        let list = self.0.entry(id.to_string()).or_default();
        list.retain(|u| u.key != unsent.key);
        let at = list.iter().position(|u| u.order > unsent.order).unwrap_or(list.len());
        list.insert(at, unsent);
    }

    pub fn newest_stamp(&self) -> i64 {
        self.iter().map(|(_, u)| u.order).max().unwrap_or_default()
    }

    pub fn remove(&mut self, id: &str, key: &str) {
        if let Some(list) = self.0.get_mut(id) {
            list.retain(|u| u.key != key);
            if list.is_empty() {
                self.0.remove(id);
            }
        }
    }

    pub fn note(&self, id: &str) -> Option<String> {
        let list = self.0.get(id)?;
        let latest = list.last()?.note();
        Some(if list.len() > 1 { format!("{} messages not sent or not confirmed. {latest}", list.len()) } else { latest })
    }

    pub fn rekey(&mut self, rekeyed: &HashMap<String, String>) {
        let retired: Vec<String> = self.0.keys().filter(|id| current(rekeyed, id) != id.as_str()).cloned().collect();
        for old in retired {
            let new = current(rekeyed, &old).to_string();
            for unsent in self.0.remove(&old).unwrap_or_default() {
                self.add(&new, unsent);
            }
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Unsent)> {
        self.0.iter().flat_map(|(id, list)| list.iter().map(move |u| (id, u)))
    }

    pub fn to_json(&self) -> Value {
        Value::Object(self.0.iter().map(|(id, list)| (id.clone(), Value::Array(list.iter().map(Unsent::to_json).collect()))).collect())
    }

    pub fn from_json(value: &Value) -> Unconfirmed {
        let mut out = Unconfirmed::default();
        for (id, raw) in value.as_object().into_iter().flatten() {
            let list = raw.as_array().cloned().unwrap_or_else(|| vec![raw.clone()]);
            for unsent in list.iter().filter_map(|u| Unsent::from_json(id, u)) {
                out.add(id, unsent);
            }
        }
        out
    }
}

pub fn reaches(rekeyed: &HashMap<String, String>, from: &str, to: &str) -> bool {
    let mut at = from;
    for _ in 0..rekeyed.len() {
        match rekeyed.get(at) {
            Some(next) if next == to => return true,
            Some(next) if next != at => at = next,
            _ => return false,
        }
    }
    false
}

pub fn current<'a>(rekeyed: &'a HashMap<String, String>, mut id: &'a str) -> &'a str {
    for _ in 0..rekeyed.len() {
        match rekeyed.get(id) {
            Some(next) if next != id => id = next,
            _ => break,
        }
    }
    id
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drafts(HashMap<String, String>);

impl Drafts {
    pub fn get(&self, id: &str) -> &str {
        self.0.get(id).map(String::as_str).unwrap_or_default()
    }

    pub fn set(&mut self, id: &str, text: &str) {
        if text.trim().is_empty() {
            self.0.remove(id);
        } else {
            self.0.insert(id.to_string(), text.to_string());
        }
    }

    pub fn take(&mut self, id: &str) -> String {
        self.0.remove(id).unwrap_or_default()
    }

    pub fn rekey(&mut self, rekeyed: &HashMap<String, String>) {
        let retired: Vec<String> = self.0.keys().filter(|id| current(rekeyed, id) != id.as_str()).cloned().collect();
        for old in retired {
            let moving = self.take(&old);
            let new = current(rekeyed, &old).to_string();
            let existing = self.get(&new).to_string();
            let text = if existing.is_empty() || existing == moving { moving } else { format!("{existing}\n\n{moving}") };
            self.set(&new, &text);
        }
    }

    pub fn texts(&self) -> impl Iterator<Item = &str> {
        self.0.values().map(String::as_str)
    }

    pub fn to_json(&self) -> Value {
        Value::Object(self.0.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect())
    }

    pub fn from_json(value: &Value) -> Drafts {
        let map = value.as_object().map(|m| m.iter().filter_map(|(k, v)| v.as_str().filter(|t| !t.trim().is_empty()).map(|t| (k.clone(), t.to_string()))).collect());
        Drafts(map.unwrap_or_default())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cover {
    pub view: Option<[f32; 4]>,
    pub composer: Option<[f32; 4]>,
    pub top: Option<f32>,
    pub bottom: Option<f32>,
    pub docks: Option<f32>,
    pub box_top: Option<f32>,
}

impl Cover {
    pub const GAP: f32 = 10.0;
    pub const KEEP: f32 = 96.0;
    pub const FLOOR: f32 = 150.0;

    pub fn set_top(&mut self, y: f32) {
        if self.top.is_none_or(|t| (t - y).abs() > 0.5) {
            self.top = Some(y);
        }
    }

    pub fn set_bottom(&mut self, y: f32) {
        if self.bottom.is_none_or(|b| (b - y).abs() > 0.5) {
            self.bottom = Some(y);
        }
    }

    pub fn set_box_top(&mut self, y: f32) {
        if self.box_top.is_none_or(|t| (t - y).abs() > 0.5) {
            self.box_top = Some(y);
        }
    }

    pub fn set_docks(&mut self, h: f32) {
        if self.docks.is_none_or(|d| (d - h).abs() > 0.5) {
            self.docks = Some(h);
        }
    }

    pub fn room(&self, below: f32) -> Option<f32> {
        let (top, bottom) = (self.top?, self.bottom?);
        Some((bottom - below - top - Self::KEEP).max(Self::FLOOR))
    }

    pub fn set_view(&mut self, r: [f32; 4]) {
        if self.view.is_none_or(|v| moved(v, r)) {
            self.view = Some(r);
        }
    }

    pub fn set_composer(&mut self, r: [f32; 4]) {
        if self.composer.is_none_or(|v| moved(v, r)) {
            self.composer = Some(r);
        }
    }

    pub fn reserve(&self) -> f32 {
        let (Some([vx, vy, vw, vh]), Some([cx, cy, cw, ch])) = (self.view, self.composer) else { return Self::GAP };
        let across = cx < vx + vw && vx < cx + cw;
        let bottom = vy + vh;
        if !across || ch <= 0.0 || cy >= bottom {
            return Self::GAP;
        }
        (bottom - cy.max(vy)) + Self::GAP
    }
}

fn moved(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).any(|(x, y)| (x - y).abs() > 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_normal_or_fast_and_only_fast_names_a_tier() {
        assert_eq!((turn_label(false), turn_label(true)), ("Normal", "Fast"));
        let mut body = json!({"sessionId": "s1"});
        TurnOptions::fast().apply(&mut body);
        assert_eq!(body, json!({"sessionId": "s1", "serviceTier": "fast"}));
    }

    #[test]
    fn an_unsent_message_keeps_its_turn_options_and_when_it_was_sent() {
        let turn = TurnOptions::fast();
        let unsent = Unsent { session: "s1".into(), text: "ship it".into(), key: "k1".into(), maybe_delivered: true, turn: Some(turn), sent_at: 1_800_000_000, order: 7, unanswered: true, ..Default::default() };
        assert_eq!(Unsent::from_json("s1", &unsent.to_json()), Some(unsent.clone()));
        let saved = json!({"text": "ship it", "key": "k1", "serviceTier": "flex", "outputSchema": {"type": "object"}});
        let mut replay = json!({});
        Unsent::from_json("s1", &saved).unwrap().turn.unwrap().apply(&mut replay);
        assert_eq!(replay, json!({"serviceTier": "flex", "outputSchema": {"type": "object"}}), "a message saved with older turn options resends exactly as first sent");
        let legacy = Unsent::from_json("s1", &saved).unwrap().turn.unwrap();
        assert_eq!(legacy.for_new_send(), None, "a new send of an older Flex or schema message is Normal");
        let fast = TurnOptions { service_tier: FAST.into(), output_schema: Some(json!({"type": "object"})) };
        assert_eq!(fast.for_new_send(), Some(TurnOptions::fast()), "a new send keeps Fast and nothing else");
        let older = json!({"text": "ship it", "key": "k1"});
        let read = Unsent::from_json("s1", &older).unwrap();
        assert_eq!((read.turn, read.sent_at, read.unanswered), (None, 0, false));
    }

    #[test]
    fn only_a_message_without_an_answer_is_sent_again_and_only_for_an_hour() {
        let error = |answered: bool, code: &str, reply: Value| crate::catalog::RespondError { message: "x".into(), code: code.into(), maybe_delivered: true, reply, answered, status: 0 };
        assert!(redelivers(&error(false, "", Value::Null)));
        assert!(!redelivers(&error(true, "unreadable_reply", Value::Null)));
        assert!(!redelivers(&error(true, "host_outcome_unknown", Value::Null)));
        assert!(!redelivers(&error(true, "bad_gateway", Value::Null)));
        assert!(!redelivers(&error(true, "invalid_request", Value::Null)));
        let unsent = Unsent { unanswered: true, sent_at: 1000, ..Default::default() };
        assert!(unsent.redelivering(1000 + REDELIVER_FOR - 1));
        assert!(!unsent.redelivering(1000 + REDELIVER_FOR));
        assert!(!unsent.redelivering(999), "a clock moved back ends the window");
        assert!(!Unsent { sent_at: 0, ..unsent.clone() }.redelivering(1000));
        assert!(!Unsent { unanswered: false, ..unsent }.redelivering(1000));
    }

    #[test]
    fn unsent_messages_stay_in_sending_order_however_they_come_back() {
        let mut list = Unconfirmed::default();
        list.add("s1", Unsent { key: "b".into(), text: "b".into(), order: 2, ..Default::default() });
        list.add("s1", Unsent { key: "c".into(), text: "c".into(), order: 3, ..Default::default() });
        list.add("s1", Unsent { key: "a".into(), text: "a".into(), order: 1, ..Default::default() });
        list.add("s1", Unsent { key: "b".into(), text: "b again".into(), order: 2, ..Default::default() });
        assert_eq!(list.list("s1").iter().map(|u| u.text.as_str()).collect::<Vec<_>>(), ["a", "b again", "c"]);
        assert_eq!(list.newest_stamp(), 3);
        assert!(list.list("gone").is_empty());
    }

    #[test]
    fn merging_a_continued_session_keeps_messages_in_the_order_they_were_sent() {
        let mut list = Unconfirmed::default();
        list.add("old", Unsent { key: "a".into(), text: "a".into(), order: 10, sent_at: 500, ..Default::default() });
        list.add("new", Unsent { key: "b".into(), text: "b".into(), order: 20, sent_at: 100, ..Default::default() });
        list.add("old", Unsent { key: "c".into(), text: "c".into(), order: 30, sent_at: 100, ..Default::default() });
        list.rekey(&HashMap::from([("old".to_string(), "new".to_string())]));
        assert_eq!(list.list("new").iter().map(|u| u.key.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert!(list.list("old").is_empty());
    }

    #[test]
    fn send_stamps_always_move_forward_within_a_millisecond() {
        let a = send_stamp(5_000);
        let b = send_stamp(5_000);
        let c = send_stamp(1);
        assert!(a < b && b < c, "{a} {b} {c}");
        saw_stamp(c + 1000);
        assert!(send_stamp(1) > c + 1000);
    }

    #[test]
    fn redelivery_waits_one_second_doubling_to_twenty_and_wakes_early() {
        let mut b = Backoff::starting(5.0);
        assert_eq!(b.due, 5.0);
        let waits: Vec<f64> = (0..7).map(|_| {
            b.failed(100.0);
            b.due - 100.0
        }).collect();
        assert_eq!(waits, vec![1.0, 2.0, 4.0, 8.0, 16.0, 20.0, 20.0]);
        b.wake(50.0);
        assert_eq!(b.due, 50.0);
        b.wake(200.0);
        assert_eq!(b.due, 50.0);
    }

    fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn a_stop_says_how_far_it_got() {
        assert_eq!(Stop::read(&json!({"ok": true, "result": {"action": "interrupt", "evidence": "delivered"}})), Stop::Stopped);
        assert_eq!(Stop::read(&json!({"ok": true, "result": {"action": "interrupt", "evidence": "transport_accepted"}})), Stop::Asked);
        assert_eq!(Stop::read(&json!({"ok": true, "result": {"action": "interrupt", "evidence": "unknown"}})), Stop::Unconfirmed);
        assert_eq!(Stop::read(&json!({"ok": true, "status": "submitted"})), Stop::Unconfirmed);
        assert_eq!(Stop::Asked.note(), "Stop sent; the turn may still be finishing");
    }

    #[test]
    fn busy_delivery_reads_the_daemons_words() {
        assert_eq!(Busy::parse("queue"), Some(Busy::Queue));
        assert_eq!(Busy::parse("steer"), Some(Busy::Steer));
        assert_eq!(Busy::parse(""), None);
        assert_eq!(Busy::Steer.other(), Busy::Queue);
        assert_eq!(Busy::Queue.as_str(), "queue");
    }

    #[test]
    fn a_receipt_says_what_happened_to_the_message() {
        assert_eq!(Delivered::read(&json!({"ok": true, "result": {"evidence": "delivered", "status": "delivered"}})), Delivered::Sent);
        assert_eq!(Delivered::read(&json!({"ok": true, "result": {"evidence": "transport_accepted", "notSteered": false}})), Delivered::Steered);
        assert_eq!(Delivered::read(&json!({"ok": true, "result": {"evidence": "delivered", "notSteered": true}})), Delivered::NotSteered);
        assert_eq!(Delivered::read(&json!({"ok": true, "result": {"evidence": "transport_accepted", "status": "sent", "requestId": "r1", "detail": "Steer sent to @scout."}})), Delivered::Steered);
        assert_eq!(Delivered::read(&json!({"ok": true, "result": {"evidence": "delivered", "status": "sent", "requestId": "r1", "notSteered": true}})), Delivered::NotSteered);
        assert_eq!(Delivered::read(&json!({"ok": true, "result": {"evidence": "delivered", "status": "sent", "turnId": "t1"}})), Delivered::Sent);
        assert_eq!(Delivered::read(&json!({"ok": true, "result": {"evidence": "queued", "queueId": 4}})), Delivered::Queued(Some(4)));
        assert_eq!(Delivered::read(&json!({"ok": true, "result": {"evidence": "queued", "queueId": 4, "waitingOn": {"kind": "ask"}}})), Delivered::QueuedUntilAnswer(Some(4)));
        assert_eq!(Delivered::read(&json!({"ok": true, "result": {"evidence": "unknown"}})), Delivered::Unconfirmed);
        assert_eq!(Delivered::read(&json!({"ok": true, "result": {"evidence": "submitted", "status": "submitted"}})), Delivered::Unconfirmed);
        assert_eq!(Delivered::read(&json!({"ok": true, "status": "submitted"})), Delivered::Unconfirmed);
        assert_eq!(Delivered::read(&json!({"ok": true})), Delivered::Sent);
        assert_eq!(Delivered::Queued(None).note(0), "Queued (1)");
        assert_eq!(Delivered::Queued(None).note(3), "Queued (3)");
        assert_eq!(Delivered::Steered.note(0), "Steered");
    }

    #[test]
    fn a_receipt_says_when_a_message_went_as_a_note() {
        assert_eq!(receipt_line("Sent", &json!({"ok": true, "result": {"evidence": "delivered", "deliveredAs": "note"}})), "Sent · Delivered as a note");
        assert_eq!(receipt_line("Sent", &json!({"ok": true, "result": {"deliveredAs": "note", "notice": "Claude holds it"}})), "Sent · Delivered as a note · Claude holds it");
        assert_eq!(receipt_line("Sent", &json!({"ok": true, "result": {"deliveredAs": "turn"}})), "Sent");
        assert_eq!(receipt_line("Queued (1)", &json!({"ok": true})), "Queued (1)");
    }

    #[test]
    fn only_an_unconfirmed_message_is_sent_again_as_it_was() {
        let unsent = Unsent { session: "s1".into(), text: "ship it".into(), attachments: vec![], key: "k1".into(), busy: Some(Busy::Steer), maybe_delivered: true, error: "timeout".into(), tries: 0, pin: None, draft: None, ..Default::default() };
        assert!(unsent.resend("ship it", &[]));
        assert!(!unsent.resend("ship it now", &[]));
        let retried = Unsent { tries: 1, ..unsent.clone() };
        assert!(retried.resend("ship it", &[]));
        assert!(retried.offers_new_send() && !unsent.offers_new_send());
        assert!(retried.note().starts_with("Still not confirmed after a retry"));
        let refused = Unsent { maybe_delivered: false, ..unsent };
        assert!(!refused.resend("ship it", &[]));
        assert!(refused.note().starts_with("Not sent: timeout"));
    }

    #[test]
    fn an_interrupted_send_keeps_its_key_offers_a_new_send_and_says_what_the_daemon_said() {
        let said = "This request was interrupted before its outcome was recorded, so it may have happened. Check the chat's transcript for the message before sending it again as a new request.";
        let unsent = Unsent { session: "s1".into(), text: "ship it".into(), key: "k1".into(), maybe_delivered: true, error: said.into(), outcome_unknown: true, ..Default::default() };
        assert!(unsent.resend("ship it", &[]) && unsent.offers_new_send());
        assert_eq!(unsent.note(), format!("{said} The outcome is unknown; check the chat before retrying."));
        let kept = Unsent::from_json("s1", &unsent.to_json()).unwrap();
        assert_eq!(kept, unsent);
        assert!(!Unsent::from_json("s1", &json!({"text": "hi", "key": "k2"})).unwrap().outcome_unknown);
    }

    #[test]
    fn attachments_travel_with_an_unconfirmed_message() {
        let shot = Upload { id: "up/1/shot.png".into(), name: "shot.png".into(), media_type: "image/png".into(), bytes: 9, width: 3, height: 3 };
        let unsent = Unsent { session: "s1".into(), text: String::new(), attachments: vec![shot.clone()], key: "k1".into(), busy: None, maybe_delivered: true, error: "timeout".into(), tries: 0, pin: None, draft: None, ..Default::default() };
        assert_eq!(Unsent::from_json("s1", &unsent.to_json()), Some(unsent.clone()));
        assert_eq!(unsent.quoted(), "“shot.png”");
        assert_eq!(unsent.ids(), vec!["up/1/shot.png".to_string()]);
        assert!(unsent.resend("", std::slice::from_ref(&shot)));
        assert!(!unsent.resend("", &[]));
        let mut held = Unconfirmed::default();
        held.add("s1", unsent.clone());
        assert_eq!(held.take_same("s1", "", &[]), None);
        assert_eq!(held.take_same("s1", "", &[shot]).map(|u| u.key), Some("k1".into()));
        let two = Unsent { attachments: vec![Upload::default(), Upload::default()], ..unsent };
        assert_eq!(two.quoted(), "2 attachments");
    }

    #[test]
    fn an_unconfirmed_message_survives_a_restart_with_its_request_id() {
        let unsent = Unsent { session: "old".into(), text: "ship it".into(), attachments: vec![], key: "k1".into(), busy: Some(Busy::Queue), maybe_delivered: true, error: "the app closed".into(), tries: 0, pin: None, draft: None, ..Default::default() };
        assert_eq!(Unsent::from_json("new", &unsent.to_json()), Some(unsent.clone()));
        let pinned = Unsent { pin: Some(crate::holders::Pin { pid: 41, started_at: Some(7) }), draft: Some("ship \u{fdd0}\u{e000}".into()), ..unsent.clone() };
        assert_eq!(Unsent::from_json("new", &pinned.to_json()), Some(pinned));
        let idle = Unsent { busy: None, maybe_delivered: false, tries: 2, ..unsent };
        assert_eq!(Unsent::from_json("new", &idle.to_json()), Some(idle));
        assert_eq!(Unsent::from_json("s1", &json!({"text": "hi"})), None);
        assert_eq!(Unsent::from_json("s1", &json!({"text": " ", "key": "k"})), None);
        let bare = Unsent::from_json("s1", &json!({"text": "hi", "key": "k"})).unwrap();
        assert!(bare.maybe_delivered);
        assert_eq!(bare.session, "s1");
    }

    #[test]
    fn a_retry_that_never_left_keeps_the_first_sends_doubt() {
        let first = unsent("k1", "hello", true).failed(false, false, false, "connection refused".into());
        assert!(!first.maybe_delivered);
        let retry = unsent("k1", "hello", true);
        let unreached = retry.clone().failed(true, false, false, "connection refused".into());
        assert!(unreached.reuses_key(), "{unreached:?}");
        assert!(!unreached.offers_new_send());
        let refused = retry.clone().failed(true, false, true, "action_reservation_failed".into());
        assert!(refused.reuses_key() && refused.offers_new_send());
        assert!(refused.note().starts_with("Still not confirmed after a retry: action_reservation_failed"));
        let unknown = retry.clone().failed(true, true, true, "host_outcome_unknown".into());
        assert!(unknown.reuses_key() && unknown.offers_new_send());
        assert_eq!(unknown.error, "host_outcome_unknown");
        let timed_out = retry.failed(true, true, false, "timeout".into());
        assert!(timed_out.reuses_key() && !timed_out.offers_new_send());
    }

    #[test]
    fn an_unsent_message_is_quoted_short() {
        assert_eq!(unsent("k", "hello", true).quoted(), "“hello”");
        assert_eq!(unsent("k", "first line\nsecond", true).quoted(), "“first line…”");
        assert_eq!(unsent("k", &"x".repeat(60), true).quoted(), format!("“{}…”", "x".repeat(48)));
    }

    #[test]
    fn a_message_put_back_keeps_what_was_typed_since() {
        assert_eq!(put_back("", "hello"), "hello");
        assert_eq!(put_back("hello", "hello"), "hello");
        assert_eq!(put_back("and more", "hello"), "hello\n\nand more");
        assert_eq!(put_back("yesterday", "yes"), "yes\n\nyesterday");
    }

    fn unsent(key: &str, text: &str, maybe_delivered: bool) -> Unsent {
        Unsent { session: "s1".into(), text: text.into(), attachments: vec![], key: key.into(), busy: None, maybe_delivered, error: "timeout".into(), tries: 0, pin: None, draft: None, ..Default::default() }
    }

    #[test]
    fn each_unconfirmed_send_is_kept_until_it_is_resolved() {
        let mut held = Unconfirmed::default();
        held.add("s1", unsent("k1", "hello", true));
        held.add("s1", unsent("k2", "hello world", false));
        assert_eq!(held.latest("s1").map(|u| u.key.as_str()), Some("k2"));
        assert!(held.note("s1").unwrap().starts_with("2 messages"));
        held.add("s1", unsent("k1", "hello", true));
        assert_eq!(held.iter().count(), 2);
        held.remove("s1", "k2");
        assert_eq!(held.latest("s1").map(|u| u.key.as_str()), Some("k1"));
        held.remove("s1", "k1");
        assert!(!held.has("s1"));
        assert_eq!(held, Unconfirmed::default());
    }

    #[test]
    fn sending_the_same_text_again_resolves_its_record() {
        let mut held = Unconfirmed::default();
        held.add("s1", unsent("k1", "hello", true));
        held.add("s1", unsent("k2", "hello", false));
        held.add("s1", unsent("k3", "other", false));
        assert_eq!(held.take_same("s1", "hello", &[]).map(|u| u.key), Some("k1".into()));
        assert_eq!(held.take_same("s1", "hello", &[]).map(|u| u.key), Some("k2".into()));
        assert_eq!(held.take_same("s1", "hello", &[]), None);
        assert_eq!(held.take_same("s1", "other", &[]).map(|u| u.maybe_delivered), Some(false));
        assert_eq!(held, Unconfirmed::default());
    }

    #[test]
    fn unconfirmed_sends_follow_a_rekey_and_survive_a_restart() {
        let mut held = Unconfirmed::default();
        held.add("old", unsent("k1", "hello", true));
        held.add("new", unsent("k2", "again", true));
        held.rekey(&map(&[("old", "new")]));
        assert!(!held.has("old"));
        assert_eq!(held.0["new"].len(), 2);
        assert_eq!(held.take_same("new", "hello", &[]).map(|u| u.session), Some("s1".into()));
        held.add("new", unsent("k1", "hello", true));
        assert_eq!(Unconfirmed::from_json(&held.to_json()), held);
        let single = Unconfirmed::from_json(&json!({"s9": {"text": "hi", "key": "k"}}));
        assert_eq!(single.latest("s9").map(|u| u.session.as_str()), Some("s9"));
    }

    fn row(id: i64, session: &str, status: &str) -> QueueRow {
        QueueRow { id, session_id: session.into(), status: status.into() }
    }

    #[test]
    fn a_queued_note_stays_until_a_fresh_snapshot_shows_the_row_gone() {
        let none = HashMap::new();
        let (seven, unnumbered) = (Delivered::Queued(Some(7)), Delivered::Queued(None));
        assert_eq!(queued_note(&[], &none, "s1", &seven, false).as_deref(), Some("Queued (1)"));
        let rows = [row(6, "s1", "pending"), row(7, "s1", "pending"), row(8, "s2", "pending"), row(5, "s1", "delivered")];
        assert_eq!(queued_note(&rows, &none, "s1", &seven, true).as_deref(), Some("Queued (2)"));
        assert_eq!(queued_note(&rows[..1], &none, "s1", &seven, true), None);
        assert_eq!(queued_note(&rows[..1], &none, "s1", &unnumbered, true).as_deref(), Some("Queued (1)"));
        assert_eq!(queued_note(&rows[2..], &none, "s1", &unnumbered, true), None);
        let moved = [row(7, "old", "pending")];
        assert_eq!(queued_note(&moved, &map(&[("old", "s1")]), "s1", &seven, true).as_deref(), Some("Queued (1)"));
        let answer = Delivered::QueuedUntilAnswer(Some(7));
        assert_eq!(queued_note(&rows, &none, "s1", &answer, true).as_deref(), Some("Queued until you answer"));
        assert_eq!(queued_note(&rows[..1], &none, "s1", &answer, true), None);
        assert_eq!(queued_note(&rows, &none, "s1", &Delivered::Steered, false), None);
    }

    #[test]
    fn a_queued_goal_waits_while_pending_or_running_and_needs_a_decision_once_dead() {
        let none = HashMap::new();
        let rows = [row(3, "s1", "pending"), row(4, "s1", "inflight"), row(5, "s1", "dead"), row(6, "s1", "delivered"), row(7, "s2", "pending")];
        assert_eq!(goal_wait(&rows, &none, "s1", 3, true), GoalWait::Waiting);
        assert_eq!(goal_wait(&rows, &none, "s1", 4, true), GoalWait::Waiting, "running is still waiting");
        assert_eq!(goal_wait(&rows, &none, "s1", 5, true), GoalWait::Stuck);
        assert_eq!(goal_wait(&rows, &none, "s1", 6, true), GoalWait::Done);
        assert_eq!(goal_wait(&[row(8, "s1", "canceled")], &none, "s1", 8, true), GoalWait::Done);
        assert_eq!(goal_wait(&[row(8, "s1", "")], &none, "s1", 8, true), GoalWait::Waiting, "a row whose state can't be read hasn't finished");
        assert_eq!(goal_wait(&rows, &none, "s1", 7, true), GoalWait::Done, "another session's row is not this goal");
        assert_eq!(goal_wait(&[], &none, "s1", 3, false), GoalWait::Waiting, "a read that may predate the queue decides nothing");
        assert_eq!(goal_wait(&[], &none, "s1", 3, true), GoalWait::Done);
        assert_eq!(goal_wait(&[row(3, "old", "pending")], &map(&[("old", "s1")]), "s1", 3, true), GoalWait::Waiting);
        let far = |id: i64, host: &str, status: &str| crate::queue::Queued { id, host: host.into(), status: status.into(), ..Default::default() };
        let rows = [far(3, "", "pending"), far(4, "h1", "inflight"), far(6, "h1", "dead")];
        assert_eq!(goal_wait_on(&rows, "h1", 3, true), GoalWait::Done, "a row this computer holds is not the other computer's goal");
        assert_eq!(goal_wait_on(&rows, "h1", 4, true), GoalWait::Waiting);
        assert_eq!(goal_wait_on(&rows, "h1", 6, true), GoalWait::Stuck);
        assert_eq!(goal_wait_on(&[], "h1", 4, false), GoalWait::Waiting);
    }

    #[test]
    fn a_retired_id_leads_to_the_current_one() {
        let rekeyed = map(&[("a", "b"), ("b", "c"), ("loop", "loop")]);
        assert_eq!(current(&rekeyed, "a"), "c");
        assert_eq!(current(&rekeyed, "c"), "c");
        assert_eq!(current(&rekeyed, "loop"), "loop");
        assert_eq!(current(&rekeyed, "x"), "x");
    }

    #[test]
    fn a_chain_of_rekeys_longer_than_sixteen_is_followed_to_its_end() {
        let ids: Vec<String> = (0..=20).map(|i| format!("h{i}::s")).collect();
        let pairs: Vec<(&str, &str)> = ids.windows(2).map(|w| (w[0].as_str(), w[1].as_str())).collect();
        let rekeyed = map(&pairs);
        assert_eq!(current(&rekeyed, "h0::s"), "h20::s");
        assert!(reaches(&rekeyed, "h0::s", "h20::s"));
        assert!(!reaches(&rekeyed, "h20::s", "h0::s"));
    }

    #[test]
    fn reaches_says_whether_a_chain_of_rekeys_arrives_at_an_id() {
        let rekeyed = map(&[("a", "b"), ("b", "c"), ("loop", "loop"), ("p", "q"), ("q", "p")]);
        assert!(reaches(&rekeyed, "a", "c"));
        assert!(reaches(&rekeyed, "a", "b"));
        assert!(!reaches(&rekeyed, "c", "a"));
        assert!(!reaches(&rekeyed, "loop", "a"));
        assert!(!reaches(&rekeyed, "p", "z"), "a cycle ends the walk");
        assert!(!reaches(&rekeyed, "x", "a"));
    }

    #[test]
    fn drafts_follow_a_rekeyed_session_and_merge() {
        let mut drafts = Drafts::default();
        drafts.set("old", "half a thought");
        drafts.set("other", "keep me");
        drafts.set("gone", "  ");
        drafts.rekey(&map(&[("old", "new")]));
        assert_eq!(drafts.get("old"), "");
        assert_eq!(drafts.get("new"), "half a thought");
        assert_eq!(drafts.get("other"), "keep me");
        assert_eq!(drafts.get("gone"), "");
        drafts.set("older", "first");
        drafts.rekey(&map(&[("older", "new")]));
        assert_eq!(drafts.get("new"), "half a thought\n\nfirst");
        drafts.rekey(&map(&[("older", "new")]));
        assert_eq!(drafts.get("new"), "half a thought\n\nfirst");
    }

    #[test]
    fn drafts_round_trip_through_the_layout_file() {
        let mut drafts = Drafts::default();
        drafts.set("s1", "line one\nline two");
        let back = Drafts::from_json(&drafts.to_json());
        assert_eq!(back, drafts);
        assert_eq!(Drafts::from_json(&json!({"s1": 3, "s2": " ", "s3": "ok"})).get("s3"), "ok");
        assert_eq!(Drafts::from_json(&json!(null)), Drafts::default());
    }

    #[test]
    fn the_view_reserves_what_the_composer_covers() {
        let view = [0.0, 100.0, 800.0, 600.0];
        let mut c = Cover::default();
        assert_eq!(c.reserve(), Cover::GAP);
        c.set_view(view);
        c.set_composer([50.0, 580.0, 700.0, 138.0]);
        assert_eq!(c.reserve(), 120.0 + Cover::GAP);
        c.set_composer([50.0, 380.0, 700.0, 338.0]);
        assert_eq!(c.reserve(), 320.0 + Cover::GAP);
    }

    #[test]
    fn a_composer_below_or_beside_the_view_reserves_only_the_gap() {
        let mut c = Cover { view: Some([0.0, 100.0, 800.0, 600.0]), ..Cover::default() };
        c.set_composer([50.0, 700.0, 700.0, 140.0]);
        assert_eq!(c.reserve(), Cover::GAP);
        c.set_composer([900.0, 500.0, 300.0, 140.0]);
        assert_eq!(c.reserve(), Cover::GAP);
    }

    #[test]
    fn the_composer_leaves_rows_of_transcript_above_it() {
        let mut c = Cover::default();
        assert_eq!(c.room(18.0), None);
        c.set_top(300.0);
        c.set_bottom(900.0);
        assert_eq!(c.room(18.0), Some(900.0 - 18.0 - 300.0 - Cover::KEEP));
        c.set_top(800.0);
        assert_eq!(c.room(18.0), Some(Cover::FLOOR));
    }

    #[test]
    fn a_composer_taller_than_the_view_reserves_the_whole_view() {
        let c = Cover { view: Some([0.0, 100.0, 800.0, 200.0]), composer: Some([0.0, 50.0, 800.0, 400.0]), ..Cover::default() };
        assert_eq!(c.reserve(), 200.0 + Cover::GAP);
    }
}
