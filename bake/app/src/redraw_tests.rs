use std::cell::Cell;

use feed::catalog::{LeadReplacement, OpenRequest, QueueRow, WorkItem};
use feed::derive::WorkKey;
use feed::source::Message;
use feed::watch::Wants;

use super::*;

thread_local! {
    static VIEWS: Cell<u64> = const { Cell::new(0) };
}

fn counted(s: &App, cx: &mut rune::Cx<App>) -> rune::El {
    VIEWS.set(VIEWS.get() + 1);
    crate::ui::view(s, cx)
}

fn counting(app: App) -> Runtime<App> {
    let size = (1200.0, 800.0);
    let spec = AppSpec::<App> { poll: Some(crate::poll), on_key: Some(crate::on_key), fonts: rune_theme_opencode::FONTS, families: rune_theme_opencode::FAMILIES, ..AppSpec::new("Agenthail", size, crate::init, counted) };
    let mut rt = rune::App::new(spec).init(move || app).headless_runtime(size, Env { system_dark: true, scale: 1.0 });
    settle(&mut rt);
    rt
}

fn settle(rt: &mut Runtime<App>) {
    for _ in 0..12 {
        rt.settle_all();
        rt.frame(DT);
    }
    for _ in 0..6 {
        rt.frame(DT);
    }
}

fn views(rt: &mut Runtime<App>, messages: Vec<Bg>) -> u64 {
    settle(rt);
    let before = VIEWS.get();
    for message in messages {
        send(rt, message);
    }
    rt.frame(DT);
    rt.frame(DT);
    VIEWS.get() - before
}

fn open(id: &str) -> Runtime<App> {
    let dir = Dir::new("redraw");
    let mut rt = counting(app(sessions(&["a", "b"]), &dir));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session(id)));
    let deadline = std::time::Instant::now() + WAIT;
    loop {
        settle(&mut rt);
        std::thread::sleep(std::time::Duration::from_millis(20));
        let before = VIEWS.get();
        for _ in 0..12 {
            rt.frame(DT);
        }
        if VIEWS.get() == before {
            return rt;
        }
        assert!(std::time::Instant::now() < deadline, "the open chat never stopped redrawing");
    }
}

fn request(id: &str, title: &str) -> OpenRequest {
    serde_json::from_value(json!({"id": id, "kind": "permission", "tool": "Bash", "title": title})).unwrap()
}

#[test]
fn a_requests_read_that_changes_nothing_does_not_redraw_and_a_new_request_does() {
    let mut rt = open("a");
    let at = std::time::Instant::now;
    assert!(views(&mut rt, vec![Bg::Requests("a".into(), vec![request("r1", "Run the tests")], at())]) > 0, "the first request shows");
    assert_eq!(views(&mut rt, vec![Bg::Requests("a".into(), vec![request("r1", "Run the tests")], at())]), 0, "the same requests again");
    assert!(views(&mut rt, vec![Bg::Requests("a".into(), vec![request("r1", "Run the tests"), request("r2", "Push")], at())]) > 0, "a second request shows");
    assert_eq!(rt.state.requests["a"].len(), 2);
    assert!(views(&mut rt, vec![Bg::Requests("a".into(), Vec::new(), at())]) > 0, "answered requests go away");
}

#[test]
fn a_catalog_round_that_changes_nothing_does_not_redraw() {
    let mut rt = open("a");
    let rows = sessions(&["a", "b"]);
    let round = |seq: u64, rows: Vec<Session>| vec![Bg::SendSettings("queue".into(), HashMap::new(), Vec::new()), Bg::DecisionsRev("r1".into()), Bg::LeadReplacements(Vec::new()), Bg::Snapshot(at(2), EPOCH.into(), seq, rows, Some(vec!["a".to_string()]))];
    views(&mut rt, round(2, rows.clone()));
    assert_eq!(views(&mut rt, round(3, rows.clone())), 0, "settings, decisions rev, replacements and a snapshot that touched the open chat but changed nothing");
    let mut renamed = rows.clone();
    renamed[0] = session("a", 0, json!({"alias": "renamed"}));
    assert!(views(&mut rt, round(4, renamed)) > 0, "a renamed chat redraws");
    assert_eq!(rt.state.ov.d.session("a").and_then(|x| x.alias.clone()).as_deref(), Some("renamed"));
}

