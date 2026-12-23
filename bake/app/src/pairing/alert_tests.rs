use std::collections::HashMap;
use std::sync::OnceLock;

use feed::notify::Route;
use feed::push::{Answer, Attestation, Handset, Permission};

use super::*;

pub static HANDSET: OnceLock<Hand> = OnceLock::new();

pub struct Hand {
    entries: Mutex<HashMap<String, String>>,
    off: AtomicBool,
    now: Mutex<Permission>,
    asked: Mutex<usize>,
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
    fn attest(&self, _: &[u8]) -> Result<Attestation, String> {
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
    HANDSET.get_or_init(|| Hand { entries: Mutex::default(), off: false.into(), now: Mutex::new(now), asked: Mutex::new(0) })
}

fn asked(hand: &Hand) -> usize {
    *hand.asked.lock().unwrap()
}

fn registered(fake: &Fake) -> usize {
    fake.heard.lock().unwrap().iter().filter(|(path, body)| path == "/v1/register" && body["deviceToken"].is_string()).count()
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
    until(&mut rt, "the desk", |rt| live(rt, "desk"));
    tapped(&mut rt, "attic", Route::Open(Some("s9".into())));
    assert_eq!((at(&rt).as_deref(), rt.state.selected()), (Some("desk"), Some("attic::s9")));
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
    desk.requests.lock().unwrap().extend(["r1", "r2"].map(|id| json!({"id": id, "kind": "question", "title": id})));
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
    rt.state.requests.insert("s1".into(), ["r1", "r2"].map(|id| serde_json::from_value(json!({"id": id, "kind": "question", "title": id})).unwrap()).to_vec());
    until(&mut rt, "the question", |rt| rt.state.ov.inspector.is_open());
    let x = feed::catalog::Session { id: "s1".into(), ..Default::default() };
    assert_eq!(crate::ui::waiting::open_request(&rt.state, &x).map(|r| r.id.as_str()), Some("r2"));
}
