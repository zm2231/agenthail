use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;

use crate::catalog::Client;

#[path = "voice_trail.rs"]
mod trail;
pub use trail::{Attempt, KEPT_CALLS, KEPT_IDS, Setup, Trail, UNFINISHED};

#[path = "voice_details.rs"]
mod details;
pub use details::Section;

#[path = "voice_picks.rs"]
mod picks;
pub use picks::{Activity, LEADS, Pick, SESSIONS, matching};

#[path = "voice_speakers.rs"]
mod speakers;
pub use speakers::Note;

#[path = "voice_log.rs"]
mod log;
pub use log::{Said, Transcript, carry};

pub const PROTOCOL: i64 = 1;
pub const HEARTBEAT_SECS: f64 = 10.0;
const HEARTBEAT_RETRY_SECS: f64 = 2.0;
const HEARTBEAT_ANSWER: std::time::Duration = std::time::Duration::from_secs(8);
pub const HEARTBEAT_GRACE_SECS: f64 = 30.0;
pub const RECOVERY_SECS: f64 = 10.0;
pub const HEARTBEAT_EXPIRY_SECS: f64 = 40.0;
#[cfg(not(target_os = "ios"))]
pub const MIC_DENIED: &str = "Microphone access is off for Agenthail. Turn it on in System Settings, Privacy & Security, Microphone, then call again.";
#[cfg(target_os = "ios")]
pub const MIC_DENIED: &str = "Microphone access is off for Agenthail. Turn it on in Settings, Apps, Agenthail, Microphone, then call again.";
#[cfg(not(target_os = "ios"))]
pub const MIC_WHERE: &str = "Turn on Agenthail in System Settings, Privacy & Security, Microphone, then call again.";
#[cfg(target_os = "ios")]
pub const MIC_WHERE: &str = "Turn on Microphone for Agenthail in the Settings app, then call again.";
#[cfg(target_os = "ios")]
pub const MIC_SETTINGS: &str = "app-settings:";
#[cfg(not(target_os = "ios"))]
pub const MIC_SETTINGS: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone";
const SYSTEM_STOPPED: &str = "The system stopped this call's audio. Call again to resume this conversation.";
pub const ELSEWHERE: &str = "A call is already active in another Agenthail window. Hang up there to call from here.";
#[cfg(not(target_os = "ios"))]
pub const OCCUPIED: &str = "Another device owns this call. Hang up there to call from this Mac.";
#[cfg(target_os = "ios")]
pub const OCCUPIED: &str = "Another device owns this call. Hang up there to call from this phone.";
const TEXT_UNKNOWN: &str = "Text outcome is unknown.";
pub const TOOLS_OUTDATED: &str = "This voice conversation was created before Agenthail's current tools";

pub fn without_tools_notice(message: &str) -> (Option<String>, Option<String>) {
    let Some(at) = message.find(TOOLS_OUTDATED) else {
        return (Some(message.trim().to_string()).filter(|m| !m.is_empty()), None);
    };
    let rest = message[..at].trim();
    ((!rest.is_empty()).then(|| rest.to_string()), Some(message[at..].trim().to_string()))
}

