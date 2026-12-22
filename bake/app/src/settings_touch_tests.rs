use std::io::{BufRead, Write};

use agenthail_ui::form;
use rune::{DisplayFeature, DisplayFeatureOrientation, DisplayFeatureState};

use super::*;
use crate::settings::{Prefs, SIZE, TABS, usage};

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
            "daemon": {"running": true, "host": {"id": "h1", "name": "studio", "state": "local"}, "hosts": [
                {"id": "h2", "name": "laptop", "state": "connected", "build": {"version": "1.2.3", "revision": "abcdef0123"}},
                {"id": "h3", "name": "a-computer-with-a-long-name", "state": "error", "error": "reach host a-computer-with-a-long-name.example.net:7412: Get \"https://a-computer-with-a-long-name.example.net:7412/api/v1/version\": i/o timeout"},
            ]},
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
        "/api/v1/notification-preferences" => json!({"preferences": [{"id": "lead-only", "title": "Only the lead's completions in projects with a lead", "detail": "Other agents stay quiet when they finish. Questions always come through.", "default": true, "value": true}]}),
        "/api/v1/devices" => json!({"devices": [{"id": "d1", "name": "iPhone", "scopes": ["read", "control"], "createdAt": at, "lastSeenAt": at, "pushEnabled": true, "browser": false}]}),
        "/api/v1/permissions" => json!({"supported": true, "holder": "Agenthail Daemon", "grants": [{"name": "Accessibility", "state": "granted", "pane": "Accessibility", "url": "x-apple.systempreferences:a"}, {"name": "Screen Recording", "state": "denied", "pane": "Screen Recording", "url": "x-apple.systempreferences:b"}, {"name": "Automation", "state": "missing", "pane": "Automation", "url": "x-apple.systempreferences:c"}]}),
        "/api/v1/agents" => json!({
            "roles": [{"name": "lead", "builtIn": true, "description": "Runs the project", "reach": "project", "definition": {"reach": "project"}, "effectiveDefaults": {"session-create": "allow"}}, {"name": "reviewer", "builtIn": true, "reach": "project", "definition": {"reach": "project"}}],
            "actions": [{"name": "session-create", "default": "allow", "detail": "Start a session on this computer"}],
            "assignments": [{"target": "s1", "kind": "session", "role": "lead"}],
        }),
        "/api/v1/usage" => json!({"sets": [
            {"host": "studio", "hostId": "h1", "local": true, "provider": "claude", "name": "default", "account": "sam.with.a.long.address@example.com", "root": "/roots/default", "meters": [meter]},
            {"host": "studio", "hostId": "h1", "local": true, "provider": "claude", "name": "shared", "root": "/roots/work", "proxy": {"id": "x", "name": "shared"}},
            {"host": "studio", "hostId": "h1", "local": true, "provider": "proxy", "proxy": {"id": "x", "name": "shared"}, "accounts": [account("one"), account("two")]},
        ]}),
        "/api/v1/pairings" => json!({"id": "code1", "expiresAt": "2099-01-02T03:04:05Z", "pairingURL": "agenthail://pair?sample"}),
        _ => json!({"items": []}),
    }
}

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
                let _ = std::io::Read::read_exact(&mut from, &mut vec![0; length]);
                let pairing = first.contains(" /api/v1/pairings");
                if pairing {
                    PAIRINGS.lock().unwrap().push(first.clone());
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
                if !pairing && !first.starts_with("GET ") {
                    eprintln!("looking at settings changed something: {first}");
                    std::process::exit(9);
                }
                let path = first.split_whitespace().nth(1).unwrap_or_default().split('?').next().unwrap_or_default().to_string();
                let body = reply(&path).to_string();
                let mut stream = stream;
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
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

fn show(rt: &mut Runtime<Prefs>, i: usize) {
    if shown(rt, "settings-back") {
        press(rt, "settings-back");
    }
    press(rt, &tab(i));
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
    for i in 0..=TABS.len() {
        assert!(shown(&rt, &tab(i)), "{i} is listed");
        show(&mut rt, i);
        assert_eq!(rt.state.tab, i);
        assert!(shown(&rt, "settings-front") && shown(&rt, "settings-done"));
        press(&mut rt, "settings-back");
        assert!(!shown(&rt, "settings-front"));
    }
    show(&mut rt, 1);
    rt.set_viewport(UPRIGHT, 1.0);
    settle(&mut rt);
    assert!(shown(&rt, "settings-beside") && shown(&rt, &tab(1)) && !shown(&rt, "settings-back"));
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
    for (to, stays) in [(60.0, true), (260.0, false)] {
        touch(&mut rt, rune::TouchPhase::Started, 4.0, 1.0);
        for i in 1..=10 {
            touch(&mut rt, rune::TouchPhase::Moved, 4.0 + (to - 4.0) * i as f32 / 10.0, 0.05);
        }
        assert!((left(&rt, "settings-front") - (to - 4.0)).abs() < 14.0, "the page is under the finger: {}", left(&rt, "settings-front"));
        assert!(left(&rt, "settings-list") < 0.0, "the list trails behind it");
        touch(&mut rt, rune::TouchPhase::Moved, to, 0.3);
        touch(&mut rt, rune::TouchPhase::Ended, to, 0.01);
        std::thread::sleep(std::time::Duration::from_millis(350));
        settle(&mut rt);
        assert_eq!(shown(&rt, "settings-front"), stays, "let go at {to}");
        assert!(stays || left(&rt, "settings-list").abs() < 0.5);
    }
}

fn faults(rt: &mut Runtime<Prefs>, page: &str, size: (f32, f32)) -> std::collections::BTreeSet<String> {
    let mut found = std::collections::BTreeSet::new();
    let small = |e: &rune::ElementInfo| ["button", "link", "combobox", "menuitem", "tab", "switch", "radio", "checkbox"].contains(&&*e.role) && e.rect[3] > 0.0 && e.rect[3] < form::TARGET - 0.5;
    for _ in 0..12 {
        for e in rt.elements().into_iter().filter(|e| !e.exiting && e.rect[2] > 0.0) {
            let [x, _, w, h] = e.rect;
            let named = e.label.clone().or_else(|| e.text.clone()).unwrap_or_default();
            if named.is_empty() {
                continue;
            }
            if x < -0.5 || x + w > size.0 + 0.5 {
                found.insert(format!("{page} at {}: {named:?} runs off the side, {}..{}", size.0, x.round(), (x + w).round()));
            }
            if small(&e) {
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
        for i in 0..=TABS.len() {
            show(&mut rt, i);
            found.append(&mut faults(&mut rt, &format!("page {i}"), size));
            if let Some(edit) = rt.elements().into_iter().find(|e| !e.exiting && e.role == "button" && e.label.as_deref() == Some("Edit")).filter(|e| !shown(&rt, "settings-relay-edit-cancel") && e.rect[1] > 60.0) {
                rt.pointer_down(edit.rect[0] + 10.0, edit.rect[1] + 10.0);
                rt.pointer_up(edit.rect[0] + 10.0, edit.rect[1] + 10.0);
                settle(&mut rt);
                assert!(shown(&rt, "settings-relay-edit-cancel"), "the handoff opens for editing");
                found.append(&mut faults(&mut rt, "editing a handoff", size));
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
fn settings_on_a_bent_phone_stay_in_one_half() {
    if !isolated("settings_touch::settings_on_a_bent_phone_stay_in_one_half") {
        return;
    }
    let mut rt = phone(PHONE);
    show(&mut rt, 1);
    for (size, across) in [(UPRIGHT, true), (UPRIGHT, false), (SIDEWAYS, true), (SIDEWAYS, false)] {
        rt.set_viewport(size, 1.0);
        let middle = if across { size.1 } else { size.0 } / 2.0;
        let (from, to) = (middle - 10.0, middle + 10.0);
        let (bounds, way) = if across { ([0.0, from, size.0, 20.0], DisplayFeatureOrientation::Horizontal) } else { ([from, 0.0, 20.0, size.1], DisplayFeatureOrientation::Vertical) };
        rt.set_display_features([DisplayFeature::fold(bounds, way, DisplayFeatureState::HalfOpened)]);
        settle(&mut rt);
        let half = rt.presented("settings-half").expect("one half holds Settings").0;
        let (start, end) = if across { (half[1], half[1] + half[3]) } else { (half[0], half[0] + half[2]) };
        assert!(end <= from + 0.5 || start >= to - 0.5, "{size:?} {across}: {half:?}");
        assert!(shown(&rt, "settings-front"));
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
    assert!(says(&rt, "macOS asks for these on its own screen") && !shown(&rt, "settings-permissions-ask"));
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
