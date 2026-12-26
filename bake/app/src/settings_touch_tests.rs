use std::io::{BufRead, Write};

use agenthail_ui::form;
use rune::{DisplayFeature, DisplayFeatureOrientation, DisplayFeatureState};

use super::*;
use crate::settings::{Prefs, SIZE, TABS, phone as pages_of, usage};

const PHONE: (f32, f32) = (402.0, 874.0);
const COVER: (f32, f32) = (466.0, 678.0);
const UPRIGHT: (f32, f32) = (669.0, 951.0);
const SIDEWAYS: (f32, f32) = (951.0, 669.0);

fn reply(path: &str) -> serde_json::Value {
    let at = "2026-01-02T03:04:05Z";
    let meter = json!({"provider": "claude", "kind": "seven_day", "label": "Claude week", "percent": 61, "severity": "warning", "resetsAt": "2099-01-02T03:04:05Z", "asOf": at});
    let account = |id: &str| json!({"id": id, "provider": "claude", "label": format!("{id}@example.com"), "status": "active", "preferred": id == "one", "routed": id == "one", "meters": [meter]});
    let root = |name: &str| json!({"root": format!("/roots/{name}"), "name": name, "settingsPath": "/roots/settings.json", "atStartup": true, "autoCompactWindow": {"tokens": 310000}, "modelWindows": {"opus": {"tokens": 700000}}, "autoCompactEnabled": true, "idleCompaction": true, "agenthailIdleCompaction": {"enabled": true, "minContextTokens": 200000, "preLimitPercent": 90}});
    let relay = |id: i64, from: &str| json!({"handoff": "turn_complete", "id": id, "from": from, "to": "@release-coordinator", "pattern": "report", "state": "active", "active": true});
    match path {
        "/api/v1/snapshot" => json!({
            "daemon": {"running": true, "host": {"id": "h1", "name": "studio", "state": "local"}, "hosts": if VIEW_ONLY.load(std::sync::atomic::Ordering::Relaxed) { json!([]) } else { json!([
                {"id": "h2", "name": "laptop", "state": "connected", "build": {"version": "1.2.3", "revision": "abcdef0123"}},
                {"id": "h3", "name": "a-computer-with-a-long-name", "state": "unreachable", "detail": "reach host a-computer-with-a-long-name.example.net:7412: Get \"https://a-computer-with-a-long-name.example.net:7412/api/v1/version\": i/o timeout"},
            ]) }},
            "surfaces": [{"name": "claude", "connected": true, "health": "healthy", "capabilities": {"send": true}}, {"name": "codex", "connected": true, "health": "degraded", "detail": "The desktop bridge is off", "capabilities": {"send": true}}],
            "relays": [relay(1, "@a-worker-with-a-long-name"), relay(2, "@b")],
            "channels": [{"name": "launch", "members": ["s1"], "memberDetails": [{"id": "s1", "display": "@release-coordinator"}]}],
            "queue": [], "busyDelivery": "steer", "codexRecentHours": 5, "person": {"name": "Sam", "set": false},
        }),
        "/api/v1/settings" => json!({
            "agents": [{"id": "claude", "label": "Claude", "mode": "auto", "state": "on"}, {"id": "codex", "label": "Codex", "mode": "auto", "state": "missing"}],
            "claudeRoots": ["default", "work"], "daemon": {"running": true},
            "dashboard": {"enabled": true, "listen": "127.0.0.1:7412", "codexRecentHours": 5, "busyDelivery": "steer"},
            "notifications": {"enabled": true, "available": true, "authorization": "authorized", "authorized": true, "alerts": true, "sounds": true},
            "remoteAccess": {"enabled": true, "desired": true, "provider": "tailscale", "url": "https://studio.example.net:7412", "dnsName": "studio.example.net", "port": 7412},
        }),
        "/api/v1/signin" => json!({
            "profiles": [{"id": "p1", "label": "work", "browser": "chrome", "profile": "Profile 1"}],
            "consumers": [{"id": "notion", "label": "Notion", "purpose": "Reads the browser's sign-in to open threads for you", "profileId": "p1", "mode": "profile", "browser": "chrome", "browserLabel": "Google Chrome", "profile": "Profile 1", "profileName": "work"}],
            "browsers": [{"browser": "chrome", "label": "Google Chrome", "available": true, "profiles": [{"profile": "Profile 2", "name": "home"}]}],
        }),
        "/api/v1/claude/remote-control" => json!({"available": true, "roots": [root("default"), root("work")]}),
        "/api/v1/claude/compact-settings" => json!({"roots": [root("default"), root("work")]}),
        "/api/v1/notification-preferences" => json!({"preferences": [{"id": "leadCompletionsOnly", "title": "Only the lead's completions in projects with a lead", "detail": "Other agents stay quiet when they finish. Questions always come through.", "default": true, "value": true}]}),
        "/api/v1/devices" => json!({"devices": [{"id": "d1", "name": "iPhone", "scopes": ["read", "control"], "createdAt": at, "lastSeenAt": at, "pushEnabled": true, "browser": false}, {"id": "d2", "name": "iPhone", "scopes": ["read", "control"], "createdAt": at, "pushEnabled": false, "browser": false}]}),
        "/api/v1/device" => json!({"device": {"id": "d2", "name": "iPhone"}}),
        "/api/v1/permissions" => json!({"supported": true, "holder": "Agenthail Daemon", "grants": [{"name": "Accessibility", "state": "granted", "pane": "Accessibility", "url": "x-apple.systempreferences:a"}, {"name": "Screen Recording", "state": "denied", "pane": "Screen Recording", "url": "x-apple.systempreferences:b"}, {"name": "Automation", "state": "missing", "pane": "Automation", "url": "x-apple.systempreferences:c"}, {"name": "Automation", "state": "target_not_running", "target": "helper", "targetName": "A Computer Use Helper With A Long Name", "pane": "Automation", "url": ""}]}),
        "/api/v1/agents" => json!({
            "roles": [{"name": "lead", "builtIn": true, "description": "Runs the project", "reach": "project", "definition": {"reach": "project"}, "effectiveDefaults": {"session-create": "allow"}}, {"name": "reviewer", "builtIn": true, "reach": "project", "definition": {"reach": "project"}}],
            "actions": [{"name": "session-create", "default": "allow", "detail": "Start a session on this computer"}],
            "assignments": [{"target": "s1", "kind": "session", "role": "lead"}],
        }),
        "/api/v1/usage" => json!({"sets": [
            {"host": "studio", "hostId": "h1", "local": true, "provider": "claude", "name": "default", "account": "sam.with.a.long.address@example.com", "root": "/roots/default", "meters": [meter]},
            {"host": "studio", "hostId": "h1", "local": true, "provider": "claude", "name": "shared", "root": "/roots/work", "proxy": {"id": "x", "name": "shared"}},
            {"host": "studio", "hostId": "h1", "local": true, "provider": "proxy", "proxy": {"id": "x", "name": "shared"}, "accounts": [account("one"), account("two")]},
            {"host": "laptop", "hostId": "h2", "provider": "proxy", "problem": "proxy shared: url \"100.99.0.2\" must be an http or https URL"},
            {"host": "laptop", "hostId": "h2", "problem": "laptop: laptop.example.net:7412 answered HTTP 502, but no Agenthail daemon answered behind it"},
        ]}),
        "/api/v1/pairings" => json!({"id": "code1", "expiresAt": "2099-01-02T03:04:05Z", "pairingURL": "agenthail://pair?sample"}),
        _ => json!({"items": []}),
    }
}

type Answers = fn(&str) -> Option<serde_json::Value>;

static ANSWERS: std::sync::Mutex<Option<Answers>> = std::sync::Mutex::new(None);

fn answer_with(answers: Answers) {
    *ANSWERS.lock().unwrap() = Some(answers);
}

const FAILS: u8 = 1;
const GONE: u8 = 2;
const SLOW: u8 = 3;
const UNSURE: u8 = 4;
static TROUBLE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

