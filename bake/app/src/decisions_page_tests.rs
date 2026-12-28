use std::sync::{Arc, Mutex};

use super::*;
use agenthail_ui::nav::Route;

type Actions = Arc<Mutex<Vec<serde_json::Value>>>;

fn ask(id: &str, title: &str) -> serde_json::Value {
    json!({"id": id, "kind": "ask", "title": title, "questions": [{"question": format!("{title}?"), "options": [{"id": format!("{id}-a"), "label": "Yes"}, {"id": format!("{id}-b"), "label": "No"}], "suggested": 0}], "actions": [{"id": format!("{id}-a"), "title": "Yes"}, {"id": format!("{id}-b"), "title": "No"}]})
}

fn listed(id: &str, title: &str, session: &str) -> serde_json::Value {
    json!({"key": format!("ask:{id}"), "group": "waiting", "sessionId": session, "sessionAlias": session, "projectId": "p1", "kind": "ask", "reason": title, "since": "2026-11-27T08:58:00Z", "answerable": true, "requests": [ask(id, title)]})
}

fn daemon(open: Arc<Mutex<Vec<serde_json::Value>>>, actions: Actions, held: Option<std::sync::mpsc::Receiver<()>>) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
            let mut length = 0usize;
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap() == 0 || header.trim_end().is_empty() {
                    break;
                }
                if let Some((name, value)) = header.trim_end().split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut sent = vec![0; length];
            std::io::Read::read_exact(&mut reader, &mut sent).unwrap();
            let (status, body) = match path.split('?').next().unwrap_or_default() {
                "/api/v1/requests" => (200, json!({"requests": []})),
                "/api/v1/decisions" => (200, json!({"decisions": open.lock().unwrap().clone(), "leadHandling": []})),
                "/api/v1/actions" => {
                    if let Some(held) = &held {
                        let _ = held.recv();
                    }
                    let action: serde_json::Value = serde_json::from_slice(&sent).unwrap_or_default();
                    let request = action["requestId"].clone();
                    open.lock().unwrap().retain(|d| d["requests"][0]["id"] != request);
                    actions.lock().unwrap().push(action);
                    (200, json!({"ok": true}))
                }
                _ => (404, json!({"error": {"code": "unknown_route", "message": "no"}})),
            };
            let body = body.to_string();
            let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    base
}

fn drawn(rt: &mut Runtime<App>) {
    rt.frame(DT);
    settle(rt);
    rt.frame(DT);
}

fn press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_move(x, y);
    rt.frame(DT);
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_up(x, y);
    drawn(rt);
}

fn shown(rt: &Runtime<App>, key: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some(key))
}

fn decisions_route(key: &str) -> Route {
    Route::project_view(key, agenthail_ui::nav::ProjectView::Decisions)
}

fn on(rt: &mut Runtime<App>, route: Route) {
    rt.update(move |s, _| crate::over::nav::go(s, route));
    drawn(rt);
}

fn listing(rt: &Runtime<App>) -> Vec<String> {
    rt.state.ov.inbox.inbox.as_ref().map(|i| i.decisions.iter().map(|d| d.id()).collect()).unwrap_or_default()
}

