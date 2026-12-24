use std::sync::{Arc, Mutex};

use super::redraw::{answering, until_quiet};
use super::*;

#[test]
fn renamed_chats_read_their_sent_prompts_only_once_they_are_on_screen() {
    if !isolated("launch_reads::renamed_chats_read_their_sent_prompts_only_once_they_are_on_screen") {
        return;
    }
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let heard = asked.clone();
    let (client, reads) = answering(move |path| {
        let Some(id) = path.strip_prefix("/api/v1/prompts?").and_then(|q| q.split('&').find_map(|p| p.strip_prefix("sessionId="))) else { return json!({}) };
        heard.lock().unwrap().push(id.to_string());
        json!({"prompts": [{"sessionId": id, "itemId": "i1", "ts": "2026-12-01T10:00:00Z", "text": format!("said in {id}")}], "nextBefore": ""})
    });
    let ids: Vec<String> = (0..20).map(|i| format!("n{i}")).collect();
    let dir = Dir::new("launch-reads");
    let mut app = app(sessions(&ids.iter().map(String::as_str).collect::<Vec<_>>()), &dir);
    app.fixtures = None;
    let mut rt = runtime(app, (1200.0, 800.0));
    rt.update(|s, _| {
        s.hosts.connected(client);
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("n0"));
    });
    until_quiet(&mut rt, &reads);
    assert_eq!(*asked.lock().unwrap(), ["n0"], "the open chat reads what was sent in it");
    asked.lock().unwrap().clear();
    rt.update(|s, _| {
        crate::follow_rekeys(s, (0..20).map(|i| (format!("o{i}"), format!("n{i}"))));
    });
    until_quiet(&mut rt, &reads);
    assert_eq!(*asked.lock().unwrap(), ["n0"], "twenty renames read again only for the chat on screen");
    asked.lock().unwrap().clear();
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("n5")));
    until_quiet(&mut rt, &reads);
    assert_eq!(*asked.lock().unwrap(), ["n5"], "a renamed chat opened later reads its prompts then");
    rt.key(rune::KeyEvent { key: rune::Key::Up, mods: rune::Mods::default() });
    rt.frame(DT);
    assert_eq!(rt.state.chat().composer.text, "said in n5", "and Up brings back what was sent in it");
}