const LONG: &str = "acomputerwhosenameisaslongasanynameisallowedtobeandhasnohyphensx";

static LONG_NAMES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static VIEW_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const NEEDS_SETTINGS: [&str; 6] = ["/api/v1/settings", "/api/v1/signin", "/api/v1/claude/remote-control", "/api/v1/claude/compact-settings", "/api/v1/devices", "/api/v1/pairings"];

static MAY_WRITE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WRITTEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

static PAIRINGS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn sample_computer() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    unsafe {
        std::env::set_var("AGENTHAIL_API_URL", base);
        std::env::set_var("AGENTHAIL_API_TOKEN", "sample");
    }
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut from = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut line = || {
                    let mut line = String::new();
                    from.read_line(&mut line).ok();
                    line.trim_end().to_string()
                };
                let (first, mut length) = (line(), 0);
                loop {
                    let header = line().to_ascii_lowercase();
                    if header.is_empty() {
                        break;
                    }
                    if let Some(n) = header.strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                }
                let mut sent = vec![0; length];
                let _ = std::io::Read::read_exact(&mut from, &mut sent);
                let pairing = first.contains(" /api/v1/pairings");
                if pairing {
                    PAIRINGS.lock().unwrap().push(first.clone());
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
                let writes = !pairing && !first.starts_with("GET ");
                if writes && MAY_WRITE.load(std::sync::atomic::Ordering::Relaxed) {
                    WRITTEN.lock().unwrap().push(format!("{first} {}", String::from_utf8_lossy(&sent)));
                } else if writes {
                    eprintln!("looking at settings changed something: {first}");
                    std::process::exit(9);
                }
                let path = first.split_whitespace().nth(1).unwrap_or_default().split('?').next().unwrap_or_default().to_string();
                let trouble = TROUBLE.load(std::sync::atomic::Ordering::Relaxed);
                match trouble {
                    GONE => return,
                    UNSURE if writes => return,
                    SLOW => std::thread::sleep(std::time::Duration::from_secs(600)),
                    _ => {}
                }
                let refused = VIEW_ONLY.load(std::sync::atomic::Ordering::Relaxed) && NEEDS_SETTINGS.contains(&path.as_str());
                let status = if trouble == FAILS { "500 Internal Server Error" } else if refused { "403 Forbidden" } else { "200 OK" };
                let answers = *ANSWERS.lock().unwrap();
                let body = if trouble == FAILS { json!({"error": {"code": "internal", "message": "database is locked"}}) } else if refused { json!({"error": {"code": "missing_scope", "message": "This device's token does not hold the settings scope."}}) } else { answers.and_then(|answers| answers(&path)).unwrap_or_else(|| reply(&path)) }.to_string();
                let body = if LONG_NAMES.load(std::sync::atomic::Ordering::Relaxed) { ["studio", "laptop", "a-computer-with-a-long-name", "A Computer Use Helper With A Long Name"].iter().fold(body, |b, name| b.replace(&format!("\"{name}\""), &format!("\"{LONG}\""))) } else { body };
                let mut stream = stream;
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
        }
    });
}

fn settle(rt: &mut Runtime<Prefs>) {
    for _ in 0..90 {
        rt.frame(DT);
    }
}

fn until(rt: &mut Runtime<Prefs>, what: &str, ready: impl Fn(&Runtime<Prefs>) -> bool) {
    let started = std::time::Instant::now();
    while !ready(rt) {
        assert!(started.elapsed() < WAIT, "{what} never came");
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
    }
    settle(rt);
}

fn opened(size: (f32, f32)) -> Runtime<Prefs> {
    let mut rt = rune::App::new(crate::settings::app()).headless_runtime(size, Env { system_dark: true, scale: 1.0 });
    rt.frame(DT);
    rt.update(|s, _| {
        crate::settings::touch::opened(s, None);
        crate::settings::reload(s);
    });
    until(&mut rt, "the settings", |rt| {
        let s = &rt.state;
        s.settings.is_some() && s.base.is_some() && s.remote.is_some() && s.compaction.is_some() && s.preferences.is_some() && s.dev.list.is_some()
    });
    rt
}

fn phone(size: (f32, f32)) -> Runtime<Prefs> {
    sample_computer();
    form::follow_width();
    opened(size)
}

fn press(rt: &mut Runtime<Prefs>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn shown(rt: &Runtime<Prefs>, key: &str) -> bool {
    rt.presented(key).is_some()
}

fn tab(i: usize) -> String {
    crate::settings::tab_key(i)
}

fn says(rt: &Runtime<Prefs>, words: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(words)))
}

fn pages(rt: &Runtime<Prefs>) -> Vec<usize> {
    [pages_of::own().to_vec(), pages_of::computers(&rt.state)].concat()
}

fn pick(rt: &mut Runtime<Prefs>, i: usize) {
    rt.update(move |_, tx| tx.scroll_into_view(tab(i)));
    settle(rt);
    press(rt, &tab(i));
}

fn show(rt: &mut Runtime<Prefs>, i: usize) {
    if shown(rt, "settings-back") {
        press(rt, "settings-back");
    }
    pick(rt, i);
    if i == usage::TAB {
        until(rt, "the usage", |rt| says(rt, "one@example.com"));
    }
}

#[test]
fn settings_on_a_phone_go_from_the_list_to_a_page_and_back() {
    if !isolated("settings_touch::settings_on_a_phone_go_from_the_list_to_a_page_and_back") {
        return;
    }
    let mut rt = phone(PHONE);
    assert!(shown(&rt, "settings-list") && !shown(&rt, "settings-front") && shown(&rt, "settings-done"));
    let listed: Vec<String> = rt.elements().iter().filter(|e| !e.exiting).filter_map(|e| e.key.clone()).filter(|k| k.starts_with("settings-tab-")).collect();
    assert_eq!(listed, pages(&rt).into_iter().map(tab).collect::<Vec<_>>());
    for i in 0..TABS.len() {
        assert!(pages(&rt).contains(&i), "{} is still reachable", TABS[i]);
    }
    for i in pages(&rt) {
        show(&mut rt, i);
        assert_eq!(rt.state.tab, i);
        assert!(shown(&rt, "settings-front") && shown(&rt, "settings-done"));
        press(&mut rt, "settings-back");
        assert!(!shown(&rt, "settings-front"));
    }
    show(&mut rt, 1);
    rt.set_viewport(UPRIGHT, 1.0);
    settle(&mut rt);
    assert!(shown(&rt, "settings-side") && shown(&rt, &tab(1)) && !shown(&rt, "settings-back"));
    rt.set_viewport(PHONE, 1.0);
    settle(&mut rt);
    assert!(shown(&rt, "settings-front") && rt.state.tab == 1, "folding keeps the open page");
}

