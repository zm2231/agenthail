use std::collections::HashMap;
use std::sync::OnceLock;

use feed::notify::Route;
use feed::push::{Answer, Attestation, Handset, Permission};

use super::*;

pub static HANDSET: OnceLock<Hand> = OnceLock::new();

pub struct Hand {
    entries: Mutex<HashMap<String, String>>,
    receipt: Mutex<Option<Vec<u8>>>,
    off: AtomicBool,
    now: Mutex<Permission>,
    asked: Mutex<usize>,
    proving: AtomicBool,
    wait: Mutex<()>,
}

impl Handset for Hand {
    fn saved(&self, host: &str) -> Result<Option<String>, String> {
        Ok(self.entries.lock().unwrap().get(host).cloned())
    }
    fn save(&self, host: &str, entry: &str) -> Result<(), String> {
        self.entries.lock().unwrap().insert(host.into(), entry.into());
        Ok(())
    }
    fn clear(&self, host: &str) -> Result<(), String> {
        self.entries.lock().unwrap().remove(host);
        Ok(())
    }
    fn kept(&self) -> Result<Vec<Vec<u8>>, String> {
        Ok(self.receipt.lock().unwrap().iter().cloned().collect())
    }
    fn drop_receipt(&self, _: &str) {
        *self.receipt.lock().unwrap() = None;
    }
    fn attest(&self, _: &[u8]) -> Result<Attestation, String> {
        self.proving.store(true, Ordering::Release);
        let _wait = self.wait.lock().unwrap();
        Ok(Attestation { key: "key".into(), statement: vec![1] })
    }
    fn environment(&self) -> String {
        "sandbox".into()
    }
    fn turned_off(&self) -> bool {
        self.off.load(Ordering::Acquire)
    }
    fn set_turned_off(&self, off: bool) {
        self.off.store(off, Ordering::Release);
    }
    fn permission(&self, answer: Answer) {
        answer(*self.now.lock().unwrap());
    }
    fn ask(&self, answer: Answer) {
        *self.asked.lock().unwrap() += 1;
        let mut now = self.now.lock().unwrap();
        if *now == Permission::NotAsked {
            *now = Permission::Allowed;
        }
        answer(*now);
    }
    fn request_token(&self) {
        crate::alerts::token(Ok("ab12".into()));
    }
    fn open_settings(&self) {}
}

fn hand(now: Permission) -> &'static Hand {
    HANDSET.get_or_init(|| Hand { entries: Mutex::default(), receipt: Mutex::default(), off: false.into(), now: Mutex::new(now), asked: Mutex::new(0), proving: false.into(), wait: Mutex::default() })
}

fn asked(hand: &Hand) -> usize {
    *hand.asked.lock().unwrap()
}

fn registered(fake: &Fake) -> usize {
    fake.heard.lock().unwrap().iter().filter(|(path, body)| path == "/v1/register" && body["deviceToken"].is_string()).count()
}

fn checked(fake: &Fake) -> usize {
    fake.heard.lock().unwrap().iter().filter(|(path, _)| path == "/v1/register/check").count()
}

fn revoked(fake: &Fake) -> usize {
    fake.heard.lock().unwrap().iter().filter(|(path, body)| path == "/v1/register" && !body["deviceToken"].is_string()).count()
}

fn paired(fake: &Fake) -> Computer {
    computers::pair(&feed::computers::Invite::parse(&fake.link(), true).unwrap(), "Test phone").unwrap()
}

fn said() -> String {
    crate::alerts::shown().said
}

fn tapped(rt: &mut Runtime<App>, host: &str, route: Route) {
    let route = crate::alerts::arrive(&mut rt.state, Some(host), route);
    crate::notify::act(&mut rt.state, route, Instant::now(), &mut rune::Tx::default());
}

#[test]
fn a_new_pairing_asks_once_and_sets_up_alerts() {
    if !isolated("alerts::a_new_pairing_asks_once_and_sets_up_alerts") {
        return;
    }
    let hand = hand(Permission::NotAsked);
    let (desk, kept) = (Fake::start("desk"), Arc::default());
    let mut rt = phone(&kept);
    super::super::offered(&mut rt.state, &desk.link());
    super::super::accept(&mut rt.state);
    until(&mut rt, "alerts to be on", |_| said() == "On");
    assert_eq!((asked(hand), registered(&desk)), (1, 1));
    assert!(hand.saved("desk").unwrap().is_some());
}

