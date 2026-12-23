use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::*;

#[derive(Default)]
struct World {
    live: BTreeMap<String, Value>,
    made: usize,
    targets: BTreeMap<String, String>,
    calls: Vec<String>,
    receipts: Vec<(String, Value)>,
    fail: BTreeMap<String, u16>,
    base: String,
}

struct Stand(Arc<Mutex<World>>);

impl Stand {
    fn start() -> Stand {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let world = Arc::new(Mutex::new(World { base: format!("http://{}", listener.local_addr().unwrap()), ..World::default() }));
        let serving = world.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap_or_default();
                let (mut length, mut token) = (0, String::new());
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                        break;
                    }
                    let (name, value) = header.split_once(':').unwrap_or_default();
                    match name.to_ascii_lowercase().as_str() {
                        "content-length" => length = value.trim().parse().unwrap(),
                        "authorization" => token = value.trim().trim_start_matches("Bearer ").to_string(),
                        _ => {}
                    }
                }
                let mut raw = vec![0; length];
                let _ = reader.read_exact(&mut raw);
                let mut parts = line.split_whitespace();
                let call = format!("{} {}", parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
                let (status, reply) = serving.lock().unwrap().reply(&call, &serde_json::from_slice(&raw).unwrap_or(Value::Null), &token);
                let reply = reply.to_string();
                let _ = write!(stream, "HTTP/1.1 {status} X\r\nRetry-After: 7\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
            }
        });
        Stand(world)
    }

    fn computer(&self, token: &str, paired_at: f64) -> Computer {
        serde_json::from_value(json!({"hostID": "h-a", "hostName": "Studio", "endpoint": self.0.lock().unwrap().base, "token": token, "pairedAt": paired_at})).unwrap()
    }

    fn world<T>(&self, f: impl FnOnce(&mut World) -> T) -> T {
        f(&mut self.0.lock().unwrap())
    }

    fn alerts_per_event(&self) -> usize {
        self.world(|w| w.targets.values().filter(|id| w.live.contains_key(*id)).count())
    }
}

impl World {
    fn known(&self, body: &Value) -> Option<String> {
        let id = body["installationId"].as_str()?;
        (body["credential"] == format!("cred-{id}") && self.live.contains_key(id)).then(|| id.to_string())
    }

    fn reply(&mut self, call: &str, body: &Value, token: &str) -> (u16, Value) {
        self.calls.push(call.to_string());
        if let Some(status) = self.fail.get(call) {
            return (*status, json!({"error": "no"}));
        }
        match call {
            "GET /api/v1/version" => (200, json!({"pushRelayUrl": self.base})),
            "POST /v1/attest/challenge" => (200, json!({"challengeId": "c1", "challenge": "-_8", "expiresAt": 1})),
            "POST /v1/register" => {
                assert_eq!((&body["challengeId"], &body["keyId"], &body["attestation"], &body["tag"]), (&json!("c1"), &json!("key"), &json!("+/8="), &json!("h-a")));
                self.made += 1;
                let id = format!("i{}", self.made);
                self.live.insert(id.clone(), body.clone());
                (201, json!({"installationId": id, "credential": format!("cred-{id}"), "expiresAt": now_ms() + 90 * 24 * 60 * 60 * 1000}))
            }
            "POST /v1/register/check" => self.known(body).map_or((401, json!({"error": "unauthorized"})), |_| (200, json!({"ok": true}))),
            "DELETE /v1/register" => match self.known(body) {
                Some(id) => {
                    self.live.remove(&id);
                    (200, json!({"ok": true}))
                }
                None => (401, json!({"error": "unauthorized"})),
            },
            "PUT /api/v1/device/push" => {
                self.targets.insert(token.into(), body["installationId"].as_str().unwrap().into());
                (200, json!({"ok": true}))
            }
            "DELETE /api/v1/device/push" => {
                self.targets.remove(token);
                (200, json!({"ok": true}))
            }
            "POST /api/v1/device/push-receipts" => {
                let rows = body["receipts"].as_array().unwrap();
                let read = |row: &Value| time::OffsetDateTime::parse(row["receivedAt"].as_str().unwrap_or_default(), &Rfc3339).is_ok();
                if rows.len() > 50 || !rows.iter().all(read) {
                    return (400, json!({"error": {"code": "invalid_request", "message": "The push receipts are invalid."}}));
                }
                let known = |row: &&Value| row["pushId"].as_str().is_some_and(|id| (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase()));
                self.receipts.push((token.into(), rows.iter().filter(known).cloned().collect()));
                (200, json!({"recorded": 1}))
            }
            other => panic!("unexpected {other}"),
        }
    }
}