#[test]
fn a_swipe_back_from_a_settings_page_follows_the_finger() {
    if !isolated("settings_touch::a_swipe_back_from_a_settings_page_follows_the_finger") {
        return;
    }
    let mut rt = phone(PHONE);
    show(&mut rt, 1);
    let mut at = 0.0;
    let mut touch = |rt: &mut Runtime<Prefs>, phase, x: f32, dt: f64| {
        at += dt;
        rt.touch(7, phase, x, 400.0, at);
        rt.frame(DT);
        rt.frame(DT);
    };
    let left = |rt: &Runtime<Prefs>, key: &str| rt.presented(key).unwrap_or_else(|| panic!("{key} is on screen")).0[0];
    for (from, to, stays) in [(4.0, 60.0, true), (150.0, 206.0, true), (4.0, 260.0, false), (150.0, 390.0, false)] {
        if !shown(&rt, "settings-front") {
            show(&mut rt, 1);
        }
        touch(&mut rt, rune::TouchPhase::Started, from, 1.0);
        for i in 1..=10 {
            touch(&mut rt, rune::TouchPhase::Moved, from + (to - from) * i as f32 / 10.0, 0.05);
        }
        assert!((left(&rt, "settings-front") - (to - from)).abs() < 14.0, "the page is under the finger: {}", left(&rt, "settings-front"));
        assert!(left(&rt, "settings-list") < 0.0, "the list trails behind it");
        touch(&mut rt, rune::TouchPhase::Moved, to, 0.3);
        touch(&mut rt, rune::TouchPhase::Ended, to, 0.01);
        std::thread::sleep(std::time::Duration::from_millis(350));
        settle(&mut rt);
        assert_eq!(shown(&rt, "settings-front"), stays, "from {from}, let go at {to}");
        assert!(stays || left(&rt, "settings-list").abs() < 0.5);
    }
    show(&mut rt, 1);
    touch(&mut rt, rune::TouchPhase::Started, 150.0, 1.0);
    for x in [170.0, 200.0, 250.0] {
        touch(&mut rt, rune::TouchPhase::Moved, x, 0.05);
    }
    assert!(left(&rt, "settings-front") > 80.0);
    rt.set_viewport(COVER, 1.0);
    settle(&mut rt);
    for x in [260.0, 300.0, 340.0] {
        touch(&mut rt, rune::TouchPhase::Moved, x, 0.05);
        assert_eq!(left(&rt, "settings-front"), 0.0, "a swipe ends with the screen it began on");
    }
    touch(&mut rt, rune::TouchPhase::Ended, 340.0, 0.01);
    settle(&mut rt);
    assert!(shown(&rt, "settings-front"));
}

#[test]
fn a_swipe_back_held_where_it_ends_lands_by_itself() {
    if !isolated("settings_touch::a_swipe_back_held_where_it_ends_lands_by_itself") {
        return;
    }
    let mut rt = phone(PHONE);
    show(&mut rt, 1);
    let mut at = 1.0;
    rt.touch(7, rune::TouchPhase::Started, 0.0, 400.0, at);
    for i in 1..=40 {
        at += 0.02;
        rt.touch(7, rune::TouchPhase::Moved, PHONE.0 * (i as f32 / 20.0).min(1.0), 400.0, at);
        rt.frame(DT);
    }
    rt.touch(7, rune::TouchPhase::Ended, PHONE.0, 400.0, at + 0.02);
    rt.frame(DT);
    assert!(!rt.animating() && shown(&rt, "settings-front"));
    super::phone::left_alone(&mut rt, &agenthail_ui::wake::SETTINGS, "Settings", |rt| !shown(rt, "settings-front"));
}

fn faults(rt: &mut Runtime<Prefs>, page: &str, size: (f32, f32)) -> std::collections::BTreeSet<String> {
    let mut found = std::collections::BTreeSet::new();
    let small = |e: &rune::ElementInfo| ["button", "link", "combobox", "menuitem", "tab", "switch", "radio", "checkbox"].contains(&&*e.role) && e.rect[3] > 0.0 && e.rect[3] < form::TARGET - 0.5;
    for _ in 0..12 {
        let all = rt.elements();
        let held: std::collections::HashMap<&str, [f32; 4]> = all.iter().filter(|e| !e.exiting).map(|e| (e.path.as_str(), e.rect)).collect();
        for e in all.iter().filter(|e| !e.exiting && e.rect[2] > 0.0) {
            let [x, _, w, h] = e.rect;
            let named = e.label.clone().or_else(|| e.text.clone()).unwrap_or_default();
            if named.is_empty() {
                continue;
            }
            if x < -0.5 || x + w > size.0 + 0.5 {
                found.insert(format!("{page} at {}: {named:?} runs off the side, {}..{}", size.0, x.round(), (x + w).round()));
            }
            let mut around = e.path.as_str();
            while let Some((outer, _)) = around.rsplit_once('/').filter(|_| e.text.is_some() || e.role == "radio") {
                around = outer;
                if let Some([left, _, wide, _]) = held.get(outer).filter(|r| r[2] > 0.0 && (x + w > r[0] + r[2] + 0.5 || x < r[0] - 0.5)) {
                    found.insert(format!("{page} at {}: {named:?} leaves its box, {}..{} in {}..{}", size.0, x.round(), (x + w).round(), left.round(), (left + wide).round()));
                    break;
                }
            }
            if small(e) {
                found.insert(format!("{page} at {}: {named:?} ({}) is {}x{}", size.0, e.role, w.round(), h.round()));
            }
            if e.text.is_some() && w < 100.0 && h > 60.0 {
                found.insert(format!("{page} at {}: {named:?} is squeezed to {}x{}", size.0, w.round(), h.round()));
            }
        }
        rt.wheel(size.0 * 0.7, size.1 * 0.6, -400.0);
        settle(rt);
    }
    found
}

#[test]
fn every_settings_page_fits_every_phone_width_with_controls_big_enough_for_a_finger() {
    if !isolated("settings_touch::every_settings_page_fits_every_phone_width_with_controls_big_enough_for_a_finger") {
        return;
    }
    let mut rt = phone(PHONE);
    let mut found = std::collections::BTreeSet::new();
    for size in [PHONE, COVER, UPRIGHT, SIDEWAYS] {
        rt.set_viewport(size, 1.0);
        settle(&mut rt);
        for i in pages(&rt) {
            show(&mut rt, i);
            found.append(&mut faults(&mut rt, &format!("page {i}"), size));
            if i == 4 {
                for (open, field) in [("settings-relay-new", "settings-relay-to"), ("settings-channel-new", "settings-channel-name"), ("settings-channel-launch", "settings-channel-member")] {
                    rt.update(move |_, tx| tx.scroll_into_view(open));
                    settle(&mut rt);
                    press(&mut rt, open);
                    assert!(shown(&rt, field), "{open} opens its form");
                    found.append(&mut faults(&mut rt, open, size));
                    press(&mut rt, "settings-form-back");
                    assert!(!shown(&rt, field) && rt.state.tab == 4);
                }
            }
        }
    }
    let agents = TABS.iter().position(|t| *t == "Agents").expect("an Agents tab");
    let signin = TABS.iter().position(|t| *t == "Devices").expect("a Devices tab");
    for size in [PHONE, UPRIGHT, SIDEWAYS] {
        rt.set_viewport(size, 1.0);
        settle(&mut rt);
        for (i, inner) in [(agents, "Roles"), (agents, "Assignments"), (signin, "Browser sign-in")] {
            show(&mut rt, i);
            rt.wheel(size.0 * 0.7, size.1 * 0.6, 20000.0);
            settle(&mut rt);
            let e = rt.elements().into_iter().find(|e| !e.exiting && e.role != "generic" && e.label.as_deref() == Some(inner)).unwrap_or_else(|| panic!("{inner} is offered"));
            let (x, y) = (e.rect[0] + e.rect[2] / 2.0, e.rect[1] + e.rect[3] / 2.0);
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            settle(&mut rt);
            found.append(&mut faults(&mut rt, inner, size));
        }
    }
    assert!(found.is_empty(), "{}", found.into_iter().collect::<Vec<_>>().join("\n"));
}

#[test]
fn a_paired_phone_fits_every_page_and_its_list_at_normal_and_largest_text() {
    if !isolated("settings_touch::a_paired_phone_fits_every_page_and_its_list_at_normal_and_largest_text") {
        return;
    }
    VIEW_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut rt = phone(PHONE);
    let mut found = std::collections::BTreeSet::new();
    for scale in [1.0, 1.6] {
        crate::look::hold_text_scale(Some(scale));
        for size in [PHONE, COVER, UPRIGHT, SIDEWAYS] {
            rt.set_viewport(size, 1.0);
            settle(&mut rt);
            if shown(&rt, "settings-back") {
                press(&mut rt, "settings-back");
            }
            found.append(&mut faults(&mut rt, &format!("the list at {scale}"), size));
            for i in pages(&rt) {
                show(&mut rt, i);
                found.append(&mut faults(&mut rt, &format!("{} at {scale}", pages_of::name(i)), size));
                found.extend(rt.overflow_warnings().into_iter().map(|w| format!("{} at {scale}, {}: {}", pages_of::name(i), size.0, w.message)));
            }
        }
    }
    assert!(found.is_empty(), "{}", found.into_iter().collect::<Vec<_>>().join("\n"));
}

