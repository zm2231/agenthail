use serde_json::Value;

use crate::catalog::{Client, enc};

pub const BODY_CAP: usize = 8 << 20;
pub const RESULT_LIMIT: usize = 1024;
const RESTARTS: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub enum Miss {
    Unreadable,
    Unavailable,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    pub text: String,
    pub version: Option<String>,
}

#[derive(Clone, Copy)]
pub struct Held<'a> {
    pub text: &'a str,
    pub version: &'a str,
}

struct Read {
    body: String,
    version: Option<String>,
    pieces: usize,
}

enum Stop {
    Rewritten,
    Miss(Miss),
}

impl Client {
    pub fn full_body(&self, session: &str, body_ref: &str, held: Option<Held>) -> Result<Body, Miss> {
        read_body(held, |start, version| {
            let mut path = format!("/api/v1/session-stream-body?id={}&ref={}&start={start}", enc(session), enc(body_ref));
            if let Some(v) = version {
                path.push_str(&format!("&version={}", enc(v)));
            }
            self.get_reply(&path)
        })
    }
}

pub fn read_body(held: Option<Held>, mut fetch: impl FnMut(usize, Option<&str>) -> Result<Value, (u16, String)>) -> Result<Body, Miss> {
    if let Some(held) = held {
        match pass(&mut fetch, Some(held)) {
            Ok(read) => return Ok(Body { text: read.body, version: read.version }),
            Err(Stop::Rewritten | Stop::Miss(Miss::Failed(_))) => {}
            Err(Stop::Miss(miss)) => return Err(miss),
        }
    }
    for _ in 0..RESTARTS {
        match pass(&mut fetch, None) {
            Ok(read) if read.version.is_some() || read.pieces == 1 => return Ok(Body { text: read.body, version: read.version }),
            Ok(read) => match pass(&mut fetch, None) {
                Ok(again) if again.body == read.body => return Ok(Body { text: read.body, version: None }),
                Ok(_) | Err(Stop::Rewritten) => {}
                Err(Stop::Miss(miss)) => return Err(miss),
            },
            Err(Stop::Rewritten) => {}
            Err(Stop::Miss(miss)) => return Err(miss),
        }
    }
    Err(Miss::Failed("it kept changing while loading".into()))
}

fn pass(fetch: &mut impl FnMut(usize, Option<&str>) -> Result<Value, (u16, String)>, held: Option<Held>) -> Result<Read, Stop> {
    let (mut body, mut version) = held.map_or((String::new(), None), |h| (h.text.to_string(), Some(h.version.to_string())));
    let (mut start, mut total, mut pieces) = (body.len(), None::<u64>, 0);
    loop {
        let value = fetch(start, version.as_deref()).map_err(|(code, text)| refused(code, &text))?;
        pieces += 1;
        let answered = match &value["version"] {
            Value::Number(n) => Some(n.to_string()),
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            _ => None,
        };
        if held.is_some() && pieces == 1 && (answered != version || value["total"].as_u64().is_none_or(|t| t < start as u64)) {
            return Err(Stop::Rewritten);
        }
        if start == 0 {
            version = answered;
        }
        let now = value["total"].as_u64().unwrap_or_default();
        if version.is_none() && *total.get_or_insert(now) != now {
            return Err(Stop::Rewritten);
        }
        body.push_str(value["body"].as_str().unwrap_or_default());
        let end = value["end"].as_u64().map_or(start, |e| e as usize);
        if value["truncated"].as_bool() != Some(true) {
            if body.len() as u64 != now {
                return Err(Stop::Rewritten);
            }
            return Ok(Read { body, version, pieces });
        }
        if end <= start {
            return Err(Stop::Miss(Miss::Failed("the daemon stopped returning more of it".into())));
        }
        if end > BODY_CAP {
            return Err(Stop::Miss(Miss::Failed("it is larger than the daemon keeps".into())));
        }
        start = end;
    }
}

fn refused(code: u16, text: &str) -> Stop {
    let value: Value = serde_json::from_str(text).unwrap_or_default();
    match (code, value["error"]["code"].as_str()) {
        (409, Some("body_rewritten")) => Stop::Rewritten,
        (404, Some("body_unavailable")) => Stop::Miss(Miss::Unavailable),
        (503, Some("body_unreadable")) => Stop::Miss(Miss::Unreadable),
        _ if code == 0 => Stop::Miss(Miss::Failed(text.to_string())),
        _ => Stop::Miss(Miss::Failed(value["error"]["message"].as_str().map(String::from).unwrap_or_else(|| if text.trim().is_empty() { format!("status {code}") } else { text.trim().to_string() }))),
    }
}

#[cfg(test)]
#[path = "body_tests.rs"]
mod tests;
