use std::sync::{Arc, Mutex};

use super::*;

fn work_api(replies: Arc<Mutex<Vec<(u16, serde_json::Value)>>>, posted: Arc<Mutex<Vec<serde_json::Value>>>) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (replies, posted) = (replies.clone(), posted.clone());
            std::thread::spawn(move || {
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
                let (status, body) = if path == "/api/v1/ledger/work" {
                    posted.lock().unwrap().push(serde_json::from_slice(&sent).unwrap_or_default());
                    replies.lock().unwrap().remove(0)
                } else if path == "/api/v1/ledger?projectKey=project%3Ap1&view=item&id=W1" {
                    (200, json!({"item": {"item": {"id": "W1", "text": "Check the copy", "state": "open", "type": "task", "priority": "P2"}}}))
                } else {
                    (404, json!({"error": {"code": "unknown_route", "message": "no"}}))
                };
                let body = body.to_string();
                let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
        }
    });
    base
}

fn press(rt: &mut Runtime<App>, key: &str) {
    rt.frame(DT);
    rt.settle_all();
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
}

fn dialog_words(rt: &Runtime<App>) -> Option<String> {
    rt.state.ov.work.words.as_ref().map(|n| n.text.text.clone())
}

fn shown(rt: &Runtime<App>, said: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.text.as_deref() == Some(said))
}

fn settles(rt: &mut Runtime<App>, said: &str) {
    let started = std::time::Instant::now();
    rt.frame(DT);
    while !shown(rt, said) {
        assert!(started.elapsed() < WAIT, "{said:?} never shown");
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
    }
}

fn write_and_send(rt: &mut Runtime<App>, words: &str, said: &str) {
    rt.state.ov.work.words.as_mut().expect("the dialog is open").text = rune::TextEdit::new(words);
    rt.frame(DT);
    rt.update(|s, _| crate::over::work::send_words(s));
    settles(rt, said);
}

#[test]
fn a_refused_comment_or_park_comes_back_with_its_words() {
    if !isolated("work_words::a_refused_comment_or_park_comes_back_with_its_words") {
        return;
    }
    let dir = Dir::new("work-words");
    let mut raw = recorded(1, sessions(&["a"]));
    raw.projects = serde_json::from_value(json!([{"id": "p1", "displayName": "Alpha", "ledgerKey": "project:p1", "lastActive": at(1)}])).unwrap();
    raw.ledgers.insert("p1".into(), vec![serde_json::from_value(json!({"id": "W1", "text": "Check the copy", "state": "open", "type": "task", "priority": "P2"})).unwrap()]);
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let replies = Arc::new(Mutex::new(vec![
        (404, json!({"error": {"code": "session_not_found", "message": "No session agenthail-person in this Agenthail."}})),
        (200, json!({"item": {"id": "W1", "state": "open"}})),
        (504, json!({"error": {"code": "host_outcome_unknown", "message": "Host mac did not answer"}})),
        (409, json!({"error": {"code": "refused", "message": "W1 is closed"}})),
    ]));
    let posted = Arc::new(Mutex::new(Vec::new()));
    let base = work_api(replies.clone(), posted.clone());
    let w1 = zk("project:p1", "W1");
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: w1.clone() });
    });
    until(&mut rt, |s| s.ov.d.work.contains_key(&w1));
    rt.frame(DT);

    press(&mut rt, "work-move-Comment");
    write_and_send(&mut rt, "Copy reads well", &format!("Not done: {}", feed::ledger::NEEDS_NEWER));
    assert_eq!(dialog_words(&rt), None, "the refused send closed the dialog");
    press(&mut rt, "work-move-Comment");
    assert_eq!(dialog_words(&rt).as_deref(), Some("Copy reads well"), "reopening the comment brings the refused words back");
    press(&mut rt, "work-words-cancel");
    assert_eq!(dialog_words(&rt), None);
    press(&mut rt, "work-move-Park");
    assert_eq!(dialog_words(&rt).as_deref(), Some(""), "only the refused move gets them");
    press(&mut rt, "work-words-cancel");
    press(&mut rt, "work-move-Comment");
    assert_eq!(dialog_words(&rt).as_deref(), Some("Copy reads well"), "cancelling keeps them");
    write_and_send(&mut rt, "Copy reads well", "Comment added.");
    press(&mut rt, "work-move-Comment");
    assert_eq!(dialog_words(&rt).as_deref(), Some(""), "a comment that landed leaves nothing to bring back");
    press(&mut rt, "work-words-cancel");

    press(&mut rt, "work-move-Park");
    write_and_send(&mut rt, "After the release", "Sent, not confirmed: Host mac did not answer. It asks Agenthail about the same send again until it answers.");
    press(&mut rt, "work-ask-again");
    settles(&mut rt, "Not done: W1 is closed");
    press(&mut rt, "work-move-Park");
    assert_eq!(dialog_words(&rt).as_deref(), Some("After the release"), "a held park refused on asking again keeps its words too");

    let posted = posted.lock().unwrap();
    let said: Vec<(&str, &str)> = posted.iter().map(|p| (p["action"].as_str().unwrap_or_default(), p["text"].as_str().or(p["park"]["why"].as_str()).unwrap_or_default())).collect();
    assert_eq!(said, [("comment", "Copy reads well"), ("comment", "Copy reads well"), ("park", "After the release"), ("park", "After the release")], "nothing goes without a press");
    assert!(replies.lock().unwrap().is_empty());
}