#[test]
fn every_choice_stays_in_its_column_beside_the_clock_at_larger_text() {
    if !isolated("settings_touch::every_choice_stays_in_its_column_beside_the_clock_at_larger_text") {
        return;
    }
    let mut rt = phone(COVER);
    rt.set_safe_area([0.0, 84.0, 34.0, 0.0]);
    let mut found = std::collections::BTreeSet::new();
    for scale in [1.0, 1.3, 1.6] {
        let view: feed::look::View = serde_json::from_value(json!({"values": {"text.scale": scale}, "chosen": {"text.scale": scale.to_string()}})).unwrap();
        crate::look::take_view(crate::look::ticket(), view);
        settle(&mut rt);
        for page in pages(&rt) {
            show(&mut rt, page);
            for e in rt.elements().iter().filter(|e| !e.exiting && e.role == "radio" && e.rect[0] + e.rect[2] > COVER.0 - 84.0 - 16.0 + 0.5) {
                found.insert(format!("page {page} at {scale}: {:?} ends at {}", e.label, (e.rect[0] + e.rect[2]).round()));
            }
        }
    }
    assert!(found.is_empty(), "{}", found.into_iter().collect::<Vec<_>>().join("\n"));
}

#[test]
fn a_finger_beside_the_clock_scrolls_settings() {
    if !isolated("settings_touch::a_finger_beside_the_clock_scrolls_settings") {
        return;
    }
    let mut rt = phone(COVER);
    let (w, clock) = (COVER.0, 84.0);
    rt.set_viewport((w, 420.0), 1.0);
    rt.set_safe_area([0.0, clock, 34.0, 0.0]);
    rt.set_display_features([DisplayFeature::fold([w - clock, 0.0, clock, 174.0], DisplayFeatureOrientation::Vertical, DisplayFeatureState::Flat).with_occlusion(rune::DisplayFeatureOcclusion::Full)]);
    settle(&mut rt);
    let mut at = 0.0;
    let mut scrolled = |rt: &mut Runtime<Prefs>, list: &str| {
        let r = rt.presented(list).unwrap_or_else(|| panic!("{list} is on screen")).0;
        assert_eq!(r[0] + r[2], w, "{list}");
        at += 1.0;
        for i in 0..=10 {
            let phase = if i == 0 { rune::TouchPhase::Started } else { rune::TouchPhase::Moved };
            rt.touch(7, phase, w - clock / 2.0, 380.0 - 20.0 * i as f32, at + 0.03 * i as f64);
            rt.frame(DT);
        }
        rt.touch(7, rune::TouchPhase::Ended, w - clock / 2.0, 180.0, at + 0.6);
        settle(rt);
        assert!(rt.scroll_offset_f64(list).unwrap().1 > 20.0, "{list} scrolls");
        let cover = rt.presented("clock-band").unwrap_or_else(|| panic!("{list}: the clock's corner is covered")).0;
        assert_eq!((cover[0], cover[1] + cover[3]), (w - clock, 174.0), "{list}");
    };
    scrolled(&mut rt, "settings-tabs");
    rt.wheel(100.0, 300.0, 20000.0);
    settle(&mut rt);
    show(&mut rt, 1);
    scrolled(&mut rt, "settings-scroll");
}

fn bend(rt: &mut Runtime<Prefs>, size: (f32, f32), across: bool) -> (f32, f32) {
    rt.set_viewport(size, 1.0);
    let middle = if across { size.1 } else { size.0 } / 2.0;
    let (from, to) = (middle - 10.0, middle + 10.0);
    let (bounds, way) = if across { ([0.0, from, size.0, 20.0], DisplayFeatureOrientation::Horizontal) } else { ([from, 0.0, 20.0, size.1], DisplayFeatureOrientation::Vertical) };
    rt.set_display_features([DisplayFeature::fold(bounds, way, DisplayFeatureState::HalfOpened)]);
    settle(rt);
    (from, to)
}

#[test]
fn settings_on_a_bent_phone_use_both_halves_and_keep_the_page_and_its_place() {
    if !isolated("settings_touch::settings_on_a_bent_phone_use_both_halves_and_keep_the_page_and_its_place") {
        return;
    }
    let mut rt = phone(PHONE);
    show(&mut rt, 1);
    for (size, across) in [(UPRIGHT, true), (UPRIGHT, false), (SIDEWAYS, true), (SIDEWAYS, false)] {
        rt.set_viewport(size, 1.0);
        rt.set_display_features([]);
        settle(&mut rt);
        pick(&mut rt, 1);
        rt.wheel(size.0 * 0.7, size.1 * 0.3, 20000.0);
        settle(&mut rt);
        rt.wheel(size.0 * 0.7, size.1 * 0.3, -150.0);
        settle(&mut rt);
        let place = |rt: &Runtime<Prefs>| rt.scroll_offset_f64("settings-scroll").unwrap().1;
        let was = place(&rt);
        assert!(was > 100.0, "{size:?}: {was}");
        let (from, to) = bend(&mut rt, size, across);
        let part = |rt: &Runtime<Prefs>, key: &str| {
            let r = rt.presented(key).unwrap_or_else(|| panic!("{key} is on screen")).0;
            if across { (r[1], r[1] + r[3]) } else { (r[0], r[0] + r[2]) }
        };
        let (page, list) = (part(&rt, "settings-main"), part(&rt, "settings-side"));
        let (first, second) = if across { (page, list) } else { (list, page) };
        assert!(first.0 < 1.0 && (first.1 - from).abs() < 1.0 && (second.0 - to).abs() < 1.0, "{size:?} {across}: {first:?} {second:?}");
        assert!(rt.state.tab == 1 && (place(&rt) - was).abs() < 1.0, "{size:?} {across}: {was} to {}", place(&rt));
        for e in rt.elements().iter().filter(|e| !e.exiting && (e.text.is_some() || e.role == "button")) {
            let (start, end) = if across { (e.rect[1], e.rect[1] + e.rect[3]) } else { (e.rect[0], e.rect[0] + e.rect[2]) };
            let clipped = across && (e.path.contains("settings-scroll") || e.path.contains(crate::settings::TAB_LIST));
            assert!(clipped || end <= from + 0.5 || start >= to - 0.5, "{size:?} {across}: {:?} is on the crease, {start}..{end}", e.text);
        }
        pick(&mut rt, 2);
        assert!(rt.state.tab == 2 && shown(&rt, "settings-main") && shown(&rt, "settings-side"));
        pick(&mut rt, 1);
        rt.wheel(if across { size.0 / 2.0 } else { to + 100.0 }, 200.0, -150.0);
        settle(&mut rt);
        let was = place(&rt);
        rt.set_display_features([]);
        settle(&mut rt);
        assert!(shown(&rt, "settings-side") && rt.state.tab == 1 && (place(&rt) - was).abs() < 1.0, "opened flat: {was} to {}", place(&rt));
    }
    let was = rt.scroll_offset_f64("settings-scroll").unwrap().1;
    rt.set_viewport(PHONE, 1.0);
    settle(&mut rt);
    assert!(was > 100.0 && (rt.scroll_offset_f64("settings-scroll").unwrap().1 - was).abs() < 1.0, "folded shut");
    for across in [true, false] {
        let (from, to) = bend(&mut rt, PHONE, across);
        let half = rt.presented("settings-half").expect("a phone too narrow for two pages uses one half").0;
        let (start, end) = if across { (half[1], half[1] + half[3]) } else { (half[0], half[0] + half[2]) };
        assert!((end <= from + 0.5 || start >= to - 0.5) && shown(&rt, "settings-front"));
    }
}