#[test]
fn a_carried_over_pairing_is_never_asked_at_launch_only_from_settings() {
    if !isolated("alerts::a_carried_over_pairing_is_never_asked_at_launch_only_from_settings") {
        return;
    }
    let hand = hand(Permission::NotAsked);
    let desk = Fake::start("desk");
    let kept = Arc::new(Mutex::new(vec![paired(&desk)]));
    let mut rt = phone(&kept);
    until(&mut rt, "the switch to read Off", |rt| live(rt, "desk") && said() == "Off");
    crate::alerts::focused();
    until(&mut rt, "the switch to still read Off", |_| said() == "Off");
    assert_eq!((asked(hand), registered(&desk)), (0, 0));
    crate::alerts::turn(true);
    until(&mut rt, "alerts to be on", |_| said() == "On");
    assert_eq!((asked(hand), registered(&desk)), (1, 1));
    crate::alerts::turn(false);
    until(&mut rt, "the registration to be gone", |_| hand.saved("desk").unwrap().is_none());
    assert_eq!(said(), "Off");
    assert!(desk.heard.lock().unwrap().iter().any(|(path, _)| path == "/api/v1/device/push"));
}

#[test]
fn opening_the_app_sends_confirmations_that_were_kept() {
    if !isolated("alerts::opening_the_app_sends_confirmations_that_were_kept") {
        return;
    }
    let hand = hand(Permission::Denied);
    let desk = Fake::start("desk");
    let kept = Arc::new(Mutex::new(vec![paired(&desk)]));
    let mut rt = phone(&kept);
    until(&mut rt, "the computer to answer", |rt| live(rt, "desk"));
    let now = (time::OffsetDateTime::now_utc() - time::OffsetDateTime::UNIX_EPOCH).as_seconds_f64() - 978_307_200.0;
    *hand.receipt.lock().unwrap() = serde_json::to_vec(&serde_json::json!({"host": "desk", "pushId": "waiting1", "receivedAt": now, "alerts": "on"})).ok();
    crate::alerts::focused();
    until(&mut rt, "the confirmation to be sent", |_| hand.receipt.lock().unwrap().is_none());
    assert!(desk.heard.lock().unwrap().iter().any(|(path, body)| path == "/api/v1/device/push-receipts" && body["receipts"][0]["pushId"] == "waiting1"));
}

#[test]
fn alerts_turned_off_earlier_stay_off() {
    if !isolated("alerts::alerts_turned_off_earlier_stay_off") {
        return;
    }
    let hand = hand(Permission::Allowed);
    hand.set_turned_off(true);
    let desk = Fake::start("desk");
    let kept = Arc::new(Mutex::new(vec![paired(&desk)]));
    let mut rt = phone(&kept);
    until(&mut rt, "the chat list", |rt| live(rt, "desk") && said() == "Off");
    crate::alerts::paired();
    until(&mut rt, "the switch to stay off", |_| said() == "Off");
    assert_eq!((asked(hand), registered(&desk)), (0, 0));
}

#[test]
fn a_tap_switches_to_a_sleeping_computer_and_opens_the_chat_there() {
    if !isolated("alerts::a_tap_switches_to_a_sleeping_computer_and_opens_the_chat_there") {
        return;
    }
    hand(Permission::Allowed);
    let (desk, attic) = (Fake::start("desk"), Fake::start("attic"));
    let kept = Arc::new(Mutex::new(vec![paired(&desk), paired(&attic)]));
    let mut rt = phone(&kept);
    super::super::switch::to(&mut rt.state, "desk");
    until(&mut rt, "the desk", |rt| live(rt, "desk"));
    attic.up.store(false, Ordering::Release);
    tapped(&mut rt, "attic", Route::Open(Some("s9".into())));
    assert_eq!((at(&rt).as_deref(), rt.state.selected()), (Some("attic"), Some("s9")));
    until(&mut rt, "the computer to read as away", |rt| rt.state.pair.down_since.is_some());
    assert_eq!(rt.state.selected(), Some("s9"));
    assert!(crate::alerts::is_on_screen("ATTIC", "s9") && !crate::alerts::is_on_screen("desk", "s9"));
}

