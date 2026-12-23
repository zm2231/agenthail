use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;

use crate::catalog::RespondError;
use crate::computers::Computer;

const TIMEOUT: Duration = Duration::from_secs(20);
const RENEW_WITHIN_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const BACKOFF: [u64; 3] = [5, 20, 60];
const RECEIPTS_LAST: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const RECEIPT_BATCH: usize = 50;
const TARGET: &str = "/api/v1/device/push";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    NotAsked,
    Denied,
    Allowed,
}

pub type Answer = Box<dyn FnOnce(Permission) + Send>;

pub trait Handset: Send + Sync {
    fn saved(&self, host: &str) -> Result<Option<String>, String>;
    fn save(&self, host: &str, entry: &str) -> Result<(), String>;
    fn clear(&self, host: &str) -> Result<(), String>;
    fn kept(&self) -> Result<Vec<Vec<u8>>, String>;
    fn drop_receipt(&self, account: &str);
    fn attest(&self, challenge: &[u8]) -> Result<Attestation, String>;
    fn environment(&self) -> String;
    fn turned_off(&self) -> bool;
    fn set_turned_off(&self, off: bool);
    fn permission(&self, answer: Answer);
    fn ask(&self, answer: Answer);
    fn request_token(&self);
    fn open_settings(&self);
}

pub struct Attestation {
    pub key: String,
    pub statement: Vec<u8>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Registration {
    installation_id: String,
    credential: String,
    expires_at: Option<i64>,
}

// The app in native/iOS reads and writes the same entries, so these field names can't change.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    registration: Registration,
    device_token: String,
    environment: String,
    endpoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pairing: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub message: String,
    pub passing: bool,
    pub wait: Option<Duration>,
}

impl Failure {
    fn lasting(message: impl Into<String>) -> Failure {
        Failure { message: message.into(), passing: false, wait: None }
    }

    fn passing(message: impl Into<String>) -> Failure {
        Failure { message: message.into(), passing: true, wait: None }
    }

    pub fn retry_in(&self, failures: usize) -> Option<Duration> {
        let next = Duration::from_secs(*BACKOFF.get(failures.checked_sub(1)?)?);
        self.passing.then(|| self.wait.unwrap_or(next).min(Duration::from_secs(BACKOFF[BACKOFF.len() - 1])))
    }
}

fn busy(status: u16) -> bool {
    status == 0 || status == 429 || (500..600).contains(&status)
}

fn refused(computer: &Computer, error: RespondError) -> Failure {
    match error.status {
        0 | 502..=504 => unreached(computer),
        status => Failure { message: error.message, passing: busy(status), wait: None },
    }
}

fn unreached(computer: &Computer) -> Failure {
    Failure::passing(format!("Can't reach {} right now.", computer.host_name))
}

enum Told {
    Unknown,
    No(Failure),
}

impl From<Told> for Failure {
    fn from(told: Told) -> Failure {
        match told {
            Told::Unknown => Failure::lasting("The notification service doesn't know this phone."),
            Told::No(failure) => failure,
        }
    }
}

struct Relay {
    base: String,
    agent: ureq::Agent,
}

impl Relay {
    fn new(base: &str) -> Relay {
        Relay { base: base.trim_end_matches('/').to_string(), agent: ureq::AgentBuilder::new().timeout(TIMEOUT).redirects(0).build() }
    }

    fn call(&self, method: &str, path: &str, body: Value) -> Result<Value, Told> {
        match self.agent.request(method, &format!("{}{path}", self.base)).send_json(body) {
            Ok(response) => response.into_json().map_err(|_| Told::No(Failure::passing("The notification service sent a reply this app can't read."))),
            Err(ureq::Error::Status(401, _)) => Err(Told::Unknown),
            Err(ureq::Error::Status(status, response)) => {
                let wait = response.header("Retry-After").and_then(|s| s.trim().parse().ok()).map(Duration::from_secs);
                if busy(status) {
                    return Err(Told::No(Failure { message: format!("The notification service is busy (HTTP {status})."), passing: true, wait }));
                }
                let said = response.into_json::<Value>().ok().and_then(|v| v["error"].as_str().map(str::to_string));
                Err(Told::No(Failure::lasting(said.map_or_else(|| format!("The notification service refused (HTTP {status})."), |why| format!("The notification service refused: {why}.")))))
            }
            Err(ureq::Error::Transport(_)) => Err(Told::No(Failure::passing("Can't reach the notification service right now."))),
        }
    }

