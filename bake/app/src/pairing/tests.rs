use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use feed::computers::{self, Computer, Keep};
use feed::platform::{Convert, Picked, Platform, SignInReturn};
use rune::{AppSpec, Env, Runtime};
use serde_json::{Value, json};

use crate::App;

const SECRET: &str = "0123456789abcdefghijklmn";

#[derive(Default)]
struct Kept(Arc<Mutex<Vec<Computer>>>);

impl Keep for Kept {
    fn all(&self) -> Result<Vec<Computer>, String> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn put(&self, computer: &Computer) -> Result<(), String> {
        let mut all = self.0.lock().unwrap();
        all.retain(|c| c.host_id != computer.host_id);
        all.push(computer.clone());
        Ok(())
    }

    fn remove(&self, host_id: &str) -> Result<(), String> {
        self.0.lock().unwrap().retain(|c| c.host_id != host_id);
        Ok(())
    }
}

#[path = "alert_tests.rs"]
mod alerts;

struct Phone(Kept);

impl Platform for Phone {
    fn read_picked(&self, path: &Path, most: u64) -> Result<Vec<u8>, Picked> {
        feed::platform::read_file(path, most)
    }
    fn convert_image(&self, _: &Path, _: Convert) -> Result<Vec<u8>, String> {
        Err("no".into())
    }
    fn device_class(&self) -> &'static str {
        "phone"
    }
    fn device_name(&self) -> String {
        "Test phone".into()
    }
    fn local_socket(&self) -> Option<PathBuf> {
        None
    }
    fn restart_daemon(&self) -> Result<(), feed::connect::Problem> {
        Err(feed::connect::Problem::StartFailed("no".into()))
    }
    fn sign_in_return(&self) -> Result<Box<dyn SignInReturn>, String> {
        Err("no".into())
    }
    fn keep(&self) -> Option<&dyn Keep> {
        Some(&self.0)
    }
    fn handset(&self) -> Option<&dyn feed::push::Handset> {
        alerts::HANDSET.get().map(|h| h as _)
    }
}

struct Fake {
    id: &'static str,
    base: String,
    up: AtomicBool,
    revoked: AtomicBool,
    blocked: AtomicBool,
    dies_on_send: AtomicBool,
    sessions: Mutex<Vec<Value>>,
    requests: Mutex<Vec<Value>>,
    others: Mutex<Vec<Arc<Fake>>>,
    heard: Mutex<Vec<(String, Value)>>,
}