#[test]
fn a_heartbeat_with_the_same_chats_in_a_new_minute_does_not_redraw() {
    let dir = Dir::new("redraw-heartbeat");
    let mut app = app(sessions(&["a", "b"]), &dir);
    app.fixtures = None;
    let mut rt = counting(app);
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("a")));
    let rows = sessions(&["a", "b"]);
    let beat = |seq: u64, rows: Vec<Session>| vec![Bg::Snapshot(at(seq), EPOCH.into(), seq, rows, None)];
    views(&mut rt, beat(2, rows.clone()));
    for seq in 3..6 {
        let shown = crate::quiet::shown_minute(&rt.state);
        settle(&mut rt);
        let drawn = views(&mut rt, beat(seq, rows.clone()));
        if crate::quiet::shown_minute(&rt.state) == shown {
            assert_eq!(drawn, 0, "the same chats in the next catalog minute, with the clock's minute unchanged");
            return;
        }
    }
    panic!("the wall clock's minute kept turning");
}

#[test]
fn send_settings_redraw_only_when_they_change() {
    let mut rt = open("a");
    views(&mut rt, vec![Bg::SendSettings("queue".into(), HashMap::new(), Vec::new())]);
    assert_eq!(views(&mut rt, vec![Bg::SendSettings("queue".into(), HashMap::new(), Vec::new())]), 0);
    assert!(views(&mut rt, vec![Bg::SendSettings("steer".into(), HashMap::new(), Vec::new())]) > 0, "a new busy default");
    let row: QueueRow = serde_json::from_value(json!({"sessionId": "a", "text": "next"})).unwrap();
    assert!(views(&mut rt, vec![Bg::SendSettings("steer".into(), HashMap::new(), vec![row])]) > 0, "a new queue row");
    assert!(views(&mut rt, vec![Bg::SendSettings("steer".into(), HashMap::from([("b".to_string(), "c".to_string())]), Vec::new())]) > 0, "a rekey");
}

#[test]
fn lead_replacements_redraw_only_when_they_change() {
    let mut rt = open("a");
    let replaced: LeadReplacement = serde_json::from_value(json!({"id": 7, "projectId": "p1", "name": "Alpha", "sessionId": "a"})).unwrap();
    assert_eq!(views(&mut rt, vec![Bg::LeadReplacements(Vec::new())]), 0);
    assert!(views(&mut rt, vec![Bg::LeadReplacements(vec![replaced.clone()])]) > 0, "a new replacement");
    assert_eq!(views(&mut rt, vec![Bg::LeadReplacements(vec![replaced])]), 0, "the same replacement again");
}

#[test]
fn session_events_and_list_moves_do_not_redraw_but_a_reset_does() {
    let mut rt = open("a");
    assert_eq!(views(&mut rt, vec![Bg::Changed(Wants { session: Some("a".into()), ..Default::default() })]), 0, "an event for the open chat only asks for reads");
    assert_eq!(views(&mut rt, vec![Bg::SessionsMoved, Bg::SessionNews, Bg::DecisionsRev("r2".into())]), 0);
    assert!(views(&mut rt, vec![Bg::Changed(Wants { reset: true, ..Default::default() })]) > 0, "a reset redraws");
}

#[test]
fn a_work_item_read_redraws_only_when_the_item_changed() {
    let mut rt = open("a");
    let key = WorkKey::new("p1", "W1");
    let item = |text: &str| -> WorkItem { serde_json::from_value(json!({"id": "W1", "text": text})).unwrap() };
    let mut asked = 0;
    let mut read = |rt: &mut Runtime<App>, item: Option<WorkItem>| {
        rt.update(|s, _| {
            s.item_reads.0 += 1;
            asked = s.item_reads.0;
            s.item_reads.1.insert(key.clone(), asked);
        });
        views(rt, vec![Bg::Item(key.clone(), asked, item)])
    };
    assert!(read(&mut rt, Some(item("Ship it"))) > 0);
    assert_eq!(read(&mut rt, Some(item("Ship it"))), 0, "the same item");
    assert!(read(&mut rt, Some(item("Ship it today"))) > 0, "an edited item");
    assert!(read(&mut rt, None) > 0, "a removed item");
    assert_eq!(views(&mut rt, vec![Bg::Item(key.clone(), 999, Some(item("late")))]), 0, "a superseded read");
}

#[test]
fn an_overview_error_redraws_once() {
    let mut rt = open("a");
    assert!(views(&mut rt, vec![Bg::OverviewError("down".into(), false)]) > 0);
    assert_eq!(views(&mut rt, vec![Bg::OverviewError("down".into(), false)]), 0, "the same error again");
    assert!(views(&mut rt, vec![Bg::OverviewError("gone".into(), false)]) > 0, "a different error");
}

