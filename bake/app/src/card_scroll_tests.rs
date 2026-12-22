use super::rows_memo_lines::settle;
use super::*;

const SIZE: (f32, f32) = (1024.0, 610.0);

fn permission_ask() -> serde_json::Value {
    let body = |n: usize| format!("Send @collab this message: Round {n} is done.\n\nThe branch builds on a Linux host and every test passes.\nThe review found nothing left to fix.\nPush when you are ready and tell me when it merges.\nI will watch the train and report back.");
    let question = |n: usize| json!({"question": body(n), "options": [{"id": format!("q{n}a"), "label": "Allow once"}, {"id": format!("q{n}b"), "label": "Deny"}]});
    json!({"id": "ask-perm", "kind": "ask", "title": "Three messages to send", "questions": (1..=3).map(question).collect::<Vec<_>>()})
}

fn daemon(request: serde_json::Value) -> String {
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
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap() == 0 || header.trim_end().is_empty() {
                    break;
                }
            }
            let (status, body) = match path.split('?').next().unwrap_or_default() {
                "/api/v1/requests" if path.contains("e2") => (200, json!({"requests": [request.clone()]})),
                "/api/v1/requests" => (200, json!({"requests": []})),
                _ => (404, json!({"error": {"code": "unknown_route", "message": "no"}})),
            };
            let body = body.to_string();
            let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    base
}

fn waiting_session(dir: &Dir, lead: bool) -> Runtime<App> {
    let e2 = session("e2", 0, json!({"attention": {"kind": "ask", "reason": "Three messages to send"}, "ask": {"id": "ask-perm", "routedTo": "person", "askedAt": "2026-12-02T08:58:00Z"}, "turnState": {"state": "waiting_person", "source": "facts"}, "capabilities": {"send": true, "reachesAsNote": true}}));
    let mut raw = recorded(1, vec![session("other", 1, json!({})), e2]);
    if lead {
        raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "e2", "sessionId": "e2", "surface": "claude"}])).unwrap();
    }
    let mut app = app(Vec::new(), dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let stream = streaming(&mut app, "e2");
    let mut rt = runtime(app, SIZE);
    let said = |n: usize| json!({"id": format!("m{n}"), "kind": "message", "role": if n.is_multiple_of(2) { "user" } else { "assistant" }, "text": format!("Line {n} of a long conversation that runs well past one screen."), "timestamp": at(n as u64)});
    let items: Vec<feed::Item> = serde_json::from_value(json!((0..60).map(said).collect::<Vec<_>>())).unwrap();
    stream.send(feed::source::Message::Batch(feed::source::Batch { seq: 1, events: items.into_iter().map(feed::wire::Event::Upsert).collect() })).unwrap();
    stream.send(feed::source::Message::CaughtUp).unwrap();
    let base = daemon(permission_ask());
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("e2"));
    });
    until(&mut rt, |s| s.requests.get("e2").is_some_and(|r| !r.is_empty()) && s.panes.get("e2").is_some_and(|p| !p.blocks.is_empty()));
    settle(&mut rt);
    let (x, y) = rt.find("question-line").expect("the chat shows the question line");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    std::mem::forget(stream);
    rt
}

fn shot(rt: &mut Runtime<App>, name: &str) {
    let Some(dir) = std::env::var_os("AGENTHAIL_SHOT_DIR") else { return };
    let gpu = rune::render::Gpu::headless();
    let mut renderer = rune::render::Renderer::new(&gpu.device, rune::render::OFFSCREEN_FORMAT);
    let target = rune::render::Offscreen::new(&gpu.device, SIZE.0 as u32, SIZE.1 as u32);
    rt.frame(DT);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, rt);
    rune::render::write_png(&std::path::PathBuf::from(dir).join(name), SIZE.0 as u32, SIZE.1 as u32, &target.read(&gpu.device)).unwrap();
}

const CONTROLS: [&str; 5] = ["Allow once", "Deny", "Send answers", "Dismiss", "Next waiting"];

fn pickable(rt: &Runtime<App>, e: &rune::ElementInfo) -> bool {
    let (x, y) = (e.rect[0] + e.rect[2] * 0.5, e.rect[1] + e.rect[3] * 0.5);
    x >= 0.0 && y >= 0.0 && x < SIZE.0 && y < SIZE.1 && rt.element_at(x, y).is_some_and(|p| p.path().contains("panel-decisions") && e.path.starts_with(p.path()))
}

fn unreached_controls(rt: &mut Runtime<App>) -> Vec<String> {
    let [x, y, w, _] = rt.presented("panel-decisions").expect("the Decisions tab is open").0;
    let mut reached = std::collections::HashSet::new();
    for _ in 0..60 {
        for e in rt.elements().iter().filter(|e| !e.exiting && e.text.as_deref().is_some_and(|t| CONTROLS.contains(&t))) {
            if pickable(rt, e) {
                reached.insert(e.path.clone());
            }
        }
        rt.wheel(x + w * 0.5, y + 24.0, -40.0);
        for _ in 0..6 {
            rt.frame(DT);
        }
    }
    let all: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && e.text.as_deref().is_some_and(|t| CONTROLS.contains(&t))).collect();
    assert_eq!(all.len(), 9, "three questions offer Allow once and Deny, and the card its three actions");
    all.into_iter().filter(|e| !reached.contains(&e.path)).map(|e| format!("{:?} at {:?}", e.text.unwrap_or_default(), e.rect)).collect()
}

#[test]
fn a_tall_question_scrolls_to_every_control_in_the_decisions_tab() {
    if !isolated("card_scroll::a_tall_question_scrolls_to_every_control_in_the_decisions_tab") {
        return;
    }
    let dir = Dir::new("card-scroll");
    let mut rt = waiting_session(&dir, false);
    shot(&mut rt, "session-card.png");
    let composer = rt.presented("composer-box").expect("the composer is shown").0;
    assert!(composer[1] + composer[3] <= SIZE.1, "the composer stays inside the window: {composer:?}");
    let (tx, ty) = rt.find("focus-switch").expect("the focus switch is shown");
    assert!(rt.element_at(tx, ty).is_some_and(|p| p.path().contains("focus-switch")), "the focus switch is not covered");
    let missed = unreached_controls(&mut rt);
    shot(&mut rt, "session-card-scrolled.png");
    assert!(missed.is_empty(), "scrolling the card never uncovers {missed:#?}");
    let transcript = rt.presented("transcript-e2").expect("the conversation is shown").0;
    assert!(transcript[3] > composer[3], "the conversation keeps room under the card: {transcript:?}");
}

#[test]
fn a_tall_question_from_the_project_page_scrolls_to_every_control() {
    if !isolated("card_scroll::a_tall_question_from_the_project_page_scrolls_to_every_control") {
        return;
    }
    let dir = Dir::new("card-scroll-lead");
    let mut rt = waiting_session(&dir, true);
    shot(&mut rt, "lead-card.png");
    let missed = unreached_controls(&mut rt);
    shot(&mut rt, "lead-card-scrolled.png");
    assert!(missed.is_empty(), "scrolling the card never uncovers {missed:#?}");
}