#[derive(Default)]
struct Hand {
    entry: Mutex<Option<String>>,
    kept: Mutex<BTreeMap<String, Vec<u8>>>,
    arrives: Mutex<Option<(String, Vec<u8>)>>,
    together: Option<std::sync::Barrier>,
    unreadable: bool,
    unwritable: bool,
}

impl Handset for Hand {
    fn saved(&self, _: &str) -> Result<Option<String>, String> {
        if self.unreadable { Err("locked".into()) } else { Ok(self.entry.lock().unwrap().clone()) }
    }
    fn save(&self, host: &str, entry: &str) -> Result<(), String> {
        assert_eq!(host, "h-a");
        if self.unwritable {
            return Err("full".into());
        }
        *self.entry.lock().unwrap() = Some(entry.into());
        Ok(())
    }
    fn clear(&self, _: &str) -> Result<(), String> {
        *self.entry.lock().unwrap() = None;
        Ok(())
    }
    fn kept(&self) -> Result<Vec<Vec<u8>>, String> {
        let read = self.kept.lock().unwrap().values().cloned().collect();
        self.together.iter().for_each(|both| drop(both.wait()));
        self.kept.lock().unwrap().extend(self.arrives.lock().unwrap().take());
        Ok(read)
    }
    fn drop_receipt(&self, account: &str) {
        self.kept.lock().unwrap().remove(account);
    }
    fn attest(&self, challenge: &[u8]) -> Result<Attestation, String> {
        Ok(Attestation { key: "key".into(), statement: challenge.to_vec() })
    }
    fn environment(&self) -> String {
        "production".into()
    }
    fn turned_off(&self) -> bool {
        false
    }
    fn set_turned_off(&self, _: bool) {}
    fn permission(&self, answer: Answer) {
        answer(Permission::Allowed);
    }
    fn ask(&self, answer: Answer) {
        answer(Permission::Allowed);
    }
    fn request_token(&self) {}
    fn open_settings(&self) {}
}

fn swift_entry(stand: &Stand, id: &str, expires: i64) -> String {
    let base = stand.world(|w| {
        w.live.insert(id.into(), Value::Null);
        w.base.clone()
    });
    json!({"registration": {"installationId": id, "credential": format!("cred-{id}"), "expiresAt": expires}, "deviceToken": "aa", "environment": "production", "endpoint": base}).to_string()
}

#[test]
fn a_registration_the_earlier_app_saved_is_checked_and_reused() {
    let stand = Stand::start();
    let hand = Hand { entry: Mutex::new(Some(swift_entry(&stand, "old", now_ms() + 2 * RENEW_WITHIN_MS))), ..Hand::default() };
    set_up(&stand.computer("t1", 5.0), "aa", &hand).unwrap();
    assert_eq!(stand.world(|w| (w.made, w.targets["t1"].clone())), (0, "old".into()));
    let kept: Value = serde_json::from_str(hand.entry.lock().unwrap().as_ref().unwrap()).unwrap();
    for field in ["registration", "deviceToken", "environment", "endpoint"] {
        assert!(!kept[field].is_null(), "the earlier app needs {field} to go back to this registration");
    }
}

#[test]
fn registering_again_leaves_one_registration_however_it_comes_about() {
    let stand = Stand::start();
    let hand = Hand::default();
    let first = stand.computer("t1", 5.0);
    set_up(&first, "aa", &hand).unwrap();
    set_up(&first, "aa", &hand).unwrap();
    assert_eq!(stand.world(|w| (w.made, w.live.len())), (1, 1), "opening the app again reuses it");
    set_up(&first, "bb", &hand).unwrap();
    assert_eq!(stand.world(|w| (w.made, w.live.len())), (2, 1), "Apple gave the phone a new address");
    set_up(&stand.computer("t2", 9.0), "bb", &hand).unwrap();
    assert_eq!(stand.world(|w| w.targets.len()), 2, "the computer still holds the earlier pairing");
    assert_eq!((stand.world(|w| w.live.len()), stand.alerts_per_event()), (1, 1), "pairing again never doubles an alert");
}