fn held_daemon() -> (feed::catalog::Client, std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (heard, log) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = std::sync::Arc::new(std::sync::Mutex::new(Some(held)));
    let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (heard, held, reads) = (heard.clone(), held.clone(), reads.clone());
            std::thread::spawn(move || {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap_or_default();
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                        break;
                    }
                }
                let n = reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = heard.send(());
                if let Some(held) = held.lock().unwrap().take() {
                    let _ = held.recv();
                }
                let reply = json!({"requests": [{"id": format!("r{n}"), "kind": "permission", "tool": "Bash"}]}).to_string();
                let mut stream = stream;
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
            });
        }
    });
    (feed::catalog::Client::new(&base, "t"), log, release)
}

#[test]
fn requests_asked_for_during_a_read_are_read_once_after_it_with_the_newest_answer() {
    let (client, heard, release) = held_daemon();
    let (tx, rx) = agenthail_ui::wake::channel();
    let reads = crate::request_reads::Reads::default();
    reads.fetch(client.clone(), tx.clone(), "a".into(), &[0]);
    heard.recv_timeout(WAIT).expect("the first read reached the daemon");
    for _ in 0..4 {
        reads.fetch(client.clone(), tx.clone(), "a".into(), &[0]);
    }
    let deadline = std::time::Instant::now() + WAIT;
    while reads.asked() < 5 {
        assert!(std::time::Instant::now() < deadline, "the asks never arrived");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    release.send(()).unwrap();
    let mut landed = Vec::new();
    while landed.len() < 2 {
        match rx.recv_timeout(WAIT) {
            Ok(Bg::Requests(_, requests, _)) => landed.push(requests),
            Ok(_) => {}
            Err(_) => panic!("only {} reads landed", landed.len()),
        }
    }
    assert!(rx.recv_timeout(std::time::Duration::from_millis(300)).is_err(), "four asks during one read make one more read, not four");
    assert_eq!(landed[1][0].id, "r1", "the read after the held one has the daemon's newest answer");
    assert_eq!(heard.try_iter().count(), 1, "the daemon saw two reads in all");
}

type Role = std::sync::Arc<std::sync::Mutex<serde_json::Value>>;

fn steady_daemon(role: Role) -> (feed::catalog::Client, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    answering(move |path| {
        if path.starts_with("/api/v1/session?") {
            json!({"role": role.lock().unwrap().clone()})
        } else if path.starts_with("/api/v1/requests") {
            json!({"requests": [{"id": "r1", "kind": "permission", "tool": "Bash", "title": "Run the tests"}]})
        } else if path.starts_with("/api/v1/session-settings") {
            json!({"agentMode": "default"})
        } else {
            json!({})
        }
    })
}

pub(super) fn answering(answer: impl Fn(&str) -> serde_json::Value + Send + Sync + 'static) -> (feed::catalog::Client, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{BufRead, Write};
    let answer = std::sync::Arc::new(answer);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = reads.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (answer, counted) = (answer.clone(), counted.clone());
            std::thread::spawn(move || {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap_or_default();
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                        break;
                    }
                }
                let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
                let reply = answer(&path).to_string();
                let mut stream = stream;
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            });
        }
    });
    (feed::catalog::Client::new(&base, "t"), reads)
}

pub(super) fn until_quiet(rt: &mut Runtime<App>, reads: &std::sync::atomic::AtomicUsize) {
    let started = std::time::Instant::now();
    let (mut seen, mut since, mut frames) = (usize::MAX, started, 0);
    while frames < 5 || since.elapsed() < std::time::Duration::from_millis(500) {
        assert!(started.elapsed() < WAIT, "the reads never settled");
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(10));
        let now = reads.load(std::sync::atomic::Ordering::SeqCst);
        if now == seen {
            frames += 1;
        } else {
            (seen, since, frames) = (now, std::time::Instant::now(), 0);
        }
    }
}