fn without_call_again(error: &str) -> String {
    error.split_once(" Call again").map_or(error, |(happened, _)| happened).to_string()
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Party {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub label: String,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Event {
    #[serde(default)]
    pub sequence: i64,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct State {
    #[serde(default)]
    pub protocol: i64,
    pub session: Option<Party>,
    #[serde(default)]
    pub phase: String,
    pub attempt_id: Option<String>,
    pub message: Option<String>,
    pub message_level: Option<String>,
    pub sdp: Option<String>,
    #[serde(default)]
    pub log_seq: i64,
    /// The call's log as far as this client has read it.
    #[serde(skip)]
    pub events: Vec<Event>,
    #[serde(default)]
    pub occupied: bool,
    pub target: Option<Party>,
    pub target_label: Option<String>,
    pub terminal_reason: Option<String>,
    pub audio_provider: Option<String>,
    pub coding_provider: Option<String>,
    pub skill_digest: Option<String>,
    pub brief: Option<Brief>,
    pub text_receipt: Option<String>,
    #[serde(default)]
    pub route_move: i64,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Brief {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub as_of: String,
    #[serde(default)]
    pub bytes: i64,
    #[serde(default)]
    pub exchanges: i64,
    #[serde(default)]
    pub omitted: Vec<String>,
}

impl Brief {
    pub fn summary(&self, name: &str, now: OffsetDateTime) -> String {
        let exchanges = match self.exchanges {
            1 => "1 recent exchange".to_string(),
            n => format!("{n} recent exchanges"),
        };
        let age = crate::catalog::ago(&self.as_of, now);
        let when = match age.as_str() {
            "" => String::new(),
            "now" => ", read just now".into(),
            age => format!(", read {age} ago"),
        };
        format!("The call was briefed on {name}: {exchanges}{when}.")
    }

    pub fn left_out(&self) -> Option<String> {
        (!self.omitted.is_empty()).then(|| format!("Left out of the brief: {}.", self.omitted.join(", ")))
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    You,
    Agent,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Line {
    pub id: String,
    pub by: Option<Party>,
    pub role: Role,
    pub text: String,
    pub open: bool,
    /// A finished utterance voice kept rather than sent to the session, until
    /// it is sent on.
    pub kept: Option<KeptLine>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct KeptLine {
    pub message: String,
    /// The session it was said to, the only one it can be sent on to.
    pub target: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Talk {
    Listening,
    Hearing,
    Speaking,
}

const ROUTE_MOVED: &str = "voice/target/changed";
const CALL_STARTED: &str = "voice/call/started";

fn party(params: &Value, side: &str) -> Option<Party> {
    let field = |key: &str| params[format!("{side}{key}")].as_str().unwrap_or_default().to_string();
    let id = field("Id");
    (!id.is_empty()).then(|| Party { id, name: field("Name"), label: field("Label") })
}

impl State {
    pub fn current(&self) -> Option<Party> {
        self.target.clone().map(|t| Party { label: self.target_label.clone().unwrap_or_default(), ..t })
    }

    fn latest(&self, party: Option<Party>) -> Option<Party> {
        let current = self.current().filter(|c| party.as_ref().is_some_and(|p| p.id == c.id));
        current.or(party)
    }

    pub fn shown_brief(&self) -> Option<(&Brief, Party)> {
        let target = self.current()?;
        self.brief.as_ref().filter(|b| b.session_id == target.id).map(|b| (b, target))
    }

    fn route(&self) -> String {
        self.target.as_ref().map(|t| t.id.clone()).unwrap_or_default()
    }

    pub fn took_text(&self, message: &str) -> bool {
        self.text_receipt.as_deref().and_then(|r| r.strip_prefix("accepted:")) == Some(message)
            || self.events.iter().any(|e| matches!(e.method.as_str(), "voice/delegation/dispatched" | "voice/delegation/held") && e.params["messageId"].as_str() == Some(message))
    }

    fn kept(events: &[Event], message: &str) -> Option<KeptLine> {
        let mut kept = None;
        for e in events.iter().filter(|e| e.params["messageId"].as_str() == Some(message)) {
            match e.method.as_str() {
                "voice/utterance/kept" => kept = e.params["targetId"].as_str().map(|target| KeptLine { message: message.into(), target: target.into() }),
                "voice/delegation/dispatched" | "voice/delegation/held" | "voice/delegation/failed" => kept = None,
                _ => {}
            }
        }
        kept
    }

    pub fn has_call(&self) -> bool {
        ["starting", "negotiating", "connected", "stopping", "unknown"].contains(&self.phase.as_str())
    }

    fn terminal(&self) -> bool {
        self.phase == "ended" || self.phase == "blocked"
    }

    fn message(&self) -> Option<String> {
        self.message.clone().filter(|m| !m.is_empty())
    }

    pub fn lines(&self) -> Vec<Line> {
        self.lines_of(&self.events)
    }

    fn lines_of(&self, events: &[Event]) -> Vec<Line> {
        let mut lines: Vec<Line> = Vec::new();
        let mut open: Vec<(Role, usize)> = Vec::new();
        let mut on = match events.iter().find(|e| e.method == CALL_STARTED) {
            Some(start) => self.latest(party(&start.params, "target")),
            None => self.current(),
        };
        for event in events {
            if event.method == ROUTE_MOVED {
                on = self.latest(party(&event.params, "target"));
                continue;
            }
            if event.method == "thread/realtime/started" {
                open.clear();
                for line in &mut lines {
                    line.open = false;
                }
            }
            let role = match event.params["role"].as_str() {
                Some("user") => Role::You,
                Some("assistant") => Role::Agent,
                _ => continue,
            };
            let at = open.iter().position(|(r, _)| *r == role);
            match event.method.as_str() {
                "thread/realtime/transcript/delta" => {
                    let Some(delta) = event.params["delta"].as_str() else { continue };
                    match at {
                        Some(k) => lines[open[k].1].text.push_str(delta),
                        None => {
                            open.push((role, lines.len()));
                            lines.push(Line { id: event.sequence.to_string(), by: on.clone().filter(|_| role == Role::Agent), role, text: delta.into(), open: true, kept: None });
                        }
                    }
                }
                "thread/realtime/transcript/done" => {
                    let Some(text) = event.params["text"].as_str() else { continue };
                    let index = match at {
                        Some(k) => {
                            let (_, index) = open.remove(k);
                            lines[index].text = text.into();
                            lines[index].open = false;
                            index
                        }
                        None => {
                            lines.push(Line { id: event.sequence.to_string(), by: on.clone().filter(|_| role == Role::Agent), role, text: text.into(), open: false, kept: None });
                            lines.len() - 1
                        }
                    };
                    if role == Role::You {
                        let message = format!("voice-transcript:{}", event.sequence);
                        lines[index].kept = Self::kept(events, &message);
                    }
                }
                _ => {}
            }
        }
        lines
    }

    pub fn talk(&self) -> Talk {
        match self.lines().iter().rev().find(|l| l.open).map(|l| l.role) {
            Some(Role::Agent) => Talk::Speaking,
            Some(Role::You) => Talk::Hearing,
            None => Talk::Listening,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stop {
    pub target: String,
    pub route_move: i64,
    pub attempt: String,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Action {
    pub action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempt_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sdp: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route_move: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub muted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_revision: Option<i64>,
}

impl Action {
    pub fn new(name: &str) -> Action {
        Action { action: name.into(), ..Action::default() }
    }

    fn attempt(mut self, id: &str) -> Action {
        self.attempt_id = Some(id.into());
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Peer {
    pub url: String,
    pub authorization: String,
    pub origin: String,
}

pub fn origin(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let secure = match parsed.scheme() {
        "https" => true,
        "http" => ["127.0.0.1", "[::1]", "::1", "localhost"].contains(&host.as_str()),
        _ => false,
    };
    (secure && parsed.username().is_empty() && parsed.password().is_none()).then(|| parsed.origin().ascii_serialization())
}

fn loopback(base: &str) -> String {
    match url::Url::parse(base) {
        Ok(mut parsed) if matches!(parsed.host_str(), Some("0.0.0.0" | "[::]" | "::")) => {
            let _ = parsed.set_host(Some("127.0.0.1"));
            parsed.as_str().trim_end_matches('/').to_string()
        }
        _ => base.to_string(),
    }
}

pub fn shown_address(url: &str) -> String {
    let Ok(mut parsed) = url::Url::parse(url) else { return "an unreadable address".into() };
    let _ = parsed.set_username("");
    let _ = parsed.set_password(None);
    parsed.set_query(None);
    parsed.set_fragment(None);
    parsed.to_string()
}

pub fn peer_allowed(url: &str, peer: &Peer) -> bool {
    url::Url::parse(url).is_ok_and(|u| u.path() == "/api/v1/voice/peer" && u.origin().ascii_serialization() == peer.origin)
}

impl Client {
    pub fn voice_peer(&self) -> Result<Peer, String> {
        let base = loopback(self.base());
        let origin = origin(&base).ok_or("Voice needs Agenthail's loopback address or an HTTPS address.")?;
        Ok(Peer { url: format!("{base}/api/v1/voice/peer"), authorization: self.bearer(), origin })
    }

    pub fn voice_state(&self) -> Result<State, String> {
        let value = self.get_reply("/api/v1/voice").map_err(|(code, body)| failure(code, &body))?;
        parse(value)
    }

    pub fn voice(&self, action: &Action) -> Result<State, Failure> {
        let body = serde_json::to_value(action).map_err(|e| Failure::from(e.to_string()))?;
        let hasty = (action.action == "heartbeat").then(|| self.timed(HEARTBEAT_ANSWER));
        let value = hasty.as_ref().unwrap_or(self).post_json("/api/v1/voice", body).map_err(|e| match e.status {
            0 => Failure { unanswered: true, ..Failure::from(e.message) },
            502..=504 if !e.reply["error"]["message"].is_string() => Failure { unanswered: true, ..Failure::from(failure(e.status, "")) },
            status => Failure { host: crate::reply::parse(e.reply["state"].clone()).ok(), ..Failure::from(failure(status, &e.reply.to_string())) },
        })?;
        parse(value).map_err(Failure::from)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub message: String,
    pub host: Option<State>,
    pub unanswered: bool,
}

impl From<String> for Failure {
    fn from(message: String) -> Failure {
        Failure { message, host: None, unanswered: false }
    }
}

impl From<&str> for Failure {
    fn from(message: &str) -> Failure {
        Failure::from(message.to_string())
    }
}

fn failure(status: u16, body: &str) -> String {
    let reply: Value = serde_json::from_str(body).unwrap_or_default();
    match reply["error"]["message"].as_str() {
        Some(message) if !message.is_empty() => message.to_string(),
        _ if status == 0 => body.to_string(),
        _ => format!("Voice connection failed ({status})."),
    }
}

fn parse(value: Value) -> Result<State, String> {
    let state: State = crate::reply::parse(value).map_err(|e| format!("the daemon's voice reply couldn't be read: {e}"))?;
    if state.protocol != PROTOCOL {
        return Err(format!("This Agenthail speaks voice protocol {}; this app speaks {PROTOCOL}. Update both to the same version.", state.protocol));
    }
    Ok(state)
}

pub fn fresh_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = OffsetDateTime::now_utc().unix_timestamp_nanos() as u64;
    let seed = nanos ^ (u64::from(std::process::id()) << 32) ^ SEQ.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let (high, low) = (mix(seed), mix(seed ^ 0xd1b5_4a32_d192_ed03));
    let hex = format!("{high:016x}{low:016x}");
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Req {
    Refresh,
    Select,
    Prepare,
    Start(String),
    Connected(String),
    Heartbeat(String, u64),
    Input(i64),
    Stop,
    Abandon,
    Text,
    Transfer,
    Interrupt,
    TargetInterrupt,
    SendKept,
    New,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub generation: u64,
    pub work: u64,
    pub req: Req,
    pub action: Option<Action>,
    moves: u64,
}

impl Job {
    pub fn left_behind(&self) -> Option<Job> {
        let Req::Start(id) = &self.req else { return None };
        Some(Job { req: Req::Abandon, action: Some(Action::new("stop").attempt(id)), ..self.clone() })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Fetch(Job),
    AskMic(String),
    PeerStart(String),
    PeerEnd,
    PeerAnswer(String),
    PeerMute(bool),
    Note(String),
}

#[derive(Clone, Default)]
pub struct Call {
    pub state: Option<State>,
    pub error: Option<String>,
    pub connection_error: Option<String>,
    pub ready: bool,
    pub dialing: bool,
    pub muted: bool,
    pub held: bool,
    pub audio_off: bool,
    pub mic_denied: bool,
    pub audio_connected: bool,
    pub hangup_pending: bool,
    pub hangup_unconfirmed: bool,
    pub ended: bool,
    pub computer: String,
    pub target: String,
    pub visible: bool,
    generation: u64,
    work: u64,
    working: bool,
    attempt: Option<String>,
    applied_sdp: Option<String>,
    channel_open: bool,
    connected_reported: bool,
    start_submitted: bool,
    host_has_call: bool,
    reported_muted: bool,
    input_revision: i64,
    hangup_attempt: Option<String>,
    hangup_by: f64,
    told_again: Option<String>,
    telling: Option<(u64, String)>,
    pub unanswered_again: bool,
    closed: bool,
    refreshing: bool,
    next_refresh: f64,
    beat_due: Option<f64>,
    beats: u64,
    beating: Option<u64>,
    beat_sent: f64,
    last_beat: f64,
    requested: Option<String>,
    transfer_from: Option<(u64, String)>,
    peer_started: bool,
    asking_mic: bool,
    lost_at: Option<f64>,
    out: Vec<Effect>,
    pub trail: Trail,
    clock: f64,
    setup: Option<(Setup, f64)>,
    setup_stuck: bool,
    unsent: Vec<(String, String, String)>,
    moves: u64,
    sent: Vec<(String, String)>,
    names: Vec<(String, String)>,
}

impl Call {
    pub fn new(target: &str) -> Call {
        Call { target: target.trim().to_string(), visible: true, ..Call::default() }
    }

    pub fn working(&self) -> bool {
        self.working
    }

    pub fn attempt(&self) -> Option<&str> {
        self.attempt.as_deref()
    }

    pub fn has_local_call(&self) -> bool {
        self.dialing || self.audio_connected || self.attempt.is_some()
    }

    pub fn keeps_on_close(&self) -> bool {
        self.has_local_call() && !self.closed
    }

    pub fn active(&self) -> bool {
        self.has_local_call() || self.hangup_pending || self.hangup_unconfirmed
    }

    pub fn host(&self) -> &str {
        if self.computer.is_empty() { "Agenthail" } else { &self.computer }
    }

    pub fn dismiss(&mut self) {
        if std::mem::take(&mut self.ended) {
            self.error = None;
        }
    }

    fn hung_up(&self, state: &State) -> bool {
        state.has_call() && state.attempt_id.as_ref().is_some_and(|id| self.hangup_attempt.as_ref() == Some(id) || self.trail.over(id))
    }

    pub fn left_over(&self) -> Option<&str> {
        let state = self.state.as_ref().filter(|s| !self.active() && !s.occupied && s.phase != "stopping" && self.hung_up(s))?;
        state.attempt_id.as_deref()
    }

    pub fn can_hang_up_again(&self) -> bool {
        self.hangup_unconfirmed || self.left_over().is_some()
    }

    pub fn said_error(&self) -> (Option<String>, Option<String>) {
        let (error, notice) = self.error.as_deref().map(without_tools_notice).unwrap_or_default();
        let ending = self.hangup_pending || self.can_hang_up_again();
        (error.map(|error| if ending { without_call_again(&error) } else { error }), notice)
    }

    pub fn elsewhere(&self) -> bool {
        !self.active() && self.state.as_ref().is_some_and(|s| s.has_call() && !s.occupied && !self.hung_up(s))
    }

    pub fn routed(&self) -> bool {
        !self.target.trim().is_empty()
    }

    pub fn unavailable(&self) -> Option<String> {
        let state = self.state.as_ref();
        let reason = if self.closed {
            "This call window is closed."
        } else if !self.ready {
            match self.setup {
                Some((stage, _)) if self.setup_stuck => stage.stuck(),
                Some((stage, _)) => stage.waiting(),
                None => "Call audio is not ready.",
            }
        } else if self.working {
            "Another voice action is in progress."
        } else if self.dialing {
            "A call is starting."
        } else if self.audio_connected {
            "A call is connected."
        } else if self.hangup_pending {
            return Some(format!("{} hasn't confirmed the last call ended yet.", self.host()));
        } else if self.hangup_unconfirmed {
            return Some(format!("{} didn't confirm the last call ended.", self.host()));
        } else if state.is_some_and(|s| s.occupied) {
            OCCUPIED
        } else if self.elsewhere() {
            ELSEWHERE
        } else if state.is_some_and(|s| s.has_call()) {
            return Some(format!("{} still has a call.", self.host()));
        } else if state.is_some_and(|s| s.phase == "blocked") {
            return Some(format!("{} blocked voice calls.", self.host()));
        } else {
            return self.connection_error.clone();
        };
        Some(reason.into())
    }

    pub fn can_call(&self) -> bool {
        self.unavailable().is_none()
    }

    pub fn setup_stuck(&self) -> bool {
        !self.ready && self.setup_stuck
    }

    pub fn checked(&mut self, ok: bool, now: f64) -> Vec<Effect> {
        if self.closed || self.ready || !self.setup.is_some_and(|(s, _)| s == Setup::Check) {
            return Vec::new();
        }
        if ok {
            self.peer("ready", "", now)
        } else {
            self.peer("unavailable", "The audio page didn't start. Check that Agenthail is running and up to date, then open this window again.", now)
        }
    }

    pub fn setup(&mut self, stage: Setup, now: f64) -> Vec<Effect> {
        if self.closed || self.ready || self.setup.is_some_and(|(s, _)| s == stage) {
            return Vec::new();
        }
        self.clock = now;
        self.setup = Some((stage, now));
        self.setup_stuck = false;
        self.out.push(Effect::Note(stage.waiting().into()));
        self.drain()
    }

    pub fn can_start_new(&self) -> bool {
        self.state.as_ref().is_some_and(|s| !s.has_call() && !s.occupied && s.phase != "creating" && s.phase != "blocked")
            && !self.working
            && !self.active()
            && !self.closed
    }

    pub fn connected_call(&self) -> bool {
        self.audio_connected && self.state.as_ref().is_some_and(|s| s.phase == "connected" && !s.occupied)
    }

    pub fn title(&self) -> String {
        if self.hangup_pending {
            return "Ending call…".into();
        }
        if self.hangup_unconfirmed {
            return "Call ended".into();
        }
        if self.connection_error.is_some() {
            return format!("Reconnecting to {}…", self.host());
        }
        if self.audio_connected {
            if self.held {
                return "On hold".into();
            }
            if self.audio_off {
                return "Audio is off".into();
            }
            if self.muted {
                return "Microphone muted".into();
            }
            return match self.state.as_ref().map(State::talk) {
                Some(Talk::Speaking) => "Speaking",
                Some(Talk::Hearing) => "Hearing you",
                _ => "Listening",
            }
            .into();
        }
        if self.dialing {
            return "Connecting audio…".into();
        }
        if self.lost_at.is_some() {
            return "Reconnecting audio…".into();
        }
        if self.left_over().is_some() {
            return "Call ended".into();
        }
        match self.state.as_ref().map(|s| s.phase.as_str()) {
            Some("starting" | "negotiating") => "Connecting audio…",
            Some("stopping") => "Ending call…",
            Some("unknown") => "Connection needs attention",
            Some("blocked") => "Voice unavailable",
            Some("creating") => "Preparing orchestrator…",
            Some("connected") => "Call in progress",
            Some("ready" | "idle" | "ended") => "Ready to talk",
            _ => return format!("Connecting to {}…", self.host()),
        }
        .into()
    }

    fn fetch(&mut self, req: Req, action: Option<Action>) {
        let job = Job { generation: self.generation, work: self.work, req, action, moves: self.moves };
        self.out.push(Effect::Fetch(job));
    }

    fn begin_work(&mut self) {
        self.work += 1;
        self.working = true;
    }

    fn end_work(&mut self, work: u64) {
        if self.work == work {
            self.working = false;
        }
    }

    fn drain(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.out)
    }

    pub fn tick(&mut self, now: f64) -> Vec<Effect> {
        if self.closed {
            return Vec::new();
        }
        self.clock = now;
        self.expire(now);
        if let Some((stage, since)) = self.setup {
            if !self.ready && !self.setup_stuck && now - since >= stage.limit() {
                self.setup_stuck = true;
                self.out.push(Effect::Note(stage.stuck().into()));
            }
        }
        if !self.refreshing && now >= self.next_refresh && (self.visible || self.active()) {
            self.refreshing = true;
            self.fetch(Req::Refresh, None);
        }
        if self.host_has_call && self.attempt.is_some() && now - self.last_beat >= HEARTBEAT_GRACE_SECS {
            let lost = format!("The connection to {} was lost. Audio has stopped. Call again when it reconnects.", self.host());
            self.error.get_or_insert(lost);
            self.end_call("host_unreachable");
        }
        if self.lost_at.is_some_and(|at| now - at >= RECOVERY_SECS) && !self.audio_connected {
            self.error.get_or_insert_with(|| "Audio could not reconnect. Call again to resume this conversation.".into());
            self.end_call("peer_disconnected");
        }
        if let (Some(due), Some(id)) = (self.next_beat(), self.attempt.clone()) {
            if now >= due {
                self.beats += 1;
                self.beating = Some(self.beats);
                self.beat_sent = now;
                self.fetch(Req::Heartbeat(id.clone(), self.beats), Some(Action::new("heartbeat").attempt(&id)));
            }
        }
        self.drain()
    }

    pub fn hangup_over_at(&self) -> Option<f64> {
        (self.hangup_pending || self.hangup_unconfirmed).then_some(self.hangup_by)
    }

    pub fn expire(&mut self, now: f64) {
        if self.hangup_over_at().is_none_or(|at| now < at) {
            return;
        }
        self.hangup_pending = false;
        self.hangup_unconfirmed = false;
        if let Some(state) = self.state.as_mut().filter(|s| s.has_call() && s.attempt_id == self.hangup_attempt) {
            state.phase = "ended".into();
        }
    }

    fn next_beat(&self) -> Option<f64> {
        if self.beating.is_some() { Some(self.beat_sent + HEARTBEAT_SECS) } else { self.beat_due }
    }

    pub fn next_due(&self) -> Option<f64> {
        if self.closed {
            return None;
        }
        let setup = self.setup.filter(|_| !self.ready && !self.setup_stuck).map(|(stage, since)| since + stage.limit());
        let refresh = (!self.refreshing && (self.visible || self.active())).then_some(self.next_refresh);
        let beat = self.next_beat().filter(|_| self.attempt.is_some());
        let grace = (self.host_has_call && self.attempt.is_some()).then_some(self.last_beat + HEARTBEAT_GRACE_SECS);
        let lost = self.lost_at.filter(|_| !self.audio_connected).map(|at| at + RECOVERY_SECS);
        [setup, refresh, beat, grace, lost, self.hangup_over_at()].into_iter().flatten().min_by(f64::total_cmp)
    }

    pub fn call(&mut self) -> Vec<Effect> {
        if !self.can_call() {
            return Vec::new();
        }
        self.begin_work();
        self.dialing = true;
        self.ended = false;
        self.hangup_attempt = None;
        self.error = None;
        self.mic_denied = false;
        self.generation += 1;
        let id = fresh_id();
        self.trail.begin(&id, self.clock);
        self.attempt = Some(id);
        self.requested = Some(self.target.trim().to_string()).filter(|t| !t.is_empty());
        let select = Action { target_id: Some(self.target.trim().to_string()), ..Action::new("select") };
        self.fetch(Req::Select, Some(select));
        self.drain()
    }

    fn dial_failed(&mut self, error: String, work: u64, stage: &str, cause: &str) {
        if let Some(id) = &self.attempt {
            self.trail.fail(id, stage);
            self.trail.end(id, cause, self.clock);
        }
        self.error = Some(error);
        self.dialing = false;
        self.attempt = None;
        self.end_peer();
        self.end_work(work);
    }

    pub fn mic(&mut self, attempt: &str, granted: bool) -> Vec<Effect> {
        if self.closed || !self.dialing || !self.asking_mic || self.attempt.as_deref() != Some(attempt) {
            return Vec::new();
        }
        self.asking_mic = false;
        let work = self.work;
        if granted {
            self.trail.mark(attempt, "microphone_granted", self.clock);
            self.peer_started = true;
            self.out.push(Effect::PeerStart(attempt.to_string()));
            self.end_work(work);
        } else {
            self.dial_failed(MIC_DENIED.into(), work, "native_audio_start", "microphone_denied");
            self.mic_denied = true;
        }
        self.drain()
    }

    pub fn heard(&mut self, call: &str, kind: &str, value: &str, now: f64) -> Vec<Effect> {
        let of_a_call = matches!(kind, "offer" | "connection" | "channel" | "error" | "mute" | "held" | "ended" | "audio");
        if kind == "ready" || of_a_call && self.attempt.as_deref() != Some(call) {
            return Vec::new();
        }
        self.peer(kind, value, now)
    }

    pub fn peer(&mut self, kind: &str, value: &str, now: f64) -> Vec<Effect> {
        if self.closed {
            return Vec::new();
        }
        self.clock = now;
        if let Some(id) = self.attempt.clone() {
            match kind {
                "offer" => self.trail.mark(&id, "offer_submitted", now),
                "connection" => self.trail.mark(&id, &format!("peer_{value}"), now),
                "channel" if value == "open" => self.trail.mark(&id, "data_channel_open", now),
                "held" | "audio" => self.trail.mark(&id, &format!("{kind}_{value}"), now),
                _ => {}
            }
        }
        match kind {
            "loading" => self.ready = false,
            "ready" => {
                self.ready = true;
                self.setup = None;
                self.setup_stuck = false;
            }
            "unavailable" => {
                self.ready = false;
                self.setup = None;
                self.setup_stuck = false;
                self.out.push(Effect::Note(value.into()));
                self.error = Some(value.into());
                self.end_call("audio_unavailable");
            }
            "offer" => {
                if let Some(id) = self.attempt.clone() {
                    self.start_submitted = true;
                    self.last_beat = now;
                    let start = Action { sdp: Some(value.into()), ..Action::new("start").attempt(&id) };
                    self.fetch(Req::Start(id), Some(start));
                }
            }
            "connection" => {
                self.audio_connected = value == "connected";
                if self.audio_connected {
                    self.lost_at = None;
                }
                if value == "disconnected" && self.lost_at.is_none() {
                    self.lost_at = Some(now);
                }
                if value == "failed" || value == "closed" {
                    self.error.get_or_insert_with(|| "Audio disconnected. Call again to resume this conversation.".into());
                    self.end_call(&format!("peer_{value}"));
                }
                self.report_connected();
            }
            "channel" => {
                self.channel_open = value == "open";
                self.report_connected();
            }
            "mute" => {
                self.muted = value == "true";
                self.report_input();
            }
            "held" => {
                self.held = value == "true";
                self.report_input();
            }
            "audio" => {
                self.audio_off = value == "off";
                self.report_input();
            }
            "ended" => {
                if value == "system_reset" {
                    self.error.get_or_insert_with(|| SYSTEM_STOPPED.into());
                }
                self.end_call(value);
            }
            "error" => {
                self.error.get_or_insert_with(|| value.to_string());
                self.end_call("audio_error");
            }
            _ => {}
        }
        self.drain()
    }

    fn report_connected(&mut self) {
        let Some(id) = self.attempt.clone() else { return };
        if !self.audio_connected || !self.channel_open || self.connected_reported {
            return;
        }
        self.connected_reported = true;
        self.dialing = false;
        self.fetch(Req::Connected(id.clone()), Some(Action::new("connected").attempt(&id)));
    }

    pub fn toggle_mute(&mut self) -> Vec<Effect> {
        if !self.audio_connected {
            return Vec::new();
        }
        self.muted = !self.muted;
        self.out.push(Effect::PeerMute(self.muted));
        self.report_input();
        self.drain()
    }

    fn report_input(&mut self) {
        let Some(id) = self.attempt.clone() else { return };
        let silent = self.muted || self.held || self.audio_off;
        if !self.host_has_call || silent == self.reported_muted {
            return;
        }
        self.reported_muted = silent;
        self.input_revision += 1;
        let report = Action { muted: Some(silent), input_revision: Some(self.input_revision), ..Action::new("input-state").attempt(&id) };
        self.fetch(Req::Input(self.input_revision), Some(report));
    }

    pub fn hangup(&mut self) -> Vec<Effect> {
        if let Some(id) = self.left_over().map(str::to_string) {
            if !self.working && !self.closed {
                self.tell_again(&id);
            }
            return self.drain();
        }
        self.end_call("local_hangup");
        self.drain()
    }

    fn tell_again(&mut self, id: &str) {
        self.begin_work();
        self.telling = Some((self.work, id.to_string()));
        self.unanswered_again = false;
        self.fetch(Req::Stop, Some(Action::new("stop").attempt(id)));
    }

    fn end_call(&mut self, cause: &str) {
        self.generation += 1;
        self.work += 1;
        self.working = false;
        self.beat_due = None;
        self.beating = None;
        self.lost_at = None;
        self.dialing = false;
        self.audio_connected = false;
        self.channel_open = false;
        self.asking_mic = false;
        self.host_has_call = false;
        self.end_peer();
        let local = self.attempt.take();
        if let Some(id) = &local {
            self.trail.end(id, cause, self.clock);
            self.hangup_by = self.last_beat + HEARTBEAT_EXPIRY_SECS;
        }
        self.ended |= local.is_some() && self.start_submitted;
        let stop = self.start_submitted || self.hangup_unconfirmed;
        self.start_submitted = false;
        let id = local.or_else(|| self.hangup_attempt.clone());
        match id {
            Some(id) if stop && !self.state.as_ref().is_some_and(|s| s.occupied) => {
                self.hangup_pending = true;
                self.hangup_unconfirmed = false;
                self.hangup_attempt = Some(id.clone());
                self.fetch(Req::Stop, Some(Action::new("stop").attempt(&id)));
            }
            _ => {}
        }
    }

    fn ended_it(&self) -> String {
        format!("{} ended the call.", self.host())
    }

    fn end_peer(&mut self) {
        if std::mem::take(&mut self.peer_started) {
            self.out.push(Effect::PeerEnd);
        }
    }

    fn host_stopped(&mut self, next: State) {
        let fallback = next.message().unwrap_or_else(|| self.ended_it());
        self.error.get_or_insert(fallback);
        self.state = Some(next);
        self.start_submitted = false;
        self.end_call("host_stopping");
    }

    pub fn send_text(&mut self, text: &str) -> Vec<Effect> {
        let Some(id) = self.attempt.clone() else { return Vec::new() };
        if self.closed || self.working || text.trim().is_empty() {
            return Vec::new();
        }
        let text = text.trim().to_string();
        let route = self.route_now();
        let message = match self.unsent.iter().find(|(words, _, to)| *words == text && *to == route) {
            Some((_, message, _)) => message.clone(),
            None => {
                let message = fresh_id();
                self.unsent.push((text.clone(), message.clone(), route));
                message
            }
        };
        self.begin_work();
        let typed = Action { text: Some(text), message_id: Some(message), ..Action::new("text").attempt(&id) };
        self.fetch(Req::Text, Some(typed));
        self.drain()
    }

    fn route_now(&self) -> String {
        self.state.as_ref().map(State::route).unwrap_or_default()
    }

    pub fn unsent(&self) -> Vec<&str> {
        self.unsent.iter().map(|(text, _, _)| text.as_str()).collect()
    }

    pub fn take_sent(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.sent)
    }

    fn settle_text(&mut self, message: &str) -> bool {
        let Some(at) = self.unsent.iter().position(|(_, id, _)| id == message) else { return false };
        let (words, id, _) = self.unsent.remove(at);
        self.sent.push((id, words));
        if self.unsent.is_empty() && self.error.as_ref().is_some_and(|e| e.starts_with(TEXT_UNKNOWN)) {
            self.error = None;
        }
        true
    }

    fn texts_landed(&mut self, host: Option<&State>) -> bool {
        let Some(host) = host else { return false };
        let landed: Vec<String> = self.unsent.iter().filter(|(_, id, _)| host.took_text(id)).map(|(_, id, _)| id.clone()).collect();
        for id in &landed {
            self.settle_text(id);
        }
        !landed.is_empty()
    }

    pub fn can_transfer_to(&self, route: &str) -> bool {
        let on = self.state.as_ref().and_then(|s| s.target.as_ref()).map_or("", |t| t.id.as_str());
        self.connected_call() && route.trim() != on
    }

    pub fn transfer(&mut self, target: &str) -> Vec<Effect> {
        if self.closed || self.working || !self.connected_call() {
            return Vec::new();
        }
        let from = std::mem::replace(&mut self.target, target.trim().to_string());
        self.begin_work();
        self.transfer_from = Some((self.work, from));
        let to = Action { target_id: Some(self.target.clone()), ..Action::new("transfer") };
        self.fetch(Req::Transfer, Some(to));
        self.drain()
    }

    pub fn can_interrupt(&self) -> bool {
        !self.closed && !self.working && self.state.as_ref().is_some_and(|s| s.session.is_some() && !s.occupied)
    }

    pub fn interrupt(&mut self) -> Vec<Effect> {
        if !self.can_interrupt() {
            return Vec::new();
        }
        self.begin_work();
        self.fetch(Req::Interrupt, Some(Action::new("interrupt")));
        self.drain()
    }

    pub fn stop_target(&self) -> Option<Stop> {
        let s = self.state.as_ref()?;
        Some(Stop { target: s.target.as_ref()?.id.clone(), route_move: s.route_move, attempt: s.attempt_id.clone()? })
    }

    pub fn interrupt_target(&mut self, stop: &Stop) -> Vec<Effect> {
        if self.stop_target().as_ref() != Some(stop) || self.closed || self.working || !self.connected_call() {
            return Vec::new();
        }
        self.begin_work();
        let mut action = Action::new("target-interrupt").attempt(&stop.attempt);
        action.target_id = Some(stop.target.clone());
        action.route_move = Some(stop.route_move);
        self.fetch(Req::TargetInterrupt, Some(action));
        self.drain()
    }

    /// A kept line can be sent on only while the call is with the session it
    /// was said to.
    pub fn can_send_kept(&self, kept: &KeptLine) -> bool {
        !self.closed && !self.working && self.connected_call() && self.state.as_ref().and_then(|s| s.target.as_ref()).is_some_and(|t| t.id == kept.target)
    }

    pub fn send_kept(&mut self, kept: &KeptLine) -> Vec<Effect> {
        let attempt = self.state.as_ref().and_then(|s| s.attempt_id.clone());
        let Some(id) = attempt.filter(|_| self.can_send_kept(kept)) else { return Vec::new() };
        self.begin_work();
        self.fetch(Req::SendKept, Some(Action { message_id: Some(kept.message.clone()), ..Action::new("send-kept").attempt(&id) }));
        self.drain()
    }

    pub fn start_new(&mut self) -> Vec<Effect> {
        if !self.can_start_new() {
            return Vec::new();
        }
        self.begin_work();
        self.error = None;
        self.generation += 1;
        self.fetch(Req::New, Some(Action::new("new")));
        self.drain()
    }

    pub fn close(&mut self) -> Vec<Effect> {
        if self.closed {
            return Vec::new();
        }
        self.end_call("window_closed");
        self.closed = true;
        self.state = None;
        self.drain()
    }

    pub fn closed(&self) -> bool {
        self.closed
    }

    pub fn reply(&mut self, job: Job, result: Result<State, Failure>, now: f64) -> Vec<Effect> {
        let current = job.generation == self.generation && !self.closed;
        self.clock = now;
        let asked = job.action.as_ref().and_then(|a| a.target_id.clone()).unwrap_or_default();
        let resolved = result.as_ref().ok().and_then(|n| n.target.as_ref()).map(|t| t.id.clone());
        let (result, host) = match result {
            Ok(next) => (Ok(self.newest(next)), None),
            Err(failure) if failure.unanswered => (Err(format!("{} didn't answer.", self.host())), failure.host),
            Err(failure) => (Err(failure.message), failure.host),
        };
        match job.req {
            Req::Refresh => {
                self.refreshing = false;
                self.next_refresh = now + if self.audio_connected { 3.0 } else { 1.0 };
                if current {
                    match result {
                        Ok(mut next) => {
                            if let Some(held) = self.state.as_ref().filter(|h| job.moves != self.moves && h.route_move == 0 && next.route_move == 0) {
                                next.target = held.target.clone();
                                next.target_label = held.target_label.clone();
                                next.message = held.message.clone();
                                next.message_level = held.message_level.clone();
                            }
                            self.refreshed(next);
                        }
                        Err(error) => self.connection_error = Some(format!("Reconnecting: {error}")),
                    }
                }
            }
            Req::Select | Req::Prepare => {
                if current {
                    match result {
                        Ok(next) => {
                            if job.req == Req::Select {
                                if self.requested.is_some() {
                                    self.requested = next.target.as_ref().map(|t| t.id.clone()).or(self.requested.take());
                                }
                                self.state = Some(next);
                                self.answered(&asked, resolved.as_deref());
                                self.fetch(Req::Prepare, Some(Action::new("prepare")));
                            } else {
                                self.state = Some(next);
                                self.reset_call();
                                if let Some(id) = self.attempt.clone() {
                                    self.trail.mark(&id, "prepared", self.clock);
                                    self.asking_mic = true;
                                    self.out.push(Effect::AskMic(id));
                                }
                            }
                        }
                        Err(error) => {
                            let stage = if job.req == Req::Select { "target_select" } else { "operator_prepare" };
                            self.dial_failed(error, job.work, stage, &format!("{stage}_failed"));
                        }
                    }
                }
            }
            Req::Start(id) => match result {
                Ok(next) if current => {
                    self.trail.mark(&id, "host_start_accepted", now);
                    let bound = next.target.as_ref().map(|t| t.id.clone());
                    self.state = Some(next);
                    self.host_has_call = true;
                    self.last_beat = now;
                    if bound != self.requested {
                        self.error = Some("Another Agenthail window changed who this call talks to before it started, so it was hung up. Call again.".into());
                        self.end_call("target_changed");
                    } else {
                        self.report_input();
                        self.beat_due = Some(now);
                    }
                }
                Err(error) if current && host.as_ref().is_some_and(|h| h.attempt_id.as_deref() != Some(id.as_str())) => {
                    self.trail.fail(&id, "host_start");
                    self.trail.end(&id, "host_start_rejected", now);
                    self.error = Some(error);
                    self.dialing = false;
                    self.attempt = None;
                    self.start_submitted = false;
                    self.end_peer();
                    self.fetch(Req::Abandon, Some(Action::new("stop").attempt(&id)));
                }
                Err(error) if current => {
                    self.trail.fail(&id, "host_start");
                    self.error = Some(error);
                    if let Some(host) = host {
                        self.state = Some(host);
                    }
                    self.end_call("host_start_rejected");
                }
                _ => {
                    self.fetch(Req::Abandon, Some(Action::new("stop").attempt(&id)));
                }
            },
            Req::Connected(id) => {
                if current {
                    match result {
                        Ok(next) => {
                            self.trail.mark(&id, "host_connected", now);
                            self.state = Some(next);
                        }
                        Err(error) => {
                            self.error = Some(error);
                            self.end_call("host_connected_failed");
                        }
                    }
                }
            }
            Req::Heartbeat(id, beat) => {
                if current && self.attempt.as_deref() == Some(id.as_str()) {
                    if self.beating == Some(beat) {
                        self.beating = None;
                        self.beat_due = Some(if result.is_ok() { now.max(self.beat_sent + HEARTBEAT_SECS) } else { now + HEARTBEAT_RETRY_SECS });
                    }
                    match result {
                        Ok(next) => {
                            self.last_beat = now;
                            if next.phase == "stopping" && next.attempt_id.as_deref() == Some(id.as_str()) {
                                self.host_stopped(next);
                            } else if ["ended", "blocked", "unknown"].contains(&next.phase.as_str()) {
                                let fallback = next.message().unwrap_or_else(|| self.ended_it());
                                self.error.get_or_insert(fallback);
                                self.end_call(&format!("host_{}", next.phase));
                            }
                        }
                        Err(_) => {}
                    }
                }
            }
            Req::Input(revision) => {
                if current {
                    match result {
                        Ok(next) if revision == self.input_revision => self.state = Some(next),
                        Ok(_) => {}
                        Err(_) => {
                            self.error.get_or_insert_with(|| "Agenthail could not record whether the microphone is muted, so the call ended.".into());
                            self.end_call("input_report_failed");
                        }
                    }
                }
            }
            Req::Abandon => {}
            Req::Stop => {
                self.end_work(job.work);
                let asked = job.action.as_ref().and_then(|a| a.attempt_id.clone());
                if current && self.hangup_pending && asked.is_some() && asked == self.hangup_attempt {
                    match result {
                        Ok(next) => self.state = Some(next),
                        Err(_) => {
                            self.hangup_pending = false;
                            self.hangup_unconfirmed = true;
                        }
                    }
                } else if current && asked.is_some() && asked.as_deref() == self.left_over() {
                    match result {
                        Ok(next) => self.state = Some(next),
                        Err(_) => self.unanswered_again = true,
                    }
                }
            }
            Req::Text => {
                self.end_work(job.work);
                let asked = job.action.as_ref().and_then(|a| a.message_id.clone());
                let asked = asked.filter(|id| current && self.unsent.iter().any(|(_, u, _)| u == id));
                match result {
                    Ok(next) if current => {
                        let took = asked.as_ref().is_some_and(|id| next.took_text(id));
                        self.state = Some(next);
                        match &asked {
                            Some(id) if took => {
                                self.settle_text(id);
                            }
                            Some(_) => self.error = Some(format!("{TEXT_UNKNOWN} The call changed while it was sent; check the conversation before sending it again.")),
                            None => {}
                        }
                    }
                    Ok(_) => {}
                    Err(error) => {
                        let landed = asked.as_ref().is_some_and(|id| host.as_ref().is_some_and(|h| h.took_text(id)));
                        if let (Some(id), true) = (&asked, landed) {
                            self.settle_text(id);
                        } else if asked.is_some() {
                            self.error = Some(format!("{TEXT_UNKNOWN} Check the conversation; sending the same text again won't repeat it. {error}"));
                        }
                    }
                }
            }
            Req::Transfer | Req::Interrupt | Req::TargetInterrupt | Req::SendKept | Req::New => {
                self.end_work(job.work);
                if job.req == Req::Transfer && self.transfer_from.as_ref().is_some_and(|(work, _)| *work == job.work) {
                    if let Some((_, from)) = self.transfer_from.take().filter(|_| current && result.is_err()) {
                        self.target = from;
                    }
                }
                if current {
                    match result {
                        Ok(next) => {
                            let moved = job.req == Req::Transfer;
                            if moved {
                                self.moves += 1;
                            }
                            self.state = Some(next);
                            if moved {
                                self.answered(&asked, resolved.as_deref());
                            }
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
            }
        }
        self.drain()
    }

    fn newest(&self, mut next: State) -> State {
        if let Some(held) = self.state.as_ref().filter(|h| h.attempt_id.is_some() && h.attempt_id == next.attempt_id && next.route_move < h.route_move) {
            next.events = held.events.clone();
            next.route_move = held.route_move;
            next.target = held.target.clone();
            next.target_label = held.target_label.clone();
            next.message = held.message.clone();
            next.message_level = held.message_level.clone();
            next.coding_provider = held.coding_provider.clone();
            next.brief = held.brief.clone();
        }
        next
    }

    fn reset_call(&mut self) {
        self.applied_sdp = None;
        self.channel_open = false;
        self.connected_reported = false;
        self.start_submitted = false;
        self.muted = false;
        self.held = false;
        self.audio_off = false;
        self.host_has_call = false;
        self.reported_muted = false;
        self.input_revision = 0;
        self.asking_mic = false;
        self.unsent.clear();
    }

    fn told(&mut self, next: &State) {
        if next.phase != "ended" {
            return;
        }
        if let Some((work, _)) = self.telling.take_if(|(_, id)| next.attempt_id.as_ref() == Some(id)) {
            self.end_work(work);
        }
    }

    fn refreshed(&mut self, next: State) {
        let ours = self.attempt.is_some() && next.attempt_id == self.attempt;
        if next.phase == "unknown" && ours {
            let fallback = next.message().unwrap_or_else(|| format!("{} can no longer confirm this call. Audio has stopped.", self.host()));
            self.error.get_or_insert(fallback);
            self.state = Some(next);
            self.end_call("host_unknown");
            return;
        }
        if next.phase == "stopping" && ours {
            self.host_stopped(next);
            return;
        }
        if !self.active() && !self.working && !next.occupied && next.phase != "stopping" && self.hung_up(&next) && self.told_again != next.attempt_id {
            self.told_again = next.attempt_id.clone();
            if let Some(id) = &next.attempt_id {
                self.tell_again(id);
            }
        }
        self.told(&next);
        let terminal = next.terminal();
        if terminal && (self.hangup_pending || self.hangup_unconfirmed) && next.attempt_id != self.hangup_attempt {
            return;
        }
        if terminal && (self.dialing || self.audio_connected) {
            if !ours {
                return;
            }
            let fallback = if next.phase == "blocked" {
                format!("{} blocked this call. Check the call details before trying again.", self.host())
            } else if self.dialing {
                format!("{} ended the call before audio connected.", self.host())
            } else {
                self.ended_it()
            };
            self.error.get_or_insert(next.message().unwrap_or(fallback));
        }
        let answer = next.sdp.clone().filter(|sdp| ours && self.applied_sdp.as_ref() != Some(sdp));
        if ours {
            self.texts_landed(Some(&next));
        }
        self.state = Some(next);
        self.connection_error = None;
        if terminal {
            let had_local = self.has_local_call();
            if let Some(id) = &self.attempt {
                let phase = self.state.as_ref().map(|s| s.phase.clone()).unwrap_or_default();
                self.trail.end(id, &format!("host_{phase}"), self.clock);
            }
            self.audio_connected = false;
            self.dialing = false;
            self.attempt = None;
            if had_local {
                self.ended = true;
                self.end_peer();
            }
            self.beat_due = None;
            self.beating = None;
            self.lost_at = None;
            self.hangup_pending = false;
            self.hangup_unconfirmed = false;
            self.hangup_attempt = None;
        }
        if let Some(sdp) = answer {
            if let Some(id) = &self.attempt {
                self.trail.mark(id, "sdp_answer_sent", self.clock);
            }
            self.applied_sdp = Some(sdp.clone());
            self.out.push(Effect::PeerAnswer(sdp));
        }
    }
}

#[cfg(test)]
#[path = "voice_tests.rs"]
mod tests;