#[test]
fn a_registration_that_cant_be_removed_yet_is_not_joined_by_a_second() {
    let stand = Stand::start();
    let hand = Hand::default();
    set_up(&stand.computer("t1", 5.0), "aa", &hand).unwrap();
    stand.world(|w| w.fail.insert("DELETE /v1/register".into(), 503));
    let failure = set_up(&stand.computer("t2", 9.0), "aa", &hand).unwrap_err();
    assert_eq!((failure.passing, failure.retry_in(1)), (true, Some(Duration::from_secs(7))));
    assert_eq!((stand.world(|w| w.made), stand.alerts_per_event()), (1, 1));
    stand.world(|w| w.fail.clear());
    set_up(&stand.computer("t2", 9.0), "aa", &hand).unwrap();
    assert_eq!((stand.world(|w| w.live.len()), stand.alerts_per_event()), (1, 1));
}

#[test]
fn an_expiring_or_forgotten_registration_is_replaced() {
    let stand = Stand::start();
    let hand = Hand { entry: Mutex::new(Some(swift_entry(&stand, "old", now_ms() + RENEW_WITHIN_MS / 2))), ..Hand::default() };
    let computer = stand.computer("t1", 5.0);
    set_up(&computer, "aa", &hand).unwrap();
    assert_eq!(stand.world(|w| (w.made, w.live.len())), (1, 1));
    stand.world(|w| w.live.clear());
    set_up(&computer, "aa", &hand).unwrap();
    assert_eq!(stand.world(|w| (w.made, w.live.len())), (2, 1));
}

#[test]
fn a_locked_or_full_keychain_leaves_no_stray_registration() {
    let stand = Stand::start();
    let computer = stand.computer("t1", 5.0);
    assert!(!set_up(&computer, "aa", &Hand { unreadable: true, ..Hand::default() }).unwrap_err().passing);
    assert_eq!(stand.world(|w| w.made), 0, "an entry that can't be read may still be live");
    assert!(set_up(&computer, "aa", &Hand { unwritable: true, ..Hand::default() }).unwrap_err().message.contains("couldn't save"));
    assert_eq!(stand.world(|w| (w.made, w.live.len(), w.targets.len())), (1, 0, 0));
}

#[test]
fn turning_off_stops_the_computer_and_the_service() {
    let stand = Stand::start();
    let hand = Hand::default();
    let computer = stand.computer("t1", 5.0);
    set_up(&computer, "aa", &hand).unwrap();
    stand.world(|w| w.fail.insert("DELETE /api/v1/device/push".into(), 503));
    assert!(tear_down(&computer, &hand).is_err() && hand.entry.lock().unwrap().is_some(), "what couldn't be turned off is still remembered");
    stand.world(|w| w.fail = [("DELETE /v1/register".to_string(), 503)].into());
    assert!(tear_down(&computer, &hand).unwrap_err().passing && hand.entry.lock().unwrap().is_some(), "the service can still be told later");
    stand.world(|w| w.fail.clear());
    tear_down(&computer, &hand).unwrap();
    assert!(hand.entry.lock().unwrap().is_none());
    assert_eq!(stand.world(|w| (w.live.len(), w.targets.len())), (0, 0));
}

#[test]
fn only_passing_failures_are_tried_again_and_only_three_times() {
    let stand = Stand::start();
    stand.world(|w| w.fail.insert("POST /v1/register".into(), 403));
    let refused = set_up(&stand.computer("t1", 5.0), "aa", &Hand::default()).unwrap_err();
    assert_eq!((refused.retry_in(1), refused.message.as_str()), (None, "The notification service refused: no."));
    let away = Failure::passing("x");
    assert_eq!([0, 1, 2, 3, 4].map(|n| away.retry_in(n).map(|d| d.as_secs())), [None, Some(5), Some(20), Some(60), None]);
    assert_eq!(Failure { wait: Some(Duration::from_secs(900)), ..away }.retry_in(1), Some(Duration::from_secs(60)));
}

