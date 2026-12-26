use std::sync::{Mutex, MutexGuard};

use serde::Deserialize;
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

use super::{Event, Failure, Job, Line, Req, State};
use crate::background::Clock;
use crate::catalog::{Client, enc};

const PAGE: usize = 500;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    attempt_id: String,
    #[serde(default)]
    entries: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    seq: i64,
    event: Event,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    attempt_id: String,
    #[serde(default)]
    started_at: String,
    #[serde(default)]
    ended: bool,
}

#[derive(Deserialize)]
struct Calls {
    #[serde(default)]
    calls: Vec<Summary>,
}

/// One call of the conversation as the window shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    pub attempt: String,
    pub started_ms: i64,
    pub lines: Vec<Line>,
}

impl Said {
    pub fn divider(&self, clock: Clock, offset: impl Fn(OffsetDateTime) -> i32) -> String {
        let at = OffsetDateTime::from_unix_timestamp_nanos(i128::from(self.started_ms) * 1_000_000);
        let Some(at) = at.ok().filter(|_| self.started_ms > 0) else { return "New call".into() };
        let at = at.to_offset(UtcOffset::from_whole_seconds(offset(at)).unwrap_or(UtcOffset::UTC));
        format!("New call · {}", clock.show(at.hour(), at.minute()))
    }

    fn closed(mut self) -> Said {
        for line in &mut self.lines {
            line.open = false;
        }
        self
    }
}

#[derive(Clone, Debug)]
struct Earlier {
    said: Said,
    whole: bool,
}

/// The daemon's logs of the conversation's calls, as far as this client has
/// read them. The current call's log is read on from where the last read
/// stopped; an ended call is read once.
#[derive(Default)]
pub struct Transcript {
    conversation: String,
    attempt: String,
    started_ms: i64,
    events: Vec<Event>,
    last: i64,
    listed: Option<(String, String)>,
    earlier: Vec<Earlier>,
}

fn held(shared: &Mutex<Transcript>) -> MutexGuard<'_, Transcript> {
    shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn started_ms(at: &str) -> i64 {
    OffsetDateTime::parse(at, &Rfc3339).map_or(0, |at| i64::try_from(at.unix_timestamp_nanos() / 1_000_000).unwrap_or(0))
}

impl Transcript {
    /// Reads what the daemon logged since the last read and hands `state` the
    /// current call's whole log.
    pub fn read(shared: &Mutex<Transcript>, client: &Client, state: &mut State) {
        let conversation = state.session.as_ref().map(|s| s.id.clone()).unwrap_or_default();
        let attempt = state.attempt_id.clone().unwrap_or_default();
        let (after, list, whole) = {
            let mut t = held(shared);
            t.follow(&conversation, &attempt, state);
            let whole: Vec<String> = t.earlier.iter().filter(|e| e.whole).map(|e| e.said.attempt.clone()).collect();
            (t.last, t.listed.as_ref() != Some(&(conversation.clone(), attempt.clone())), whole)
        };
        let fresh = match attempt.as_str() {
            "" => Ok((Vec::new(), after)),
            _ if after >= state.log_seq => Ok((Vec::new(), after)),
            _ => client.voice_log(&attempt, after, Some(state.log_seq)),
        };
        let listing = list.then(|| {
            client.voice_calls().map(|calls| {
                calls
                    .into_iter()
                    .map(|c| {
                        let read = (c.ended && c.attempt_id != attempt && !whole.contains(&c.attempt_id)).then(|| client.voice_log(&c.attempt_id, 0, None).map(|(events, _)| events));
                        (c, read)
                    })
                    .collect::<Vec<_>>()
            })
        });
        let mut t = held(shared);
        match fresh {
            Ok((events, last)) if t.attempt == attempt && t.last == after => {
                t.events.extend(events);
                t.last = last;
            }
            Ok(_) => {}
            Err(error) => eprintln!("voice: the call's lines couldn't be read: {error}"),
        }
        match listing {
            Some(Ok(calls)) if t.conversation == conversation && t.attempt == attempt => t.list(calls, state),
            Some(Err(error)) => eprintln!("voice: the earlier calls couldn't be listed: {error}"),
            _ => {}
        }
        state.events = if t.attempt == attempt { t.events.clone() } else { Vec::new() };
    }

    fn known(shared: &Mutex<Transcript>, state: &mut State) {
        let t = held(shared);
        state.events = if state.attempt_id.as_ref() == Some(&t.attempt) { t.events.clone() } else { Vec::new() };
    }

