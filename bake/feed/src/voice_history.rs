use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, UtcOffset};

use super::{Event, KEPT_CALLS, KeptLine, Line, Party, ROUTE_MOVED, Role, State, party};
use crate::background::Clock;

pub const KEPT_LINES: usize = 400;

const KEEPING: [&str; 4] = ["voice/utterance/kept", "voice/delegation/dispatched", "voice/delegation/held", "voice/delegation/failed"];

const SPOKEN: [&str; 4] = ["thread/realtime/transcript/delta", "thread/realtime/transcript/done", "thread/realtime/started", ROUTE_MOVED];

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Said {
    pub attempt: String,
    #[serde(default)]
    pub started_ms: i64,
    #[serde(default)]
    pub lines: Vec<Line>,
    #[serde(default)]
    on: Option<Party>,
    #[serde(default)]
    open: Vec<(Role, String)>,
    #[serde(default)]
    seen: i64,
    #[serde(default)]
    moved: i64,
    #[serde(default)]
    messages: Vec<(String, String)>,
}

impl Said {
    pub fn divider(&self, clock: Clock, offset: impl Fn(OffsetDateTime) -> i32) -> String {
        let Ok(at) = OffsetDateTime::from_unix_timestamp_nanos(i128::from(self.started_ms) * 1_000_000) else { return "New call".into() };
        let at = at.to_offset(UtcOffset::from_whole_seconds(offset(at)).unwrap_or(UtcOffset::UTC));
        format!("New call · {}", clock.show(at.hour(), at.minute()))
    }

    fn unseen<'a>(&self, window: &[&'a Event]) -> Vec<&'a Event> {
        let (mut seen, mut moved) = (self.seen, self.moved);
        let mut fresh = Vec::new();
        for event in window {
            let new = if event.method == ROUTE_MOVED {
                move_number(event).is_some_and(|n| n > moved)
            } else {
                event.sequence > seen
            };
            if new {
                seen = seen.max(event.sequence);
                moved = moved.max(move_number(event).unwrap_or(0));
                fresh.push(*event);
            }
        }
        fresh
    }

    fn fold(&mut self, state: &State, event: &Event) {
        self.seen = self.seen.max(event.sequence);
        if event.method == ROUTE_MOVED {
            self.moved = self.moved.max(move_number(event).unwrap_or(0));
            self.on = state.latest(party(&event.params, "target"));
            return;
        }
        if event.method == "thread/realtime/started" {
            self.settle();
            return;
        }
        let role = match event.params["role"].as_str() {
            Some("user") => Role::You,
            Some("assistant") => Role::Agent,
            _ => return,
        };
        let by = self.on.clone().filter(|_| role == Role::Agent);
        let at = self.open.iter().position(|(r, _)| *r == role);
        let line = at.and_then(|k| self.lines.iter().position(|l| l.id == self.open[k].1));
        match event.method.as_str() {
            "thread/realtime/transcript/delta" => {
                let Some(delta) = event.params["delta"].as_str() else { return };
                match line {
                    Some(i) => self.lines[i].text.push_str(delta),
                    None => {
                        if let Some(k) = at {
                            self.open.remove(k);
                        }
                        let id = event.sequence.to_string();
                        self.open.push((role, id.clone()));
                        self.lines.push(Line { id, by, role, text: delta.into(), open: true, kept: None });
                    }
                }
            }
            "thread/realtime/transcript/done" => {
                let Some(text) = event.params["text"].as_str() else { return };
                if let Some(k) = at {
                    self.open.remove(k);
                }
                let id = match line {
                    Some(i) => {
                        self.lines[i].text = text.into();
                        self.lines[i].open = false;
                        self.lines[i].id.clone()
                    }
                    None => {
                        let id = event.sequence.to_string();
                        self.lines.push(Line { id: id.clone(), by, role, text: text.into(), open: false, kept: None });
                        id
                    }
                };
                if role == Role::You {
                    self.messages.push((format!("voice-transcript:{}", event.sequence), id));
                }
            }
            _ => {}
        }
    }

    fn keep(&mut self, events: &[Event]) -> bool {
        let mut last: Vec<(&str, Option<KeptLine>)> = Vec::new();
        for event in events.iter().filter(|e| KEEPING.contains(&e.method.as_str())) {
            let Some(message) = event.params["messageId"].as_str() else { continue };
            let kept = (event.method == "voice/utterance/kept").then(|| event.params["targetId"].as_str().map(|target| KeptLine { message: message.into(), target: target.into() })).flatten();
            match last.iter_mut().find(|(m, _)| *m == message) {
                Some(entry) => entry.1 = kept,
                None => last.push((message, kept)),
            }
        }
        let mut changed = false;
        for (message, kept) in last {
            let Some((_, id)) = self.messages.iter().find(|(m, _)| m == message) else { continue };
            if let Some(line) = self.lines.iter_mut().find(|l| l.id == *id && l.kept != kept) {
                line.kept = kept;
                changed = true;
            }
        }
        changed
    }

    fn settle(&mut self) -> bool {
        self.open.clear();
        let mut changed = false;
        for line in self.lines.iter_mut().filter(|l| l.open) {
            line.open = false;
            changed = true;
        }
        changed
    }
}