#[test]
fn reads_for_the_open_chat_that_come_back_the_same_do_not_redraw() {
    if !isolated("redraw::reads_for_the_open_chat_that_come_back_the_same_do_not_redraw") {
        return;
    }
    let role: Role = std::sync::Arc::new(std::sync::Mutex::new(json!({"name": "reviewer", "label": "Reviewer"})));
    let (client, reads) = steady_daemon(role.clone());
    let dir = Dir::new("redraw-reads");
    let mut app = app(sessions(&["a", "b"]), &dir);
    app.fixtures = None;
    let mut rt = counting(app);
    rt.update(|s, _| {
        s.hosts.connected(client);
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("a"));
    });
    until_quiet(&mut rt, &reads);
    assert!(rt.state.requests.get("a").is_some_and(|r| r.len() == 1), "the open chat's reads landed");
    let asked = reads.load(std::sync::atomic::Ordering::SeqCst);
    let event = || Bg::Changed(Wants { session: Some("a".into()), ..Default::default() });
    let (before, minute) = (VIEWS.get(), rt.state.now);
    send(&rt, event());
    until_quiet(&mut rt, &reads);
    assert!(reads.load(std::sync::atomic::Ordering::SeqCst) > asked, "the event read the chat again");
    assert_eq!(VIEWS.get() - before, u64::from(rt.state.now != minute), "every read came back the same, so nothing but a new minute redraws");
    *role.lock().unwrap() = json!({"name": "builder", "label": "Builder"});
    let before = VIEWS.get();
    send(&rt, event());
    until_quiet(&mut rt, &reads);
    assert!(VIEWS.get() - before > 0, "a changed role redraws");
}