#[test]
fn a_tap_stays_on_this_computer_when_it_lists_the_chat() {
    if !isolated("alerts::a_tap_stays_on_this_computer_when_it_lists_the_chat") {
        return;
    }
    hand(Permission::Allowed);
    let (desk, attic) = (Fake::start("desk"), Fake::start("attic"));
    desk.sessions.lock().unwrap().push(chat("attic::s9", "Upstairs"));
    let kept = Arc::new(Mutex::new(vec![paired(&desk), paired(&attic)]));
    let mut rt = phone(&kept);
    super::super::switch::to(&mut rt.state, "desk");
    until(&mut rt, "the desk to list the chat", |rt| live(rt, "desk") && rt.state.ov.d.session("attic::s9").is_some());
    tapped(&mut rt, "attic", Route::Open(Some("s9".into())));
    assert_eq!((at(&rt).as_deref(), rt.state.selected()), (Some("desk"), Some("attic::s9")));
    assert!(crate::alerts::arrive(&mut rt.state, None, Route::Answer { session: "s1".into(), request: "r".into(), choice: "allow".into(), text: None }) == Route::Open(Some("s1".into())), "nor one that names no computer");
    assert!(crate::alerts::arrive(&mut rt.state, Some("desk"), Route::Reply { session: "s1".into(), text: "no".into() }) == Route::Open(Some("s1".into())), "an alert never sends an answer");
}

#[test]
fn a_tapped_question_opens_its_chat_and_shows_once_it_is_known() {
    if !isolated("alerts::a_tapped_question_opens_its_chat_and_shows_once_it_is_known") {
        return;
    }
    hand(Permission::Allowed);
    let desk = Fake::start("desk");
    desk.sessions.lock().unwrap().push(chat("s1", "Printer"));
    let question = |id: &str| json!({"id": id, "kind": "question", "title": id});
    desk.requests.lock().unwrap().push(question("r1"));
    let kept = Arc::new(Mutex::new(vec![paired(&desk)]));
    let mut rt = phone(&kept);
    until(&mut rt, "the desk", |rt| live(rt, "desk"));
    tapped(&mut rt, "desk", Route::Question { session: "s1".into(), request: "answered".into() });
    assert_eq!(rt.state.selected(), Some("s1"));
    until(&mut rt, "the chat's open questions", |rt| rt.state.requests.contains_key("s1"));
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.ov.inspector.is_open(), "an answered question leaves just its chat");
    rt.state.requests.clear();
    tapped(&mut rt, "desk", Route::Question { session: "s1".into(), request: "r2".into() });
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.ov.inspector.is_open(), "its question isn't known yet");
    desk.requests.lock().unwrap().push(question("r2"));
    crate::fetch_requests(&mut rt.state, "s1");
    until(&mut rt, "the question", |rt| rt.state.ov.inspector.is_open());
    let x = feed::catalog::Session { id: "s1".into(), ..Default::default() };
    assert_eq!(crate::ui::waiting::open_request(&rt.state, &x).map(|r| r.id.as_str()), Some("r2"));
}

#[test]
fn pairing_again_while_alerts_are_being_set_up_leaves_one_registration() {
    if !isolated("alerts::pairing_again_while_alerts_are_being_set_up_leaves_one_registration") {
        return;
    }
    let hand = hand(Permission::Allowed);
    let desk = Fake::start("desk");
    let held = hand.wait.lock().unwrap();
    let kept = Arc::new(Mutex::new(vec![paired(&desk)]));
    let mut rt = phone(&kept);
    until(&mut rt, "the first set up to be under way", |_| hand.proving.load(Ordering::Acquire));
    computers::with(|b| b.drop("desk"));
    crate::alerts::computers_changed();
    std::thread::sleep(Duration::from_millis(5));
    let again = paired(&desk);
    computers::with(|b| b.put(again.clone()));
    crate::alerts::computers_changed();
    assert_eq!(registered(&desk), 0);
    drop(held);
    until(&mut rt, "alerts to be on", |_| said() == "On");
    assert_eq!((registered(&desk), revoked(&desk)), (2, 1), "the first registration is removed before the second is made");
    let entry: Value = serde_json::from_str(&hand.saved("desk").unwrap().unwrap()).unwrap();
    assert_eq!(entry["pairing"], again.pairing());
}

#[test]
fn a_registration_is_checked_again_when_the_app_comes_back_later() {
    if !isolated("alerts::a_registration_is_checked_again_when_the_app_comes_back_later") {
        return;
    }
    hand(Permission::Allowed);
    let desk = Fake::start("desk");
    let kept = Arc::new(Mutex::new(vec![paired(&desk)]));
    let mut rt = phone(&kept);
    until(&mut rt, "alerts to be on", |_| said() == "On");
    crate::alerts::focused();
    rt.frame(1.0 / 60.0);
    assert_eq!(checked(&desk), 0, "a quick look away and back asks nothing");
    crate::alerts::age(Duration::from_secs(2 * 60 * 60));
    crate::alerts::focused();
    assert_eq!(said(), "On", "the switch doesn't flicker while it checks");
    until(&mut rt, "the check", |_| checked(&desk) == 1);
}