    fn check(&self, kept: &Registration) -> Result<(), Told> {
        self.call("POST", "/v1/register/check", json!({"installationId": kept.installation_id, "credential": kept.credential})).map(drop)
    }

    fn revoke(&self, kept: &Registration) -> Result<(), Failure> {
        match self.call("DELETE", "/v1/register", json!({"installationId": kept.installation_id, "credential": kept.credential})) {
            Ok(_) | Err(Told::Unknown) => Ok(()),
            Err(Told::No(failure)) => Err(failure),
        }
    }

    fn register(&self, token: &str, host: &str, handset: &dyn Handset) -> Result<Registration, Failure> {
        let unreadable = || Failure::lasting("The notification service returned an invalid verification challenge.");
        let asked = self.call("POST", "/v1/attest/challenge", json!({}))?;
        let id = asked["challengeId"].as_str().ok_or_else(unreadable)?;
        let challenge = asked["challenge"].as_str().and_then(|c| URL_SAFE_NO_PAD.decode(c.trim_end_matches('=')).ok()).ok_or_else(unreadable)?;
        let proof = handset.attest(&challenge).map_err(Failure::lasting)?;
        let body = json!({
            "deviceToken": token,
            "environment": handset.environment(),
            "challengeId": id,
            "keyId": proof.key,
            "attestation": STANDARD.encode(proof.statement),
            "tag": host,
        });
        serde_json::from_value(self.call("POST", "/v1/register", body)?).map_err(|_| Failure::lasting("The notification service sent a reply this app can't read."))
    }
}

fn relay_of(computer: &Computer) -> Result<Option<Relay>, Failure> {
    let version = computer.client().timed(TIMEOUT).get_coded("/api/v1/version").map_err(|(status, _)| match status {
        401 => signed_out(computer),
        _ => unreached(computer),
    })?;
    Ok(version["pushRelayUrl"].as_str().filter(|u| !u.is_empty()).map(Relay::new))
}

fn signed_out(computer: &Computer) -> Failure {
    Failure::lasting(format!("{} no longer accepts this phone. Pair it again.", computer.host_name))
}

fn saved(computer: &Computer, handset: &dyn Handset) -> Result<Option<Stored>, Failure> {
    let entry = handset.saved(&computer.host_id).map_err(Failure::lasting)?;
    Ok(entry.and_then(|text| serde_json::from_str(&text).ok()))
}

fn save(computer: &Computer, stored: &Stored, handset: &dyn Handset) -> Result<(), Failure> {
    let text = serde_json::to_string(stored).map_err(|_| Failure::lasting("This phone couldn't save its alert registration."))?;
    handset.save(&computer.host_id, &text).map_err(|why| Failure::lasting(format!("This phone couldn't save its alert registration: {why}.")))
}

fn hand_over(computer: &Computer, registration: &Registration) -> Result<(), Failure> {
    let body = json!({"installationId": registration.installation_id, "credential": registration.credential});
    computer.client().timed(TIMEOUT).put_json(TARGET, body).map(drop).map_err(|e| refused(computer, e))
}