#[test]
fn confirmations_that_could_not_be_sent_go_out_once_the_computer_answers() {
    let stand = Stand::start();
    let hand = Hand::default();
    let computer = stand.computer("t1", 5.0);
    let now = now_ms() as f64 / 1000.0 - 978_307_200.0;
    let keep = |host: &str, id: &str, at: f64| {
        let entry = json!({"host": host, "pushId": id, "receivedAt": at, "alerts": "on"}).to_string().into_bytes();
        hand.kept.lock().unwrap().insert(format!("push-receipt:{host}:{id}"), entry);
    };
    keep("h-a", "waiting1", now - 60.0);
    keep("h-a", "ancient1", now - 8.0 * 24.0 * 60.0 * 60.0);
    keep("h-b", "another1", now);
    hand.kept.lock().unwrap().insert("host:h-a".into(), serde_json::to_vec(&computer).unwrap());
    let left = || hand.kept.lock().unwrap().keys().cloned().collect::<Vec<_>>();

    stand.world(|w| w.fail.insert("POST /api/v1/device/push-receipts".into(), 503));
    send_receipts(std::slice::from_ref(&computer), &hand);
    assert_eq!(left(), ["host:h-a", "push-receipt:h-a:waiting1", "push-receipt:h-b:another1"], "an old one is dropped, the rest wait");

    stand.world(|w| w.fail.clear());
    send_receipts(std::slice::from_ref(&computer), &hand);
    assert_eq!(left(), ["host:h-a", "push-receipt:h-b:another1"]);
    let (token, sent) = stand.world(|w| w.receipts.pop().unwrap());
    assert_eq!((token.as_str(), sent.as_array().unwrap().len(), &sent[0]["pushId"], &sent[0]["alerts"]), ("t1", 1, &json!("waiting1"), &json!("on")));
    let at = time::OffsetDateTime::parse(sent[0]["receivedAt"].as_str().unwrap(), &Rfc3339).unwrap();
    assert!((at - time::OffsetDateTime::now_utc() + Duration::from_secs(60)).abs() < Duration::from_secs(5), "{at}");

    send_receipts(&[computer], &hand);
    assert!(stand.world(|w| w.receipts.is_empty()), "nothing left means nothing is asked");
}

#[test]
fn many_confirmations_go_in_batches_and_only_what_was_taken_is_removed() {
    let stand = Stand::start();
    let hand = Hand::default();
    let computer = stand.computer("t1", 5.0);
    let now = now_ms() as f64 / 1000.0 - 978_307_200.0;
    let entry = |id: &str, at: f64| (format!("push-receipt:h-a:{id}"), json!({"host": "h-a", "pushId": id, "receivedAt": at, "alerts": "on"}).to_string().into_bytes());
    hand.kept.lock().unwrap().extend((0..60).map(|n| entry(&format!("waiting{n:02}"), now)));
    hand.kept.lock().unwrap().extend([entry("REFUSED1", now), entry("faraway1", 3.0e11), entry("faraway2", 1.0e300), ("push-receipt:h-a:broken01".into(), b"{".to_vec())]);
    *hand.arrives.lock().unwrap() = Some(entry("justnow1", now));

    send_receipts(std::slice::from_ref(&computer), &hand);
    let sent: Vec<usize> = stand.world(|w| w.receipts.drain(..).map(|(_, rows)| rows.as_array().unwrap().len()).collect());
    assert_eq!(sent, [49, 11], "neither a time that can't be written nor an id the computer refuses holds the others back");
    let left: Vec<String> = hand.kept.lock().unwrap().keys().cloned().collect();
    assert_eq!(left, ["push-receipt:h-a:broken01", "push-receipt:h-a:justnow1"], "one that arrived meanwhile waits for the next time");
}

#[test]
fn two_sends_at_once_leave_nothing_behind_and_keep_what_arrived_meanwhile() {
    let stand = Stand::start();
    let hand = Hand { together: Some(std::sync::Barrier::new(2)), ..Hand::default() };
    let computer = stand.computer("t1", 5.0);
    let now = now_ms() as f64 / 1000.0 - 978_307_200.0;
    let entry = |id: &str| (format!("push-receipt:h-a:{id}"), json!({"host": "h-a", "pushId": id, "receivedAt": now, "alerts": "on"}).to_string().into_bytes());
    hand.kept.lock().unwrap().extend([entry("waiting1")]);
    *hand.arrives.lock().unwrap() = Some(entry("justnow1"));
    std::thread::scope(|s| {
        s.spawn(|| send_receipts(std::slice::from_ref(&computer), &hand));
        s.spawn(|| send_receipts(std::slice::from_ref(&computer), &hand));
    });
    let sent: Vec<Value> = stand.world(|w| w.receipts.drain(..).map(|(_, rows)| rows[0]["pushId"].clone()).collect());
    assert_eq!(sent, [json!("waiting1"), json!("waiting1")], "both read it before either sent it, and the computer takes a repeat");
    assert_eq!(hand.kept.lock().unwrap().keys().collect::<Vec<_>>(), ["push-receipt:h-a:justnow1"]);
}

#[test]
fn an_alert_names_its_chat_from_any_computer() {
    let tap = Tap::new("h-b", "s1");
    assert_eq!((tap.from("h-b"), tap.from("H-B"), tap.from("h-a")), ("s1".into(), "s1".into(), "h-b::s1".into()));
    assert!(tap.is(&Tap::new("h-a", "h-b::s1")) && !tap.is(&Tap::new("h-a", "s1")));
}