    fn follow(&mut self, conversation: &str, attempt: &str, state: &State) {
        if !conversation.is_empty() && conversation != self.conversation {
            *self = Transcript { conversation: conversation.to_string(), ..Transcript::default() };
        }
        if attempt == self.attempt {
            return;
        }
        if !self.attempt.is_empty() && !self.earlier.iter().any(|e| e.said.attempt == self.attempt) {
            let said = Said { attempt: std::mem::take(&mut self.attempt), started_ms: self.started_ms, lines: state.lines_of(&self.events) };
            self.earlier.push(Earlier { said: said.closed(), whole: false });
        }
        self.attempt = attempt.to_string();
        self.started_ms = 0;
        self.events.clear();
        self.last = 0;
    }

    fn list(&mut self, calls: Vec<(Summary, Option<Result<Vec<Event>, String>>)>, state: &State) {
        let mut earlier = Vec::new();
        let mut whole = true;
        for (call, read) in calls.into_iter().rev() {
            let started_ms = started_ms(&call.started_at);
            if call.attempt_id == self.attempt {
                self.started_ms = started_ms;
                continue;
            }
            let kept = self.earlier.iter().find(|e| e.said.attempt == call.attempt_id);
            let entry = match read {
                Some(Ok(events)) => Earlier { said: Said { attempt: call.attempt_id, started_ms, lines: state.lines_of(&events) }.closed(), whole: true },
                Some(Err(error)) => {
                    eprintln!("voice: an earlier call's lines couldn't be read: {error}");
                    whole = false;
                    match kept {
                        Some(kept) => kept.clone(),
                        None => continue,
                    }
                }
                None => match kept {
                    Some(kept) => kept.clone(),
                    None => Earlier { said: Said { attempt: call.attempt_id, started_ms, lines: Vec::new() }, whole: call.ended },
                },
            };
            earlier.push(entry);
        }
        self.earlier = earlier;
        if whole {
            self.listed = Some((self.conversation.clone(), self.attempt.clone()));
        }
    }

    /// The conversation's calls with lines, oldest first, ending with the
    /// current call while there is one.
    pub fn calls(&self, state: Option<&State>) -> Vec<Said> {
        let attempt = state.and_then(|s| s.attempt_id.as_deref()).filter(|a| !a.is_empty());
        let mut calls: Vec<Said> = self.earlier.iter().filter(|e| !e.said.lines.is_empty() && Some(e.said.attempt.as_str()) != attempt).map(|e| e.said.clone()).collect();
        if let (Some(state), Some(attempt)) = (state, attempt) {
            let started_ms = if self.attempt == attempt { self.started_ms } else { 0 };
            let said = Said { attempt: attempt.to_string(), started_ms, lines: state.lines() };
            let said = if state.has_call() { said } else { said.closed() };
            if !said.lines.is_empty() || !calls.is_empty() {
                calls.push(said);
            }
        }
        calls
    }

    /// Ends the current call as an earlier one with the lines it had.
    pub fn end_call(&mut self, state: &State) {
        let Some(attempt) = state.attempt_id.clone() else { return };
        self.earlier.retain(|e| e.said.attempt != attempt);
        self.earlier.push(Earlier { said: Said { attempt, started_ms: self.started_ms, lines: state.lines() }.closed(), whole: true });
        self.attempt.clear();
        self.events.clear();
        self.last = 0;
    }
}

pub fn carry(client: &Client, transcript: &Mutex<Transcript>, job: &Job) -> Result<State, Failure> {
    let mut result = match &job.action {
        Some(action) => client.voice(action),
        None => client.voice_state().map_err(Failure::from),
    };
    if let Some(state) = match &mut result {
        Ok(state) => Some(state),
        Err(failure) => failure.host.as_mut(),
    } {
        match job.req {
            Req::Start(_) | Req::Connected(_) | Req::Heartbeat(..) | Req::Input(_) | Req::Stop | Req::Abandon => Transcript::known(transcript, state),
            _ => Transcript::read(transcript, client, state),
        }
    }
    result
}

impl Client {
    fn voice_log(&self, attempt: &str, mut after: i64, until: Option<i64>) -> Result<(Vec<Event>, i64), String> {
        let mut events = Vec::new();
        while until.is_none_or(|until| after < until) {
            let path = format!("/api/v1/voice/log?attemptId={}&after={after}&limit={PAGE}", enc(attempt));
            let value = match self.get_reply(&path) {
                Ok(value) => value,
                Err((404, _)) => break,
                Err((code, body)) => return Err(super::failure(code, &body)),
            };
            let page: Page = serde_json::from_value(value).map_err(|e| e.to_string())?;
            let Some(last) = page.entries.last().map(|e| e.seq).filter(|_| page.attempt_id == attempt) else { break };
            events.extend(page.entries.into_iter().map(|e| e.event));
            after = last;
        }
        Ok((events, after))
    }

    fn voice_calls(&self) -> Result<Vec<Summary>, String> {
        let value = self.get_reply("/api/v1/voice/calls").map_err(|(code, body)| super::failure(code, &body))?;
        let calls: Calls = serde_json::from_value(value).map_err(|e| e.to_string())?;
        Ok(calls.calls)
    }
}