#[test]
fn settings_on_a_phone_name_the_computer_and_leave_out_what_only_a_computer_can_do() {
    if !isolated("settings_touch::settings_on_a_phone_name_the_computer_and_leave_out_what_only_a_computer_can_do") {
        return;
    }
    let mut rt = phone((PHONE.0, 4000.0));
    assert!(says(&rt, "This phone") && says(&rt, "studio"));
    for i in pages(&rt) {
        show(&mut rt, i);
        for e in rt.elements().into_iter().filter(|e| !e.exiting) {
            let words = e.text.or(e.label).unwrap_or_default().to_lowercase();
            assert!(!words.contains("this computer") && !words.contains("this mac"), "page {i} says {words:?}");
        }
    }
    let agents = TABS.iter().position(|t| *t == "Agents").unwrap();
    show(&mut rt, agents);
    assert!(says(&rt, "installed on studio") && !says(&rt, "agenthail agents use"));
    let texts: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t == "Automatic") && !texts.iter().any(|t| t.contains("(when installed)")), "{texts:?}");
    let picker = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref() == Some("Automatic")).expect("the picker is on screen").rect;
    rt.pointer_down(picker[0] + 4.0, picker[1] + 4.0);
    rt.pointer_up(picker[0] + 4.0, picker[1] + 4.0);
    settle(&mut rt);
    assert!(says(&rt, "Automatic (when installed)"), "the menu keeps the longer words");
}

#[test]
fn an_automatic_agent_shows_a_short_word_and_opens_on_its_own_option() {
    if !isolated("settings_touch::an_automatic_agent_shows_a_short_word_and_opens_on_its_own_option") {
        return;
    }
    sample_computer();
    let mut rt = opened(SIZE);
    show(&mut rt, TABS.iter().position(|t| *t == "Agents").unwrap());
    assert!(says(&rt, "Automatic") && !says(&rt, "(when installed)"));
    assert!(rt.accessibility_tree().nodes.iter().any(|(_, n)| n.value() == Some("Automatic (when installed)")), "the field reads its whole choice aloud");
    let picker = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref() == Some("Automatic")).expect("the picker is on screen").rect;
    rt.pointer_down(picker[0] + 4.0, picker[1] + 4.0);
    rt.pointer_up(picker[0] + 4.0, picker[1] + 4.0);
    settle(&mut rt);
    let tree = rt.accessibility_tree();
    let chosen: Vec<_> = tree.nodes.iter().filter(|(_, n)| n.is_selected() == Some(true)).filter_map(|(_, n)| n.label()).filter(|l| l.starts_with("Automatic")).collect();
    assert!(!chosen.is_empty() && chosen.iter().all(|l| *l == "Automatic (when installed)"), "{chosen:?}");
}

#[test]
fn a_phone_that_may_only_look_offers_what_it_can_change_and_says_where_the_rest_is() {
    if !isolated("settings_touch::a_phone_that_may_only_look_offers_what_it_can_change_and_says_where_the_rest_is") {
        return;
    }
    VIEW_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
    crate::look::take_view(crate::look::ticket(), serde_json::from_value(json!({"values": {}, "chosen": {}, "overrides": {"text.scale": "device.phone"}})).unwrap());
    let mut rt = phone((PHONE.0, 4000.0));
    assert_eq!(pages(&rt), [pages_of::ALERTS, pages_of::TEXT_SIZE, usage::TAB, 4, 0, pages_of::COMPUTERS]);
    assert!(says(&rt, "Other settings are changed in Agenthail on studio."));
    for i in pages(&rt) {
        show(&mut rt, i);
        let front = |e: &&rune::ElementInfo| !e.exiting && e.path.contains("settings-front");
        assert!(!rt.elements().iter().filter(front).any(|e| e.text.as_deref().is_some_and(|t| t.contains("in Agenthail on studio"))), "page {i}");
        for e in rt.elements().into_iter().filter(|e| !e.exiting) {
            let words = e.text.or(e.label).unwrap_or_default();
            assert!(!words.contains("sign-in doesn't include") && !words.contains("scope") && !words.contains("refused") && !words.contains("agenthail hosts"), "page {i} says {words:?}");
        }
    }
    show(&mut rt, pages_of::COMPUTERS);
    assert!(shown(&rt, "settings-own-device") && says(&rt, "This phone") && !says(&rt, "Revoke"), "this phone's own row, with nothing it may not do");
    show(&mut rt, pages_of::TEXT_SIZE);
    assert!(shown(&rt, "text-size-sample") && !shown(&rt, "appearance-accents") && !shown(&rt, "appearance-scope"));
    assert!(!shown(&rt, "appearance-clear-text.scale"), "a value this phone's key can't clear isn't offered for clearing");
}

#[test]
fn pictures_waiting_for_the_other_appearance_are_let_go_when_it_changes() {
    if !isolated("settings_touch::pictures_waiting_for_the_other_appearance_are_let_go_when_it_changes") {
        return;
    }
    crate::look::take_view(crate::look::ticket(), serde_json::from_value(json!({"values": {}, "chosen": {}})).unwrap());
    let mut rt = phone(PHONE);
    show(&mut rt, 2);
    let presets: Vec<feed::look::Preset> = serde_json::from_value(json!((0..9).map(|i| json!({"name": format!("p{i}"), "value": format!("p{i}"), "dark": format!("image: dark-{i}.jpg"), "light": format!("image: light-{i}.jpg")})).collect::<Vec<_>>())).unwrap();
    rt.state.appearance.loading = 100;
    rt.update(move |s, _| crate::settings::appearance::take(s, crate::settings::appearance::Got::Presets(Ok(presets))));
    let waiting = |rt: &Runtime<Prefs>, side: &str| rt.state.appearance.waiting.iter().filter(|p| p.contains(side)).count();
    assert_eq!((waiting(&rt, "dark"), waiting(&rt, "light")), (9, 0));
    rt.set_system_dark(false);
    settle(&mut rt);
    assert_eq!((waiting(&rt, "dark"), waiting(&rt, "light")), (0, 9), "only what is on screen is still wanted");
    rt.set_system_dark(true);
    settle(&mut rt);
    assert_eq!((waiting(&rt, "dark"), waiting(&rt, "light")), (9, 0), "what was let go is asked for again");

    let first = rt.state.appearance.waiting.pop_front().unwrap();
    rt.set_system_dark(false);
    settle(&mut rt);
    rt.set_system_dark(true);
    settle(&mut rt);
    let wanted = |rt: &Runtime<Prefs>| rt.state.appearance.waiting.iter().filter(|p| **p == first).count();
    assert_eq!(wanted(&rt), 0, "it is still on its way");
    let failed = |rt: &mut Runtime<Prefs>| {
        let first = first.clone();
        rt.update(move |s, _| crate::settings::appearance::take(s, crate::settings::appearance::Got::Thumb(first, Err("gone".into()))));
    };
    failed(&mut rt);
    assert_eq!(wanted(&rt), 1, "a picture wanted again while on its way is asked for once more when that fails");
    rt.state.appearance.waiting.clear();
    failed(&mut rt);
    assert_eq!(wanted(&rt), 0, "and not over and over");
}

#[test]
fn a_phone_asks_for_no_pictures_until_it_knows_what_it_is_allowed() {
    if !isolated("settings_touch::a_phone_asks_for_no_pictures_until_it_knows_what_it_is_allowed") {
        return;
    }
    crate::look::take_view(crate::look::ticket(), serde_json::from_value(json!({"values": {}, "chosen": {}})).unwrap());
    let mut rt = phone(PHONE);
    show(&mut rt, 2);
    let presets: Vec<feed::look::Preset> = serde_json::from_value(json!([{"name": "p", "value": "p", "dark": "image: dark.jpg", "light": "image: light.jpg"}])).unwrap();
    let settings = rt.state.settings.take();
    rt.state.appearance.loading = 0;
    rt.update(move |s, _| crate::settings::appearance::take(s, crate::settings::appearance::Got::Presets(Ok(presets))));
    assert_eq!((rt.state.appearance.waiting.len(), rt.state.appearance.loading), (1, 0), "nothing is asked for before the settings are read");
    let refused = feed::prefs::Failure { denied: true, scope: "settings", ..feed::prefs::Failure::new("no") };
    rt.state.settings = Some(Err(refused));
    rt.update(|s, _| crate::settings::appearance::load_waiting(s));
    assert_eq!((rt.state.appearance.waiting.len(), rt.state.appearance.loading), (0, 0), "a phone that may only look asks for none");
    rt.state.settings = settings;
}