#[test]
fn answering_or_dismissing_a_decision_on_one_screen_clears_it_from_every_screen() {
    if !isolated("decisions_page::answering_or_dismissing_a_decision_on_one_screen_clears_it_from_every_screen") {
        return;
    }
    let dir = Dir::new("decisions-everywhere");
    let worker = |id: &str, ask: &str, reason: &str| session(id, 2, json!({"attention": {"kind": "ask", "reason": reason}, "ask": {"id": ask, "routedTo": "person", "askedAt": "2026-11-27T08:58:00Z"}}));
    let lead = session("lead", 0, json!({"display": {"kind": "waiting", "label": "Waiting on w1"}}));
    let mut raw = recorded(1, vec![session("other", 1, json!({})), lead, worker("w1", "ask-1", "Ship it"), worker("w2", "ask-2", "Rename it")]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let open = Arc::new(Mutex::new(vec![listed("ask-1", "Ship it", "w1"), listed("ask-2", "Rename it", "w2")]));
    let actions = Actions::default();
    let (release, held) = std::sync::mpsc::channel();
    let base = daemon(open, actions.clone(), Some(held));
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::inbox::refresh(s.hosts.client().unwrap(), &s.ov.inbox);
    });
    until(&mut rt, |s| s.ov.inbox.inbox.as_ref().is_some_and(|i| i.decisions.len() == 2));
    rt.update(|s, _| {
        crate::rebuild(s);
    });
    on(&mut rt, decisions_route("p1"));
    assert!(shown(&rt, "ask-card-ask:ask-1") && shown(&rt, "ask-card-ask:ask-2"), "the Decisions page shows both");
    on(&mut rt, Route::project("p1"));
    assert!(shown(&rt, "ask-card-ask:ask-1") && shown(&rt, "ask-card-ask:ask-2"), "and so does the project's lead view");

    on(&mut rt, decisions_route("p1"));
    press(&mut rt, "pick-ask-1-a");
    press(&mut rt, "pick-submit");
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Sending…")), "Send answers says it is sending while the answer is in flight");
    release.send(()).unwrap();
    until(&mut rt, |_| !actions.lock().unwrap().is_empty());
    until(&mut rt, |s| s.ov.inbox.inbox.as_ref().is_some_and(|i| i.decisions.len() == 1));
    drawn(&mut rt);
    assert_eq!(actions.lock().unwrap()[0]["requestId"], "ask-1", "the answer goes out for the first question");
    assert!(!shown(&rt, "ask-card-ask:ask-1") && shown(&rt, "ask-card-ask:ask-2"), "the answered card leaves the Decisions page");
    assert!(rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.starts_with("Answered: Ship it"))), "and is listed under Answered today");
    on(&mut rt, Route::project("p1"));
    assert!(!shown(&rt, "ask-card-ask:ask-1") && shown(&rt, "ask-card-ask:ask-2"), "it is gone from the lead view too");

    release.send(()).unwrap();
    press(&mut rt, "decision-menu-ask:ask-2-trigger");
    press(&mut rt, "decision-dismiss");
    until(&mut rt, |s| s.ov.inbox.inbox.as_ref().is_some_and(|i| i.decisions.is_empty()));
    drawn(&mut rt);
    assert_eq!(actions.lock().unwrap()[1]["action"], "dismiss-decision", "the second is dismissed from the lead view");
    assert!(!shown(&rt, "ask-card-ask:ask-2"), "and leaves it");
    on(&mut rt, decisions_route("p1"));
    assert!(listing(&rt).is_empty() && !shown(&rt, "ask-card-ask:ask-2"), "and the Decisions page");
    assert!(shown(&rt, "decisions-empty"), "which then says what will land there");
}

fn two_questions() -> serde_json::Value {
    json!({"id": "ask-9", "kind": "ask", "title": "Two things before release", "questions": [
        {"question": "Which account should the app use?", "options": [{"id": "q1a", "label": "Use the live account", "description": "Upside: real payments. Risk: charges go through."}, {"id": "q1b", "label": "Keep the test account"}], "suggested": 0},
        {"question": "Ship tonight?", "options": [{"id": "q2a", "label": "Yes"}, {"id": "q2b", "label": "Wait for Monday"}]}]})
}

