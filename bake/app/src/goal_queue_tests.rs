use std::collections::HashMap;

use feed::catalog::QueueRow;
use feed::composer::Delivered;

use super::*;
use crate::ui::complete::Done;

fn queue(rows: &[(i64, &str)]) -> Bg {
    Bg::SendSettings(String::new(), HashMap::new(), rows.iter().map(|(id, status)| QueueRow { id: *id, session_id: "a".into(), status: (*status).into() }).collect())
}

fn goal(key: &str, queue_id: i64) -> Bg {
    Bg::Complete(Done::Goal("a".into(), "/goal ship it".into(), format!("ship it {key}"), key.into(), crate::ui::window::MAIN, None, Ok(Delivered::Queued(Some(queue_id)))))
}

fn reads(rt: &mut Runtime<App>, rows: &[(i64, &str)], times: usize) {
    for _ in 0..times {
        send(rt, queue(rows));
        rt.frame(DT);
    }
}

fn note(rt: &Runtime<App>) -> String {
    crate::composer_note(&rt.state, "a").unwrap_or_default()
}

const WAITING: &str = "The goal is set once the session is idle";

#[test]
fn a_queued_goal_says_so_only_while_it_waits() {
    if !isolated("goal_queue::a_queued_goal_says_so_only_while_it_waits") {
        return;
    }
    let dir = Dir::new("goal-queue");
    let mut rt = unframed(app(sessions(&["a"]), &dir));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("a")));
    send(&rt, goal("k1", 3));
    rt.frame(DT);
    assert_eq!(note(&rt), WAITING);
    reads(&mut rt, &[(3, "inflight")], 3);
    assert_eq!(note(&rt), WAITING, "a goal being run still waits");
    send(&rt, goal("k2", 4));
    rt.frame(DT);
    reads(&mut rt, &[(4, "pending")], 3);
    assert_eq!(note(&rt), WAITING, "the first goal ran, the second still waits");
    reads(&mut rt, &[], 3);
    assert_eq!(note(&rt), "", "once the daemon has run them, nothing says a goal is waiting");
    send(&rt, goal("k4", 5));
    rt.frame(DT);
    reads(&mut rt, &[(5, "dead")], 3);
    assert_eq!(note(&rt), "The goal wasn't confirmed set; it needs a decision in Delivery");
    reads(&mut rt, &[], 3);
    assert_eq!(note(&rt), "", "once Delivery stops listing it, neither does the composer");
    send(&rt, goal("k6", 7));
    rt.frame(DT);
    reads(&mut rt, &[(7, "pending")], 2);
    send(&rt, Bg::SendSettings(String::new(), HashMap::from([("a".to_string(), "a2".to_string())]), vec![QueueRow { id: 7, session_id: "a2".into(), status: "pending".into() }]));
    rt.frame(DT);
    for _ in 0..3 {
        send(&rt, Bg::SendSettings(String::new(), HashMap::new(), vec![QueueRow { id: 7, session_id: "a2".into(), status: "pending".into() }]));
        rt.frame(DT);
    }
    assert_eq!(crate::composer_note(&rt.state, "a2").as_deref(), Some(WAITING), "a goal whose session moved keeps waiting under the new id");
}