#[test]
fn a_healthy_agent_says_so_once_and_keeps_the_rest_behind_details() {
    if !isolated("settings_touch::a_healthy_agent_says_so_once_and_keeps_the_rest_behind_details") {
        return;
    }
    let mut rt = phone((PHONE.0, 4000.0));
    show(&mut rt, 0);
    let surfaces: Vec<feed::health::Surface> = serde_json::from_value(json!([
        {"name": "claude", "connected": true, "health": "healthy"},
        {"name": "codex", "connected": true, "health": "healthy", "healthDetail": "The bridge is missing at ws://127.0.0.1:1", "runtime": {"name": "Codex app-server daemon", "reachable": true, "durable": true, "notes": [{"message": "The bridge is missing at ws://127.0.0.1:1", "remediation": "run a command"}]}},
        {"name": "notion", "connected": false, "health": "degraded", "error": "exit 3"},
    ])).unwrap();
    rt.update(move |s, _| {
        if let Some(Ok(base)) = &mut s.base {
            base.surfaces = surfaces;
        }
    });
    settle(&mut rt);
    assert!(says(&rt, "Ready") && !says(&rt, "Healthy") && !says(&rt, "ws://127") && !says(&rt, "stays available"));
    assert!(says(&rt, "Notion isn't available right now."), "a failure says why without a tap");
    press(&mut rt, "settings-details-codex");
    assert!(says(&rt, "stays available in the background."));
    assert_eq!(rt.elements().iter().filter(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains("ws://127"))).count(), 1);
}

#[test]
fn a_computer_that_cannot_be_reached_keeps_the_technical_reason_behind_details() {
    if !isolated("settings_touch::a_computer_that_cannot_be_reached_keeps_the_technical_reason_behind_details") {
        return;
    }
    let mut rt = phone((PHONE.0, 4000.0));
    show(&mut rt, crate::settings::phone::COMPUTERS);
    assert!(says(&rt, "Can't be reached"));
    let technical = |rt: &Runtime<Prefs>| rt.elements().iter().any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains("i/o timeout")));
    assert!(!technical(&rt));
    press(&mut rt, "settings-computer-h3");
    assert!(technical(&rt));
}

#[test]
fn a_computer_that_cannot_give_its_usage_keeps_its_address_behind_details() {
    if !isolated("settings_touch::a_computer_that_cannot_give_its_usage_keeps_its_address_behind_details") {
        return;
    }
    let mut rt = phone((PHONE.0, 4000.0));
    show(&mut rt, usage::TAB);
    let address = |rt: &Runtime<Prefs>| rt.elements().iter().any(|e| !e.exiting && [&e.text, &e.label].into_iter().flatten().any(|t| t.contains("7412") || t.contains("example.net")));
    assert!(says(&rt, "Can't reach laptop right now.") && !address(&rt));
    press(&mut rt, "usage-details-h2::");
    assert!(address(&rt));
    press(&mut rt, "usage-details-h2::");
    assert!(says(&rt, "Can't reach laptop right now.") && !address(&rt));
    assert!(says(&rt, "The proxy settings on laptop aren't valid.") && !says(&rt, "100.99.0.2"));
    press(&mut rt, "usage-details-proxy:laptop");
    assert!(says(&rt, "100.99.0.2"));
}

#[test]
fn a_mac_keeps_a_computers_address_behind_details_too() {
    if !isolated("settings_touch::a_mac_keeps_a_computers_address_behind_details_too") {
        return;
    }
    fn says_it<S: 'static>(rt: &Runtime<S>, words: &str) -> bool {
        rt.elements().iter().any(|e| !e.exiting && [&e.text, &e.label].into_iter().flatten().any(|t| t.contains(words)))
    }
    fn press_on<S: 'static>(rt: &mut Runtime<S>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..90 {
            rt.frame(DT);
        }
    }
    let dir = Dir::new("mac-usage");
    let mut mac = runtime(app(sessions(&["a"]), &dir), (1280.0, 900.0));
    let sets: Vec<feed::prefer::Set> = feed::reply::parse(reply("/api/v1/usage")["sets"].clone()).unwrap();
    mac.update(move |s, _| {
        s.accounts.open = true;
        s.accounts.sets = Some(Ok(sets));
    });
    for _ in 0..90 {
        mac.frame(DT);
    }
    assert!(!form::touch());
    assert!(says_it(&mac, "Can't reach laptop right now.") && !says_it(&mac, "laptop.example.net"));
    press_on(&mut mac, "usage-details-h2::");
    assert!(says_it(&mac, "laptop.example.net"));
    assert!(says_it(&mac, "The proxy settings on laptop aren't valid.") && !says_it(&mac, "100.99.0.2"));

    sample_computer();
    let mut rt = opened((SIZE.0, 4000.0));
    show(&mut rt, TABS.iter().position(|t| *t == "Devices").unwrap());
    assert!(says_it(&rt, "Unreachable") && !says_it(&rt, "i/o timeout"));
    press_on(&mut rt, "settings-details-host-h3");
    assert!(says_it(&rt, "i/o timeout"));
}

#[test]
fn the_longest_name_a_computer_can_have_breaks_inside_its_card() {
    if !isolated("settings_touch::the_longest_name_a_computer_can_have_breaks_inside_its_card") {
        return;
    }
    LONG_NAMES.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut rt = phone((PHONE.0, 4000.0));
    let mut spilled = std::collections::BTreeSet::new();
    let mut look = |rt: &Runtime<Prefs>, page: &str| {
        spilled.extend(rt.overflow_warnings().into_iter().map(|w| format!("{page}: {}", w.message)));
        rt.elements().iter().filter(|e| !e.exiting && e.key.as_deref() != Some("settings-whose") && e.text.as_deref().is_some_and(|t| t.contains(LONG))).count()
    };
    for page in pages(&rt) {
        show(&mut rt, page);
        let named = look(&rt, pages_of::name(page));
        assert!(page != 0 || named >= 1, "where to allow a permission: {named}");
        assert!(page != pages_of::COMPUTERS || named >= 3, "the connected computer and two others: {named}");
    }
    VIEW_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut rt = phone((PHONE.0, 4000.0));
    for page in pages(&rt) {
        show(&mut rt, page);
        look(&rt, pages_of::name(page));
    }
    assert!(spilled.is_empty(), "{}", spilled.into_iter().collect::<Vec<_>>().join("\n"));
}

fn beside_the_clock(rt: &mut Runtime<Prefs>, size: (f32, f32), across: Option<bool>) -> f32 {
    let clock = 84.0;
    rt.set_viewport(size, 1.0);
    rt.set_safe_area([0.0, clock, 34.0, 0.0]);
    let covered = DisplayFeature::fold([size.0 - clock, 0.0, clock, 100.0], DisplayFeatureOrientation::Vertical, DisplayFeatureState::Flat).with_occlusion(rune::DisplayFeatureOcclusion::Full);
    let fold = across.map(|across| {
        let middle = if across { size.1 } else { size.0 } / 2.0 - 10.0;
        let (bounds, way) = if across { ([0.0, middle, size.0, 20.0], DisplayFeatureOrientation::Horizontal) } else { ([middle, 0.0, 20.0, size.1], DisplayFeatureOrientation::Vertical) };
        DisplayFeature::fold(bounds, way, DisplayFeatureState::HalfOpened)
    });
    rt.set_display_features(fold.into_iter().chain([covered]).collect::<Vec<_>>());
    settle(rt);
    size.0 - clock / 2.0
}