impl Fake {
    fn start(id: &'static str) -> Arc<Fake> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fake = Arc::new(Fake { id, base, up: true.into(), revoked: false.into(), blocked: false.into(), dies_on_send: false.into(), sessions: Mutex::default(), requests: Mutex::default(), others: Mutex::default(), heard: Mutex::default() });
        let serving = fake.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let fake = serving.clone();
                std::thread::spawn(move || fake.answer(stream));
            }
        });
        fake
    }

    fn answer(&self, mut stream: std::net::TcpStream) {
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
        if !self.up.load(Ordering::Acquire) {
            return;
        }
        let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
        let body: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        self.heard.lock().unwrap().push((path.clone(), body.clone()));
        if self.dies_on_send.load(Ordering::Acquire) && body["action"] == "send" {
            self.up.store(false, Ordering::Release);
            return;
        }
        let (status, reply) = self.reply(&path, &body, &token);
        let reply = reply.to_string();
        let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
    }

    fn reply(&self, path: &str, body: &Value, token: &str) -> (u16, Value) {
        let others = self.others.lock().unwrap();
        if self.blocked.load(Ordering::Acquire) {
            return (403, json!({"error": {"code": "forbidden", "message": "blocked"}}));
        }
        if path == "/api/v1/pair" {
            return if body["secret"] == SECRET { (201, json!({"token": format!("token-{}", self.id), "host": {"id": self.id, "name": self.id}})) } else { (401, json!({"error": {"code": "pairing_invalid"}})) };
        }
        match path {
            "/v1/attest/challenge" => return (200, json!({"challengeId": "c", "challenge": "AAAA"})),
            "/v1/register" if body["deviceToken"].is_string() => return (200, json!({"installationId": "i", "credential": "k", "expiresAt": 4_000_000_000_000_i64})),
            "/v1/register" | "/v1/register/check" => return (200, json!({})),
            _ => {}
        }
        if self.revoked.load(Ordering::Acquire) || token != format!("token-{}", self.id) {
            return (401, json!({"error": {"code": "unauthorized", "message": "A valid Agenthail device token is required."}}));
        }
        match path.split('?').next().unwrap_or_default() {
            "/api/v1/snapshot" => (200, json!({"updatedAt": "2026-12-22T10:00:00Z", "hostEpoch": self.id, "catalogSeq": 1, "sessions": *self.sessions.lock().unwrap()})),
            "/api/v1/network" => {
                let members: Vec<Value> = others.iter().map(|f| json!({"subject": f.id, "kind": "host", "name": f.id, "state": "member"})).collect();
                (200, json!({"self": self.id, "members": members}))
            }
            "/api/v1/network/introduce" => match others.iter().find(|f| body["host"] == f.id && f.up.load(Ordering::Acquire)) {
                Some(f) if f.revoked.load(Ordering::Acquire) => (502, json!({"error": {"code": "introduction_failed", "message": "This device was removed from the network."}})),
                Some(f) => (200, json!({"pairingUrl": f.link()})),
                None => (503, json!({"error": {"code": "host_unreachable", "message": "asleep"}})),
            },
            "/api/v1/version" => (200, json!({"pushRelayUrl": self.base})),
            "/api/v1/requests" => (200, json!({"requests": *self.requests.lock().unwrap()})),
            "/api/v1/hosts" => (200, json!({"hosts": others.iter().map(|f| json!({"id": f.id, "name": f.id, "state": if f.up.load(Ordering::Acquire) { "connected" } else { "unreachable" }})).collect::<Vec<_>>()})),
            "/api/v1/extensions" if path.contains("host=") => (502, json!({"error": {"code": "not_relayed", "message": "pages aren't passed on"}})),
            "/api/v1/extensions" => (200, json!({"host": "running", "extensions": [{"id": format!("notes-{}", self.id), "label": format!("Notes on {}", self.id), "state": "loaded", "page": {"port": 4400, "entry": "/", "published": true}}]})),
            "/api/v1/web-session" => (200, json!({"name": "s", "value": self.id, "expiresAt": "2099-01-01T00:00:00Z"})),
            _ => (200, json!({})),
        }
    }

    fn link(&self) -> String {
        format!("agenthail://pair?endpoint={}&secret={SECRET}&host={}&name={}", self.base.replace(':', "%3A").replace('/', "%2F"), self.id, self.id)
    }

    fn sent(&self) -> Vec<Value> {
        self.heard.lock().unwrap().iter().filter(|(path, _)| path.contains("/send") || path.contains("/actions")).map(|(_, body)| body.clone()).collect()
    }
}

fn isolated(test: &str) -> bool {
    if std::env::var_os("AGENTHAIL_PAIRING_CHILD").is_some() {
        return true;
    }
    let home = std::env::temp_dir().join(format!("agenthail-pairing-{}-{test}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([&format!("pairing::tests::{test}"), "--exact", "--nocapture", "--test-threads=1"])
        .env("AGENTHAIL_PAIRING_CHILD", "1")
        .env("HOME", &home)
        .env("CFFIXED_USER_HOME", &home)
        .env_remove("AGENTHAIL_API_URL")
        .env_remove("AGENTHAIL_API_TOKEN")
        .env_remove("AGENTHAIL_FIXTURES")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&home);
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && said.contains("1 passed"), "{said}");
    false
}

fn phone(kept: &Arc<Mutex<Vec<Computer>>>) -> Runtime<App> {
    agenthail_ui::form::follow_width();
    let _ = feed::platform::install(Box::new(Phone(Kept(kept.clone()))));
    computers::open(kept.lock().unwrap().clone(), crate::over::layout::computer().as_deref());
    let spec = AppSpec::<App> { poll: Some(crate::poll), fonts: rune_theme_opencode::FONTS, families: rune_theme_opencode::FAMILIES, ..AppSpec::new("Agenthail", (402.0, 874.0), crate::init, crate::ui::view) };
    rune::App::new(spec).headless_runtime((402.0, 874.0), Env { system_dark: true, scale: 1.0 })
}