#[test]
fn a_goal_on_another_computer_follows_that_computers_queue() {
    if !isolated("goal_queue::a_goal_on_another_computer_follows_that_computers_queue") {
        return;
    }
    let dir = Dir::new("goal-queue-remote");
    let far = session("r", 1, serde_json::json!({"host": {"id": "h1", "name": "buildbox", "state": "connected"}}));
    let mut rt = unframed(app(vec![far], &dir));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("r")));
    let note = |rt: &Runtime<App>| crate::composer_note(&rt.state, "r").unwrap_or_default();
    let read = |rt: &mut Runtime<App>, rows: Vec<feed::queue::Queued>, partial: Option<String>| {
        let epoch = rt.state.queue_epoch;
        send(rt, Bg::Queue("r".into(), epoch, Ok(feed::queue::Read { rows, partial, host: "h1".into() })));
        rt.frame(DT);
    };
    let row = |id: i64, host: &str, status: &str| feed::queue::Queued { id, session_id: "r".into(), host: host.into(), status: status.into(), operation: "goal".into(), ..Default::default() };
    send(&rt, Bg::Complete(Done::Goal("r".into(), "/goal ship it".into(), "ship it".into(), "k1".into(), crate::ui::window::MAIN, None, Ok(Delivered::Queued(Some(8))))));
    rt.frame(DT);
    reads(&mut rt, &[], 3);
    assert_eq!(note(&rt), WAITING, "this computer's snapshot never lists the other computer's queue");
    read(&mut rt, vec![row(8, "h1", "inflight")], None);
    assert_eq!(note(&rt), WAITING);
    read(&mut rt, vec![row(8, "", "pending")], Some("buildbox didn't answer".into()));
    assert_eq!(note(&rt), WAITING, "a read that missed the other computer decides nothing, and a row held here is not the goal");
    read(&mut rt, Vec::new(), None);
    assert_eq!(note(&rt), "", "its own computer's queue no longer has it");
    send(&rt, Bg::Complete(Done::Goal("r".into(), "/goal x".into(), "x".into(), "k2".into(), crate::ui::window::MAIN, None, Ok(Delivered::Queued(Some(9))))));
    rt.frame(DT);
    read(&mut rt, vec![row(9, "h1", "dead")], None);
    assert_eq!(note(&rt), "The goal wasn't confirmed set; it needs a decision in Delivery");
    read(&mut rt, Vec::new(), Some("buildbox didn't answer".into()));
    assert_eq!(note(&rt), "The goal wasn't confirmed set; it needs a decision in Delivery", "a read that missed its computer keeps what it last said");
    let epoch = rt.state.queue_epoch;
    send(&rt, Bg::Queue("r".into(), epoch, Ok(feed::queue::Read { rows: Vec::new(), partial: None, host: String::new() })));
    rt.frame(DT);
    assert_eq!(note(&rt), "The goal wasn't confirmed set; it needs a decision in Delivery", "a read of this computer's queue says nothing about the other computer's goal");
    send(&rt, Bg::SendSettings(String::new(), HashMap::from([("r".to_string(), "r2".to_string())]), Vec::new()));
    rt.frame(DT);
    reads(&mut rt, &[], 3);
    assert_eq!(crate::composer_note(&rt.state, "r2").as_deref(), Some(WAITING), "a goal whose session moved waits for a read under the new id");
    let epoch = rt.state.queue_epoch;
    send(&rt, Bg::Queue("r2".into(), epoch, Ok(feed::queue::Read { rows: vec![feed::queue::Queued { id: 9, session_id: "r2".into(), host: "h1".into(), status: "dead".into(), ..Default::default() }], partial: None, host: "h1".into() })));
    rt.frame(DT);
    assert_eq!(crate::composer_note(&rt.state, "r2").as_deref(), Some("The goal wasn't confirmed set; it needs a decision in Delivery"), "and then follows its computer's queue again");
    send(&rt, Bg::SendSettings(String::new(), HashMap::from([("x".to_string(), "y".to_string())]), Vec::new()));
    rt.frame(DT);
    assert_eq!(crate::composer_note(&rt.state, "r2").as_deref(), Some("The goal wasn't confirmed set; it needs a decision in Delivery"), "another session moving leaves this goal's state alone");
}

fn queue_api(host_has: &'static str) -> (feed::catalog::Client, std::sync::mpsc::Receiver<String>) {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (heard, log) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            let _ = reader.read_line(&mut first);
            let path = first.split_whitespace().nth(1).unwrap_or_default().to_string();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let body = if path.starts_with("/api/v1/queue?sessionId=") { host_has.to_string() } else { r#"{"items": []}"#.to_string() };
            let _ = heard.send(path);
            let mut stream = stream;
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (feed::catalog::Client::new(&base, "t"), log)
}

#[test]
fn a_goal_on_another_computer_reads_its_queue_without_looping() {
    if !isolated("goal_queue::a_goal_on_another_computer_reads_its_queue_without_looping") {
        return;
    }
    let dir = Dir::new("goal-queue-reads");
    let far = session("r", 1, serde_json::json!({"host": {"id": "h1", "name": "buildbox", "state": "connected"}}));
    let mut rt = unframed(app(vec![far], &dir));
    let (client, heard) = queue_api(r#"{"items": [{"id": 8, "sessionId": "r", "status": "pending", "operation": "goal"}]}"#);
    rt.update(|s, _| {
        s.hosts.connected(client);
        s.fixtures = None;
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("r"));
    });
    send(&rt, Bg::Complete(Done::Goal("r".into(), "/goal ship it".into(), "ship it".into(), "k1".into(), crate::ui::window::MAIN, Some("h1".into()), Ok(Delivered::Queued(Some(8))))));
    let started = std::time::Instant::now();
    let mut asked: Vec<String> = Vec::new();
    let mut first = None::<std::time::Instant>;
    while first.is_none_or(|at| at.elapsed() < std::time::Duration::from_millis(1500)) {
        assert!(first.is_some() || started.elapsed() < WAIT, "the session's queue was never read");
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(10));
        asked.extend(heard.try_iter().filter(|p| p.starts_with("/api/v1/queue?sessionId=r")));
        first = first.or_else(|| (!asked.is_empty()).then(std::time::Instant::now));
    }
    assert!(!asked.is_empty() && asked.len() <= 3, "it reads the session's queue when the goal is queued and when the session opens, not in a loop: {asked:?}");
    assert!(crate::composer_note(&rt.state, "r").is_some_and(|n| n.starts_with(WAITING)), "the other computer still lists the goal");
}