#[test]
fn a_decisions_read_that_comes_back_the_same_does_not_redraw() {
    if !isolated("redraw::a_decisions_read_that_comes_back_the_same_does_not_redraw") {
        return;
    }
    use std::sync::atomic::Ordering::SeqCst;
    let waiting: Role = std::sync::Arc::new(std::sync::Mutex::new(json!([{"group": "waiting", "sessionId": "a", "since": "2026-11-24T10:00:00Z"}])));
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (decisions, counted) = (waiting.clone(), asked.clone());
    let (client, reads) = answering(move |path| {
        if path.starts_with("/api/v1/decisions") {
            counted.fetch_add(1, SeqCst);
            json!({"decisions": decisions.lock().unwrap().clone(), "leadHandling": []})
        } else {
            json!({})
        }
    });
    let dir = Dir::new("redraw-decisions");
    let mut app = app(sessions(&["a", "b"]), &dir);
    app.fixtures = None;
    let mut rt = counting(app);
    rt.update(|s, _| {
        crate::over::inbox::start(&mut s.ov.inbox, &client);
        s.hosts.connected(client);
    });
    let reread = |rt: &mut Runtime<App>, rev: &str| {
        let read = asked.load(SeqCst);
        send(rt, Bg::DecisionsRev(rev.into()));
        let started = std::time::Instant::now();
        while asked.load(SeqCst) == read {
            assert!(started.elapsed() < std::time::Duration::from_secs(30), "the decisions were read again");
            rt.frame(DT);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        until_quiet(rt, &reads);
    };
    until_quiet(&mut rt, &reads);
    assert!(rt.state.ov.inbox.inbox.as_ref().is_some_and(|i| i.decisions.len() == 1), "the first read landed");
    let (before, minute) = (VIEWS.get(), rt.state.now);
    reread(&mut rt, "r1");
    assert_eq!(VIEWS.get() - before, u64::from(rt.state.now != minute), "the same decisions again redraw nothing but a new minute");
    *waiting.lock().unwrap() = json!([]);
    let before = VIEWS.get();
    reread(&mut rt, "r2");
    assert!(VIEWS.get() - before > 0, "an answered decision redraws");
}

fn listed(s: &App, names: &[&str]) -> feed::listing::Page {
    let ids: Vec<&str> = s.ov.d.sessions.iter().map(|x| x.id.as_str()).collect();
    let families: Vec<serde_json::Value> = ids.iter().map(|id| json!({"id": id, "rootId": id, "projectId": "p1", "members": [{"id": id}]})).collect();
    let view = serde_json::from_value(json!({"projects": [{"id": "p1", "name": "Alpha", "counts": {"families": ids.len(), "sessions": ids.len()}, "collapsedFamilyIds": ids}], "families": families})).unwrap();
    let mut sessions = s.ov.d.sessions.to_vec();
    for (x, name) in sessions.iter_mut().zip(names) {
        x.name = name.to_string();
    }
    feed::listing::Page { sessions, view, next: None }
}

#[test]
fn a_background_chat_list_refresh_redraws_only_when_the_list_changed() {
    let dir = Dir::new("redraw-list");
    let mut rt = counting(app(sessions(&["a", "b"]), &dir));
    rt.update(|s, _| {
        crate::over::nav::go(s, crate::over::sessions::route());
        let page = listed(s, &["a", "b"]);
        crate::over::listing::show(s, feed::listing::Listing::first(page));
    });
    settle(&mut rt);
    assert!(rt.update_if(|s, _| crate::over::sessions::lists_rows(s)), "the list shows rows");
    let refresh = |rt: &mut Runtime<App>, names: &[&str]| {
        settle(rt);
        let before = VIEWS.get();
        rt.update_if(|s, _| {
            let page = listed(s, names);
            crate::over::listing::refreshed(s, page);
            false
        });
        rt.frame(DT);
        rt.frame(DT);
        VIEWS.get() - before
    };
    refresh(&mut rt, &["a", "b"]);
    assert_eq!(refresh(&mut rt, &["a", "b"]), 0, "the same list again");
    assert!(refresh(&mut rt, &["a", "renamed"]) > 0, "a renamed chat in the list redraws");
}

#[test]
fn subagents_show_loading_only_until_their_first_page_and_a_same_page_refresh_does_not_redraw() {
    let mut rt = open("a");
    let shows = |rt: &Runtime<App>| rt.elements().iter().any(|e| !e.exiting && e.text.as_deref() == Some("Loading subagents"));
    let child = |name: &str| session("a-sub", 0, json!({"parentId": "a", "name": name}));
    let read = |rt: &mut Runtime<App>, rows: Vec<Session>| {
        let mut seq = 0;
        rt.update(|s, _| seq = crate::ui::subagents::reading(s, "a"));
        rt.frame(DT);
        let loading = shows(rt);
        settle(rt);
        (loading, views(rt, vec![Bg::Crew(crate::ui::subagents::Done::Page("a".into(), seq, Ok(rows)))]))
    };
    let (loading, ran) = read(&mut rt, vec![child("helper")]);
    assert!(loading, "the first read shows Loading");
    assert!(ran > 0, "its page redraws");
    assert!(!shows(&rt), "and Loading goes away");
    let (loading, ran) = read(&mut rt, vec![child("helper")]);
    assert!(!loading, "a refresh under a page already shown does not say Loading");
    assert_eq!(ran, 0, "the same page again");
    let (_, ran) = read(&mut rt, vec![child("renamed helper")]);
    assert!(ran > 0, "a changed page redraws");
}

#[test]
fn a_touched_chat_from_the_catalog_stream_brings_the_link_back_without_a_new_list() {
    let mut rt = open("a");
    send(&rt, Bg::Down(feed::connect::Problem::Slow));
    settle(&mut rt);
    assert!(rt.state.link.problem.is_some());
    let listed = std::sync::Arc::as_ptr(&rt.state.sessions);
    assert!(views(&mut rt, vec![Bg::Touched(vec!["a".into()])]) > 0, "the link coming back shows");
    assert!(rt.state.link.problem.is_none());
    assert_eq!(rt.state.status, "live");
    assert_eq!(std::sync::Arc::as_ptr(&rt.state.sessions), listed);
}

type Shared = std::sync::Arc<std::sync::Mutex<serde_json::Value>>;

fn catalog_daemon(snapshot: Shared, requests: Shared) -> (feed::catalog::Client, std::sync::mpsc::Sender<String>, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (events, stream) = std::sync::mpsc::channel::<String>();
    let stream = std::sync::Arc::new(std::sync::Mutex::new(stream));
    let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = reads.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (snapshot, requests, stream, counted) = (snapshot.clone(), requests.clone(), stream.clone(), counted.clone());
            std::thread::spawn(move || {
                let mut reader = std::io::BufReader::new(conn.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap_or_default();
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                        break;
                    }
                }
                let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
                let mut conn = conn;
                if path.starts_with("/api/v1/catalog-events") || path.starts_with("/api/v1/events") || path.starts_with("/api/v1/ledger/events") {
                    let _ = write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n: connected\n\n");
                    let _ = conn.flush();
                    if !path.starts_with("/api/v1/catalog-events") {
                        std::thread::sleep(WAIT * 4);
                        return;
                    }
                    let Ok(stream) = stream.try_lock() else { return };
                    while let Ok(event) = stream.recv() {
                        if write!(conn, "{event}").and_then(|()| conn.flush()).is_err() {
                            return;
                        }
                    }
                    return;
                }
                let reply = if path.starts_with("/api/v1/snapshot") {
                    snapshot.lock().unwrap().clone()
                } else if path.starts_with("/api/v1/requests") {
                    counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    json!({"requests": requests.lock().unwrap().clone()})
                } else {
                    json!({})
                };
                let reply = reply.to_string();
                let _ = write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
            });
        }
    });
    (feed::catalog::Client::new(&base, "t"), events, reads)
}

