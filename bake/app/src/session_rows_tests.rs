use super::*;

pub(super) fn settings_daemon() -> feed::catalog::Client {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                let _ = reader.read_line(&mut first);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                let reply = if first.starts_with("GET /api/v1/session-settings") {
                    json!({"surface": "claude", "model": {"value": "opus"}, "effort": {"value": "high"}, "permission": {"mode": "default"}})
                } else if first.starts_with("GET /api/v1/models") {
                    json!({"models": [{"id": "opus", "displayName": "Opus"}, {"id": "sonnet", "displayName": "Sonnet"}]})
                } else {
                    json!({"items": []})
                }
                .to_string();
                let mut stream = stream;
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
            });
        }
    });
    feed::catalog::Client::new(&base, "t")
}

fn rect(rt: &Runtime<App>, key: &str) -> Option<[f32; 4]> {
    rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).map(|e| e.rect)
}

fn settle(rt: &mut Runtime<App>, what: &str, done: impl Fn(&Runtime<App>) -> bool) {
    let started = std::time::Instant::now();
    while !done(rt) {
        assert!(started.elapsed() < WAIT, "{what}");
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    for _ in 0..40 {
        rt.frame(DT);
    }
}

fn in_box(rt: &Runtime<App>) -> Vec<String> {
    rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("/composer-box/")).filter_map(|e| e.key).collect()
}

const MOVED: [&str; 9] = ["chip-model-trigger", "chip-effort-trigger", "chip-permission-trigger", "session-agent", "context-use", "compact", "turn-speed", "holder-picker-trigger", "steer-now"];

#[test]
fn the_box_holds_only_the_message_and_model_opens_in_the_panel_even_when_closed() {
    if !isolated("session_rows::the_box_holds_only_the_message_and_model_opens_in_the_panel_even_when_closed") {
        return;
    }
    let dir = Dir::new("session-rows");
    for size in [(1440.0, 900.0), (820.0, 700.0)] {
        let mut a = app(vec![session("a", 0, json!({"capabilities": {"send": true, "model": true, "attach": true, "compact": true}}))], &dir);
        a.hosts.connected(settings_daemon());
        a.fixtures = None;
        let mut rt = runtime(a, size);
        rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("a")));
        settle(&mut rt, "the panel never showed the model row", |rt| rect(rt, "chip-model-trigger").is_some() || !rt.state.ov.inspector.is_open());

        let held = in_box(&rt);
        assert!(held.iter().any(|k| k == "composer") && held.iter().any(|k| k == "send"), "{size:?}: the box holds the field and send: {held:?}");
        let strays: Vec<_> = held.iter().filter(|k| MOVED.contains(&k.as_str()) || k.starts_with("chip-")).collect();
        assert!(strays.is_empty(), "{size:?}: session settings stay out of the box: {strays:?}");
        assert!(!rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains("sends as you") || t.contains("Return steers"))), "{size:?}: no resting hints");

        rt.update(|s, _| s.ov.inspector.set_open(false));
        settle(&mut rt, "the panel never closed", |rt| rect(rt, "chip-model-trigger").is_none_or(|r| r[0] >= size.0));
        rt.update(|s, tx| {
            crate::ui::paste::set_composer(s, "/model");
            crate::send(s, tx);
        });
        settle(&mut rt, "/model never opened its menu", |rt| rect(rt, "chip-model-menu").is_some());
        assert!(rt.state.ov.inspector.is_open() && rt.state.tab == crate::ui::panel::OVERVIEW, "{size:?}: /model opens the panel on Overview");
        let (trigger, menu) = (rect(&rt, "chip-model-trigger").expect("the model row is on screen"), rect(&rt, "chip-model-menu").unwrap());
        assert!(menu[1] >= trigger[1] + trigger[3] - 1.0 && menu[1] - (trigger[1] + trigger[3]) < 24.0, "{size:?}: the menu opens under its row: {trigger:?} {menu:?}");
        assert!(menu[0] >= -0.5 && menu[0] + menu[2] <= size.0 + 0.5, "{size:?}: the menu stays in the window: {menu:?}");
        assert!(rt.elements().iter().any(|e| e.path.contains("chip-model-menu") && e.text.as_deref() == Some("Sonnet")), "{size:?}: it lists the models");
    }
}

#[test]
fn the_host_row_names_a_known_computer_and_is_left_out_otherwise() {
    if !isolated("session_rows::the_host_row_names_a_known_computer_and_is_left_out_otherwise") {
        return;
    }
    let dir = Dir::new("session-host");
    let hosts = [
        ("named", json!({"id": "h1f00d", "name": "forge-agents", "state": "local"}), Some("forge-agents")),
        ("bare", json!({}), None),
        ("idonly", json!({"id": "h1f00d", "name": "", "state": "connected"}), None),
    ];
    let sessions = hosts.iter().enumerate().map(|(i, (id, host, _))| session(id, i as u64, json!({"host": host}))).collect();
    let mut rt = runtime(app(sessions, &dir), (1440.0, 900.0));
    for (id, _, want) in hosts {
        rt.update(move |s, _| {
            crate::over::nav::go(s, agenthail_ui::nav::Route::session(id));
            s.ov.inspector.set_open(true);
        });
        for _ in 0..30 {
            rt.frame(DT);
        }
        let rail: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("/rail/")).filter_map(|e| e.text).collect();
        assert_eq!(rail.iter().any(|t| t == "Host"), want.is_some(), "{id}: {rail:?}");
        if let Some(name) = want {
            assert!(rail.iter().any(|t| t == name), "{id}: the computer's name shows: {rail:?}");
        }
        assert!(!rail.iter().any(|t| t.contains("h1f00d")), "{id}: never a host id: {rail:?}");
    }
}