pub(super) fn every_state() -> Vec<feed::decisions::Decision> {
    let item = |v: serde_json::Value| serde_json::from_value::<feed::decisions::Decision>(v).unwrap();
    vec![
        item(json!({"key": "ask:ask-1", "group": "stopped", "sessionId": "w", "sessionAlias": "w", "projectId": "p1", "kind": "ask", "reason": "Stripe is on 2020-03-02; the keys in the code are another account's. Which account should the app use?", "since": "2026-11-27T07:58:00Z", "answerable": true, "requests": [ask("ask-1", "Stripe is on 2020-03-02; the keys in the code are another account's. Which account should the app use")], "workItem": "p1-W573", "workTitle": "Stripe account", "ledgerKey": "p1", "phase": "check", "holdsUp": ["s1"]})),
        item(json!({"key": "ask:ask-9", "group": "holding", "sessionId": "w", "sessionAlias": "w", "projectId": "p1", "kind": "ask", "reason": "Two things before release", "since": "2026-11-27T08:10:00Z", "answerable": true, "requests": [two_questions()]})),
        item(json!({"key": "review:p1:p1-W600", "group": "review", "sessionId": "w", "sessionAlias": "w", "projectId": "p1", "kind": "review", "reason": "Ready for review", "since": "2026-11-27T08:20:00Z", "workItem": "p1-W600", "workTitle": "Move billing to the new ledger", "ledgerKey": "p1", "phase": "check", "proof": {"pass": 4, "fail": 0, "pending": 1}, "submit": 3})),
        item(json!({"key": "review:p1:p1-W601", "group": "review", "sessionId": "w", "sessionAlias": "w", "projectId": "p1", "kind": "review", "reason": "Ready for review", "since": "2026-11-27T08:21:00Z", "workItem": "p1-W601", "workTitle": "An outdated review", "ledgerKey": "p1", "phase": "check"})),
        item(json!({"group": "waiting", "sessionId": "w", "sessionAlias": "w", "projectId": "p1", "kind": "parked", "reason": "The migration needs a maintenance window. When can it run?", "since": "2026-11-27T08:30:00Z", "workItem": "p1-W610", "workTitle": "Schema migration", "ledgerKey": "p1", "phase": "build"})),
        item(json!({"key": "ask:ask-3", "group": "waiting", "sessionId": "w", "sessionAlias": "w", "projectId": "p1", "kind": "ask", "reason": "Sending", "since": "2026-11-27T08:40:00Z", "answerable": true, "requests": [ask("ask-3", "This one is sending")]})),
        item(json!({"key": "ask:ask-4", "group": "waiting", "sessionId": "w", "sessionAlias": "w", "projectId": "p1", "kind": "ask", "reason": "Unconfirmed", "since": "2026-11-27T08:41:00Z", "answerable": true, "requests": [ask("ask-4", "This one was sent, not confirmed")]})),
        item(json!({"key": "ask:ask-5", "group": "waiting", "sessionId": "w", "sessionAlias": "w", "projectId": "p1", "kind": "ask", "reason": "Failed", "since": "2026-11-27T08:42:00Z", "answerable": true, "requests": [ask("ask-5", "This one failed to send")]})),
    ]
}