fn upserted(seq: u64, row: serde_json::Value) -> String {
    let data = json!({"stream": "catalog", "seq": seq, "type": "session.upserted", "data": {"session": row}});
    format!("id: {seq}\nevent: session.upserted\ndata: {data}\n\n")
}

#[test]
fn a_new_request_beside_an_unchanged_chat_row_shows_without_a_new_chat_list() {
    if !isolated("redraw::a_new_request_beside_an_unchanged_chat_row_shows_without_a_new_chat_list") {
        return;
    }
    let rows = sessions(&["a", "b"]);
    let snapshot: Shared = std::sync::Arc::new(std::sync::Mutex::new(json!({"updatedAt": at(1), "hostEpoch": EPOCH, "catalogSeq": 1, "sessions": rows})));
    let requests: Shared = std::sync::Arc::new(std::sync::Mutex::new(json!([{"id": "r1", "kind": "permission", "tool": "Bash", "title": "Run the tests"}])));
    let (client, events, reads) = catalog_daemon(snapshot, requests.clone());
    let dir = Dir::new("redraw-catalog");
    let mut app = app(rows.clone(), &dir);
    app.fixtures = None;
    let mut rt = counting(app);
    rt.update(|s, _| {
        s.hosts.connected(client.clone());
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("a"));
    });
    let (poke, poked) = agenthail_ui::wake::to_thread();
    crate::ui::connect::sessions(client, rt.state.outbox.clone(), poke, poked, std::sync::Arc::default());
    until_quiet(&mut rt, &reads);
    assert!(rt.state.requests.get("a").is_some_and(|r| r.len() == 1), "the open chat's requests landed");
    let listed = std::sync::Arc::as_ptr(&rt.state.sessions);
    *requests.lock().unwrap() = json!([{"id": "r1", "kind": "permission", "tool": "Bash", "title": "Run the tests"}, {"id": "r2", "kind": "permission", "tool": "Bash", "title": "Push"}]);
    let mut same = serde_json::to_value(&rows[0]).unwrap();
    same["freshness"] = json!("fresh");
    same["observedAt"] = json!("2026-11-27T10:01:30Z");
    events.send(upserted(2, same)).unwrap();
    let started = std::time::Instant::now();
    while !rt.state.requests.get("a").is_some_and(|r| r.len() == 2) {
        assert!(started.elapsed() < WAIT, "the new request never showed");
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(std::sync::Arc::as_ptr(&rt.state.sessions), listed, "an unchanged row sends no new chat list");
    events.send(upserted(3, serde_json::to_value(session("a", 0, json!({"alias": "renamed"}))).unwrap())).unwrap();
    let started = std::time::Instant::now();
    while rt.state.ov.d.session("a").and_then(|x| x.alias.clone()).as_deref() != Some("renamed") {
        assert!(started.elapsed() < WAIT, "the renamed row never showed");
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

pub(super) fn live_pane(rt: &mut Runtime<App>, id: &str) -> feed::wake::Sender<Message> {
    let (stream, live) = agenthail_ui::wake::channel();
    let mut live = Some(live);
    rt.update_if(|s, _| {
        let mut pane = crate::transcript::Pane::new();
        pane.live = live.take().map(|rx| feed::source::Feed::new(rx).0);
        pane.caught_up = true;
        s.panes.insert(id.to_string(), pane);
        false
    });
    stream
}

pub(super) fn said(seq: u64, items: serde_json::Value) -> Message {
    let items: Vec<feed::Item> = serde_json::from_value(items).unwrap();
    Message::Batch(feed::source::Batch { seq, events: items.into_iter().map(feed::wire::Event::Upsert).collect() })
}

fn reply(text: &str) -> serde_json::Value {
    json!([{"id": "r", "kind": "message", "role": "assistant", "text": text}])
}

fn seq_of(rt: &Runtime<App>, id: &str) -> u64 {
    rt.state.panes[id].transcript.seq
}

#[test]
fn output_of_a_chat_not_on_screen_never_redraws_and_lands_within_a_quarter_second() {
    let mut rt = open("a");
    let b = live_pane(&mut rt, "b");
    settle(&mut rt);
    let before = VIEWS.get();
    let mut applied = 0;
    let mut text = String::new();
    for seq in 1..=60u64 {
        text.push_str("more ");
        b.send(said(seq, reply(&text))).unwrap();
        let at = seq_of(&rt, "b");
        rt.frame(DT);
        applied += u64::from(seq_of(&rt, "b") != at);
    }
    assert!(VIEWS.get() - before <= 1, "only the world's once-a-second rebuild redraws, never the stream itself: {}", VIEWS.get() - before);
    assert!(applied <= 5, "a second of output lands at most about four times, landed {applied}");
    for _ in 0..16 {
        rt.frame(DT);
    }
    assert_eq!(seq_of(&rt, "b"), 60, "the last batch lands once the quarter second is up");
}

#[test]
fn output_of_the_open_chat_redraws_at_most_about_thirty_times_a_second() {
    let mut rt = open("a");
    let a = live_pane(&mut rt, "a");
    settle(&mut rt);
    let before = VIEWS.get();
    let mut text = String::new();
    for seq in 1..=60u64 {
        text.push_str("more ");
        a.send(said(seq, reply(&text))).unwrap();
        rt.frame(DT);
    }
    rt.frame(DT);
    rt.frame(DT);
    let views = VIEWS.get() - before;
    assert!(views > 0 && views <= 34, "60 batches a frame apart redraw about every other frame, redrew {views}");
    assert_eq!(seq_of(&rt, "a"), 60);
}

#[test]
fn events_that_matter_land_at_once_after_the_output_queued_before_them() {
    let ask = |id: &str| json!({"id": id, "kind": "toolCall", "title": "AskUserQuestion", "callId": "ask-1", "text": "{}"});
    let cases: Vec<(&str, Message)> = vec![
        ("a question asked", said(3, json!([ask("q1")]))),
        ("a question answered", said(3, json!([{"id": "q1r", "kind": "toolResult", "callId": "ask-1", "text": "yes"}]))),
        ("the turn finished", Message::Batch(feed::source::Batch { seq: 3, events: vec![feed::wire::Event::Done] })),
        ("an error", Message::Batch(feed::source::Batch { seq: 3, events: vec![feed::wire::Event::SourceError("lost".into())] })),
        ("a notice such as a usage limit", said(3, json!([{"id": "n1", "kind": "notice", "title": "Usage limit", "text": "Out of usage"}]))),
        ("an event line", said(3, json!([{"id": "e1", "kind": "event", "title": "Compacted", "text": ""}]))),
        ("the chat ended its turn", said(3, json!([{"id": "t1", "kind": "toolCall", "title": "agenthail_end_turn", "text": "{}"}]))),
        ("the stream status", Message::Status("reconnecting".into())),
        ("the stream ended", Message::Ended),
        ("the history read caught up", Message::CaughtUp),
    ];
    for (name, event) in cases {
        let mut rt = open("a");
        let b = live_pane(&mut rt, "b");
        b.send(said(1, json!([ask("q1")]))).unwrap();
        rt.frame(DT);
        assert_eq!(seq_of(&rt, "b"), 1, "{name}: the first batch after a quiet spell lands at once");
        b.send(said(2, json!([{"id": "m2", "kind": "message", "role": "assistant", "text": "queued"}]))).unwrap();
        rt.frame(DT);
        assert_eq!(seq_of(&rt, "b"), 1, "{name}: plain output waits");
        b.send(event).unwrap();
        rt.frame(DT);
        let items: Vec<&str> = rt.state.panes["b"].transcript.items().iter().map(|i| i.id.as_str()).collect();
        assert!(items.contains(&"m2"), "{name}: the queued output landed with it, got {items:?}");
        assert!(seq_of(&rt, "b") >= 2, "{name}: in order");
    }
}

#[test]
fn opening_a_chat_shows_its_queued_output_at_once() {
    let mut rt = open("a");
    let b = live_pane(&mut rt, "b");
    b.send(said(1, reply("first"))).unwrap();
    rt.frame(DT);
    b.send(said(2, reply("first and second"))).unwrap();
    rt.frame(DT);
    assert_eq!(seq_of(&rt, "b"), 1, "held while the chat is not on screen");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("b")));
    assert_eq!(seq_of(&rt, "b"), 2, "caught up before the chat draws");
}

