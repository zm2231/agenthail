use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::catalog::{Client, RespondError, transport_words};
use crate::host::{Endpoint, TokenSource};

pub const NOT_A_CODE: &str = "This pairing code is not a secure Agenthail Tailscale link.";
const REMOVED: &str = "removed from the network";
pub const OTHER_COMPUTER: &str = "This pairing code is for a different computer than it names. Show a new code on the computer and try again.";
const REFERENCE: f64 = 978_307_200.0;
const CHECK: Duration = Duration::from_secs(8);

pub(crate) fn since_2001(seconds: f64) -> Option<time::OffsetDateTime> {
    time::OffsetDateTime::from_unix_timestamp_nanos(((seconds + REFERENCE) * 1e9) as i128).ok()
}

#[derive(Clone, PartialEq, Eq)]
pub struct Invite {
    pub endpoint: String,
    pub host_id: String,
    pub name: Option<String>,
    secret: String,
}

impl std::fmt::Debug for Invite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invite").field("host_id", &self.host_id).finish_non_exhaustive()
    }
}

pub fn is_invite(url: &str) -> bool {
    url::Url::parse(url.trim()).is_ok_and(|u| u.scheme() == "agenthail" && u.host_str().is_some_and(|h| h.eq_ignore_ascii_case("pair")))
}

impl Invite {
    pub fn parse(link: &str, loopback: bool) -> Result<Invite, String> {
        Invite::read(link, loopback).ok_or_else(|| NOT_A_CODE.to_string())
    }

    fn read(link: &str, loopback: bool) -> Option<Invite> {
        let link = link.trim();
        let url = url::Url::parse(link).ok().filter(|u| is_invite(link) && u.fragment().is_none())?;
        let field = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
        let endpoint = url::Url::parse(&field("endpoint")?).ok()?;
        let plain = endpoint.username().is_empty() && endpoint.password().is_none() && endpoint.query().is_none() && endpoint.fragment().is_none() && matches!(endpoint.path(), "" | "/") && endpoint.port() != Some(0);
        let host = endpoint.host_str()?.trim_matches('.').to_ascii_lowercase();
        let tailscale = endpoint.scheme() == "https" && host.strip_suffix(".ts.net").is_some_and(|name| !name.is_empty());
        let local = loopback && endpoint.scheme() == "http" && host == "127.0.0.1" && endpoint.port().is_some();
        let secret = field("secret").filter(|s| (20..=256).contains(&s.chars().count()))?;
        let host_id = field("host").filter(|h| (1..=64).contains(&h.chars().count()) && !h.contains("::"))?;
        (plain && (tailscale || local)).then(|| Invite { endpoint: endpoint.as_str().trim_end_matches('/').to_string(), host_id, name: field("name").filter(|n| !n.trim().is_empty()), secret })
    }

    pub fn address(&self) -> String {
        url::Url::parse(&self.endpoint).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
    }

    pub fn title(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.address())
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Computer {
    #[serde(rename = "hostID")]
    pub host_id: String,
    pub host_name: String,
    pub endpoint: String,
    token: String,
    #[serde(default)]
    paired_at: Value,
}

impl std::fmt::Debug for Computer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Computer").field("host_id", &self.host_id).finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    Answers,
    Removed,
    Silent,
}

impl Computer {
    pub fn new(host_id: &str, host_name: &str, endpoint: &str, token: &str) -> Computer {
        let since_2001 = (time::OffsetDateTime::now_utc() - time::OffsetDateTime::UNIX_EPOCH).as_seconds_f64() - REFERENCE;
        Computer { host_id: host_id.into(), host_name: host_name.into(), endpoint: endpoint.into(), token: token.into(), paired_at: json!(since_2001) }
    }

    pub fn pairing(&self) -> i64 {
        (self.paired_at.as_f64().unwrap_or_default() * 1000.0).round() as i64
    }

    pub fn endpoint(&self) -> Endpoint {
        Endpoint::new(&self.endpoint, TokenSource::Given(self.token.clone()))
    }

    pub fn client(&self) -> Client {
        Client::new(&self.endpoint, &self.token)
    }

    pub fn standing(&self) -> Standing {
        let client = self.client().timed(CHECK);
        match client.get_coded("/api/v1/version") {
            Ok(_) => Standing::Answers,
            Err((401, code)) if code == "unauthorized" => Standing::Removed,
            Err(_) => Standing::Silent,
        }
    }

    pub fn sign_out(&self) {
        let _ = self.client().timed(CHECK).delete_json("/api/v1/device", json!({}));
    }
}

pub trait Keep: Send + Sync {
    fn all(&self) -> Result<Vec<Computer>, String>;
    fn put(&self, computer: &Computer) -> Result<(), String>;
    fn remove(&self, host_id: &str) -> Result<(), String>;
}

#[derive(Default)]
pub struct Book {
    list: Vec<Computer>,
    current: Option<String>,
}

impl Book {
    pub fn all(&self) -> &[Computer] {
        &self.list
    }

    pub fn get(&self, host_id: &str) -> Option<&Computer> {
        self.list.iter().find(|c| c.host_id == host_id)
    }

    pub fn current(&self) -> Option<&Computer> {
        self.get(self.current.as_deref()?)
    }

