use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::redraw::answering;
use super::*;
use crate::ledger_pace::{OFF_SCREEN_EVERY, OnScreen};

type Heard = Arc<Mutex<Vec<(String, Instant, Instant)>>>;

fn ledger_daemon() -> (feed::catalog::Client, Heard, Arc<AtomicUsize>) {
    let heard: Heard = Arc::default();
    let overlap = Arc::new(AtomicUsize::new(0));
    let (log, most) = (heard.clone(), overlap.clone());
    let running = Arc::new(AtomicUsize::new(0));
    let now = time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339).unwrap();
    let (client, _) = answering(move |path| {
        if path.starts_with("/api/v1/snapshot") {
            let sessions: Vec<_> = (1..=3).map(|i| json!({"id": format!("s{i}"), "surface": "claude", "name": format!("Chat {i}"), "lastActive": now, "project": {"id": format!("p{i}"), "name": format!("P{i}")}})).collect();
            let projects: Vec<_> = (1..=3).map(|i| json!({"id": format!("p{i}"), "displayName": format!("P{i}")})).collect();
            return json!({"updatedAt": now, "sessions": sessions, "projects": projects});
        }
        if path.starts_with("/api/v1/hosts") {
            return json!({"host": {"id": "h1", "name": "Here", "state": "online"}, "hosts": []});
        }
        let Some(project) = path.strip_prefix("/api/v1/ledger?projectKey=").and_then(|q| q.split('&').next()) else { return json!({}) };
        let started = Instant::now();
        most.fetch_max(running.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(40));
        running.fetch_sub(1, Ordering::SeqCst);
        log.lock().unwrap().push((project.to_string(), started, Instant::now()));
        json!({"work": [], "nextCursor": ""})
    });
    (client, heard, overlap)
}

fn reads_of(heard: &Heard, project: &str) -> Vec<(Instant, Instant)> {
    heard.lock().unwrap().iter().filter(|(p, _, _)| p == project).map(|(_, a, b)| (*a, *b)).collect()
}

fn heard_by(heard: &Heard, what: &str, done: impl Fn(&Heard) -> bool) {
    let deadline = Instant::now() + WAIT;
    while !done(heard) {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn changes(poke: &std::sync::mpsc::Sender<crate::Ask>, project: &str, over: Duration) -> Instant {
    let mut last = Instant::now();
    for _ in 0..20 {
        last = Instant::now();
        poke.send(crate::Ask::Ledger(project.into(), last)).unwrap();
        std::thread::sleep(over / 20);
    }
    last
}

#[test]
fn a_project_off_screen_reads_once_for_a_burst_and_one_on_screen_reads_every_change_in_turn() {
    let (client, heard, overlap) = ledger_daemon();
    let (outbox, inbox) = agenthail_ui::wake::channel();
    let (poke, poked) = std::sync::mpsc::channel();
    let stream = feed::watch::Stream::default();
    stream.open();
    crate::watch_overview(client, outbox, poked, stream);
    poke.send(crate::Ask::Shown(OnScreen::of(&["p1"]))).unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        match inbox.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Bg::Overview(_)) => break,
            Ok(Bg::OverviewError(e, _)) => panic!("the overview read failed: {e}"),
            Ok(_) => {}
            Err(_) => panic!("the first overview read never landed"),
        }
    }
    std::thread::sleep(Duration::from_millis(100));
    heard.lock().unwrap().clear();
    overlap.store(0, Ordering::SeqCst);

    let first = Instant::now();
    let burst = changes(&poke, "p2", OFF_SCREEN_EVERY / 2);
    heard_by(&heard, "the off-screen project is read after the gap", |h| !reads_of(h, "p2").is_empty());
    std::thread::sleep(OFF_SCREEN_EVERY * 2);
    let p2 = reads_of(&heard, "p2");
    let reads = if burst < p2[0].0 { 1 } else { 2 };
    assert_eq!(p2.len(), reads, "twenty changes to a project off screen read it once, and once more only for changes after that read began");
    assert!(p2[0].0 >= first + OFF_SCREEN_EVERY, "and not before the gap");

    let last = changes(&poke, "p1", Duration::from_millis(400));
    heard_by(&heard, "a read of the project on screen after its last change", |h| reads_of(h, "p1").last().is_some_and(|r| r.0 >= last));
    let p1 = reads_of(&heard, "p1");
    assert!(p1.len() >= 2, "the project on screen reads as changes come: {}", p1.len());
    assert_eq!(overlap.load(Ordering::SeqCst), 1, "its reads never overlap");
    assert!(p1.last().unwrap().0 >= last, "the read after the last change starts after it");

    poke.send(crate::Ask::Ledger("p3".into(), Instant::now())).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert!(reads_of(&heard, "p3").is_empty(), "a project off screen waits");
    let shown = Instant::now();
    poke.send(crate::Ask::Shown(OnScreen::of(&["p1", "p3"]))).unwrap();
    heard_by(&heard, "the project coming on screen is read", |h| !reads_of(h, "p3").is_empty());
    let p3 = reads_of(&heard, "p3");
    assert_eq!(p3.len(), 1, "coming on screen reads it");
    assert!(p3[0].0 < shown + OFF_SCREEN_EVERY / 2, "at once");

    heard.lock().unwrap().clear();
    std::thread::sleep(OFF_SCREEN_EVERY * 2);
    assert!(heard.lock().unwrap().is_empty(), "nothing is read while nothing changes");
}

#[test]
fn the_overview_worker_hears_which_projects_are_on_screen_as_pages_change() {
    if !isolated("ledger_pace::the_overview_worker_hears_which_projects_are_on_screen_as_pages_change") {
        return;
    }
    let dir = Dir::new("ledger-on-screen");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    let (poke, asked) = std::sync::mpsc::channel();
    rt.state.overview_poke = Some(poke);
    let shown = |asked: &std::sync::mpsc::Receiver<crate::Ask>| asked.try_iter().filter_map(|a| if let crate::Ask::Shown(s) = a { Some(s) } else { None }).last();
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::project("p1")));
    rt.frame(DT);
    assert_eq!(shown(&asked), Some(OnScreen::of(&["p1"])), "a project page");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: feed::derive::WorkKey { ledger: "k8".into(), id: "W1".into() } }));
    rt.frame(DT);
    assert_eq!(shown(&asked), Some(OnScreen::of(&["k8"])), "a work item's ledger");
    rt.frame(DT);
    assert_eq!(shown(&asked), None, "nothing new while the page stays");
}