#[test]
fn output_held_when_a_chat_is_rekeyed_moves_with_it() {
    let mut rt = open("a");
    let b = live_pane(&mut rt, "b");
    b.send(said(1, reply("first"))).unwrap();
    rt.frame(DT);
    b.send(said(2, json!([{"id": "m2", "kind": "message", "role": "assistant", "text": "queued"}]))).unwrap();
    rt.frame(DT);
    assert_eq!(seq_of(&rt, "b"), 1, "held while the chat is not on screen");
    rt.update(|s, _| {
        crate::follow_rekeys(s, [("b".to_string(), "b2".to_string())]);
    });
    assert!(rt.state.panes["b2"].blocks.iter().any(|x| x.id == "item:m2"), "the held output shows under the chat's new id");
}

#[test]
fn the_answer_to_a_question_asked_long_ago_lands_at_once() {
    let mut rt = open("a");
    let b = live_pane(&mut rt, "b");
    b.send(said(1, json!([{"id": "q1", "kind": "toolCall", "title": "AskUserQuestion", "callId": "ask-1", "text": "{}"}]))).unwrap();
    rt.frame(DT);
    let many: Vec<serde_json::Value> = (0..40).map(|i| json!({"id": format!("x{i}"), "kind": "message", "role": "assistant", "text": "meanwhile"})).collect();
    b.send(said(2, json!(many))).unwrap();
    for _ in 0..20 {
        rt.frame(DT);
    }
    assert_eq!(seq_of(&rt, "b"), 2);
    b.send(said(3, reply("still going"))).unwrap();
    rt.frame(DT);
    b.send(said(4, json!([{"id": "q1r", "kind": "toolResult", "callId": "ask-1", "text": "yes"}]))).unwrap();
    rt.frame(DT);
    assert_eq!(seq_of(&rt, "b"), 4, "the answer and the output before it land together");
}

