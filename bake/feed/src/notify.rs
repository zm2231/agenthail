use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::catalog::RespondError;

pub const COMPLETION: &str = "AGENTHAIL_COMPLETION";
pub const SESSION: &str = "AGENTHAIL_SESSION";
pub const OPEN: &str = "OPEN_DASHBOARD";
pub const REPLY: &str = "REPLY";
pub const REQUEST_PREFIX: &str = "AGENTHAIL_REQ_";
pub const REQUEST_REPLY: &str = "reply";
pub const SESSION_KEY: &str = "sessionId";
pub const REQUEST_KEY: &str = "requestId";
pub const RETAINED_REQUESTS: usize = 32;
pub const RECENT_SECONDS: i64 = 120;
pub const SETTINGS_URLS: [&str; 2] = ["x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=", "x-apple.systempreferences:com.apple.preference.notifications"];
const SYSTEM_PREFIX: &str = "com.apple.";
const DESTRUCTIVE: [&str; 5] = ["deny", "never", "stop", "delete", "cancel"];
const STALE: &str = "That request was already answered or has expired.";
const MAYBE_DELIVERED: &str = "Your answer may have reached the chat, so Agenthail did not send it again. Check the chat before writing more.";

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Action {
    pub id: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Send {
    pub title: String,
    pub message: String,
    pub identifier: Option<String>,
    pub session: Option<String>,
    pub request: Option<String>,
    pub actions: Vec<Action>,
    pub no_reply: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Status,
    Request,
    Send(Send),
    Withdraw(String),
    Settings,
    Service(Service),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Enable,
    Disable,
    Status,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginStep {
    Register,
    Unregister,
    OpenSettings,
    Nothing,
}

pub const LOGIN_NOT_REGISTERED: isize = 0;
pub const LOGIN_ENABLED: isize = 1;

pub fn login_step(service: Service, status: isize) -> LoginStep {
    match service {
        Service::Enable if status != LOGIN_ENABLED => LoginStep::Register,
        Service::Disable if status != LOGIN_NOT_REGISTERED => LoginStep::Unregister,
        Service::Settings => LoginStep::OpenSettings,
        _ => LoginStep::Nothing,
    }
}

pub fn login_status_name(status: isize) -> &'static str {
    match status {
        LOGIN_NOT_REGISTERED => "notRegistered",
        LOGIN_ENABLED => "enabled",
        2 => "requiresApproval",
        3 => "notFound",
        _ => "unknown",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Usage(pub String);

pub fn command(args: &[String]) -> Option<Result<Command, Usage>> {
    let (name, rest) = args.split_first()?;
    let values = values(rest);
    let got = |key: &str| values.get(key).cloned();
    Some(match name.as_str() {
        "status" => Ok(Command::Status),
        "request" => Ok(Command::Request),
        "settings" => Ok(Command::Settings),
        "withdraw" => match got("identifier").filter(|i| !i.is_empty()) {
            Some(identifier) => Ok(Command::Withdraw(identifier)),
            None => Err(Usage("withdraw requires --identifier".into())),
        },
        "send" => match (got("title"), got("message")) {
            (Some(title), Some(message)) => Ok(Command::Send(Send {
                title,
                message,
                identifier: got("identifier"),
                session: got("session").filter(|s| !s.is_empty()),
                request: got("request").filter(|r| !r.is_empty()),
                actions: got("actions").and_then(|a| serde_json::from_str(&a).ok()).unwrap_or_default(),
                no_reply: got("reply").as_deref() == Some("false"),
            })),
            _ => Err(Usage("send requires --title and --message".into())),
        },
        "service" => match rest.first().map(String::as_str) {
            Some("enable") => Ok(Command::Service(Service::Enable)),
            Some("disable") => Ok(Command::Service(Service::Disable)),
            Some("status") => Ok(Command::Service(Service::Status)),
            Some("settings") => Ok(Command::Service(Service::Settings)),
            Some(other) => Err(Usage(format!("Unknown service action: {other}"))),
            None => Err(Usage("service requires enable, disable, status, or settings".into())),
        },
        _ => return None,
    })
}

fn values(args: &[String]) -> HashMap<String, String> {
    args.chunks_exact(2).filter_map(|pair| Some((pair[0].strip_prefix("--")?.to_string(), pair[1].clone()))).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    pub id: String,
    pub title: String,
    pub text_input: bool,
    pub destructive: bool,
    pub authenticated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Category {
    pub id: String,
    pub buttons: Vec<Button>,
}

pub fn base_categories() -> Vec<Category> {
    let open = Button { id: OPEN.into(), title: "Open Agenthail".into(), text_input: false, destructive: false, authenticated: false };
    let reply = Button { id: REPLY.into(), title: "Reply".into(), text_input: true, destructive: false, authenticated: false };
    vec![Category { id: COMPLETION.into(), buttons: vec![open.clone()] }, Category { id: SESSION.into(), buttons: vec![reply, open] }]
}

pub fn request_category_id(request: &str) -> String {
    format!("{REQUEST_PREFIX}{request}")
}

pub fn request_of_category(id: &str) -> Option<&str> {
    id.strip_prefix(REQUEST_PREFIX)
}

pub fn request_category(request: &str, actions: &[Action]) -> Category {
    let buttons = actions
        .iter()
        .map(|a| Button { id: a.id.clone(), title: a.title.clone(), text_input: a.id == REQUEST_REPLY, destructive: a.id != REQUEST_REPLY && DESTRUCTIVE.contains(&a.id.as_str()), authenticated: true })
        .collect();
    Category { id: request_category_id(request), buttons }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Post {
    pub identifier: String,
    pub title: String,
    pub body: String,
    pub category: Option<String>,
    pub info: Vec<(String, String)>,
    pub thread: Option<String>,
    pub sound: bool,
    pub adding: Option<Category>,
}

pub fn post(send: &Send, fallback_identifier: impl FnOnce() -> String) -> Post {
    let actions: Vec<Action> = send.actions.iter().filter(|a| !(send.no_reply && a.id == REQUEST_REPLY)).cloned().collect();
    let answerable = send.request.is_some() && !actions.is_empty() && send.session.is_some();
    let mut info = Vec::new();
    let mut category = COMPLETION.to_string();
    let mut adding = None;
    if let Some(session) = &send.session {
        info.push((SESSION_KEY.to_string(), session.clone()));
        if !send.no_reply {
            category = SESSION.into();
        }
        if let (true, Some(request)) = (answerable || send.no_reply, &send.request) {
            info.push((REQUEST_KEY.to_string(), request.clone()));
        }
        if let (true, Some(request)) = (answerable, &send.request) {
            let made = request_category(request, &actions);
            category = made.id.clone();
            adding = Some(made);
        }
    }
    Post {
        identifier: send.identifier.clone().unwrap_or_else(fallback_identifier),
        title: send.title.clone(),
        body: send.message.clone(),
        category: Some(category),
        info,
        thread: send.session.clone(),
        sound: true,
        adding,
    }
}

pub fn kept_categories(existing: &[String], adding: Option<&str>, recent: &[String], shown: &[String]) -> Vec<String> {
    let mut retained: Vec<&str> = Vec::new();
    for id in adding.into_iter().chain(recent.iter().map(String::as_str)).chain(shown.iter().map(String::as_str)) {
        if !retained.contains(&id) && retained.len() < RETAINED_REQUESTS {
            retained.push(id);
        }
    }
    let base: Vec<String> = base_categories().into_iter().map(|c| c.id).collect();
    existing
        .iter()
        .filter(|id| !base.contains(id))
        .filter(|id| match request_of_category(id) {
            None => true,
            Some(request) => Some(request) != adding && retained.contains(&request),
        })
        .cloned()
        .collect()
}

fn recent(text: &str, now: i64) -> Vec<(i64, String)> {
    let mut found: Vec<(i64, String)> = text
        .lines()
        .filter_map(|line| {
            let (at, id) = line.split_once('\t')?;
            let at: i64 = at.parse().ok()?;
            (now - at < RECENT_SECONDS && !id.is_empty()).then(|| (at, id.to_string()))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out: Vec<(i64, String)> = Vec::new();
    for (at, id) in found {
        if !out.iter().any(|(_, kept)| *kept == id) && out.len() < RETAINED_REQUESTS {
            out.push((at, id));
        }
    }
    out
}

pub fn recent_requests(text: &str, now: i64) -> Vec<String> {
    recent(text, now).into_iter().map(|(_, id)| id).collect()
}

pub fn note_recent(text: &str, request: &str, now: i64) -> String {
    let mut out = format!("{now}\t{request}\n");
    for (at, id) in recent(text, now).into_iter().filter(|(_, id)| id != request).take(RETAINED_REQUESTS - 1) {
        out.push_str(&format!("{at}\t{id}\n"));
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Answer { session: String, request: String, choice: String, text: Option<String> },
    Reply { session: String, text: String },
    Question { session: String, request: String },
    Open(Option<String>),
    Nothing,
}

pub fn route(session: Option<&str>, request: Option<&str>, action: Option<&str>, text: Option<&str>) -> Route {
    let session = session.filter(|s| !s.is_empty());
    let action = action.filter(|a| !a.is_empty() && !a.starts_with(SYSTEM_PREFIX));
    match (session, request.filter(|r| !r.is_empty()), action) {
        (Some(session), Some(request), None | Some(OPEN)) => Route::Question { session: session.into(), request: request.into() },
        (Some(session), Some(request), Some(choice)) => Route::Answer { session: session.into(), request: request.into(), choice: choice.into(), text: text.map(str::to_string) },
        (Some(session), _, Some(REPLY)) => match text.filter(|t| !t.trim().is_empty()) {
            Some(text) => Route::Reply { session: session.into(), text: text.into() },
            None => Route::Nothing,
        },
        (session, _, None | Some(OPEN)) => Route::Open(session.map(str::to_string)),
        _ => Route::Nothing,
    }
}

pub fn answer_failure(error: &RespondError, text: Option<&str>) -> String {
    let mut out = if error.code == "stale" {
        STALE.to_string()
    } else if error.maybe_delivered || (error.status == 502 && error.message.to_lowercase().contains("may have reached the session")) || error.code == "submitted" {
        MAYBE_DELIVERED.to_string()
    } else {
        format!("Agenthail could not send your answer: {} Open the chat to answer it.", error.message)
    };
    if let Some(text) = text.filter(|t| !t.is_empty()) {
        out.push_str(&format!(" You wrote: {text}"));
    }
    out
}

pub fn reply_refused(why: &str, text: &str) -> String {
    format!("Your reply wasn't sent: {why} You wrote: {text}")
}

pub fn failure_post(session: &str, request: &str, body: String) -> Post {
    Post { identifier: format!("answer-{request}"), title: "Agenthail".into(), body, category: None, info: vec![(SESSION_KEY.into(), session.into())], thread: Some(session.into()), sound: false, adding: None }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct State {
    pub available: bool,
    pub authorization: String,
    pub authorized: bool,
    pub alerts: bool,
    pub sounds: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl State {
    pub fn failed(available: bool, error: impl Into<String>) -> State {
        let authorization = if available { "unknown" } else { "unavailable" };
        State { available, authorization: authorization.into(), authorized: false, alerts: false, sounds: false, error: Some(error.into()) }
    }

    pub fn from_settings(status: isize, alert: isize, sound: isize) -> State {
        const ENABLED: isize = 2;
        let authorization = match status {
            0 => "notDetermined",
            1 => "denied",
            2 => "authorized",
            3 => "provisional",
            4 => "ephemeral",
            _ => "unknown",
        };
        State { available: true, authorization: authorization.into(), authorized: matches!(status, 2 | 3), alerts: alert == ENABLED, sounds: sound == ENABLED, error: None }
    }

    pub fn line(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

#[cfg(test)]
#[path = "notify_tests.rs"]
mod tests;