#[test]
fn a_finger_beside_the_clock_scrolls_settings_on_an_open_or_bent_phone() {
    if !isolated("settings_touch::a_finger_beside_the_clock_scrolls_settings_on_an_open_or_bent_phone") {
        return;
    }
    let mut rt = phone(SIDEWAYS);
    show(&mut rt, 1);
    let mut at = 0.0;
    for across in [None, Some(false), Some(true)] {
        let x = beside_the_clock(&mut rt, SIDEWAYS, across);
        let mut tried = |rt: &mut Runtime<Prefs>, strip: &str, list: &str| {
            let r = rt.presented(strip).unwrap_or_else(|| panic!("{strip} {across:?}")).0;
            assert!(r[0] + r[2] == SIDEWAYS.0 && r[2] == 84.0, "{strip} {across:?}: {r:?}");
            let before = rt.scroll_offset_f64(list).unwrap().1;
            let (from, to) = (r[1] + r[3] * 0.8, r[1] + r[3] * 0.8 - 60.0);
            at += 10.0;
            rt.touch(7, rune::TouchPhase::Started, x, from, at);
            for i in 1..=10 {
                rt.touch(7, rune::TouchPhase::Moved, x, from + (to - from) * i as f32 / 10.0, at + 0.03 * i as f64);
                rt.frame(DT);
            }
            let held = rt.scroll_offset_f64(list).unwrap().1 - before;
            assert!((held - (from - to) as f64).abs() < 12.0, "{list} {across:?} follows the finger: {held}");
            rt.touch(7, rune::TouchPhase::Ended, x, to, at + 0.31);
            settle(rt);
            assert!(rt.scroll_offset_f64(list).unwrap().1 - before > held + 5.0, "{list} {across:?} coasts on");
            let tab = rt.state.tab;
            rt.touch(8, rune::TouchPhase::Started, x, to, at + 5.0);
            rt.touch(8, rune::TouchPhase::Ended, x, to, at + 5.05);
            settle(rt);
            assert!(rt.state.tab == tab && shown(rt, "settings-main"), "a tap there does nothing");
        };
        tried(&mut rt, "settings-beside-clock", "settings-scroll");
        assert_eq!(shown(&rt, "settings-tabs-beside-clock"), across == Some(true));
        rt.wheel(SIDEWAYS.0 * 0.7, 200.0, 20000.0);
        settle(&mut rt);
        for e in rt.elements().iter().filter(|e| !e.exiting && e.text.is_some()) {
            assert!(e.rect[0] + e.rect[2] <= SIDEWAYS.0 - 84.0 + 0.5, "{across:?}: {:?} runs into the column", e.text);
        }
    }
}

#[test]
fn cards_reach_as_far_as_done_on_a_phone() {
    if !isolated("settings_touch::cards_reach_as_far_as_done_on_a_phone") {
        return;
    }
    let mut rt = phone(SIDEWAYS);
    for across in [None, Some(true), Some(false)] {
        beside_the_clock(&mut rt, SIDEWAYS, across);
        show(&mut rt, 1);
        let done = rt.presented("settings-done").unwrap().0;
        let scroll = rt.presented("settings-scroll").unwrap().0;
        let widest = rt.elements().iter().filter(|e| !e.exiting && e.path.contains("settings-scroll/")).map(|e| e.rect[0] + e.rect[2]).filter(|end| *end < scroll[0] + scroll[2] - 1.0).fold(0.0, f32::max);
        assert!((done[0] + done[2] - widest).abs() <= 24.5, "{across:?}: cards end at {widest}, Done at {}", done[0] + done[2]);
    }
}

#[test]
fn a_usage_bar_has_a_line_of_its_own_where_the_row_is_narrow() {
    if !isolated("settings_touch::a_usage_bar_has_a_line_of_its_own_where_the_row_is_narrow") {
        return;
    }
    let mut rt = phone(PHONE);
    show(&mut rt, usage::TAB);
    let looked = |rt: &Runtime<Prefs>| {
        let bar = rt.elements().iter().find(|e| !e.exiting && e.path.ends_with("usage-bar")).expect("a bar").rect;
        let percent = rt.elements().iter().find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.ends_with('%'))).expect("a percentage").rect;
        (bar[2], bar[1] >= percent[1] + percent[3] - 1.0)
    };
    let (wide, below) = looked(&rt);
    assert!(wide > 300.0 && below, "402: {wide}");
    rt.set_viewport(COVER, 1.0);
    settle(&mut rt);
    let (wide, below) = looked(&rt);
    assert!(wide > 300.0 && below, "466: {wide}");
    for (across, least) in [(Some(false), 300.0), (Some(true), 120.0), (None, 120.0)] {
        beside_the_clock(&mut rt, SIDEWAYS, across);
        show(&mut rt, usage::TAB);
        let (wide, below) = looked(&rt);
        assert!(wide >= least && below == (across == Some(false)), "{across:?}: {wide} {below}");
    }
}

#[test]
fn the_phone_in_the_hand_is_named_in_the_devices_list() {
    if !isolated("settings_touch::the_phone_in_the_hand_is_named_in_the_devices_list") {
        return;
    }
    let mut rt = phone((PHONE.0, 3000.0));
    show(&mut rt, TABS.iter().position(|t| *t == "Devices").unwrap());
    let named = |words: &str| rt.elements().iter().filter(|e| !e.exiting && e.path.contains("settings-front") && e.text.as_deref() == Some(words)).count();
    assert_eq!((named("This phone"), named("iPhone")), (1, 1));
    assert!(says(&rt, "iPhone · Notifications off"), "its own name stays beside it");
    press(&mut rt, "settings-revoke-d2");
    assert!(says(&rt, "Disconnect this phone from"));
}

#[test]
fn the_chats_of_an_account_are_one_line_that_opens() {
    if !isolated("settings_touch::the_chats_of_an_account_are_one_line_that_opens") {
        return;
    }
    let mut rt = phone(PHONE);
    let chat = |id: &str| session(id, 1, json!({"name": format!("chat {id}"), "claudeConfigRoot": {"root": "/roots/default", "name": "default"}}));
    let chats: Vec<_> = ["a", "b", "c"].map(chat).into();
    crate::settings::overview::sessions_changed(&std::sync::Arc::new(chats), &[], Some(0));
    show(&mut rt, usage::TAB);
    assert!(says(&rt, "3 chats") && !says(&rt, "chat a"));
    press(&mut rt, "usage-chats-h1:/roots/default");
    assert!(says(&rt, "chat a") && says(&rt, "chat c"));
    press(&mut rt, "usage-chats-h1:/roots/default");
    assert!(!says(&rt, "chat a"));
    press(&mut rt, "usage-chats-h1:/roots/default");
    press(&mut rt, "usage-session-b");
    assert_eq!(crate::ui::delivery::asked(), 1, "a chat in the list opens");
}

#[test]
fn every_accent_colour_stays_inside_its_card() {
    if !isolated("settings_touch::every_accent_colour_stays_inside_its_card") {
        return;
    }
    let mut rt = phone(COVER);
    let clock = 84.0;
    for scale in [1.0, 1.3, 1.6] {
        let view: feed::look::View = serde_json::from_value(json!({"values": {"text.scale": scale}, "chosen": {"text.scale": scale.to_string()}})).unwrap();
        crate::look::take_view(crate::look::ticket(), view);
        for (size, right) in [(PHONE, 0.0), (COVER, clock), (UPRIGHT, 0.0), (SIDEWAYS, 0.0)] {
            rt.set_viewport(size, 1.0);
            rt.set_safe_area([0.0, right, 34.0, 0.0]);
            settle(&mut rt);
            show(&mut rt, 2);
            let row = rt.presented("appearance-accents").expect("the accents are on screen").0;
            let page = rt.presented("appearance-page").expect("the page is on screen").0;
            for one in rt.elements().iter().filter(|e| !e.exiting && e.path.contains("appearance-accents") && e.role == "button") {
                assert!(one.rect[0] + one.rect[2] <= page[0] + page[2] - 8.0, "{size:?} at {scale}: {:?} in {row:?} on {page:?}", one.rect);
            }
            assert!(shown(&rt, "appearance-swatch-Any colour"));
        }
    }
}

