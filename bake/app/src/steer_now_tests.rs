use super::*;

use std::sync::{Arc, Mutex};

fn steering_daemon() -> (feed::catalog::Client, std::sync::mpsc::Receiver<serde_json::Value>) {
    use std::io::{BufRead, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (heard, log) = std::sync::mpsc::channel();
    let queue: Arc<Mutex<Vec<serde_json::Value>>> = Arc::default();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (heard, queue) = (heard.clone(), queue.clone());
            std::thread::spawn(move || {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                let _ = reader.read_line(&mut first);
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0; length];
                let _ = reader.read_exact(&mut body);
                let reply = if first.starts_with("POST") {
                    let body: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
                    let _ = heard.send(body.clone());
                    match body["action"].as_str() {
                        Some("send") if body["busyDelivery"] == "steer" => json!({"ok": true, "result": {"evidence": "transport_accepted", "notSteered": false}}),
                        Some("send") => {
                            queue.lock().unwrap().push(json!({"id": 7, "sessionId": body["sessionId"], "message": body["message"], "status": "pending"}));
                            json!({"ok": true, "result": {"evidence": "queued", "queueId": 7}})
                        }
                        Some("queue-cancel") => {
                            let mut rows = queue.lock().unwrap();
                            let message = rows.first().map(|r| r["message"].clone()).unwrap_or_default();
                            rows.clear();
                            json!({"ok": true, "result": {"message": message}})
                        }
                        Some("steer") => json!({"ok": true, "result": {"evidence": "transport_accepted", "notSteered": false}}),
                        _ => json!({"ok": true}),
                    }
                } else if first.contains("/api/v1/queue") {
                    json!({"items": *queue.lock().unwrap()})
                } else {
                    json!({"items": []})
                }
                .to_string();
                let mut stream = stream;
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
            });
        }
    });
    (feed::catalog::Client::new(&base, "t"), log)
}

fn working(id: &str, steer: bool) -> Session {
    session(id, 0, json!({"status": "busy", "capabilities": {"send": true, "attach": true, "interrupt": true, "steer": steer}}))
}

fn steer_now(rt: &Runtime<App>) -> bool {
    rt.find("steer-now").is_some()
}

fn note(rt: &Runtime<App>) -> Option<String> {
    rt.elements().into_iter().filter(|e| e.path.contains("composer-note")).find_map(|e| e.text.filter(|t| !t.is_empty()))
}

fn until(rt: &mut Runtime<App>, what: &str, done: impl Fn(&Runtime<App>) -> bool) {
    let started = std::time::Instant::now();
    while !done(rt) {
        assert!(started.elapsed() < WAIT, "{what}");
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn heard(rt: &mut Runtime<App>, log: &std::sync::mpsc::Receiver<serde_json::Value>, action: &str) -> serde_json::Value {
    let started = std::time::Instant::now();
    loop {
        if let Ok(body) = log.recv_timeout(std::time::Duration::from_millis(20))
            && body["action"] == action
        {
            return body;
        }
        assert!(started.elapsed() < WAIT, "no {action} reached the daemon");
        rt.frame(DT);
    }
}

fn press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
}

fn type_text(rt: &mut Runtime<App>, words: &str) {
    let words = words.to_string();
    rt.update(move |s, _| crate::ui::paste::set_composer(s, &words));
    rt.frame(DT);
}

fn open(rt: &mut Runtime<App>, id: &str) {
    let id = id.to_string();
    rt.update(move |s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session(id)));
    rt.frame(DT);
    rt.frame(DT);
}

#[test]
fn steer_now_shows_only_while_a_running_turn_has_a_message_for_it() {
    if !isolated("steer_now::steer_now_shows_only_while_a_running_turn_has_a_message_for_it") {
        return;
    }
    let dir = Dir::new("steer-now");
    let mut a = app(vec![working("w", true), working("n", false), session("idle", 2, json!({"capabilities": {"send": true, "steer": true}}))], &dir);
    let (client, log) = steering_daemon();
    a.client = Some(client);
    a.fixtures = None;
    let mut rt = runtime(a, (1440.0, 900.0));
    open(&mut rt, "w");
    assert!(!steer_now(&rt), "a running turn with an empty box offers nothing to steer");
    assert!(rt.find("stop").is_some(), "stop stays in the box while the turn runs");

    type_text(&mut rt, "look at the tests first");
    assert!(steer_now(&rt), "text in the box during a turn can be steered in");
    shot(&mut rt, (1440.0, 900.0), "box-text-during-turn");

    press(&mut rt, "steer-now");
    let sent = heard(&mut rt, &log, "send");
    assert_eq!((sent["message"].as_str(), sent["busyDelivery"].as_str()), (Some("look at the tests first"), Some("steer")), "{sent}");
    until(&mut rt, "the steer never settled", |rt| note(rt).as_deref() == Some("Steered"));
    assert!(!steer_now(&rt), "once the message is steered in there is nothing left to steer");

    std::thread::sleep(crate::ui::send_bar::CONFIRMED_FOR);
    until(&mut rt, "Steered stayed past its moment", |rt| note(rt).is_none());

    type_text(&mut rt, "then the docs");
    rt.update(|s, tx| crate::send(s, tx));
    let queued = heard(&mut rt, &log, "send");
    assert_ne!(queued["busyDelivery"].as_str(), Some("steer"), "a plain send waits for the turn: {queued}");
    until(&mut rt, "the queued message never left the box", |rt| crate::shown_text(&rt.state, "w").is_empty() && !crate::sending(&rt.state, "w"));
    until(&mut rt, "the queued message never offered a steer", steer_now);

    press(&mut rt, "steer-now");
    let steered = heard(&mut rt, &log, "steer");
    assert_eq!(steered["message"].as_str(), Some("then the docs"), "{steered}");
    until(&mut rt, "the steered queue row still offered a steer", |rt| !steer_now(rt));

    type_text(&mut rt, "one more");
    assert!(steer_now(&rt));
    send(&rt, Bg::Overview(Box::new(fetched(recorded(3, vec![session("w", 0, json!({"capabilities": {"send": true, "interrupt": true, "steer": true}})), working("n", false), session("idle", 2, json!({"capabilities": {"send": true, "steer": true}}))])))));
    until(&mut rt, "the turn never ended", |rt| !crate::busy_now(&rt.state, "w"));
    rt.frame(DT);
    assert!(!steer_now(&rt), "the offer ends with the turn");

    open(&mut rt, "n");
    type_text(&mut rt, "can't steer me");
    assert!(!steer_now(&rt), "an agent that can't be steered never offers it");

    open(&mut rt, "idle");
    type_text(&mut rt, "nothing running");
    assert!(!steer_now(&rt), "an idle chat has no turn to steer into");
}

pub(super) fn shot(rt: &mut Runtime<App>, size: (f32, f32), name: &str) {
    let Some(out) = std::env::var_os("AGENTHAIL_SHOT_DIR").map(std::path::PathBuf::from) else { return };
    let gpu = rune::render::Gpu::headless();
    let mut renderer = rune::render::Renderer::new(&gpu.device, rune::render::OFFSCREEN_FORMAT);
    let target = rune::render::Offscreen::new(&gpu.device, size.0 as u32, size.1 as u32);
    for _ in 0..30 {
        rt.frame(DT);
    }
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, rt);
    rune::render::write_png(&out.join(format!("{name}.png")), size.0 as u32, size.1 as u32, &target.read(&gpu.device)).unwrap();
}