    pub fn put(&mut self, computer: Computer) {
        match self.list.iter_mut().find(|c| c.host_id == computer.host_id) {
            Some(known) => *known = computer,
            None => self.list.push(computer),
        }
    }

    pub fn drop(&mut self, host_id: &str) {
        self.list.retain(|c| c.host_id != host_id);
        if self.current.as_deref() == Some(host_id) {
            self.current = None;
        }
    }

    pub fn choose(&mut self, host_id: &str) -> bool {
        let known = self.get(host_id).is_some();
        if known {
            self.current = Some(host_id.to_string());
        }
        known
    }

    pub fn choose_last(&mut self, last: Option<&str>) {
        let pick = last.filter(|id| self.get(id).is_some()).map(str::to_string).or_else(|| self.list.first().map(|c| c.host_id.clone()));
        self.current = pick;
    }
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);

pub fn open(list: Vec<Computer>, last: Option<&str>) {
    let mut book = Book { list, current: None };
    book.choose_last(last);
    *BOOK.lock().unwrap_or_else(|e| e.into_inner()) = Some(book);
}

fn lock() -> MutexGuard<'static, Option<Book>> {
    BOOK.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn with<T>(f: impl FnOnce(&mut Book) -> T) -> Option<T> {
    lock().as_mut().map(f)
}

pub fn current() -> Option<Computer> {
    with(|b| b.current().cloned()).flatten()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub message: String,
    pub unreachable: bool,
}

impl Refusal {
    fn no(message: impl Into<String>) -> Refusal {
        Refusal { message: message.into(), unreachable: false }
    }
}

pub fn unreached(name: &str) -> String {
    format!("Can't reach {name}. Check that Tailscale is on for this phone and that {name} is awake and online, then try again.")
}

pub fn pair(invite: &Invite, device: &str) -> Result<Computer, Refusal> {
    let name = if device.trim().is_empty() { "iPhone" } else { device.trim() };
    let agent = ureq::AgentBuilder::new().timeout_connect(CHECK).timeout(Duration::from_secs(20)).redirects(0).build();
    let sent = agent.post(&format!("{}/api/v1/pair", invite.endpoint)).set("Accept", "application/json").send_json(json!({"secret": invite.secret, "name": name}));
    let reply: Value = match sent {
        Ok(response) => response.into_json().map_err(|_| Refusal::no(format!("{} sent a reply this app can't read.", invite.title())))?,
        Err(ureq::Error::Status(status, response)) => {
            let failed = RespondError::from_status("pair", status, &response.into_string().unwrap_or_default());
            return Err(Refusal::no(match failed.code.as_str() {
                "pairing_expired" => "This pairing code has expired. Show a new one on the computer.".into(),
                "pairing_invalid" => "This pairing code no longer works. Show a new one on the computer.".into(),
                _ => failed.message,
            }));
        }
        Err(ureq::Error::Transport(t)) => {
            let unreachable = transport_words(&t) != "Agenthail didn't answer";
            let message = if unreachable { unreached(&invite.title()) } else { format!("{} stopped answering before pairing finished. Show a new code on the computer and try again.", invite.title()) };
            return Err(Refusal { message, unreachable });
        }
    };
    let text = |v: &Value| v.as_str().unwrap_or_default().trim().to_string();
    let (token, id, host) = (text(&reply["token"]), text(&reply["host"]["id"]), text(&reply["host"]["name"]));
    if token.is_empty() || id.is_empty() {
        return Err(Refusal::no(format!("{} sent a reply this app can't read.", invite.title())));
    }
    let computer = Computer::new(&id, if host.is_empty() { &id } else { &host }, &invite.endpoint, &token);
    if id != invite.host_id {
        computer.sign_out();
        return Err(Refusal::no(OTHER_COMPUTER));
    }
    Ok(computer)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Introduced {
    Invite(Invite),
    Asleep,
    Refused(String),
}

impl Client {
    pub fn network_members(&self) -> Result<Vec<Member>, (u16, String)> {
        let reply = self.get_coded("/api/v1/network")?;
        let me = reply["self"].as_str().unwrap_or_default();
        let rows = reply["members"].as_array().into_iter().flatten();
        Ok(rows
            .filter(|m| m["kind"] == "host" && m["state"] == "member" && m["subject"] != me)
            .filter_map(|m| {
                let id = m["subject"].as_str().filter(|s| !s.is_empty())?;
                Some(Member { id: id.into(), name: m["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(id).into() })
            })
            .collect())
    }

    pub fn introduce(&self, host: &str, loopback: bool) -> Introduced {
        match self.post_json("/api/v1/network/introduce", json!({"host": host})) {
            Ok(reply) => match Invite::parse(reply["pairingUrl"].as_str().unwrap_or_default(), loopback) {
                Ok(invite) if invite.host_id == host => Introduced::Invite(invite),
                Ok(_) => Introduced::Refused(OTHER_COMPUTER.into()),
                Err(why) => Introduced::Refused(why),
            },
            Err(e) if matches!(e.status, 0 | 502..=504) && !e.message.contains(REMOVED) => Introduced::Asleep,
            Err(e) => Introduced::Refused(e.message),
        }
    }
}

#[cfg(test)]
#[path = "computers_tests.rs"]
mod tests;
