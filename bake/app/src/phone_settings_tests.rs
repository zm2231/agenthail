use std::sync::OnceLock;
use std::sync::atomic::Ordering;

use feed::push::{Answer, Attestation, Handset, Permission};

use super::super::phone::{Screen, Shots, as_phone_with, reshape};
use super::*;

struct Alerts;

static ALLOWED: OnceLock<Permission> = OnceLock::new();

impl Handset for Alerts {
    fn saved(&self, _: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn save(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn clear(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn kept(&self) -> Result<Vec<Vec<u8>>, String> {
        Ok(Vec::new())
    }
    fn drop_receipt(&self, _: &str) {}
    fn attest(&self, _: &[u8]) -> Result<Attestation, String> {
        Err("no proof on a test phone".into())
    }
    fn environment(&self) -> String {
        "sandbox".into()
    }
    fn turned_off(&self) -> bool {
        false
    }
    fn set_turned_off(&self, _: bool) {}
    fn permission(&self, answer: Answer) {
        answer(*ALLOWED.get().unwrap_or(&Permission::Allowed));
    }
    fn ask(&self, answer: Answer) {
        self.permission(answer);
    }
    fn request_token(&self) {
        crate::alerts::token(Ok("ab12".into()));
    }
    fn open_settings(&self) {}
}

fn ago(minutes: i64) -> String {
    (time::OffsetDateTime::now_utc() - time::Duration::minutes(minutes)).format(&time::format_description::well_known::Rfc3339).unwrap()
}

fn day_to_day(path: &str) -> Option<serde_json::Value> {
    let queued = |id: i64, to: &str, message: &str, status: &str, error: &str| json!({"id": id, "sessionId": format!("s{id}"), "target": to, "message": message, "status": status, "queuedAt": ago(id * 7), "author": "person", "lastError": error, "heldBy": if status == "pending" { "busy" } else { "" }, "evidence": if status == "dead" { "failed" } else { "" }});
    let relay = |id: i64, from: &str, to: &str, paused: bool| json!({"handoff": "turn_complete", "id": id, "from": from, "to": to, "pattern": ".*", "state": if paused { "paused" } else { "active" }, "active": true, "paused": paused, "fireCount": id * 3, "lastFiredAt": ago(id * 31)});
    let sent = |id: i64, to: &str, message: &str, error: Option<&str>| json!({"id": id, "createdAt": ago(id * 11), "kind": if error.is_some() { "failed" } else { "delivered" }, "sessionId": format!("s{id}"), "target": to, "source": "agenthail-person", "message": message, "error": error, "evidence": if error.is_some() { "failed" } else { "submitted" }});
    let meter = |label: &str, percent: i64, hours: i64| json!({"provider": "claude", "kind": label, "label": label, "percent": percent, "severity": if percent > 90 { "critical" } else if percent > 60 { "warning" } else { "ok" }, "resetsAt": ago(-hours * 60), "asOf": ago(2)});
    let account = |id: &str, label: &str, five: i64, week: i64, routed: bool| json!({"id": id, "provider": "claude", "label": label, "status": "active", "preferred": routed, "routed": routed, "meters": [meter("Claude 5h", five, 3), meter("Claude week", week, 71)]});
    let action = |name: &str, default: &str, detail: &str| json!({"name": name, "default": default, "detail": detail});
    let grant = |name: &str, state: &str| json!({"name": name, "state": state, "pane": name, "url": "x-apple.systempreferences:a"});
    Some(match path {
        "/api/v1/snapshot" => json!({
            "daemon": {"running": true, "host": {"id": "h1", "name": "studio", "state": "local"}, "hosts": [
                {"id": "h2", "name": "laptop", "state": "connected", "build": {"version": "1.42.0", "revision": "abcdef0123"}},
                {"id": "h3", "name": "build-server", "state": "unreachable", "detail": "reach host build-server.example.net:7412: Get \"https://build-server.example.net:7412/api/v1/version\": i/o timeout"},
            ]},
            "surfaces": [
                {"name": "claude", "connected": true, "health": "healthy", "capabilities": {"send": true}},
                {"name": "codex", "connected": true, "health": "healthy", "capabilities": {"send": true}, "runtime": {"name": "Codex app-server daemon", "reachable": true, "durable": true}},
                {"name": "notion", "connected": false, "health": "signin_off"},
            ],
            "relays": [relay(1, "@frontend", "@release-lead", false), relay(2, "@import-tests", "@reviewer", true)],
            "channels": [{"name": "launch", "members": ["s1", "s2"], "memberDetails": [{"id": "s1", "display": "@release-lead"}, {"id": "s2", "display": "@frontend"}]}, {"name": "design-review", "members": [], "memberDetails": []}],
            "queue": [
                queued(1, "@release-lead", "Hold the release until the import fix is checked on a real phone", "pending", ""),
                queued(2, "Fix the flaky import test", "Can you also cover an empty file and one with only a header row?", "pending", ""),
                queued(3, "@frontend", "Use the larger button on the folded phone", "dead", "The chat was closed before the message could be sent."),
            ],
            "busyDelivery": "steer", "codexRecentHours": 5, "person": {"name": "Sam", "set": true},
        }),
        "/api/v1/history" => json!({"items": [
            sent(1, "@release-lead", "Go ahead with the rename", None),
            sent(2, "@frontend", "Try the wider column first", None),
            sent(3, "Fix the flaky import test", "Run the whole suite again", Some("The chat is archived.")),
            sent(4, "@reviewer", "Look at the settings pages next", None),
        ]}),
        "/api/v1/notification-preferences" => json!({"preferences": [
            {"id": "leadCompletionsOnly", "title": "Only the lead's completions in projects with a lead", "detail": "Other agents in a project with a lead stay quiet when they finish. Questions, permission requests and Needs you always come through.", "default": true, "value": true},
            {"id": "agentStartedTurns", "title": "Turns other agents start", "detail": "Tell me when an agent finishes a turn that only other agents' messages started. Questions, permission requests and Needs you always come through.", "default": true, "value": false},
        ]}),
        "/api/v1/device" => json!({"device": {"id": "d2", "name": "Sam's iPhone", "createdAt": ago(60 * 24 * 30), "lastSeenAt": ago(0), "pushEnabled": true}}),
        "/api/v1/devices" => json!({"devices": [
            {"id": "d1", "name": "Sam's iPad", "scopes": ["read", "control"], "createdAt": ago(60 * 24 * 50), "lastSeenAt": ago(60 * 26), "pushEnabled": false},
            {"id": "d2", "name": "Sam's iPhone", "scopes": ["read", "control"], "createdAt": ago(60 * 24 * 30), "lastSeenAt": ago(0), "pushEnabled": true},
        ]}),
        "/api/v1/permissions" => json!({"supported": true, "holder": "/Applications/Agenthail Daemon.app", "grants": [grant("Accessibility", "granted"), grant("Screen Recording", "denied"), grant("Automation", "missing"), grant("Full Disk Access", "granted")]}),
        "/api/v1/agents" => json!({
            "roles": [
                {"name": "lead", "builtIn": true, "edited": true, "description": "Runs a project: plans the work, hands it out and checks what comes back.", "reach": "project", "definition": {"reach": "project", "description": "Runs a project: plans the work, hands it out and checks what comes back."}, "effectiveDefaults": {"session-create-remote": "notify"}},
                {"name": "worker", "builtIn": true, "reach": "descendants", "definition": {"reach": "descendants"}},
                {"name": "reviewer", "builtIn": false, "reach": "project", "definition": {"reach": "project"}},
            ],
            "tools": ["agenthail_send", "agenthail_create", "agenthail_ask", "agenthail_history", "agenthail_queue"],
            "actions": [
                action("session-create-remote", "notify", "Start a session on a paired computer"),
                action("project-add", "allow", "Add a folder on this computer that is in no project"),
                action("project-setting", "allow", "Change its own project's settings: its tools, and where its worktrees start"),
                action("relay-edit", "allow", "Change such a relay's destination, pattern or handoff, keeping both ends in its own project"),
                action("work-takeover", "notify", "Take over a work item in its own project whose holder is archived or gone: release it, submit it, or mark it done once its PR merged"),
                action("cross-project-steer", "notify", "Steer or interrupt a session in another project, on any computer, within its ceiling"),
            ],
            "assignments": [{"target": "s1", "kind": "session", "role": "lead"}, {"target": "reviewer", "kind": "alias", "role": "reviewer"}],
        }),
        "/api/v1/usage" => json!({"sets": [
            {"host": "studio", "hostId": "h1", "local": true, "provider": "claude", "name": "default", "account": "sam@example.com", "root": "/roots/default", "meters": [meter("Claude 5h", 34, 2), meter("Claude week", 71, 52)]},
            {"host": "studio", "hostId": "h1", "local": true, "provider": "codex", "name": "codex", "account": "sam@example.com", "root": "/roots/codex", "meters": [meter("Codex 5h", 12, 4), meter("Codex week", 95, 20)]},
            {"host": "studio", "hostId": "h1", "local": true, "provider": "proxy", "proxy": {"id": "x", "name": "shared"}, "accounts": [account("one", "sam.work@example.com", 55, 40, true), account("two", "sam.second.account@example.com", 8, 22, false)]},
            {"host": "build-server", "hostId": "h3", "problem": "build-server: build-server.example.net:7412 answered HTTP 502, but no Agenthail daemon answered behind it"},
        ]}),
        "/api/v1/ui/presets" => json!({"presets": [
            {"value": "gradient: dusk", "name": "Dusk", "dark": "mesh: 3x3, #171934, #181a36, #171934, #94425e, #944247, #94425c, #1f1324, #0f0a14, #1f1324", "light": "mesh: 3x3, #b7bae6, #b8bae6, #b7bae6, #f2d9e2, #f2d9db, #f2d9e1, #d4b4e2, #c7aee0, #d4b4e2"},
            {"value": "gradient: slate", "name": "Slate", "dark": "mesh: 3x3, #1b2230, #222c3d, #1a2433, #2a3447, #33405a, #263042, #161c27, #1d2533, #141a24", "light": "mesh: 3x3, #b9c7e2, #c3d0e7, #b9cae4, #cdd7ea, #dbe2f0, #c8d4e8, #b2c2df, #bccae3, #afc1df"},
            {"value": "gradient: forest", "name": "Forest", "dark": "mesh: 3x3, #0f2a22, #163a2d, #0e2620, #1d4a38, #2a5d47, #1a3f31, #0c1f19, #12302a, #0b1b16", "light": "mesh: 3x3, #b2e8d8, #beeada, #b0e7d9, #c9eedf, #d9f2e7, #c3ebdc, #ace5d3, #b7e8df, #abe3d1"},
            {"value": "gradient: ember", "name": "Ember", "dark": "mesh: 3x3, #2a1410, #3d1d14, #2a120d, #682c1a, #863c21, #582516, #1f0f0b, #2e1610, #1a0c09", "light": "mesh: 3x3, #e7bab2, #ebc3b8, #e9b8ae, #f2d2c8, #f5ded6, #f0cbc1, #e6b7ab, #e8bdb2, #e5b3a9"},
        ]}),
        "/api/v1/ui/log" => json!({"entries": [{"rev": "b2", "author": "Studio", "time": ago(90), "message": "background to Dusk"}, {"rev": "a1", "author": "Studio", "time": ago(900), "message": "text size to 1.1"}]}),
        _ => return None,
    })
}

fn nothing(path: &str) -> Option<serde_json::Value> {
    Some(match path {
        "/api/v1/snapshot" => json!({"daemon": {"running": true, "host": {"id": "h1", "name": "studio", "state": "local"}, "hosts": []}, "surfaces": [], "relays": [], "channels": [], "queue": [], "busyDelivery": "queue", "codexRecentHours": 5, "person": {"name": "Sam", "set": false}}),
        "/api/v1/history" => json!({"items": []}),
        "/api/v1/usage" => json!({"sets": []}),
        "/api/v1/agents" => json!({"roles": [], "tools": [], "actions": [], "assignments": []}),
        "/api/v1/permissions" => json!({"supported": false}),
        _ => return day_to_day(path),
    })
}

fn plenty(path: &str) -> Option<serde_json::Value> {
    let mut reply = day_to_day(path)?;
    if path == "/api/v1/snapshot" {
        for (list, most) in [("queue", 12), ("relays", 9)] {
            let some = reply[list].as_array().unwrap().clone();
            reply[list] = (0..most).map(|i| { let mut one = some[i % some.len()].clone(); one["id"] = json!(i + 1); one }).collect();
        }
        let hosts = reply["daemon"]["hosts"].as_array().unwrap().clone();
        reply["daemon"]["hosts"] = (0..7).map(|i| { let mut one = hosts[i % 2].clone(); one["id"] = json!(format!("h{}", i + 2)); one["name"] = json!(format!("{}-{}", one["name"].as_str().unwrap(), i + 1)); one }).collect();
    }
    if path == "/api/v1/usage" {
        let one = reply["sets"][2]["accounts"][1].clone();
        reply["sets"][2]["accounts"] = (0..8).map(|i| { let mut a = one.clone(); a["id"] = json!(format!("a{i}")); a["label"] = json!(format!("sam.account.{i}@example.com")); a }).collect();
    }
    Some(reply)
}

fn begin(alerts: Permission) {
    let _ = ALLOWED.set(alerts);
    as_phone_with(Some(&Alerts));
    sample_computer();
    answer_with(day_to_day);
    VIEW_ONLY.store(true, Ordering::Relaxed);
    form::follow_width();
    let dir = Dir::new("phone-settings");
    let mut main = runtime(app(sessions(&["a"]), &dir), PHONE);
    for _ in 0..5 {
        main.frame(DT);
    }
    let chat = |id: &str, surface: &str, extra: serde_json::Value| {
        let mut row = extra;
        row["surface"] = json!(surface);
        session(id, 1, row)
    };
    let chats = vec![
        chat("s1", "claude", json!({"name": "Release", "alias": "release-lead", "status": "busy", "claudeConfigRoot": {"root": "/roots/default", "name": "default"}})),
        chat("s2", "claude", json!({"name": "Front end", "alias": "frontend", "claudeConfigRoot": {"root": "/roots/default", "name": "default"}})),
        chat("s3", "codex", json!({"name": "Fix the flaky import test"})),
    ];
    crate::settings::overview::sessions_changed(&std::sync::Arc::new(chats), &[], Some(2));
    crate::pairing::answers_as("studio");
}

const PAGES: [(usize, &str); 11] = [(pages_of::ALERTS, "alerts"), (pages_of::TEXT_SIZE, "text-size"), (usage::TAB, "usage"), (4, "messages"), (0, "apps"), (pages_of::COMPUTERS, "computers"), (1, "general"), (2, "colours"), (3, "phones"), (5, "claude"), (6, "agents")];

fn fresh(screen: Screen, dark: bool) -> Runtime<Prefs> {
    let mut rt = rune::App::new(crate::settings::app()).headless_runtime(screen.size(), Env { system_dark: dark, scale: 1.0 });
    rt.set_system_dark(dark);
    rt.frame(DT);
    reshape(&mut rt, screen);
    rt.update(|s, _| {
        crate::settings::touch::opened(s, None);
        crate::settings::reload(s);
    });
    rt
}

fn waited(rt: &mut Runtime<Prefs>) {
    for _ in 0..60 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        rt.frame(DT);
    }
    settle(rt);
}

fn at_page(rt: &mut Runtime<Prefs>, page: usize) {
    if shown(rt, "settings-back") {
        press(rt, "settings-back");
    }
    rt.update(move |_, tx| tx.scroll_into_view(tab(page)));
    settle(rt);
    press(rt, &tab(page));
    waited(rt);
}

fn every(shots: &mut Shots, tag: &str, screens: &[Screen], looks: &[(&str, bool)]) {
    for &(look, dark) in looks {
        for &screen in screens {
            let mut rt = fresh(screen, dark);
            waited(&mut rt);
            if !shown(&rt, "settings-side") {
                shots.take(&mut rt, screen.size(), &format!("list-{tag}-{}-{look}", screen.name()));
            }
            for (page, name) in PAGES.into_iter().filter(|(page, _)| pages(&rt).contains(page)).collect::<Vec<_>>() {
                at_page(&mut rt, page);
                shots.take(&mut rt, screen.size(), &format!("{name}-{tag}-{}-{look}", screen.name()));
            }
        }
    }
}

fn choose(rt: &mut Runtime<Prefs>, choice: &str) {
    let e = rt.elements().into_iter().find(|e| !e.exiting && e.role == "radio" && e.label.as_deref() == Some(choice)).unwrap_or_else(|| panic!("{choice} is offered"));
    let (x, y) = (e.rect[0] + e.rect[2] / 2.0, e.rect[1] + e.rect[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    waited(rt);
}

fn whole(shots: &mut Shots, tag: &str) {
    for (page, name) in PAGES {
        let mut rt = fresh(Screen::Phone, true);
        waited(&mut rt);
        if !pages(&rt).contains(&page) {
            continue;
        }
        let size = (PHONE.0, 2400.0);
        rt.set_viewport(size, 1.0);
        at_page(&mut rt, page);
        shots.take(&mut rt, size, &format!("whole-{name}-{tag}"));
        for choice in if name == "agents" { &["Roles", "Assignments"][..] } else if name == "phones" { &["Browser sign-in"][..] } else { &[] } {
            choose(&mut rt, choice);
            shots.take(&mut rt, size, &format!("whole-{name}-{}-{tag}", choice.to_lowercase().replace(' ', "-")));
        }
    }
}

const DARK: [(&str, bool); 1] = [("dark", true)];
const LIGHT: [(&str, bool); 1] = [("light", false)];

fn part(name: &str, alerts: Permission) -> Option<Shots> {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated(&format!("settings_touch::phone::{name}")) {
        return None;
    }
    let shots = Shots::new()?;
    begin(alerts);
    Some(shots)
}

#[test]
fn settings_shot_dark() {
    let Some(mut shots) = part("settings_shot_dark", Permission::Allowed) else { return };
    every(&mut shots, "paired", &Screen::ALL, &DARK);
}

#[test]
fn settings_shot_light() {
    let Some(mut shots) = part("settings_shot_light", Permission::Allowed) else { return };
    every(&mut shots, "paired", &Screen::ALL, &LIGHT);
}

#[test]
fn settings_shot_whole() {
    let Some(mut shots) = part("settings_shot_whole", Permission::Allowed) else { return };
    whole(&mut shots, "paired");
}

#[test]
fn settings_shot_largest_text() {
    let Some(mut shots) = part("settings_shot_largest_text", Permission::Allowed) else { return };
    crate::look::hold_text_scale(Some(1.6));
    every(&mut shots, "largest-text", &Screen::ALL, &DARK);
}

#[test]
fn settings_shot_largest_text_light() {
    let Some(mut shots) = part("settings_shot_largest_text_light", Permission::Allowed) else { return };
    crate::look::hold_text_scale(Some(1.6));
    every(&mut shots, "largest-text", &Screen::ALL, &LIGHT);
}

#[test]
fn settings_shot_plenty() {
    let Some(mut shots) = part("settings_shot_plenty", Permission::Allowed) else { return };
    answer_with(plenty);
    every(&mut shots, "plenty", &Screen::ALL, &DARK);
}

#[test]
fn settings_shot_nothing() {
    let Some(mut shots) = part("settings_shot_nothing", Permission::Allowed) else { return };
    answer_with(nothing);
    every(&mut shots, "nothing", &Screen::ALL, &DARK);
}

#[test]
fn settings_shot_failed() {
    let Some(mut shots) = part("settings_shot_failed", Permission::Allowed) else { return };
    TROUBLE.store(FAILS, Ordering::Relaxed);
    every(&mut shots, "failed", &Screen::ALL, &DARK);
}

#[test]
fn settings_shot_unreachable() {
    let Some(mut shots) = part("settings_shot_unreachable", Permission::Allowed) else { return };
    TROUBLE.store(GONE, Ordering::Relaxed);
    every(&mut shots, "unreachable", &Screen::ALL, &DARK);
}

#[test]
fn settings_shot_loading() {
    let Some(mut shots) = part("settings_shot_loading", Permission::Allowed) else { return };
    TROUBLE.store(SLOW, Ordering::Relaxed);
    every(&mut shots, "loading", &Screen::ALL, &DARK);
}

#[test]
fn settings_shot_moving() {
    let Some(mut shots) = part("settings_shot_moving", Permission::Allowed) else { return };
    for (from, to) in [(Screen::Upright, Screen::Cover), (Screen::Cover, Screen::Upright), (Screen::Upright, Screen::Sideways)] {
        let mut rt = fresh(from, true);
        waited(&mut rt);
        at_page(&mut rt, 4);
        rt.wheel(from.size().0 * 0.7, from.size().1 * 0.6, -420.0);
        settle(&mut rt);
        let tag = format!("fold-{}-to-{}", from.name(), to.name());
        shots.take(&mut rt, from.size(), &format!("{tag}-1-before"));
        reshape(&mut rt, to);
        shots.take(&mut rt, to.size(), &format!("{tag}-2-after"));
    }
}

fn goes_away(rt: &mut Runtime<Prefs>) {
    TROUBLE.store(GONE, Ordering::Relaxed);
    rt.update(|s, _| crate::settings::reload(s));
    waited(rt);
}

fn cover(shots: &mut Shots, text: &str) {
    for (page, name) in [(None, "list")].into_iter().chain(PAGES.into_iter().take(6).map(|(page, name)| (Some(page), name))) {
        TROUBLE.store(0, Ordering::Relaxed);
        let mut rt = fresh(Screen::Cover, true);
        waited(&mut rt);
        if let Some(page) = page {
            at_page(&mut rt, page);
        }
        shots.take(&mut rt, COVER, &format!("cover-{name}-{text}"));
        goes_away(&mut rt);
        shots.take(&mut rt, COVER, &format!("cover-{name}-{text}-unreachable"));
    }
}

#[test]
fn settings_shot_cover() {
    let Some(mut shots) = part("settings_shot_cover", Permission::Allowed) else { return };
    cover(&mut shots, "normal");
}

#[test]
fn settings_shot_cover_largest() {
    let Some(mut shots) = part("settings_shot_cover_largest", Permission::Allowed) else { return };
    crate::look::hold_text_scale(Some(1.6));
    cover(&mut shots, "largest");
}

#[test]
fn on_the_folded_cover_a_page_starts_beside_the_clock_and_stays_put_when_the_computer_goes_away() {
    if !isolated("settings_touch::phone::on_the_folded_cover_a_page_starts_beside_the_clock_and_stays_put_when_the_computer_goes_away") {
        return;
    }
    begin(Permission::Allowed);
    let clock = [382.0, 174.0];
    let place = |rt: &Runtime<Prefs>, what: &str| rt.elements().into_iter().find(|e| !e.exiting && !e.path.contains("settings-list/") && (e.key.as_deref() == Some(what) || e.text.as_deref() == Some(what))).unwrap_or_else(|| panic!("{what} is on screen")).rect;
    for (page, first, next) in [
        (pages_of::ALERTS, "settings-phone-alerts", Some(("When agents finish", 0.5))),
        (pages_of::TEXT_SIZE, "settings-text-size", Some(("Message box", 28.0))),
        (usage::TAB, "sam@example.com", None),
        (4, "@frontend", None),
        (0, "Notion", Some(("Claude", 28.0))),
        (pages_of::COMPUTERS, "settings-computer-here", Some(("settings-computer-h2", 0.5))),
    ] {
        TROUBLE.store(0, Ordering::Relaxed);
        let mut rt = fresh(Screen::Cover, true);
        waited(&mut rt);
        at_page(&mut rt, page);
        let [x, y, w, _] = place(&rt, first);
        assert!(y < clock[1] && x + w <= clock[0], "page {page}: {first} is beside the clock, not at {:?}", [x, y, w]);
        let was = next.map(|(next, _)| place(&rt, next));
        if let Some(was) = was {
            assert!(was[1] >= clock[1], "page {page}: what follows clears the clock: {was:?}");
        }
        goes_away(&mut rt);
        let away = place(&rt, "settings-away");
        assert!(away[1] < clock[1] && away[0] + away[2] <= clock[0], "page {page}: {away:?}");
        if let (Some((next, most)), Some(was)) = (next, was) {
            assert!((place(&rt, next)[1] - was[1]).abs() < most, "page {page}: {next} moved from {was:?} to {:?}", place(&rt, next));
        }
    }
    TROUBLE.store(0, Ordering::Relaxed);
    let mut rt = fresh(Screen::Cover, true);
    waited(&mut rt);
    let row = |rt: &Runtime<Prefs>, page| rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(tab(page).as_str())).expect("the list has the page").rect;
    let (alerts, usage) = (row(&rt, pages_of::ALERTS), row(&rt, usage::TAB));
    assert!(alerts[1] < clock[1] && alerts[0] + alerts[2] <= clock[0] && usage[1] >= clock[1], "{alerts:?} {usage:?}");
    goes_away(&mut rt);
    assert!((row(&rt, usage::TAB)[1] - usage[1]).abs() < 0.5, "the computer's settings stay where they were");
}

fn old_news(path: &str) -> Option<serde_json::Value> {
    let mut reply = day_to_day(path)?;
    if path == "/api/v1/snapshot" {
        reply["daemon"]["stale"] = json!(true);
    }
    Some(reply)
}

#[test]
fn what_limits_a_page_is_said_above_its_first_row_on_every_shape() {
    if !isolated("settings_touch::phone::what_limits_a_page_is_said_above_its_first_row_on_every_shape") {
        return;
    }
    begin(Permission::Allowed);
    answer_with(old_news);
    let top = |rt: &Runtime<Prefs>, words: &str| rt.elements().into_iter().find(|e| !e.exiting && !e.path.contains("settings-list/") && e.text.as_deref().is_some_and(|t| t.contains(words))).unwrap_or_else(|| panic!("{words} is on screen")).rect[1];
    for screen in Screen::ALL {
        let mut rt = fresh(screen, true);
        waited(&mut rt);
        at_page(&mut rt, 0);
        assert!(top(&rt, "This may be out of date.") < top(&rt, "Notion"), "{}", screen.name());
        at_page(&mut rt, 4);
        rt.update(|s, _| s.preferences = Some(Err(feed::prefs::Failure { scope: "control", denied: true, ..feed::prefs::Failure::new("refused") })));
        settle(&mut rt);
        assert!(top(&rt, "read-only here") < top(&rt, "Waiting to go out"), "{}", screen.name());
    }
}

fn forms(shots: &mut Shots, tag: &str) {
    for screen in Screen::ALL {
        let keyboard = if matches!(screen, Screen::Cover) { 300.0 } else { 335.0 };
        for (open, field, name) in [("settings-relay-new", "settings-relay-to", "new-handoff"), ("settings-channel-new", "settings-channel-name", "new-channel"), ("settings-channel-launch", "settings-channel-member", "channel")] {
            let mut rt = fresh(screen, true);
            waited(&mut rt);
            at_page(&mut rt, 4);
            rt.update(move |_, tx| tx.scroll_into_view(open));
            settle(&mut rt);
            press(&mut rt, open);
            shots.take(&mut rt, screen.size(), &format!("{name}-{tag}-{}", screen.name()));
            rt.update(move |_, tx| tx.scroll_into_view(field));
            settle(&mut rt);
            press(&mut rt, field);
            rt.set_keyboard_inset(keyboard);
            settle(&mut rt);
            shots.take(&mut rt, screen.size(), &format!("{name}-keyboard-{tag}-{}", screen.name()));
        }
        let mut rt = fresh(screen, true);
        waited(&mut rt);
        at_page(&mut rt, 4);
        rt.update(|_, tx| tx.scroll_into_view("settings-relay-more-1"));
        settle(&mut rt);
        shots.take(&mut rt, screen.size(), &format!("handoffs-{tag}-{}", screen.name()));
        press(&mut rt, "settings-relay-more-1");
        shots.take(&mut rt, screen.size(), &format!("handoff-more-{tag}-{}", screen.name()));
    }
}

#[test]
fn settings_shot_forms() {
    let Some(mut shots) = part("settings_shot_forms", Permission::Allowed) else { return };
    forms(&mut shots, "normal");
}

#[test]
fn settings_shot_forms_largest() {
    let Some(mut shots) = part("settings_shot_forms_largest", Permission::Allowed) else { return };
    crate::look::hold_text_scale(Some(1.6));
    forms(&mut shots, "largest");
}

#[test]
fn settings_shot_allowed() {
    let Some(mut shots) = part("settings_shot_allowed", Permission::Denied) else { return };
    VIEW_ONLY.store(false, Ordering::Relaxed);
    every(&mut shots, "allowed", &Screen::ALL, &DARK);
}

#[test]
fn settings_shot_allowed_whole() {
    let Some(mut shots) = part("settings_shot_allowed_whole", Permission::Denied) else { return };
    VIEW_ONLY.store(false, Ordering::Relaxed);
    whole(&mut shots, "allowed");
}

fn mac_usage() -> serde_json::Value {
    let mut sets = day_to_day("/api/v1/usage").unwrap();
    let accounts = sets["sets"][2]["accounts"].as_array_mut().unwrap();
    for (id, label, status) in [("three", "sam.third@example.com", "disabled"), ("four", "sam.fourth@example.com", "cooling"), ("five", "sam.fifth@example.com", "unavailable")] {
        let mut one = accounts[1].clone();
        (one["id"], one["label"], one["status"]) = (json!(id), json!(label), json!(status));
        accounts.push(one);
    }
    sets["sets"].as_array_mut().unwrap().push(json!({"host": "studio", "hostId": "h1", "local": true, "provider": "proxy", "proxy": {"id": "y", "name": "backup"}, "accounts": [], "problem": "backup: connection refused"}));
    sets
}

#[test]
fn settings_shot_mac_usage() {
    let name = "settings_shot_mac_usage";
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated(&format!("settings_touch::phone::{name}")) {
        return;
    }
    let Some(mut shots) = Shots::new() else { return };
    let size = (1000.0, 760.0);
    let resets = ago(-120);
    let root = json!({"root": "/roots/default", "name": "default"});
    let chats = vec![
        session("a", 1, json!({"name": "Release", "claudeConfigRoot": root})),
        session("b", 1, json!({"name": "Front end", "claudeConfigRoot": root, "display": {"kind": "limited"}, "limitResume": {"state": "waiting", "resetsAt": resets}})),
    ];
    for (look, dark) in [("dark", true), ("light", false)] {
        let dir = Dir::new(&format!("mac-usage-{look}"));
        let mut mac = runtime(app(chats.clone(), &dir), size);
        mac.set_system_dark(dark);
        let sets: Vec<feed::prefer::Set> = feed::reply::parse(mac_usage()["sets"].clone()).unwrap();
        mac.update(move |s, _| {
            s.accounts.open = true;
            s.accounts.sets = Some(Ok(sets));
        });
        for _ in 0..90 {
            mac.frame(DT);
        }
        shots.take(&mut mac, size, &format!("mac-usage-{look}-1"));
        for part in 2..=3 {
            mac.wheel(size.0 / 2.0, size.1 / 2.0, -420.0);
            for _ in 0..90 {
                mac.frame(DT);
            }
            shots.take(&mut mac, size, &format!("mac-usage-{look}-{part}"));
        }
    }
}