fn page_with(dir: &Dir, size: (f32, f32), decisions: Vec<feed::decisions::Decision>) -> Runtime<App> {
    let worker = session("w", 2, json!({}));
    let mut raw = recorded(1, vec![session("lead", 0, json!({})), worker]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = app(Vec::new(), dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, size);
    rt.update(move |s, _| {
        let held: Vec<(String, String)> = decisions.iter().map(|d| (d.id(), d.hold_key())).collect();
        let handled = serde_json::from_value(json!([{"sessionId": "w", "projectId": "p1", "heldBy": "lead", "reason": "Whether to retry the flaky upload", "since": "2026-11-27T08:50:00Z", "workItem": "p1-W620"}])).unwrap();
        s.ov.inbox.inbox = Some(feed::decisions::Inbox { decisions, lead_handling: handled, read: vec![String::new()], ..Default::default() });
        for (id, hold) in held {
            match id.as_str() {
                "ask:ask-3" => drop(s.ov.inbox.acting.insert(id)),
                "ask:ask-4" => drop(s.ov.inbox.unconfirmed.insert(hold)),
                "ask:ask-5" => drop(s.ov.inbox.notes.insert(id, (hold, "Not sent: the chat stopped before the answer reached it".into()))),
                _ => {}
            }
        }
        s.ov.inbox.shown = crate::over::decisions_page::Shown::All;
        crate::rebuild(s);
        crate::over::nav::go(s, decisions_route("p1"));
    });
    drawn(&mut rt);
    rt
}

struct Camera {
    gpu: rune::render::Gpu,
    renderer: rune::render::Renderer,
}

impl Camera {
    fn new() -> Camera {
        let gpu = rune::render::Gpu::headless();
        let renderer = rune::render::Renderer::new(&gpu.device, rune::render::OFFSCREEN_FORMAT);
        Camera { gpu, renderer }
    }

    fn shot(&mut self, rt: &mut Runtime<App>, size: (f32, f32), path: &std::path::Path) {
        let target = rune::render::Offscreen::new(&self.gpu.device, size.0 as u32, size.1 as u32);
        rt.frame(DT);
        self.renderer.render_runtime_to_offscreen(&self.gpu.device, &self.gpu.queue, &target, rt);
        rune::render::write_png(path, size.0 as u32, size.1 as u32, &target.read(&self.gpu.device)).unwrap();
    }
}

fn page_shot(camera: &mut Option<Camera>, rt: &mut Runtime<App>, size: (f32, f32), name: &str) {
    let Some(out) = std::env::var_os("AGENTHAIL_SHOT_DIR").map(std::path::PathBuf::from) else { return };
    let camera = camera.get_or_insert_with(Camera::new);
    let (x, y) = rt.find("decisions-page").expect("the page is laid out");
    rt.wheel_xy(x, y, 0.0, 10000.0);
    rt.wheel_ended();
    for _ in 0..60 {
        rt.frame(DT);
    }
    let mut at = 0;
    loop {
        camera.shot(rt, size, &out.join(format!("{name}-{at}.png")));
        let before = rt.presented("decisions-body").map(|(r, _)| r[1]);
        rt.wheel_xy(x, y, 0.0, -(size.1 - 120.0));
        rt.wheel_ended();
        for _ in 0..60 {
            rt.frame(DT);
        }
        at += 1;
        if at > 6 || rt.presented("decisions-body").map(|(r, _)| r[1]) == before {
            break;
        }
    }
}

fn crowded(rt: &Runtime<App>) -> Vec<String> {
    let els: Vec<rune::ElementInfo> = rt.elements().into_iter().filter(|e| !e.exiting).collect();
    let meets = |a: [f32; 4], b: [f32; 4]| a[0] < b[0] + b[2] - 0.5 && b[0] < a[0] + a[2] - 0.5 && a[1] < b[1] + b[3] - 0.5 && b[1] < a[1] + a[3] - 0.5;
    let mut out = Vec::new();
    for pill in els.iter().filter(|e| e.key.as_deref() == Some("recommended")) {
        let Some(option) = pill.path.rsplit_once("/recommended").map(|(p, _)| p.rsplit_once('/').map_or(p, |(o, _)| o).to_string()) else { continue };
        let words = els.iter().filter(|e| e.path.starts_with(&format!("{option}/")) && !e.path.contains("/recommended") && e.text.as_deref().is_some_and(|t| !t.is_empty()));
        out.extend(words.filter(|w| meets(w.rect, pill.rect)).map(|w| format!("{option}: Recommended overlaps {:?}", w.text)));
    }
    out
}

fn outside(rt: &Runtime<App>, key: &str) -> Option<String> {
    let rect = |k: &str| rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(k)).map(|e| e.rect);
    let (Some(page), Some(it)) = (rect("decisions-page"), rect(key)) else { return Some(format!("{key} or the page is not laid out")) };
    (it[0] < page[0] - 0.5 || it[0] + it[2] > page[0] + page[2] + 0.5).then(|| format!("{key} {it:?} leaves the page {page:?}"))
}

fn overflow(rt: &Runtime<App>) -> Vec<String> {
    let els: Vec<rune::ElementInfo> = rt.elements().into_iter().filter(|e| !e.exiting).collect();
    let mut out = Vec::new();
    for card in els.iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("ask-card-") || k.starts_with("handled-"))) {
        let key = card.key.clone().unwrap_or_default();
        let edge = card.rect[0] + card.rect[2] + 0.5;
        out.extend(els.iter().filter(|e| e.path.contains(&format!("{key}/")) && e.rect[2] > 0.0 && e.rect[0] + e.rect[2] > edge).map(|e| format!("{key}: {:?} {:?}", e.key, e.text)));
    }
    out
}