fn now_ms() -> i64 {
    (time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64
}

pub fn set_up(computer: &Computer, token: &str, handset: &dyn Handset) -> Result<(), Failure> {
    let Some(relay) = relay_of(computer)? else {
        return Err(Failure::lasting(format!("{} isn't set up to send alerts to phones.", computer.host_name)));
    };
    let (pairing, environment) = (computer.pairing(), handset.environment());
    if let Some(mut kept) = saved(computer, handset)? {
        let same_pairing = kept.pairing.is_none_or(|p| p == pairing);
        let lasts = kept.registration.expires_at.is_some_and(|at| at > now_ms() + RENEW_WITHIN_MS);
        if same_pairing && lasts && kept.device_token == token && kept.environment == environment && kept.endpoint == computer.endpoint {
            match relay.check(&kept.registration) {
                Ok(()) => {
                    if kept.pairing.is_none() {
                        kept.pairing = Some(pairing);
                        save(computer, &kept, handset)?;
                    }
                    return hand_over(computer, &kept.registration);
                }
                Err(Told::Unknown) => {}
                Err(Told::No(failure)) => return Err(failure),
            }
        }
        // An earlier pairing the computer still holds keeps sending until its registration is gone.
        relay.revoke(&kept.registration)?;
    }
    let registration = relay.register(token, &computer.host_id, handset)?;
    let stored = Stored { registration, device_token: token.into(), environment, endpoint: computer.endpoint.clone(), pairing: Some(pairing) };
    if let Err(failure) = save(computer, &stored, handset) {
        let _ = relay.revoke(&stored.registration);
        return Err(failure);
    }
    hand_over(computer, &stored.registration)
}

pub fn tear_down(computer: &Computer, handset: &dyn Handset) -> Result<(), Failure> {
    if handset.saved(&computer.host_id).map_err(Failure::lasting)?.is_none() {
        return Ok(());
    }
    let relay = relay_of(computer)?;
    computer.client().timed(TIMEOUT).delete_json(TARGET, json!({})).map_err(|e| refused(computer, e))?;
    if let (Some(relay), Some(kept)) = (relay, saved(computer, handset)?) {
        relay.revoke(&kept.registration)?;
    }
    handset.clear(&computer.host_id).map_err(Failure::lasting)
}

// native/PushReceipts.swift writes these entries, so these field names can't change.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Receipt {
    host: String,
    push_id: String,
    received_at: f64,
    alerts: String,
}

impl Receipt {
    fn account(&self) -> String {
        format!("push-receipt:{}:{}", self.host, self.push_id)
    }

    fn row(&self, oldest: time::OffsetDateTime) -> Option<Value> {
        let at = crate::computers::since_2001(self.received_at).filter(|at| *at >= oldest)?.format(&Rfc3339).ok()?;
        Some(json!({"pushId": self.push_id, "receivedAt": at, "alerts": self.alerts}))
    }
}

pub fn send_receipts(computers: &[Computer], handset: &dyn Handset) {
    let Ok(kept) = handset.kept() else { return };
    let oldest = time::OffsetDateTime::now_utc() - RECEIPTS_LAST;
    let mut waiting: Vec<(Receipt, Value)> = Vec::new();
    for receipt in kept.iter().filter_map(|value| serde_json::from_slice::<Receipt>(value).ok()) {
        match receipt.row(oldest) {
            Some(row) => waiting.push((receipt, row)),
            None => handset.drop_receipt(&receipt.account()),
        }
    }
    for computer in computers {
        let own: Vec<&(Receipt, Value)> = waiting.iter().filter(|(r, _)| r.host == computer.host_id).collect();
        for batch in own.chunks(RECEIPT_BATCH) {
            let rows: Vec<&Value> = batch.iter().map(|(_, row)| row).collect();
            if computer.client().timed(TIMEOUT).post_json("/api/v1/device/push-receipts", json!({"receipts": rows})).is_ok() {
                batch.iter().for_each(|(r, _)| handset.drop_receipt(&r.account()));
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tap {
    pub host: String,
    pub session: String,
}

impl Tap {
    pub fn new(host: &str, session: &str) -> Tap {
        match session.split_once("::") {
            Some((host, own)) if !host.is_empty() && !own.is_empty() => Tap { host: host.into(), session: own.into() },
            _ => Tap { host: host.into(), session: session.into() },
        }
    }

    pub fn from(&self, at: &str) -> String {
        if self.host.eq_ignore_ascii_case(at) { self.session.clone() } else { format!("{}::{}", self.host, self.session) }
    }

    pub fn is(&self, other: &Tap) -> bool {
        self.host.eq_ignore_ascii_case(&other.host) && self.session == other.session
    }
}

#[cfg(test)]
#[path = "push_tests.rs"]
mod tests;