#[test]
fn the_answer_to_a_question_from_an_earlier_page_lands_at_once() {
    let mut rt = open("a");
    let b = live_pane(&mut rt, "b");
    let generation = rt.state.panes["b"].generation;
    let page: Vec<feed::Item> = serde_json::from_value(json!([{"id": "q1", "kind": "toolCall", "title": "AskUserQuestion", "callId": "ask-1", "text": "{}"}])).unwrap();
    send(&rt, Bg::Older("b".into(), generation, Ok(feed::history::Older { items: page, next: 0, anchored: true })));
    b.send(said(1, reply("first"))).unwrap();
    rt.frame(DT);
    b.send(said(2, reply("first, then more"))).unwrap();
    rt.frame(DT);
    assert_eq!(seq_of(&rt, "b"), 1, "plain output waits");
    b.send(said(3, json!([{"id": "q1r", "kind": "toolResult", "callId": "ask-1", "text": "yes"}]))).unwrap();
    rt.frame(DT);
    assert_eq!(seq_of(&rt, "b"), 3, "the answer and the output before it land together");
}

#[test]
fn a_chat_no_longer_listed_redraws_when_its_lookup_answers_differently_and_not_when_it_answers_the_same() {
    if !isolated("redraw::a_chat_no_longer_listed_redraws_when_its_lookup_answers_differently_and_not_when_it_answers_the_same") {
        return;
    }
    let said: Role = std::sync::Arc::new(std::sync::Mutex::new(json!("Hello")));
    let replying = said.clone();
    let (client, reads) = answering(move |path| {
        if path.starts_with("/api/v1/session?") {
            json!({"session": {"id": "z", "name": "Old chat"}, "exchanges": [{"user": "Hi", "assistant": replying.lock().unwrap().clone()}]})
        } else {
            json!({})
        }
    });
    let dir = Dir::new("redraw-looked");
    let mut app = app(sessions(&["a"]), &dir);
    app.fixtures = None;
    let mut rt = counting(app);
    rt.update(|s, _| {
        s.hosts.connected(client);
        s.snapshots = 1;
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("z"));
    });
    until_quiet(&mut rt, &reads);
    let assistant = |rt: &Runtime<App>| match rt.state.missing.get("z").map(|m| &m.look) {
        Some(crate::ui::gone::Look::Found(g)) => g.exchanges.first().map(|e| e.assistant.clone()),
        _ => None,
    };
    assert_eq!(assistant(&rt).as_deref(), Some("Hello"), "the lookup landed");
    let again = |rt: &mut Runtime<App>| {
        let (before, minute) = (VIEWS.get(), rt.state.now);
        rt.update_if(|s, _| {
            crate::ui::gone::changed(s, "z");
            false
        });
        until_quiet(rt, &reads);
        (VIEWS.get() - before, u64::from(rt.state.now != minute))
    };
    let asked = reads.load(std::sync::atomic::Ordering::SeqCst);
    let (drawn, minute) = again(&mut rt);
    assert_eq!(drawn, minute, "the same answer again redraws nothing but a new minute");
    assert!(reads.load(std::sync::atomic::Ordering::SeqCst) > asked, "the chat was looked up again");
    *said.lock().unwrap() = json!("Goodbye");
    let (drawn, minute) = again(&mut rt);
    assert!(drawn > minute, "a different answer redraws");
    assert_eq!(assistant(&rt).as_deref(), Some("Goodbye"));
}
