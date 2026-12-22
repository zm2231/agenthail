use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::*;

fn daemon(dropping: Arc<AtomicBool>, asked: Arc<AtomicUsize>) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap() == 0 || header.trim_end().is_empty() {
                    break;
                }
            }
            let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
            let body = if path.starts_with("/api/v1/session-metadata") {
                asked.fetch_add(1, Ordering::SeqCst);
                if dropping.load(Ordering::SeqCst) {
                    drop(stream);
                    continue;
                }
                json!({"sessionId": "c", "claudeSubagents": [{"parentSessionId": "c", "agentId": "a1", "agentType": "fork", "description": "Check the tab strip", "working": true}], "claudeSubagentsTotal": 1})
            } else {
                json!({"items": []})
            }
            .to_string();
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    base
}

fn says(rt: &Runtime<App>, words: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(words)))
}

fn after_read(rt: &mut Runtime<App>, asked: &AtomicUsize, reads: usize) {
    let started = std::time::Instant::now();
    while asked.load(Ordering::SeqCst) < reads {
        assert!(started.elapsed() < WAIT, "read {reads} was never asked");
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    for _ in 0..40 {
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

fn age(rt: &mut Runtime<App>) {
    rt.update(|s, _| crate::ui::subagents::age_claude_ask(s, "c", feed::subagents::CLAUDE_EVERY));
    rt.frame(DT);
}

#[test]
fn an_unanswered_subagent_read_retries_quietly_and_only_a_repeat_failure_shows() {
    if !isolated("subagent_retry::an_unanswered_subagent_read_retries_quietly_and_only_a_repeat_failure_shows") {
        return;
    }
    let dir = Dir::new("subagent-retry");
    let (dropping, asked) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicUsize::new(0)));
    let base = daemon(dropping.clone(), asked.clone());
    let mut a = app(vec![session("c", 0, json!({"name": "rune-lead"}))], &dir);
    a.fixtures = None;
    let mut rt = runtime(a, (1440.0, 900.0));
    rt.update(move |s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("c"));
        s.ov.inspector.set_open(true);
    });
    after_read(&mut rt, &asked, 1);
    assert!(!says(&rt, "Couldn't read Claude's subagents"), "one unanswered read shows nothing");

    age(&mut rt);
    after_read(&mut rt, &asked, 2);
    assert!(says(&rt, "Couldn't read Claude's subagents: Agenthail didn't answer"), "it asks again on its own, and a second miss in a row shows");

    dropping.store(false, Ordering::SeqCst);
    age(&mut rt);
    after_read(&mut rt, &asked, 3);
    assert!(!says(&rt, "Couldn't read Claude's subagents"), "an answer clears the note");
    assert!(says(&rt, "Check the tab strip"), "and lists the subagent");
}