#[test]
fn a_read_asked_before_a_session_moved_says_nothing_about_its_goal() {
    if !isolated("goal_queue::a_read_asked_before_a_session_moved_says_nothing_about_its_goal") {
        return;
    }
    let dir = Dir::new("goal-queue-moved-read");
    let far = session("r", 1, serde_json::json!({"host": {"id": "h1", "name": "buildbox", "state": "connected"}}));
    let mut rt = unframed(app(vec![far], &dir));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("r")));
    send(&rt, Bg::Complete(Done::Goal("r".into(), "/goal ship it".into(), "ship it".into(), "k1".into(), crate::ui::window::MAIN, Some("h1".into()), Ok(Delivered::Queued(Some(8))))));
    rt.frame(DT);
    send(&rt, Bg::SendSettings(String::new(), HashMap::from([("r".to_string(), "r2".to_string())]), Vec::new()));
    rt.frame(DT);
    let epoch = rt.state.queue_epoch;
    send(&rt, Bg::Queue("r".into(), epoch, Ok(feed::queue::Read { rows: Vec::new(), partial: None, host: "h1".into() })));
    rt.frame(DT);
    assert_eq!(crate::composer_note(&rt.state, "r2").as_deref(), Some(WAITING), "an answer to a read asked under the old id doesn't settle the goal");
    send(&rt, Bg::Queue("r2".into(), epoch, Ok(feed::queue::Read { rows: Vec::new(), partial: None, host: "h1".into() })));
    rt.frame(DT);
    assert_eq!(crate::composer_note(&rt.state, "r2"), None, "a read under the new id does");
    let before = rt.state.queue_epoch;
    send(&rt, Bg::Complete(Done::Goal("r3".into(), "/goal again".into(), "again".into(), "k2".into(), crate::ui::window::MAIN, Some("h1".into()), Ok(Delivered::Queued(Some(9))))));
    rt.frame(DT);
    send(&rt, Bg::SendSettings(String::new(), HashMap::from([("r3".to_string(), "r2".to_string())]), Vec::new()));
    rt.frame(DT);
    assert_eq!(crate::composer_note(&rt.state, "r2").as_deref(), Some(WAITING), "a read the new id had before the goal moved there doesn't settle it");
    send(&rt, Bg::Queue("r2".into(), before, Ok(feed::queue::Read { rows: Vec::new(), partial: None, host: "h1".into() })));
    rt.frame(DT);
    assert_eq!(crate::composer_note(&rt.state, "r2").as_deref(), Some(WAITING), "nor does one asked before the goal and answered after it moved");
    send(&rt, Bg::Queue("r4".into(), rt.state.queue_epoch, Ok(feed::queue::Read { rows: Vec::new(), partial: None, host: "h1".into() })));
    rt.frame(DT);
    send(&rt, Bg::Complete(Done::Goal("r5".into(), "/goal later".into(), "later".into(), "k3".into(), crate::ui::window::MAIN, Some("h1".into()), Ok(Delivered::Queued(Some(10))))));
    rt.frame(DT);
    send(&rt, Bg::SendSettings(String::new(), HashMap::from([("r4".to_string(), "r5".to_string())]), Vec::new()));
    rt.frame(DT);
    assert_eq!(crate::composer_note(&rt.state, "r5").as_deref(), Some(WAITING), "an older read moved onto the goal's session doesn't settle it either");
}