#[test]
fn phone_access_cannot_be_turned_off_from_the_phone_using_it() {
    if !isolated("settings_touch::phone_access_cannot_be_turned_off_from_the_phone_using_it") {
        return;
    }
    let mut rt = phone(PHONE);
    show(&mut rt, 3);
    let access = rt.elements().into_iter().find(|e| !e.exiting && e.role == "switch" && e.label.as_deref() == Some("Phone access")).expect("the switch is on screen");
    let (x, y) = (access.rect[0] + access.rect[2] / 2.0, access.rect[1] + access.rect[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert!(says(&rt, "turn it off on the computer"));
}

#[test]
fn another_computer_keeps_the_open_settings_page_and_reads_it_again() {
    if !isolated("settings_touch::another_computer_keeps_the_open_settings_page_and_reads_it_again") {
        return;
    }
    let mut rt = phone(PHONE);
    show(&mut rt, 1);
    rt.update(|s, _| crate::settings::touch::restart(s));
    settle(&mut rt);
    assert!(rt.state.tab == 1 && shown(&rt, "settings-front"));
    assert!(rt.state.settings.is_none(), "nothing from the last computer is left");
}

#[test]
fn chats_from_the_last_computer_are_not_shown_as_the_next_ones() {
    if !isolated("settings_touch::chats_from_the_last_computer_are_not_shown_as_the_next_ones") {
        return;
    }
    let mut rt = phone(PHONE);
    crate::settings::overview::sessions_changed(&std::sync::Arc::new(vec![session("a", 1, json!({"name": "a"}))]), &[], Some(3));
    assert_eq!((crate::settings::overview::chats().len(), crate::settings::overview::initial().needs), (1, 3));
    crate::ui::delivery::ask(crate::ui::delivery::Asked::ShowChat("a".into()));
    rt.update(|s, _| crate::settings::touch::restart(s));
    assert!(crate::settings::overview::chats().is_empty() && rt.state.overview.needs == 0);
    assert_eq!(crate::ui::delivery::asked(), 0, "a chat asked for on the last computer isn't opened on the next one");
}

#[test]
fn a_pairing_code_still_being_made_is_cancelled_where_it_was_asked_for() {
    if !isolated("settings_touch::a_pairing_code_still_being_made_is_cancelled_where_it_was_asked_for") {
        return;
    }
    let mut rt = phone(PHONE);
    show(&mut rt, 3);
    let asked = |what: &str| PAIRINGS.lock().unwrap().iter().filter(|line| line.starts_with(what)).count();
    rt.update(|s, _| crate::settings::devices::start(s));
    until(&mut rt, "the request for a code", |_| asked("POST") == 1);
    rt.update(|s, _| crate::settings::touch::restart(s));
    until(&mut rt, "the cancel", |_| asked("DELETE /api/v1/pairings?id=code1") == 1);
}

fn cancelled(leave: fn(&mut Prefs), answered: bool) {
    let mut rt = phone(PHONE);
    show(&mut rt, 3);
    let asked = |what: &str| PAIRINGS.lock().unwrap().iter().filter(|line| line.starts_with(what)).count();
    let wait = |what: &str| {
        let started = std::time::Instant::now();
        while asked(what) == 0 {
            assert!(started.elapsed() < WAIT, "{what} never came");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    rt.update(|s, _| crate::settings::devices::start(s));
    wait("POST");
    if answered {
        std::thread::sleep(std::time::Duration::from_millis(600));
    }
    leave(&mut rt.state);
    wait("DELETE /api/v1/pairings?id=code1");
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(asked("DELETE"), 1);
}

#[test]
fn done_cancels_a_pairing_code_still_being_made_without_opening_settings_again() {
    if isolated("settings_touch::done_cancels_a_pairing_code_still_being_made_without_opening_settings_again") {
        cancelled(crate::settings::touch::away, false);
    }
}

#[test]
fn done_cancels_a_pairing_code_that_came_but_was_not_shown_yet() {
    if isolated("settings_touch::done_cancels_a_pairing_code_that_came_but_was_not_shown_yet") {
        cancelled(crate::settings::touch::away, true);
    }
}

#[test]
fn another_computer_cancels_a_pairing_code_that_came_but_was_not_shown_yet() {
    if isolated("settings_touch::another_computer_cancels_a_pairing_code_that_came_but_was_not_shown_yet") {
        cancelled(crate::settings::touch::restart, true);
    }
}

#[test]
fn closed_settings_stop_listening_to_the_computer() {
    if !isolated("settings_touch::closed_settings_stop_listening_to_the_computer") {
        return;
    }
    let mut rt = phone(PHONE);
    let before = rt.state.watcher.load(std::sync::atomic::Ordering::Acquire);
    rt.update(|s, _| s.rewatch = true);
    press(&mut rt, "settings-done");
    assert!(rt.state.watcher.load(std::sync::atomic::Ordering::Acquire) > before && !rt.state.rewatch);
}

#[test]
fn a_phone_says_where_to_allow_what_macos_asks_for() {
    if !isolated("settings_touch::a_phone_says_where_to_allow_what_macos_asks_for") {
        return;
    }
    let mut rt = phone(PHONE);
    show(&mut rt, 0);
    until(&mut rt, "the permissions", |rt| rt.state.overview.permissions.is_some());
    assert!(says(&rt, "on studio. Turn them on there.") && !shown(&rt, "settings-permissions-ask"));
}

#[test]
fn the_settings_window_on_a_computer_keeps_its_tabs_and_has_no_usage_page() {
    if !isolated("settings_touch::the_settings_window_on_a_computer_keeps_its_tabs_and_has_no_usage_page") {
        return;
    }
    sample_computer();
    let mut rt = opened(SIZE);
    assert!(shown(&rt, &tab(TABS.len() - 1)) && !shown(&rt, &tab(usage::TAB)));
    assert!(!shown(&rt, "settings-done") && !shown(&rt, "settings-list"));
    press(&mut rt, &tab(1));
    let mut seen = false;
    for _ in 0..20 {
        seen |= says(&rt, "Brings Agenthail forward");
        rt.wheel(SIZE.0 * 0.6, SIZE.1 * 0.6, -300.0);
        settle(&mut rt);
    }
    assert!(seen, "the shortcuts are listed on a computer");
}

#[test]
fn scrolling_with_a_finger_on_a_slider_moves_the_page_and_not_the_slider() {
    if !isolated("settings_touch::scrolling_with_a_finger_on_a_slider_moves_the_page_and_not_the_slider") {
        return;
    }
    let mut rt = phone(PHONE);
    show(&mut rt, 2);
    let slider = |rt: &Runtime<Prefs>| rt.elements().into_iter().find(|e| !e.exiting && e.role == "slider").expect("a slider is on screen");
    let before = slider(&rt);
    let words = |rt: &Runtime<Prefs>| rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).collect::<Vec<_>>();
    let said = words(&rt);
    let (x, y) = (before.rect[0] + before.rect[2] * 0.75, before.rect[1] + before.rect[3] / 2.0);
    rt.touch(7, rune::TouchPhase::Started, x, y, 1.0);
    for i in 1..=10 {
        rt.touch(7, rune::TouchPhase::Moved, x + i as f32 * 0.3, y - i as f32 * 12.0, 1.0 + i as f64 * 0.03);
        rt.frame(DT);
    }
    rt.touch(7, rune::TouchPhase::Ended, x + 3.0, y - 120.0, 1.5);
    settle(&mut rt);
    let after = slider(&rt);
    assert!(after.rect[1] < before.rect[1] - 60.0, "the page scrolls: {:?} to {:?}", before.rect, after.rect);
    assert_eq!(words(&rt), said);
}

#[path = "phone_settings_tests.rs"]
mod phone;

#[path = "phone_settings_state_tests.rs"]
mod state;
#[path = "phone_messages_tests.rs"]
mod messages;
