use std::io::{BufRead, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::*;

fn streaming_daemon() -> (String, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let open = Arc::new(AtomicUsize::new(0));
    let accepted = Arc::new(AtomicUsize::new(0));
    let (counted, seen) = (open.clone(), accepted.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (open, seen) = (counted.clone(), seen.clone());
            std::thread::spawn(move || {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                let _ = reader.read_line(&mut first);
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                    line.clear();
                }
                let mut stream = stream;
                if !first.contains("/api/v1/session-stream") {
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}");
                    return;
                }
                open.fetch_add(1, Ordering::SeqCst);
                seen.fetch_add(1, Ordering::SeqCst);
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n: live\n\n");
                while write!(stream, ": keepalive\n\n").and_then(|_| stream.flush()).is_ok() {
                    std::thread::sleep(Duration::from_millis(100));
                }
                open.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    (base, open, accepted)
}

#[test]
fn chats_opened_and_left_let_their_streams_go() {
    if !isolated("uptime::chats_opened_and_left_let_their_streams_go") {
        return;
    }
    let (base, open, accepted) = streaming_daemon();
    let ids: Vec<String> = (0..20).map(|i| format!("c{i}")).collect();
    let dir = Dir::new("uptime-streams");
    let mut app = app(sessions(&ids.iter().map(String::as_str).collect::<Vec<_>>()), &dir);
    app.fixtures = None;
    app.hosts = feed::host::Hosts::at(feed::host::Endpoint::new(&base, feed::host::TokenSource::Given("t".into())));
    app.hosts.connected(feed::catalog::Client::new(&base, "t"));
    let mut rt = runtime(app, (1440.0, 900.0));
    for id in &ids {
        rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session(id.as_str())));
        for _ in 0..3 {
            rt.frame(DT);
        }
    }
    let deadline = Instant::now() + WAIT;
    while accepted.load(Ordering::SeqCst) < ids.len() {
        assert!(Instant::now() < deadline, "only {} of {} chats started a stream", accepted.load(Ordering::SeqCst), ids.len());
        rt.frame(DT);
        std::thread::sleep(Duration::from_millis(20));
    }
    while open.load(Ordering::SeqCst) > rt.state.panes.len() {
        assert!(Instant::now() < deadline, "{} streams stay open for {} chats held", open.load(Ordering::SeqCst), rt.state.panes.len());
        rt.frame(DT);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(rt.state.panes.len() <= 8, "at most eight chats are held, held {}", rt.state.panes.len());
    assert!(open.load(Ordering::SeqCst) >= 1, "the open chat keeps its stream");
}