fn shown(rt: &Runtime<App>) -> String {
    rt.elements().into_iter().filter_map(|e| e.text).collect::<Vec<_>>().join("\n")
}

fn until(rt: &mut Runtime<App>, what: &str, ready: impl Fn(&Runtime<App>) -> bool) {
    let started = Instant::now();
    loop {
        rt.frame(1.0 / 60.0);
        if ready(rt) {
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(30), "waited for {what}; at {:?} standing {:?} down {:?} checking {} checked {:?}; showing:\n{}", rt.state.pair.at, rt.state.pair.standing, rt.state.pair.down_since.map(|t| t.elapsed()), rt.state.pair.checking, rt.state.pair.checked.map(|t| t.elapsed()), shown(rt));
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key} in:\n{}", shown(rt)));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
}

fn chat(id: &str, title: &str) -> Value {
    json!({"id": id, "title": title, "surface": "claude", "status": "idle", "updatedAt": "2026-12-22T10:00:00Z"})
}

fn at(rt: &Runtime<App>) -> Option<String> {
    rt.state.pair.at.clone()
}

fn live(rt: &Runtime<App>, on: &str) -> bool {
    at(rt).as_deref() == Some(on) && rt.state.snapshots > 0
}

#[test]
fn one_pairing_joins_every_computer_and_a_lost_one_hands_over_without_mixing_up_chats() {
    if !isolated("one_pairing_joins_every_computer_and_a_lost_one_hands_over_without_mixing_up_chats") {
        return;
    }
    let (a, b, c) = (Fake::start("h-a"), Fake::start("h-b"), Fake::start("h-c"));
    *a.others.lock().unwrap() = vec![b.clone(), c.clone()];
    *b.others.lock().unwrap() = vec![a.clone(), c.clone()];
    *a.sessions.lock().unwrap() = vec![chat("s1", "Check the release notes")];
    *b.sessions.lock().unwrap() = vec![chat("s1", "Check the release notes")];
    c.up.store(false, Ordering::Release);
    let kept = Arc::new(Mutex::new(Vec::new()));
    let mut rt = phone(&kept);
    until(&mut rt, "the pairing page", |rt| shown(rt).contains("Connect to your computer"));
    rt.update(|s, _| crate::ui::attach::setup(s, Arc::new(|| {})));
    rt.frame(1.0 / 60.0);
    assert!(rt.find("pairing-scan").is_some() && rt.find("pairing-paste").is_some());

    rt.update(|s, _| super::offered(s, "https://example.com"));
    until(&mut rt, "a refusal", |rt| shown(rt).contains(computers::NOT_A_CODE));
    rt.update(|s, _| super::offered(s, &a.link()));
    until(&mut rt, "the question", |rt| shown(rt).contains("Add h-a?"));
    assert!(a.heard.lock().unwrap().is_empty(), "nothing is asked of the computer before the person agrees");
    press(&mut rt, "pairing-accept");
    until(&mut rt, "h-a", |rt| live(rt, "h-a"));
    until(&mut rt, "h-b to join and h-c to be asleep", |rt| computers::with(|k| k.get("h-b").is_some()) == Some(true) && rt.state.pair.joining.get("h-c") == Some(&super::Joining::Asleep));
    assert_eq!(kept.lock().unwrap().iter().map(|c| c.host_id.clone()).collect::<Vec<_>>(), ["h-a", "h-b"]);
    assert!(rt.state.attach.cache.is_some(), "pictures in chats can load once the phone is paired");

    rt.update(|s, _| super::open(s));
    until(&mut rt, "the list, after the retry that opening it starts", |rt| shown(rt).contains("Ready") && shown(rt).contains("Asleep or offline. Joins when it's back."));
    let list = shown(&rt);
    assert!(list.contains("Connected"), "{list}");
    assert!(!list.contains("Can't reach"), "a sleeping computer isn't an error: {list}");
    rt.update(|s, _| super::close(s));

    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("s1")));
    until(&mut rt, "the chat", |rt| rt.state.chat().composer_for.as_deref() == Some("s1"));
    rt.update(|s, _| crate::ui::paste::set_composer(s, "only for h-a"));
    rt.frame(1.0 / 60.0);
    a.up.store(false, Ordering::Release);
    until(&mut rt, "h-b to take over", |rt| live(rt, "h-b"));
    let s = &rt.state;
    assert!(s.attach.cache.is_some(), "and after another computer takes over");
    assert_eq!(s.selected(), Some("h-a::s1"), "the open chat stays the same chat");
    assert_eq!((s.drafts.get("h-a::s1"), s.drafts.get("s1")), ("only for h-a", ""), "the draft never lands in the chat that shares its title");
    rt.update(crate::send);
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(b.sent(), Vec::<Value>::new(), "an unlisted chat takes no message");

    a.up.store(true, Ordering::Release);
    let waited = Instant::now();
    while waited.elapsed() < Duration::from_secs(2) {
        rt.frame(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(at(&rt).as_deref(), Some("h-b"), "it doesn't bounce back");
    assert_eq!(rt.state.pair.standing.get("h-a"), Some(&computers::Standing::Silent));
    rt.update(|s, _| s.pair.checked = Some(Instant::now() - super::ASLEEP));
    until(&mut rt, "h-a to be seen awake", |rt| rt.state.pair.standing.get("h-a") == Some(&computers::Standing::Answers));
    assert_eq!(at(&rt).as_deref(), Some("h-b"), "seeing it awake doesn't move the phone either");

    b.revoked.store(true, Ordering::Release);
    crate::ui::connect::changed(&rt.state);
    until(&mut rt, "h-a again", |rt| live(rt, "h-a"));
    assert_eq!(rt.state.drafts.get("s1"), "only for h-a");
    assert_eq!(kept.lock().unwrap().iter().map(|c| c.host_id.clone()).collect::<Vec<_>>(), ["h-a"], "a removed phone forgets that computer's key");

    a.others.lock().unwrap().clear();
    a.revoked.store(true, Ordering::Release);
    crate::ui::connect::changed(&rt.state);
    until(&mut rt, "the pairing page again", |rt| shown(rt).contains("Connect to your computer"));
    assert!(shown(&rt).contains("This phone was removed from h-a."), "{}", shown(&rt));
    assert!(kept.lock().unwrap().is_empty());
    crate::over::layout::save_now(&rt.state).unwrap();
    let file = std::fs::read_to_string(Path::new(&std::env::var("HOME").unwrap()).join("Library/Application Support/Agenthail/layout.json")).unwrap();
    assert!(file.contains("only for h-a") && !file.contains("token-") && !file.contains(SECRET), "{file}");
}

#[test]
fn a_message_caught_by_a_lost_computer_is_never_sent_again_by_itself() {
    if !isolated("a_message_caught_by_a_lost_computer_is_never_sent_again_by_itself") {
        return;
    }
    let (a, b) = (Fake::start("h-a"), Fake::start("h-b"));
    *a.others.lock().unwrap() = vec![b.clone()];
    *a.sessions.lock().unwrap() = vec![chat("s1", "Check the release notes")];
    *b.sessions.lock().unwrap() = vec![chat("s1", "Check the release notes"), chat("h-a::s1", "Check the release notes")];
    let mut rt = phone(&Arc::default());
    rt.update(|s, _| super::offered(s, &a.link()));
    until(&mut rt, "the question", |rt| shown(rt).contains("Add h-a?"));
    press(&mut rt, "pairing-accept");
    until(&mut rt, "both", |rt| live(rt, "h-a") && computers::with(|k| k.get("h-b").is_some()) == Some(true));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("s1")));
    until(&mut rt, "the chat", |rt| rt.state.chat().composer_for.as_deref() == Some("s1"));
    a.dies_on_send.store(true, Ordering::Release);
    rt.update(|s, _| crate::ui::paste::set_composer(s, "ship it"));
    rt.update(crate::send);
    until(&mut rt, "h-b to take over", |rt| live(rt, "h-b"));
    let waited = Instant::now();
    while waited.elapsed() < Duration::from_secs(4) {
        rt.frame(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(a.sent().len(), 1);
    assert_eq!(b.sent(), Vec::<Value>::new(), "only the person sends it again");
    let held = rt.state.unsent.latest("h-a::s1").expect("the message is kept with its chat");
    assert!(held.outcome_unknown && held.text == "ship it" && rt.state.unsent.latest("s1").is_none());
    assert!(shown(&rt).to_lowercase().contains("not confirmed"), "{}", shown(&rt));
}

#[test]
fn apps_come_from_every_computer_and_open_with_that_computers_own_key() {
    if !isolated("apps_come_from_every_computer_and_open_with_that_computers_own_key") {
        return;
    }
    let (a, b) = (Fake::start("h-a"), Fake::start("h-b"));
    *a.others.lock().unwrap() = vec![b.clone()];
    let mut rt = phone(&Arc::default());
    rt.update(|s, _| super::offered(s, &a.link()));
    until(&mut rt, "the question", |rt| shown(rt).contains("Add h-a?"));
    press(&mut rt, "pairing-accept");
    until(&mut rt, "both", |rt| live(rt, "h-a") && computers::with(|k| k.get("h-b").is_some()) == Some(true));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::apps()));
    until(&mut rt, "both apps", |rt| shown(rt).contains("Notes on h-a") && shown(rt).contains("Notes on h-b"));
    let page = crate::over::extensions::pages(&rt.state).into_iter().find(|e| e.host_id == "h-b").unwrap();
    assert!(page.url.is_some(), "{page:?}");
    let asked = |fake: &Fake| fake.heard.lock().unwrap().iter().filter(|(path, _)| path == "/api/v1/web-session").count();
    rt.update(|s, _| crate::over::extensions::open(s, &page));
    until(&mut rt, "h-b's own sign-in", |_| asked(&b) > 0);
    assert_eq!(asked(&a), 0, "h-a's key never opens h-b's page");
}