fn chats_and_authors(slow: Arc<std::sync::atomic::AtomicBool>) -> (feed::catalog::Client, Arc<std::sync::atomic::AtomicUsize>, Arc<Mutex<Vec<String>>>, Arc<std::sync::atomic::AtomicUsize>) {
    let ledger_reads: Arc<std::sync::atomic::AtomicUsize> = Arc::default();
    let ledgers = ledger_reads.clone();
    let looked_up: Arc<Mutex<Vec<String>>> = Arc::default();
    let heard = looked_up.clone();
    let listed: Vec<serde_json::Value> = (0..200).map(|i| json!({"id": format!("chat{i}"), "surface": "claude", "name": format!("Chat {i}"), "alias": format!("c{i}"), "status": if i == 0 { "waiting" } else { "idle" }, "readState": {"firstUnread": if i == 1 { "m1" } else { "" }}, "lastActive": at(1), "project": {"id": "p1", "name": "Alpha"}})).collect();
    let work: Vec<serde_json::Value> = (0..200)
        .map(|i| {
            let author = format!("author{i}");
            if i == 43 {
                let crew: Vec<serde_json::Value> = (0..60).map(|a| json!({"at": at(1), "actor": format!("crew{a:02}"), "kind": "log", "text": "Did a part"})).collect();
                return json!({"id": "W43", "text": "Item 43", "state": "open", "timeline": crew});
            }
            json!({"id": format!("W{i}"), "text": format!("Item {i}"), "state": if i == 7 { "in_review" } else { "open" }, "assignee": if i == 5 { json!("chat5") } else { json!(author) }, "timeline": [{"at": at(1), "actor": author, "kind": "created"}, {"at": at(1), "actor": author, "kind": "state", "state": "in_progress"}]})
        })
        .collect();
    let (client, reads) = answering(move |path| {
        if let Some(id) = path.strip_prefix("/api/v1/session?").and_then(|q| q.split('&').find_map(|p| p.strip_prefix("id="))) {
            heard.lock().unwrap().push(id.to_string());
            while slow.load(std::sync::atomic::Ordering::SeqCst) && id != "crew59" {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            return json!({"alias": format!("by-{id}"), "session": {"id": id, "name": id, "surface": "codex"}});
        }
        if path.starts_with("/api/v1/snapshot") {
            return json!({"updatedAt": at(2), "hostEpoch": EPOCH, "catalogSeq": 1, "projects": [{"id": "p1", "displayName": "Alpha", "ledgerKey": "project:p1"}], "sessions": listed});
        }
        if path.starts_with("/api/v1/ledger?") {
            ledgers.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return json!({"work": work, "nextCursor": ""});
        }
        if path == "/api/v1/hosts" {
            return json!({"host": {"id": "h1", "name": "This Mac", "state": "local"}});
        }
        json!({})
    });
    (client, reads, looked_up, ledger_reads)
}

fn launched(client: &feed::catalog::Client, dir: &Dir) -> Runtime<App> {
    let mut app = app(Vec::new(), dir);
    app.fixtures = None;
    let (poke, poked) = std::sync::mpsc::channel();
    let stream = feed::watch::Stream::default();
    stream.open();
    crate::watch_overview(client.clone(), app.outbox.clone(), poked, stream);
    app.overview_poke = Some(poke);
    crate::watch_names(&mut app, client.clone());
    let mut rt = runtime(app, (1200.0, 800.0));
    rt.update(|s, _| {
        s.hosts.connected(client.clone());
        crate::over::nav::go(s, agenthail_ui::nav::Route::Home);
    });
    rt
}

#[test]
fn a_launch_with_200_chats_looks_up_only_the_authors_on_screen() {
    if !isolated("launch_reads::a_launch_with_200_chats_looks_up_only_the_authors_on_screen") {
        return;
    }
    let slow: Arc<std::sync::atomic::AtomicBool> = Arc::default();
    let (client, reads, looked_up, ledger_reads) = chats_and_authors(slow.clone());
    let dir = Dir::new("launch-names");
    let mut rt = launched(&client, &dir);
    let deadline = std::time::Instant::now() + WAIT;
    while rt.state.ov.d.work.len() < 200 {
        assert!(std::time::Instant::now() < deadline, "the ledger never landed");
        until_quiet(&mut rt, &reads);
    }
    until_quiet(&mut rt, &reads);
    let at_launch = std::mem::take(&mut *looked_up.lock().unwrap());
    let w = &rt.state.ov.d;
    assert_eq!(w.sessions.len(), 200);
    assert_eq!(w.title(w.session("chat3").unwrap()), "@c3", "a listed chat is called what the list calls it");
    assert!(w.session("chat0").is_some_and(|x| x.status == "waiting") && w.session("chat1").is_some_and(|x| x.unread()));
    assert!(at_launch.len() <= 1 && at_launch.iter().all(|id| id == "author7"), "only the review on Home needs its author: {at_launch:?}");

    let key = w.work.keys().find(|k| k.id == "W42").unwrap().clone();
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: agenthail_ui::nav::WorkKey::new(key.ledger.clone(), key.id.clone()) }));
    until_quiet(&mut rt, &reads);
    until_quiet(&mut rt, &reads);
    let opened = std::mem::take(&mut *looked_up.lock().unwrap());
    assert_eq!(opened, ["author42"], "an opened item looks up its own author, once");
    assert_eq!(rt.state.ov.d.name_of("author42"), "@by-author42");
    rt.update(|s, _| crate::read_again(s));
    until_quiet(&mut rt, &reads);
    let again = std::mem::take(&mut *looked_up.lock().unwrap());
    assert_eq!(again.iter().filter(|id| *id == "author42").count(), 1, "a reset looks the shown names up again without waiting: {again:?}");

    slow.store(true, std::sync::atomic::Ordering::SeqCst);
    let crew = agenthail_ui::nav::WorkKey::new(key.ledger.clone(), "W43");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: crew }));
    let deadline = std::time::Instant::now() + WAIT;
    while looked_up.lock().unwrap().is_empty() {
        assert!(std::time::Instant::now() < deadline, "the crew were never looked up");
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let before = ledger_reads.load(std::sync::atomic::Ordering::SeqCst);
    crate::ask_overview(&rt.state, crate::Ask::Read("p1".into()));
    while ledger_reads.load(std::sync::atomic::Ordering::SeqCst) == before {
        assert!(std::time::Instant::now() < deadline, "a ledger read waited behind slow name lookups");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    while rt.state.ov.d.name_of("crew59") != "@by-crew59" {
        assert!(std::time::Instant::now() < deadline, "an answered name waited for a slow one");
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(looked_up.lock().unwrap().len() <= 9, "eight at a time, and the one that was answered");
    slow.store(false, std::sync::atomic::Ordering::SeqCst);
    until_quiet(&mut rt, &reads);
    let crew = std::mem::take(&mut *looked_up.lock().unwrap());
    assert!((1..=24).contains(&crew.len()), "of sixty people, only the twenty steps and four agents drawn are looked up: {}", crew.len());
}
