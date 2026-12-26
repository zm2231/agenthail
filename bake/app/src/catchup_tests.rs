use std::sync::{Arc, Mutex};

use super::rows_memo_lines::settle;
use super::*;

type Seen = Arc<Mutex<Vec<(String, String)>>>;

fn daemon(seen: Seen) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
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
            seen.lock().unwrap().push((line.trim().to_string(), String::from_utf8_lossy(&sent).into_owned()));
            let body = if line.contains("/brief") { json!({"ok": true, "ref": "@lead", "result": {"evidence": "delivered", "sessionId": "lead"}}) } else { json!({"ok": true}) };
            let body = body.to_string();
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    base
}

#[test]
fn catchup_in_the_lead_composer_sends_one_brief_request_and_no_message() {
    if !isolated("catchup::catchup_in_the_lead_composer_sends_one_brief_request_and_no_message") {
        return;
    }
    let dir = Dir::new("catchup");
    let mut raw = recorded(1, vec![session("lead", 0, json!({})), session("w1", 1, json!({}))]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let seen = Seen::default();
    let base = daemon(seen.clone());
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::project("p1"));
    });
    settle(&mut rt);
    let cleared = std::cell::Cell::new(None);
    rt.update(|s, tx| {
        s.chat_mut().composer = rune::TextEdit::new("/catchup");
        crate::send_to(s, "lead", tx);
        cleared.set(Some(s.chat().composer.text.clone()));
        s.chat_mut().composer = rune::TextEdit::new("/catchup");
        crate::send_to(s, "lead", tx);
    });
    until(&mut rt, |s| s.ov.inbox.briefs.get("p1").is_some_and(|b| !b.asking && b.asked.is_some()));
    settle(&mut rt);
    let seen = seen.lock().unwrap().clone();
    let briefs: Vec<&(String, String)> = seen.iter().filter(|(line, _)| line.starts_with("POST /api/v1/projects/p1/brief")).collect();
    assert_eq!(briefs.len(), 1, "one brief request: {seen:?}");
    assert!(seen.iter().all(|(_, body)| !body.contains("/catchup")), "the command is not sent as a message: {seen:?}");
    assert_eq!(cleared.take().as_deref(), Some(""), "the composer is cleared");
    assert!(rt.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some("catchup-asking")), "the catch-up slot shows the request");
}

fn held_daemon(release: std::sync::mpsc::Receiver<()>) -> String {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let release = Arc::new(Mutex::new(release));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let release = release.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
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
                reader.read_exact(&mut sent).unwrap();
                let body = if String::from_utf8_lossy(&sent).contains("hello") {
                    let _ = release.lock().unwrap().recv();
                    json!({"ok": true, "ref": "@lead", "result": {"evidence": "delivered", "sessionId": "lead"}})
                } else if line.contains("/api/v1/prompts") {
                    json!({"ok": true, "prompts": [], "nextBefore": ""})
                } else {
                    json!({"ok": true})
                };
                let body = body.to_string();
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
        }
    });
    base
}

#[test]
fn a_message_to_an_idle_lead_opens_the_overview_composer_while_it_sends_and_rests_after() {
    if !isolated("catchup::a_message_to_an_idle_lead_opens_the_overview_composer_while_it_sends_and_rests_after") {
        return;
    }
    let dir = Dir::new("catchup-sending");
    let mut raw = recorded(1, vec![session("lead", 0, json!({})), session("w1", 1, json!({}))]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let (release, held) = std::sync::mpsc::channel();
    let base = held_daemon(held);
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::project("p1"));
    });
    settle(&mut rt);
    let height = |rt: &Runtime<App>| rt.presented("composer-box").expect("the composer is shown").0[3];
    let resting = height(&rt);
    let texts = |rt: &Runtime<App>| rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("composer-box")).filter_map(|e| e.text).collect::<Vec<_>>();
    rt.update(|s, tx| {
        s.chat_mut().composer = rune::TextEdit::new("hello");
        crate::send_to(s, "lead", tx);
    });
    settle(&mut rt);
    assert!(texts(&rt).iter().any(|t| t.contains("Sending…")), "the send shows while it is in flight: {:?}", texts(&rt));
    assert!(height(&rt) > resting, "the composer opens for its controls");
    release.send(()).unwrap();
    until(&mut rt, |s| !crate::sending(s, "lead"));
    settle(&mut rt);
    assert_eq!(height(&rt), resting, "the composer rests on one line once delivered: {:?}", texts(&rt));
}

fn chat(name: &str, open: &str, typed_to: &str) -> (Runtime<App>, Seen, Dir) {
    let dir = Dir::new(name);
    let mut raw = recorded(1, vec![session("lead", 0, json!({})), session("w1", 1, json!({}))]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let seen = Seen::default();
    let base = daemon(seen.clone());
    let open = open.to_string();
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::session(open.clone()));
    });
    settle(&mut rt);
    let to = typed_to.to_string();
    rt.update(|s, tx| {
        s.chat_mut().composer = rune::TextEdit::new("/catchup");
        crate::send_to(s, &to, tx);
    });
    settle(&mut rt);
    (rt, seen, dir)
}

#[test]
fn catchup_in_the_leads_own_chat_asks_for_the_projects_catch_up() {
    if !isolated("catchup::catchup_in_the_leads_own_chat_asks_for_the_projects_catch_up") {
        return;
    }
    let (mut rt, seen, _dir) = chat("catchup-chat", "lead", "lead");
    until(&mut rt, |s| s.ov.inbox.briefs.get("p1").is_some_and(|b| !b.asking && b.asked.is_some()));
    let seen = seen.lock().unwrap().clone();
    let briefs = seen.iter().filter(|(line, _)| line.starts_with("POST /api/v1/projects/p1/brief")).count();
    assert_eq!(briefs, 1, "one catch-up request: {seen:?}");
    assert!(seen.iter().all(|(_, body)| !body.contains("/catchup")), "the command is not sent as a message: {seen:?}");
}

#[test]
fn catchup_in_a_chat_that_leads_no_project_says_so_and_sends_nothing() {
    if !isolated("catchup::catchup_in_a_chat_that_leads_no_project_says_so_and_sends_nothing") {
        return;
    }
    let (rt, seen, _dir) = chat("catchup-other", "w1", "w1");
    let seen = seen.lock().unwrap().clone();
    assert!(seen.iter().all(|(line, body)| !line.contains("/brief") && !body.contains("/catchup")), "nothing is asked or sent: {seen:?}");
    assert!(rt.state.ov.inbox.briefs.get("p1").is_none(), "no catch-up is asked for");
    assert_eq!(rt.state.chat().composer.text, "/catchup", "the command stays in the composer");
    let said = crate::composer_note(&rt.state, "w1").unwrap_or_default();
    assert!(said.contains("/catchup isn't available"), "the chat says it isn't available: {said:?}");
}
