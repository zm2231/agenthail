use std::collections::HashMap;

use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::catalog::{Client, RespondError, ago, confirmed, enc, request_key};
use crate::prefs::{Failure, write_failure};

fn listed<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    pub id: String,
    #[serde(default)]
    pub display: String,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    pub name: String,
    #[serde(default, deserialize_with = "listed")]
    pub members: Vec<String>,
    #[serde(default)]
    pub member_details: Option<Vec<Member>>,
}

impl Channel {
    pub fn people(&self) -> Vec<Member> {
        match &self.member_details {
            Some(details) => details.iter().map(|m| Member { display: if m.display.is_empty() { m.id.clone() } else { m.display.clone() }, ..m.clone() }).collect(),
            None => self.members.iter().map(|id| Member { id: id.clone(), display: id.clone() }).collect(),
        }
    }
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Relay {
    pub id: i64,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
    #[serde(default)]
    pub pattern: String,
    #[serde(default)]
    pub handoff: String,
    #[serde(default)]
    pub once: bool,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub paused_at: Option<String>,
    #[serde(default)]
    pub pending_count: i64,
    #[serde(default)]
    pub fire_count: i64,
    #[serde(default)]
    pub last_fired_at: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
}

pub const ANY_REPORT: &str = r#"(?:\A|\n)`{3}agenthail-report\n[ \t\r]*\{[^\n]*\}[ \t\r]*\n`{3}[ \t\r\n]*\z"#;
pub const DONE_REPORT: &str = r#"(?:\A|\n)`{3}agenthail-report\n[ \t\r]*\{[^\n]*"status"[ \t\r]*:[ \t\r]*"done"[^\n]*\}[ \t\r]*\n`{3}[ \t\r\n]*\z"#;
pub const ATTENTION_REPORT: &str = r#"(?:\A|\n)`{3}agenthail-report\n[ \t\r]*\{[^\n]*"status"[ \t\r]*:[ \t\r]*"(?:blocked|failed|partial)"[^\n]*\}[ \t\r]*\n`{3}[ \t\r\n]*\z"#;

pub const EVERY: &str = "every";
pub const WORDS: &str = "words";
pub const KEEP: &str = "keep";

const PRESETS: [(&str, &str, &str); 4] = [
    (EVERY, "Every reply", ".*"),
    ("report", "Replies that end with a report", ANY_REPORT),
    ("done", "Replies that end with a done report", DONE_REPORT),
    ("attention", "Replies that end with a blocked, failed or partial report", ATTENTION_REPORT),
];

const SPECIAL: &str = "\\.+*?()|[]{}^$#&-~";

pub fn escape(words: &str) -> String {
    words.chars().fold(String::new(), |mut out, c| {
        if SPECIAL.contains(c) {
            out.push('\\');
        }
        out.push(c);
        out
    })
}

fn literal(pattern: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(n) if SPECIAL.contains(n) => out.push(n),
                _ => return None,
            },
            c if SPECIAL.contains(c) => return None,
            c => out.push(c),
        }
    }
    Some(out)
}

const OFFERED: [&str; 2] = [EVERY, "report"];

pub fn rule_choices(pattern: &str) -> Vec<(String, String)> {
    let current = rule_of(pattern).0;
    let mut out: Vec<(String, String)> = PRESETS.iter().filter(|(key, ..)| OFFERED.contains(key) || *key == current).map(|(key, label, _)| (label.to_string(), key.to_string())).collect();
    out.push(("Replies that mention…".into(), WORDS.into()));
    if current == KEEP {
        out.push(("Keep its current rule".into(), KEEP.into()));
    }
    out
}

pub fn rule_of(pattern: &str) -> (&'static str, String) {
    let p = pattern;
    if p.is_empty() || p == "(?s).*" {
        return (EVERY, String::new());
    }
    if let Some((key, ..)) = PRESETS.iter().find(|(_, _, preset)| *preset == p) {
        return (key, String::new());
    }
    match literal(pattern) {
        Some(words) if !words.trim().is_empty() => (WORDS, words),
        _ => (KEEP, String::new()),
    }
}