#[test]
fn decision_cards_in_every_state_fit_the_page_in_dark_and_light() {
    if !isolated("decisions_page::decision_cards_in_every_state_fit_the_page_in_dark_and_light") {
        return;
    }
    let mut over = Vec::new();
    for (size, tag) in [((1440.0, 900.0), "1440"), ((1100.0, 800.0), "1100"), ((400.0, 900.0), "panel")] {
        let dir = Dir::new(&format!("decisions-fit-{tag}"));
        let mut rt = page_with(&dir, size, every_state());
        let mut camera = None;
        if tag == "panel" {
            rt.update(|s, _| s.ov.sidebar.toggle());
            drawn(&mut rt);
        }
        for dark in [true, false] {
            rt.set_system_dark(dark);
            drawn(&mut rt);
            let theme = if dark { "dark" } else { "light" };
            for id in ["ask:ask-1", "ask:ask-9", "review:p1:p1-W600", "review:p1:p1-W601", "p1-W610", "ask:ask-3", "ask:ask-4", "ask:ask-5"] {
                assert!(rt.elements().iter().any(|e| e.key.as_deref().is_some_and(|k| k.starts_with("ask-card-") && k.ends_with(id))), "{tag} {theme}: the {id} card is drawn");
            }
            assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("handled-w")), "{tag} {theme}: the lead's item is listed");
            over.extend(overflow(&rt).into_iter().chain(crowded(&rt)).chain(outside(&rt, "decisions-filter")).map(|o| format!("{tag} {theme}: {o}")));
            page_shot(&mut camera, &mut rt, size, &format!("page-many-{tag}-{theme}"));
        }
        let dir = Dir::new(&format!("decisions-none-{tag}"));
        let mut rt = page_with(&dir, size, Vec::new());
        let mut camera = None;
        if tag == "panel" {
            rt.update(|s, _| s.ov.sidebar.toggle());
        }
        rt.update(|s, _| {
            s.ov.inbox.inbox.as_mut().unwrap().lead_handling.clear();
            s.ov.inbox.shown = crate::over::decisions_page::Shown::NeedYou;
        });
        for dark in [true, false] {
            rt.set_system_dark(dark);
            drawn(&mut rt);
            assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("decisions-empty")), "{tag}: an empty page says what lands there");
            page_shot(&mut camera, &mut rt, size, &format!("page-none-{tag}-{}", if dark { "dark" } else { "light" }));
        }
    }
    assert!(over.is_empty(), "{over:#?}");
}

#[test]
fn a_decision_menu_closes_when_its_decision_goes_and_keys_work_again() {
    if !isolated("decisions_page::a_decision_menu_closes_when_its_decision_goes_and_keys_work_again") {
        return;
    }
    let dir = Dir::new("decisions-menu-gone");
    let mut raw = recorded(1, vec![session("w1", 2, json!({}))]);
    raw.projects[0].coordinators = Vec::new();
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let open = Arc::new(Mutex::new(vec![listed("ask-1", "Ship it", "w1")]));
    let base = daemon(open.clone(), Actions::default(), None);
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::inbox::refresh(s.hosts.client().unwrap(), &s.ov.inbox);
    });
    until(&mut rt, |s| s.ov.inbox.inbox.as_ref().is_some_and(|i| i.decisions.len() == 1));
    on(&mut rt, decisions_route("p1"));
    press(&mut rt, "decision-menu-ask:ask-1-trigger");
    assert!(shown(&rt, "decision-dismiss"), "the menu is open");

    open.lock().unwrap().clear();
    rt.update(|s, _| crate::over::inbox::refresh(s.hosts.client().unwrap(), &s.ov.inbox));
    until(&mut rt, |s| s.ov.inbox.inbox.as_ref().is_some_and(|i| i.decisions.iter().all(|d| crate::ui::answers::over(s, d))));
    drawn(&mut rt);
    assert_eq!(rt.state.ov.inbox.menu, None, "answered elsewhere, its menu closes");
    rt.key(rune::KeyEvent { key: rune::Key::Command('s'), mods: rune::Mods { cmd: true, shift: true, ..rune::Mods::default() } });
    drawn(&mut rt);
    assert!(rt.state.route().is_some_and(|r| r.is(agenthail_ui::nav::CHATS)), "and the next shortcut is not swallowed");
}

#[test]
fn a_card_says_how_many_chats_its_question_holds_up() {
    let card = |item: &str, held: &[&str]| crate::over::decision_card::work_line(&feed::decisions::Decision { work_item: item.into(), holds_up: held.iter().map(|h| h.to_string()).collect(), ..Default::default() });
    assert_eq!(card("W12", &[]).as_deref(), Some("W12"));
    assert_eq!(card("W12", &["a"]).as_deref(), Some("Holds up W12"));
    assert_eq!(card("W12", &["a", "b", "c"]).as_deref(), Some("Holds up W12 and 3 chats"));
    assert_eq!(card("", &["a", "b"]).as_deref(), Some("Holds up 2 chats"), "a question with no work item still says what waits on it");
    assert_eq!(card("", &[]), None);
}