fn both(a: &Arc<Fake>, b: &Arc<Fake>, kept: &Arc<Mutex<Vec<Computer>>>) -> Runtime<App> {
    *a.others.lock().unwrap() = vec![b.clone()];
    *b.others.lock().unwrap() = vec![a.clone()];
    let mut rt = phone(kept);
    rt.update(|s, _| super::offered(s, &a.link()));
    until(&mut rt, "the question", |rt| shown(rt).contains("Add h-a?"));
    press(&mut rt, "pairing-accept");
    until(&mut rt, "both", |rt| live(rt, "h-a") && computers::with(|k| k.get("h-b").is_some()) == Some(true));
    rt
}

#[test]
fn a_new_chat_keeps_its_computer_and_its_started_chat_through_a_switch() {
    if !isolated("a_new_chat_keeps_its_computer_and_its_started_chat_through_a_switch") {
        return;
    }
    let (a, b) = (Fake::start("h-a"), Fake::start("h-b"));
    *b.sessions.lock().unwrap() = vec![chat("s9", "Someone else's chat")];
    let mut rt = both(&a, &b, &Arc::default());
    rt.update(|s, tx| crate::ui::new_session::open(s, Default::default(), tx));
    rt.update(|s, _| crate::ui::new_session::touch_for_test(s));
    rt.update(|s, _| {
        s.ov.inspector.set_width(420.0);
        s.ov.chosen.inspector.hold(true);
    });
    a.up.store(false, Ordering::Release);
    a.others.lock().unwrap().clear();
    b.others.lock().unwrap().clear();
    until(&mut rt, "h-b to take over", |rt| live(rt, "h-b"));
    let waited = Instant::now();
    while waited.elapsed() < Duration::from_secs(1) {
        rt.frame(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(crate::ui::new_session::place_for_test(&rt.state), Some(("h-a", "Fix the build", false)), "it still belongs to h-a and can't start on h-b");
    assert!(shown(&rt).contains("h-a isn't connected."), "{}", shown(&rt));
    assert_eq!(rt.state.ov.inspector.width(), 420.0, "the panel keeps its width through the switch");
    assert!(!rt.state.ov.chosen.inspector.held(), "and a drag the switch cut short doesn't stop it fitting the window");
    rt.update(|s, _| crate::ui::new_session::halt_for_test(s, "s9"));
    a.up.store(true, Ordering::Release);
    b.up.store(false, Ordering::Release);
    until(&mut rt, "h-a to take over", |rt| live(rt, "h-a"));
    rt.update(|s, _| assert!(crate::ui::new_session::keep_started(s)));
    assert_eq!(rt.state.selected(), Some("h-b::s9"), "the started chat is opened on the computer it started on");
}

#[test]
fn a_late_answer_about_an_old_key_leaves_the_new_one() {
    if !isolated("a_late_answer_about_an_old_key_leaves_the_new_one") {
        return;
    }
    let (a, b) = (Fake::start("h-a"), Fake::start("h-b"));
    let kept = Arc::new(Mutex::new(Vec::new()));
    let mut rt = both(&a, &b, &kept);
    let old = Computer::new("h-b", "h-b", &b.base, "an-older-key");
    rt.update(|s, _| super::take(s, super::Done::Checked(vec![(old, computers::Standing::Removed)])));
    assert!(computers::with(|k| k.get("h-b").is_some()) == Some(true) && kept.lock().unwrap().len() == 2);
    let now = computers::with(|k| k.get("h-b").cloned()).flatten().unwrap();
    rt.update(|s, _| super::take(s, super::Done::Checked(vec![(now, computers::Standing::Removed)])));
    assert!(computers::with(|k| k.get("h-b").is_some()) == Some(false) && kept.lock().unwrap().len() == 1);
}

#[test]
fn looking_at_the_computers_never_hands_over_before_the_wait_is_up() {
    if !isolated("looking_at_the_computers_never_hands_over_before_the_wait_is_up") {
        return;
    }
    let (a, b) = (Fake::start("h-a"), Fake::start("h-b"));
    let mut rt = both(&a, &b, &Arc::default());
    a.up.store(false, Ordering::Release);
    crate::ui::connect::changed(&rt.state);
    until(&mut rt, "h-a to be lost", |rt| rt.state.pair.down_since.is_some());
    let since = rt.state.pair.down_since.unwrap();
    rt.update(|s, _| super::open(s));
    until(&mut rt, "the early check", |rt| rt.state.pair.checked.is_some_and(|at| at > since) && !rt.state.pair.checking);
    assert!(since.elapsed() < super::GRACE && at(&rt).as_deref() == Some("h-a"), "it waits before moving");
    until(&mut rt, "h-b to take over", |rt| live(rt, "h-b"));
    assert!(since.elapsed() >= super::GRACE && since.elapsed() < super::AGAIN, "the early check doesn't put the move off");
}

#[test]
fn a_computer_that_refuses_the_phone_gets_the_same_wait_and_keeps_its_key() {
    if !isolated("a_computer_that_refuses_the_phone_gets_the_same_wait_and_keeps_its_key") {
        return;
    }
    let (a, b) = (Fake::start("h-a"), Fake::start("h-b"));
    let mut rt = both(&a, &b, &Arc::default());
    a.blocked.store(true, Ordering::Release);
    crate::ui::connect::changed(&rt.state);
    until(&mut rt, "h-a to refuse", |rt| rt.state.link.problem == Some(feed::connect::Problem::Refused) && rt.state.pair.down_since.is_some());
    let since = rt.state.pair.down_since.unwrap();
    until(&mut rt, "the early check", |rt| rt.state.pair.checked.is_some_and(|at| at > since) && !rt.state.pair.checking);
    assert!(since.elapsed() < super::GRACE && at(&rt).as_deref() == Some("h-a"), "it waits before moving");
    until(&mut rt, "h-b to take over", |rt| live(rt, "h-b"));
    assert!(since.elapsed() >= super::GRACE && since.elapsed() < super::AGAIN, "moved after {:?}", since.elapsed());
    assert!(computers::with(|k| k.get("h-a").is_some()) == Some(true), "a refusal isn't a removal");
}

#[test]
fn a_phone_refused_before_it_has_anything_to_show_can_still_reach_its_computers() {
    if !isolated("a_phone_refused_before_it_has_anything_to_show_can_still_reach_its_computers") {
        return;
    }
    let a = Fake::start("h-a");
    a.blocked.store(true, Ordering::Release);
    let kept: Arc<Mutex<Vec<Computer>>> = Arc::new(Mutex::new(vec![serde_json::from_value(json!({"hostID": "h-a", "hostName": "h-a", "endpoint": a.base, "token": SECRET})).unwrap()]));
    let mut rt = phone(&kept);
    until(&mut rt, "the refusal", |rt| rt.state.link.problem == Some(feed::connect::Problem::Refused));
    until(&mut rt, "the way to its computers", |rt| rt.find("connect-computers").is_some());
    rt.update(|s, _| crate::ui::connect::down(s, feed::connect::Problem::Slow));
    until(&mut rt, "the same way while it is slow", |rt| rt.state.link.problem == Some(feed::connect::Problem::Slow) && rt.find("connect-computers").is_some());
    press(&mut rt, "connect-computers");
    until(&mut rt, "its computers", |rt| rt.find("computers-add").is_some());
}

#[test]
fn a_computer_outside_the_network_says_its_chats_arent_shown() {
    if !isolated("a_computer_outside_the_network_says_its_chats_arent_shown") {
        return;
    }
    let (a, b) = (Fake::start("h-a"), Fake::start("h-b"));
    let mut rt = both(&a, &b, &Arc::default());
    rt.update(|s, _| super::open(s));
    until(&mut rt, "the list", |rt| shown(rt).contains("Ready"));
    assert!(!shown(&rt).contains("Not joined"));
    a.others.lock().unwrap().clear();
    rt.update(|s, _| s.pair.poked = Some(Instant::now() - super::AGAIN));
    until(&mut rt, "h-b to be apart", |rt| shown(rt).contains("Not joined to h-a, so its chats aren't shown"));
}

#[test]
fn a_phone_whose_only_computer_is_gone_can_still_reach_its_computers_and_add_one() {
    if !isolated("a_phone_whose_only_computer_is_gone_can_still_reach_its_computers_and_add_one") {
        return;
    }
    let kept: Arc<Mutex<Vec<Computer>>> = Arc::new(Mutex::new(vec![serde_json::from_value(json!({"hostID": "h-a", "hostName": "h-a", "endpoint": "http://127.0.0.1:1", "token": SECRET})).unwrap()]));
    let mut rt = phone(&kept);
    until(&mut rt, "the lost computer", |rt| rt.state.ov.notice.is_some() && shown(rt).contains("Can't reach h-a"));
    assert!(!shown(&rt).contains("Couldn't refresh the overview"), "the page says it once");
    for e in rt.elements().iter().filter(|e| e.text.as_deref().is_some_and(|t| t.contains("Tailscale"))) {
        assert!(e.rect[0] >= 16.0 && e.rect[0] + e.rect[2] <= 386.0, "the words keep clear of the edges: {:?}", e.rect);
    }
    press(&mut rt, "connect-computers");
    until(&mut rt, "its computers", |rt| rt.find("computers-add").is_some());
    press(&mut rt, "computers-add");
    until(&mut rt, "the way to pair", |rt| rt.find("pairing-paste").is_some());
}

fn line(rt: &Runtime<App>) -> Option<String> {
    rt.elements().into_iter().find(|e| !e.exiting && e.path.contains("/connect-line")).and_then(|e| e.text)
}

fn recheck(rt: &mut Runtime<App>) {
    rt.update(|s, _| s.pair.checked = Some(Instant::now() - super::ASLEEP));
}

fn moved(a: &Arc<Fake>, b: &Arc<Fake>) -> Runtime<App> {
    let mut rt = both(a, b, &Arc::default());
    assert_eq!((line(&rt), super::left(&rt.state)), (None, None));
    a.up.store(false, Ordering::Release);
    until(&mut rt, "h-b to take over and say so", |rt| live(rt, "h-b") && line(rt).as_deref() == Some("Can't reach h-a · showing h-b"));
    assert_eq!(super::left(&rt.state), Some("h-a"));
    rt
}

#[test]
fn moving_off_a_lost_computer_says_so_until_it_is_back_among_what_is_shown() {
    if !isolated("moving_off_a_lost_computer_says_so_until_it_is_back_among_what_is_shown") {
        return;
    }
    let (a, b) = (Fake::start("h-a"), Fake::start("h-b"));
    let mut rt = moved(&a, &b);
    until(&mut rt, "who h-b is joined to", |rt| rt.state.pair.members.is_some());
    assert!(!super::covered(&rt.state), "nothing of h-a's is read");
    assert!(rt.find("connect-switch").is_none());

    b.up.store(false, Ordering::Release);
    crate::ui::connect::changed(&rt.state);
    until(&mut rt, "both to be named", |rt| line(rt).is_some_and(|l| l.starts_with("Can't reach h-a or h-b")));
    b.up.store(true, Ordering::Release);
    crate::ui::connect::changed(&rt.state);
    until(&mut rt, "h-a alone again", |rt| line(rt).as_deref() == Some("Can't reach h-a · showing h-b"));

    a.up.store(true, Ordering::Release);
    recheck(&mut rt);
    until(&mut rt, "the line to go", |rt| line(rt).is_none());
    assert_eq!((at(&rt).as_deref(), super::left(&rt.state)), (Some("h-b"), None), "and the page stays where it is");
    rt.update(|s, _| crate::over::inbox::changed(s));
    until(&mut rt, "h-a to be read through h-b", |rt| super::covered(&rt.state));
}

#[test]
fn a_lost_computer_that_is_back_but_not_joined_offers_the_way_to_it() {
    if !isolated("a_lost_computer_that_is_back_but_not_joined_offers_the_way_to_it") {
        return;
    }
    let (a, b) = (Fake::start("h-a"), Fake::start("h-b"));
    let mut rt = both(&a, &b, &Arc::default());
    b.others.lock().unwrap().clear();
    a.up.store(false, Ordering::Release);
    until(&mut rt, "h-b to take over", |rt| live(rt, "h-b") && rt.state.pair.members.is_some());
    assert_eq!(line(&rt).as_deref(), Some("Can't reach h-a · showing h-b"));
    a.up.store(true, Ordering::Release);
    recheck(&mut rt);
    until(&mut rt, "h-a to be back", |rt| line(rt).as_deref() == Some("h-a is back"));
    assert_eq!((at(&rt).as_deref(), super::left(&rt.state)), (Some("h-b"), None), "nothing moves by itself");
    assert!(!super::covered(&rt.state), "h-a answers, but h-b doesn't pass on its work");
    press(&mut rt, "connect-switch");
    until(&mut rt, "h-a", |rt| live(rt, "h-a"));
    assert_eq!(line(&rt), None);

    a.up.store(false, Ordering::Release);
    until(&mut rt, "h-b again", |rt| live(rt, "h-b") && line(rt).is_some());
    rt.update(|s, _| super::switch::to(s, "h-b"));
    until(&mut rt, "h-b, picked by hand", |rt| live(rt, "h-b"));
    assert_eq!((line(&rt), super::left(&rt.state)), (None, None), "a computer the person picked isn't explained");
}

#[test]
fn a_phone_with_three_joined_computers_names_only_the_one_it_lost() {
    if !isolated("a_phone_with_three_joined_computers_names_only_the_one_it_lost") {
        return;
    }
    let (a, b, c) = (Fake::start("h-a"), Fake::start("h-b"), Fake::start("h-c"));
    *c.others.lock().unwrap() = vec![a.clone(), b.clone()];
    let mut rt = both(&a, &b, &Arc::default());
    *a.others.lock().unwrap() = vec![b.clone(), c.clone()];
    *b.others.lock().unwrap() = vec![a.clone(), c.clone()];
    rt.update(|s, _| super::open(s));
    until(&mut rt, "all three", |_| computers::with(|k| k.all().len()) == Some(3));
    rt.update(|s, _| super::close(s));
    a.up.store(false, Ordering::Release);
    until(&mut rt, "another one to take over", |rt| at(rt).as_deref() != Some("h-a") && rt.state.snapshots > 0);
    rt.update(|s, _| crate::over::inbox::changed(s));
    until(&mut rt, "what the joined ones say", |rt| rt.state.ov.inbox.inbox.as_ref().is_some_and(|i| !i.pending));
    assert_eq!(rt.state.ov.inbox.inbox.as_ref().unwrap().notes, ["h-a isn't answering, so its decisions aren't shown."]);
    assert!(line(&rt).is_some_and(|l| l.starts_with("Can't reach h-a · showing ")));
    assert!(!super::covered(&rt.state));
}