pub fn rule_pattern(key: &str, words: &str, kept: &str) -> String {
    match key {
        WORDS if words.trim().is_empty() => ".*".into(),
        WORDS => escape(words),
        KEEP => kept.to_string(),
        key => PRESETS.iter().find(|(k, ..)| *k == key).map_or(".*", |(.., p)| p).to_string(),
    }
}

pub fn rule(pattern: &str) -> String {
    match rule_of(pattern) {
        (WORDS, words) => format!("Replies that mention “{words}”"),
        (KEEP, _) if pattern.contains("agenthail-report") => "Replies that end with a matching report".into(),
        (KEEP, _) => "Replies that match a rule set outside this window".into(),
        (key, _) => PRESETS.iter().find(|(k, ..)| *k == key).map_or("Every reply", |(_, label, _)| label).to_string(),
    }
}

pub const TURN_FINISHED: &str = "turn_finished";
pub const GOAL_COMPLETED: &str = "goal_completed";

pub fn handoff_label(handoff: &str) -> &'static str {
    if handoff == GOAL_COMPLETED { "Goal completed" } else { "Turn finished" }
}

impl Relay {
    pub fn route(&self) -> String {
        format!("{} → {}", crate::delivery::who(&self.from), crate::delivery::who(&self.to))
    }

    pub fn state(&self, now: OffsetDateTime) -> String {
        let fired = if self.fire_count == 1 { "fired once".to_string() } else { format!("fired {} times", self.fire_count) };
        let mut parts = vec![
            handoff_label(&self.handoff).to_string(),
            if self.once { "Once" } else { "Every time" }.to_string(),
            format!("{} pending", self.pending_count),
            match self.listed_state() {
                "paused" => match self.paused_at.as_deref().map(|at| ago(at, now)).as_deref() {
                    None | Some("") => "paused".to_string(),
                    Some("now") => "paused just now".to_string(),
                    Some(age) => format!("paused {age} ago"),
                },
                _ if self.stuck() => "not handing off".to_string(),
                "complete" => "finished".to_string(),
                state => state.to_string(),
            },
            fired,
        ];
        if let Some(last) = &self.last_fired_at {
            match ago(last, now).as_str() {
                "" => {}
                "now" => parts.push("last just now".into()),
                age => parts.push(format!("last {age} ago")),
            }
        }
        parts.join(" · ")
    }

    fn listed_state(&self) -> &str {
        match self.state.as_str() {
            "" if !self.active => "complete",
            "" if self.paused => "paused",
            "" => "active",
            state => state,
        }
    }

    pub fn stuck(&self) -> bool {
        self.active && (self.state == "failed" || self.last_error.as_deref().is_some_and(crate::delivery::stops_relay))
    }

    pub fn problem(&self) -> Option<String> {
        self.last_error.as_deref().filter(|e| !e.trim().is_empty()).map(crate::delivery::relay_problem)
    }

    pub fn rule(&self) -> String {
        rule(&self.pattern)
    }

    pub fn changeable(&self) -> bool {
        self.active
    }

