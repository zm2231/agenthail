use super::*;

fn heard_posts() -> (feed::catalog::Client, std::sync::mpsc::Receiver<serde_json::Value>) {
    use std::io::{BufRead, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (heard, log) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let heard = heard.clone();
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
                    let _ = heard.send(serde_json::from_slice(&body).unwrap_or_default());
                    r#"{"ok": true, "result": {"evidence": "delivered", "status": "delivered"}}"#
                } else {
                    r#"{"items": []}"#
                };
                let mut stream = stream;
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
            });
        }
    });
    (feed::catalog::Client::new(&base, "t"), log)
}

fn press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
}

fn speed(rt: &Runtime<App>) -> Option<String> {
    rt.elements().into_iter().find(|e| e.path.ends_with("turn-speed")).and_then(|e| e.label)
}

fn sent(rt: &mut Runtime<App>, heard: &std::sync::mpsc::Receiver<serde_json::Value>, words: &str) -> serde_json::Value {
    let words = words.to_string();
    rt.update(move |s, tx| {
        crate::ui::paste::set_composer(s, &words);
        crate::send(s, tx);
    });
    let started = std::time::Instant::now();
    loop {
        rt.frame(DT);
        if let Some(body) = heard.try_iter().find(|b| b["action"] == "send") {
            return body;
        }
        assert!(started.elapsed() < WAIT, "the message was never sent");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn a_codex_message_is_normal_or_fast_and_a_fast_one_carries_the_tier() {
    if !isolated("turn_speed::a_codex_message_is_normal_or_fast_and_a_fast_one_carries_the_tier") {
        return;
    }
    let dir = Dir::new("turn-speed");
    let codex = session("c", 0, json!({"surface": "codex"}));
    let mut a = app(vec![codex, session("a", 1, json!({}))], &dir);
    let (client, heard) = heard_posts();
    a.hosts.connected(client);
    a.fixtures = None;
    let mut rt = runtime(a, (1440.0, 900.0));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("c")));
    rt.frame(DT);
    rt.frame(DT);
    assert!(!rt.elements().iter().any(|e| e.path.contains("composer-box") && e.key.as_deref() == Some("turn-speed")), "the message box carries no speed control");
    rt.update(|s, _| s.ov.inspector.set_open(true));
    for _ in 0..20 {
        rt.frame(DT);
    }
    assert_eq!(speed(&rt).as_deref(), Some("Speed, Normal"), "Speed is a row of the panel's Session section");
    let normal = sent(&mut rt, &heard, "first");
    assert_eq!((normal["message"].as_str(), normal.get("serviceTier"), normal.get("outputSchema")), (Some("first"), None, None), "a normal message leaves the tier to the chat: {normal}");

    press(&mut rt, "turn-speed");
    assert_eq!(speed(&rt).as_deref(), Some("Speed, Fast"));
    assert!(rt.elements().iter().all(|e| !e.path.contains("turn-options") && !e.path.contains("turn-tier") && !e.path.contains("turn-schema")), "no dialog, tier list or schema field opens");
    let fast = sent(&mut rt, &heard, "second");
    assert_eq!((fast["message"].as_str(), fast["serviceTier"].as_str(), fast.get("outputSchema")), (Some("second"), Some("fast"), None), "{fast}");
    let again = sent(&mut rt, &heard, "third");
    assert_eq!(again["serviceTier"].as_str(), Some("fast"), "Fast stays on for the next message: {again}");

    press(&mut rt, "turn-speed");
    assert_eq!(speed(&rt).as_deref(), Some("Speed, Normal"));
    let back = sent(&mut rt, &heard, "fourth");
    assert_eq!(back.get("serviceTier"), None, "{back}");

    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("a")));
    rt.frame(DT);
    rt.frame(DT);
    assert_eq!(speed(&rt), None, "a Claude session has no speed row");
}

#[test]
fn a_moved_session_keeps_its_speed_and_never_takes_over_the_one_it_lands_on() {
    let dir = Dir::new("turn-speed-rekey");
    let ids = ["c1", "c2", "c3", "c4"];
    let rows = ids.iter().enumerate().map(|(i, id)| session(id, i as u64, json!({"surface": "codex"}))).collect();
    let mut s = app(rows, &dir);
    crate::ui::turn_options::toggle(&mut s, "c1");
    crate::ui::turn_options::rekey(&mut s, "c1", "c2");
    assert!(crate::ui::turn_options::fast(&s, "c2") && !crate::ui::turn_options::fast(&s, "c1"), "a Fast session moved to a new id stays Fast");
    crate::ui::turn_options::toggle(&mut s, "c3");
    crate::ui::turn_options::toggle(&mut s, "c3");
    crate::ui::turn_options::rekey(&mut s, "c2", "c3");
    assert!(!crate::ui::turn_options::fast(&s, "c3"), "landing on a session set to Normal keeps Normal");
    crate::ui::turn_options::toggle(&mut s, "c4");
    crate::ui::turn_options::rekey(&mut s, "c1", "c4");
    assert!(crate::ui::turn_options::fast(&s, "c4"), "landing on a session set to Fast keeps Fast");
}

#[test]
fn an_older_flex_message_replays_as_sent_but_a_new_send_of_it_is_normal() {
    if !isolated("turn_speed::an_older_flex_message_replays_as_sent_but_a_new_send_of_it_is_normal") {
        return;
    }
    let dir = Dir::new("turn-speed-legacy");
    let mut a = app(vec![session("c", 0, json!({"surface": "codex"}))], &dir);
    let (client, heard) = heard_posts();
    a.hosts.connected(client);
    a.fixtures = None;
    let mut rt = runtime(a, (1440.0, 900.0));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("c")));
    rt.frame(DT);
    let saved = |key: &str, maybe_delivered: bool| {
        let mut row = json!({"session": "c", "text": format!("saved {key}"), "key": key, "maybeDelivered": maybe_delivered, "serviceTier": "flex", "outputSchema": {"type": "object"}});
        row["tries"] = json!(0);
        feed::composer::Unsent::from_json("c", &row).unwrap()
    };
    let replay = |rt: &mut Runtime<App>, key: &'static str, maybe_delivered: bool| {
        let unsent = saved(key, maybe_delivered);
        let started = std::time::Instant::now();
        while crate::sending(&rt.state, "c") {
            assert!(started.elapsed() < WAIT, "the send before {key} never settled");
            rt.frame(DT);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        rt.update(move |s, tx| {
            s.unsent.add("c", unsent);
            crate::retry_key(s, "c", key, false, tx);
        });
        let started = std::time::Instant::now();
        loop {
            rt.frame(DT);
            if let Some(body) = heard.try_iter().find(|b| b["action"] == "send") {
                return body;
            }
            assert!(started.elapsed() < WAIT, "{key} was never sent: {:?}", rt.state.unsent.list("c").iter().map(|u| (&u.key, &u.error)).collect::<Vec<_>>());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    let same = replay(&mut rt, "k-same", true);
    assert_eq!((same["serviceTier"].as_str(), same.get("outputSchema")), (Some("flex"), Some(&json!({"type": "object"}))), "a resend under the same key matches what the daemon may hold: {same}");
    let new = replay(&mut rt, "k-new", false);
    assert_eq!((new.get("serviceTier"), new.get("outputSchema")), (None, None), "a new send of it is Normal: {new}");
}