// The daemon keeps only the current call's latest 100 events, so lines are kept here as they arrive.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct History {
    #[serde(default)]
    pub conversation: String,
    #[serde(default)]
    pub calls: Vec<Said>,
    #[serde(default)]
    forgotten: Vec<String>,
    #[serde(skip)]
    pub changed: bool,
}

impl History {
    pub fn parse(saved: &str) -> Result<History, String> {
        serde_json::from_str(saved).map_err(|e| e.to_string())
    }

    pub fn save(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn shown(&self) -> impl Iterator<Item = &Said> {
        self.calls.iter().filter(|c| !c.lines.is_empty())
    }

    pub fn has_lines(&self) -> bool {
        self.shown().next().is_some()
    }

    pub fn observe(&mut self, state: &State, now_ms: i64) -> bool {
        let before = self.changed;
        self.changed = false;
        self.follow(state, now_ms);
        let changed = self.changed;
        self.changed |= before;
        changed
    }

    fn forget(&mut self) {
        self.forgotten = self.calls.drain(..).map(|c| c.attempt).collect();
        self.changed = true;
    }

    fn follow(&mut self, state: &State, now_ms: i64) {
        let conversation = state.session.as_ref().map_or("", |s| s.id.as_str());
        if !conversation.is_empty() && conversation != self.conversation {
            if !self.conversation.is_empty() {
                self.forget();
            }
            self.conversation = conversation.to_string();
            self.changed = true;
        }
        let Some(attempt) = state.attempt_id.as_deref().filter(|a| !a.is_empty() && !self.forgotten.iter().any(|f| f == a)) else { return };
        let window: Vec<&Event> = state.events.iter().filter(|e| SPOKEN.contains(&e.method.as_str())).collect();
        if self.calls.last().is_none_or(|c| c.attempt != attempt) {
            if self.calls.iter().any(|c| c.attempt == attempt) {
                return;
            }
            for call in &mut self.calls {
                self.changed |= call.settle();
            }
            let on = match window.iter().find(|e| e.method == ROUTE_MOVED) {
                Some(first) => state.latest(party(&first.params, "from")),
                None => state.current(),
            };
            self.calls.push(Said { attempt: attempt.to_string(), started_ms: now_ms, on, ..Said::default() });
            self.changed = true;
        }
        let Some(call) = self.calls.last_mut() else { return };
        let missed = call.seen > 0 && !state.events.iter().any(|e| e.sequence > 0 && e.sequence <= call.seen);
        if missed {
            self.changed |= call.settle();
        }
        let first_move = window.iter().find(|e| e.method == ROUTE_MOVED && move_number(e).is_some_and(|n| n > call.moved));
        let before = first_move.and_then(|e| move_number(e)).map_or(state.route_move, |n| n - 1);
        if before > call.moved {
            call.on = match first_move {
                Some(e) => state.latest(party(&e.params, "from")),
                None => state.current(),
            };
            call.moved = before;
            self.changed = true;
        }
        for event in call.unseen(&window) {
            call.fold(state, event);
            self.changed = true;
        }
        self.changed |= call.keep(&state.events);
        if state.terminal() {
            self.changed |= call.settle();
        }
        self.cap();
    }

    fn cap(&mut self) {
        while self.calls.len() > KEPT_CALLS || (self.calls.len() > 1 && self.calls.iter().map(|c| c.lines.len()).sum::<usize>() > KEPT_LINES) {
            self.calls.remove(0);
            self.changed = true;
        }
        if let Some(call) = self.calls.first_mut().filter(|c| c.lines.len() > KEPT_LINES) {
            let extra = call.lines.len() - KEPT_LINES;
            let gone: Vec<String> = call.lines.drain(..extra).map(|l| l.id).collect();
            call.open.retain(|(_, id)| !gone.contains(id));
            call.messages.retain(|(_, id)| !gone.contains(id));
            self.changed = true;
        }
    }
}

fn move_number(event: &Event) -> Option<i64> {
    event.params["move"].as_i64()
}

#[cfg(test)]
pub(super) fn said_by(history: &History) -> Vec<Vec<(Role, String)>> {
    history.shown().map(|c| c.lines.iter().map(|l| (l.role, l.text.clone())).collect()).collect()
}