    pub fn edit(&self) -> RelayEdit {
        RelayEdit { to: self.to.clone(), pattern: self.pattern.clone(), handoff: if self.handoff == GOAL_COMPLETED { GOAL_COMPLETED } else { TURN_FINISHED }.into(), once: self.once }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RelayEdit {
    pub to: String,
    pub pattern: String,
    pub handoff: String,
    pub once: bool,
}

impl RelayEdit {
    pub fn problem(&self, from: &str) -> Option<&'static str> {
        match session_ref(&self.to) {
            None => Some("Name the session that receives them."),
            Some(to) if to == from.trim() => Some("A session can't hand off to itself."),
            _ => None,
        }
    }

    pub fn body(&self, was: &Relay) -> Option<Value> {
        let before = was.edit();
        let mut body = json!({"relayId": was.id});
        if self.to != before.to && self.to.trim() != before.to {
            body["toId"] = json!(self.to.trim());
        }
        if self.pattern != before.pattern {
            body["pattern"] = json!(pattern_of(&self.pattern));
        }
        if self.handoff != before.handoff {
            body["handoff"] = json!(if self.handoff == GOAL_COMPLETED { GOAL_COMPLETED } else { TURN_FINISHED });
        }
        if self.once != before.once {
            body["once"] = json!(self.once);
        }
        (body.as_object().is_some_and(|b| b.len() > 1)).then_some(body)
    }
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Handoffs {
    #[serde(default, deserialize_with = "listed")]
    pub channels: Vec<Channel>,
    #[serde(default, deserialize_with = "listed")]
    pub relays: Vec<Relay>,
    #[serde(default, deserialize_with = "listed")]
    pub queue: Vec<crate::queue::Queued>,
    #[serde(skip)]
    pub history: Option<Result<Vec<crate::search::Entry>, String>>,
}

impl Handoffs {
    pub fn channel(&self, name: &str) -> Option<&Channel> {
        self.channels.iter().find(|c| c.name == name)
    }
}

pub fn channel_name(draft: &str) -> Result<String, &'static str> {
    let name = draft.trim().trim_start_matches('#');
    if name.is_empty() {
        return Err("Name the channel.");
    }
    if name.len() > 80 || name.contains([' ', '\t', '\r', '\n', '/', ':', '#']) {
        return Err("A channel name is 1 to 80 characters without spaces, /, : or #.");
    }
    Ok(name.to_string())
}

pub fn session_ref(draft: &str) -> Option<String> {
    let s = draft.trim();
    (!s.is_empty()).then(|| s.to_string())
}

fn pattern_of(typed: &str) -> &str {
    if typed.trim().is_empty() { ".*" } else { typed }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RelayDraft {
    pub from: String,
    pub to: String,
    pub pattern: String,
    pub handoff: String,
    pub once: bool,
}

impl RelayDraft {
    pub fn problem(&self) -> Option<&'static str> {
        match (session_ref(&self.from), session_ref(&self.to)) {
            (None, _) => Some("Name the session whose replies hand off."),
            (_, None) => Some("Name the session that receives them."),
            (Some(a), Some(b)) if a == b => Some("A session can't hand off to itself."),
            _ => None,
        }
    }

    pub fn body(&self) -> Value {
        let pattern = pattern_of(&self.pattern);
        let handoff = if self.handoff == GOAL_COMPLETED { GOAL_COMPLETED } else { TURN_FINISHED };
        json!({
            "fromId": self.from.trim(),
            "toId": self.to.trim(),
            "pattern": pattern,
            "once": self.once,
            "handoff": handoff,
        })
    }
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sent {
    #[serde(default)]
    pub sent: i64,
    #[serde(default)]
    pub queued: i64,
    #[serde(default)]
    pub submitted: i64,
    #[serde(default)]
    pub skipped: i64,
    #[serde(default)]
    pub older: i64,
    #[serde(default, deserialize_with = "listed")]
    pub unreachable: Vec<String>,
}

fn count(n: i64, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

impl Sent {
    pub fn summary(&self) -> String {
        let mut parts = vec![];
        if self.sent > 0 {
            parts.push(format!("delivered to {}", count(self.sent, "session", "sessions")));
        }
        if self.queued > 0 {
            parts.push(format!("queued for {}", count(self.queued, "session", "sessions")));
        }
        if self.submitted > 0 {
            parts.push(format!("{} taken but not yet confirmed", count(self.submitted, "delivery", "deliveries")));
        }
        if self.skipped > 0 {
            parts.push(format!("{} skipped", count(self.skipped, "member", "members")));
        }
        if self.older > 0 {
            parts.push(format!("{} not reached", count(self.older, "older session", "older sessions")));
        }
        if !self.unreachable.is_empty() {
            parts.push(format!("held for {}", self.unreachable.join(", ")));
        }
        if parts.is_empty() {
            return "Sent.".into();
        }
        let mut out = parts.join("; ");
        out[..1].make_ascii_uppercase();
        out.push('.');
        out
    }
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PickHost {
    #[serde(default)]
    pub state: String,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Pick {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub host: Option<PickHost>,
    #[serde(default)]
    pub surface: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub last_active: String,
}

impl Pick {
    pub fn local(&self) -> bool {
        self.host.as_ref().is_none_or(|h| h.state.is_empty() || h.state == "local")
    }

    pub fn alias(&self) -> Option<&str> {
        self.alias.as_deref().filter(|a| !a.is_empty())
    }

    pub fn label(&self) -> String {
        match self.alias() {
            Some(alias) => format!("@{alias}"),
            None if self.name.trim().is_empty() => "Untitled session".into(),
            None => self.name.trim().to_string(),
        }
    }

    pub fn target(&self) -> String {
        self.alias().map(|a| format!("@{a}")).unwrap_or_else(|| self.id.clone())
    }
}

pub fn labels(found: &[Pick], now: OffsetDateTime) -> Vec<String> {
    let plain: Vec<String> = found.iter().map(Pick::label).collect();
    let place = |p: &Pick| {
        let surface = match p.surface.as_str() {
            "claude" => "Claude",
            "codex" => "Codex",
            "" => "Session",
            other => other,
        };
        match p.cwd.trim_end_matches('/').rsplit('/').next().filter(|f| !f.is_empty()) {
            Some(folder) => format!("{surface} in {folder}"),
            None => surface.to_string(),
        }
    };
    let placed: Vec<String> = found.iter().zip(&plain).map(|(p, l)| if plain.iter().filter(|o| *o == l).count() > 1 { format!("{l} · {}", place(p)) } else { l.clone() }).collect();
    let aged: Vec<String> = found
        .iter()
        .zip(&placed)
        .map(|(p, l)| {
            if placed.iter().filter(|o| *o == l).count() < 2 {
                return l.clone();
            }
            match ago(&p.last_active, now).as_str() {
                "" => l.clone(),
                "now" => format!("{l} · active just now"),
                age => format!("{l} · active {age} ago"),
            }
        })
        .collect();
    let mut out: Vec<String> = aged
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let same = aged.iter().filter(|o| *o == l).count();
            if same < 2 {
                return l.clone();
            }
            let nth = aged[..=i].iter().filter(|o| *o == l).count();
            format!("{l} ({nth} of {same})")
        })
        .collect();
    loop {
        let clashing: Vec<usize> = (0..out.len()).filter(|&i| out.iter().filter(|o| **o == out[i]).count() > 1).collect();
        if clashing.is_empty() {
            return out;
        }
        for i in clashing {
            out[i] = format!("{} · {}", out[i], i + 1);
        }
    }
}

pub fn picks(found: Vec<Pick>, writable_only: bool) -> Vec<Pick> {
    let mut seen = std::collections::HashSet::new();
    found.into_iter().filter(|p| p.local() && !(writable_only && p.read_only) && seen.insert(p.id.clone())).collect()
}

#[derive(Deserialize)]
struct Found {
    #[serde(default, deserialize_with = "listed")]
    sessions: Vec<Pick>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unsettled(HashMap<(String, String), String>);

impl Unsettled {
    pub fn key_for(&self, channel: &str, message: &str) -> String {
        self.0.get(&(channel.to_string(), message.to_string())).cloned().unwrap_or_else(request_key)
    }

    pub fn record<T>(&mut self, channel: &str, message: &str, key: &str, result: &Result<T, Failure>) {
        let at = (channel.to_string(), message.to_string());
        match result {
            Ok(_) => drop(self.0.remove(&at)),
            Err(f) if f.uncertain => drop(self.0.insert(at, key.to_string())),
            Err(_) => {}
        }
    }

    pub fn forget_channel(&mut self, channel: &str) {
        self.0.retain(|(at, _), _| at != channel);
    }

    pub fn keep_channels(&mut self, listed: &Handoffs) {
        self.0.retain(|(at, _), _| listed.channel(at).is_some());
    }
}

pub const MAY_HAVE_REACHED: &str = "Some members may already have this message. Sending it again unchanged finishes that same request or reports what became of it, and never delivers it twice. Edit it to send it as a new message.";

fn unsettled(error: RespondError) -> Failure {
    let partial = error.status == 409 && error.code == "conflict";
    if !(partial || error.maybe_delivered) {
        return write_failure("control", error);
    }
    Failure { uncertain: true, ..Failure::new(format!("{MAY_HAVE_REACHED} ({})", error.message)) }
}

fn act(client: &Client, name: &str, payload: Value) -> Result<Value, Failure> {
    let failed = client.action(name, payload).and_then(confirmed).map_err(|e| write_failure("control", e));
    if name.starts_with("relay-") { failed.map_err(relay_failure) } else { failed }
}

fn relay_failure(f: Failure) -> Failure {
    if f.denied {
        return f;
    }
    if f.uncertain {
        return Failure { message: "Agenthail didn't hear back whether this handoff changed. What shows is what it reports now.".into(), ..f };
    }
    let m = f.message.trim();
    let words = if m.starts_with("resolve source agent") {
        "Agenthail couldn't find the session whose replies hand off."
    } else if m.starts_with("resolve destination agent") || m == "destination session not found" {
        "Agenthail couldn't find the session to hand off to."
    } else if m.contains("before its saved cursor") {
        "This session's conversation was rewritten, so Agenthail can't follow its replies to hand them off."
    } else if m.contains("would create a cycle") {
        "That handoff would pass replies back and forth in a loop, so Agenthail didn't add it."
    } else if m.contains("stays paused") {
        "The handoff stays paused: Agenthail couldn't read what the session said while it was paused. Try again once the session is back."
    } else if m == "destination surface is not configured" || m.starts_with("destination is read-only") {
        "The session it hands off to can't take messages."
    } else {
        "Agenthail couldn't change this handoff."
    };
    Failure { message: words.into(), ..f }
}

impl Client {
    pub fn find_sessions(&self, query: &str) -> Result<Vec<Pick>, Failure> {
        let path = format!("/api/v1/snapshot?scope=all&members=1&limit=20&q={}", enc(query.trim()));
        let value = self.get_reply(&path).map_err(|(status, body)| crate::prefs::read_failure("read", status, &body))?;
        let found: Found = crate::reply::parse(value).map_err(|e| Failure::new(format!("the daemon's reply couldn't be read: {e}")))?;
        Ok(found.sessions)
    }

    pub fn channel_create(&self, name: &str) -> Result<(), Failure> {
        act(self, "channel-create", json!({"channel": name})).map(drop)
    }

    pub fn channel_delete(&self, name: &str) -> Result<(), Failure> {
        act(self, "channel-delete", json!({"channel": name})).map(drop)
    }

    pub fn channel_add(&self, name: &str, target: &str) -> Result<(), Failure> {
        act(self, "channel-add", json!({"channel": name, "targetId": target})).map(drop)
    }

    pub fn channel_remove(&self, name: &str, target: &str) -> Result<(), Failure> {
        act(self, "channel-remove", json!({"channel": name, "targetId": target})).map(drop)
    }

    pub fn channel_send(&self, name: &str, message: &str, key: &str) -> Result<Sent, Failure> {
        let reply = self.action_keyed("channel-send", json!({"channel": name, "message": message, "author": "person"}), key).and_then(confirmed).map_err(unsettled)?;
        Ok(crate::reply::parse(reply).unwrap_or_default())
    }

    pub fn relay_add(&self, draft: &RelayDraft) -> Result<(), Failure> {
        act(self, "relay-add", draft.body()).map(drop)
    }

    pub fn relay_remove(&self, id: i64) -> Result<(), Failure> {
        act(self, "relay-remove", json!({"relayId": id})).map(drop)
    }

    pub fn relay_pause(&self, id: i64) -> Result<(), Failure> {
        act(self, "relay-pause", json!({"relayId": id})).map(drop)
    }

    pub fn relay_resume(&self, id: i64) -> Result<(), Failure> {
        act(self, "relay-resume", json!({"relayId": id})).map(drop)
    }

    pub fn relay_edit(&self, body: Value) -> Result<(), Failure> {
        act(self, "relay-edit", body).map(drop)
    }

    pub fn queue_remove(&self, id: i64, host: &str) -> Result<(), Failure> {
        act(self, "queue-cancel", json!({"queueId": id, "host": host})).map(drop)
    }
}

#[cfg(test)]
#[path = "handoffs_tests.rs"]
mod tests;
