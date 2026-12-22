use std::sync::{Arc, Mutex};

use super::*;

static SUBMIT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
static SENT: Mutex<Vec<serde_json::Value>> = Mutex::new(Vec::new());
static FEATURE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static RELEASED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SEARCH_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SEARCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static ITEMS_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static UNREAD_CHILD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn held_while(held: impl Fn() -> bool) {
    while held() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn submit() -> u64 {
    SUBMIT.load(std::sync::atomic::Ordering::SeqCst)
}

fn submitted_at() -> &'static str {
    if submit() > 1 { "2026-11-27T09:10:00Z" } else { "2026-11-27T08:50:00Z" }
}

fn review_api(verdicts: Arc<Mutex<Vec<(String, String)>>>, reads_fail: Arc<std::sync::atomic::AtomicBool>) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (verdicts, reads_fail) = (verdicts.clone(), reads_fail.clone());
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
                let sent: serde_json::Value = serde_json::from_slice(&sent).unwrap_or_default();
                let verdict_of = |id: &str| {
                    let under = if UNREAD_CHILD.load(std::sync::atomic::Ordering::SeqCst) { "W3" } else { "W2" };
                    let id = if id == under && FEATURE.load(std::sync::atomic::Ordering::SeqCst) && verdicts.lock().unwrap().iter().any(|(w, v)| w == "W1" && v == "approve") { "W1" } else { id };
                    verdicts.lock().unwrap().iter().rev().find(|(w, _)| w == id).map(|(_, v)| v.clone())
                };
                let (status, body) = if path == "/api/v1/actions" && sent["action"] == "work-review" {
                    SENT.lock().unwrap().push(sent.clone());
                    let id = sent["workItem"].as_str().unwrap_or_default().to_string();
                    let verdict = sent["verdict"].as_str().unwrap_or_default().to_string();
                    let outcome = if verdict == "approve" { "approved" } else { "sent back" };
                    held_while(|| submit() > 2 && !RELEASED.load(std::sync::atomic::Ordering::SeqCst));
                    if sent["submits"].get(&id).is_some_and(|n| n.as_u64() != Some(submit())) {
                        (409, json!({"error": {"code": "moved_on", "message": format!("{id} was sent back and submitted again")}}))
                    } else {
                        verdicts.lock().unwrap().push((id.clone(), verdict));
                        (200, json!({"ok": true, "result": {"outcome": outcome, "workItem": id}}))
                    }
                } else if path.starts_with("/api/v1/ledger?") && reads_fail.load(std::sync::atomic::Ordering::SeqCst) {
                    (500, json!({"error": {"code": "internal", "message": "the ledger store is busy"}}))
                } else if let Some(id) = path.strip_prefix("/api/v1/ledger?projectKey=project%3Ap1&view=item&id=").or_else(|| path.strip_prefix("/api/v1/ledger?projectKey=shared%3Ap1&view=item&id=")) {
                    held_while(|| ITEMS_HELD.load(std::sync::atomic::Ordering::SeqCst));
                    let (state, phase) = match verdict_of(id).as_deref() {
                        Some("approve") => ("done", "ship"),
                        Some(_) => ("in_progress", "build"),
                        None => ("in_review", "check"),
                    };
                    (200, json!({"item": {"item": {"id": id, "text": format!("Ship {id}"), "state": state, "phase": phase, "type": "task", "priority": "P2", "timeline": timeline(state)}}}))
                } else if path.starts_with("/api/v1/ledger/search?") {
                    SEARCHES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    held_while(|| SEARCH_HELD.load(std::sync::atomic::Ordering::SeqCst));
                    (200, json!({"items": [{"projectKey": "project:p1", "projectName": "Alpha", "id": "W3", "title": "Ship W3", "state": "open"}], "truncated": false}))
                } else if path == "/api/v1/decisions" {
                    let mut listed: Vec<serde_json::Value> = ["W1", "W2", "W3"].iter().filter(|id| verdict_of(id).is_none() && (submit() < 3 || **id != "W2")).map(|id| review(id)).collect();
                    if FEATURE.load(std::sync::atomic::Ordering::SeqCst) && !UNREAD_CHILD.load(std::sync::atomic::Ordering::SeqCst) && listed.len() > 1 && listed[0]["workItem"] == "W1" && listed[1]["workItem"] == "W2" {
                        let mut child = listed.remove(1);
                        child["parent"] = json!("W1");
                        listed[0]["items"] = json!([child]);
                    }
                    if UNREAD_CHILD.load(std::sync::atomic::Ordering::SeqCst) {
                        listed.retain(|r| r["workItem"] != "W2");
                    }
                    if UNREAD_CHILD.load(std::sync::atomic::Ordering::SeqCst)
                        && let Some(at) = listed.iter().position(|r| r["workItem"] == "W3")
                        && listed[0]["workItem"] == "W1"
                    {
                        let mut child = listed.remove(at);
                        child["parent"] = json!("W1");
                        listed[0]["items"] = json!([child]);
                    }
                    let batch = json!({"key": "review:project:p1", "group": "review", "sessionId": "", "projectId": "p1", "kind": "review", "reason": format!("{} to review", listed.len()), "since": "2026-11-27T08:50:00Z", "answerable": false, "ledgerKey": "project:p1", "projectName": "Alpha", "reviews": listed});
                    (200, json!({"decisions": if listed.is_empty() { json!([]) } else { json!([batch]) }, "leadHandling": []}))
                } else if path == "/api/v1/hosts" {
                    (200, json!({"host": {"id": "h1", "name": "here"}, "hosts": []}))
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

fn timeline(state: &str) -> serde_json::Value {
    let mut t = vec![json!({"at": submitted_at(), "actor": "a", "kind": "state", "state": "in_review"})];
    if state != "in_review" {
        t.push(json!({"at": "2026-11-27T08:52:00Z", "actor": "agenthail-person", "kind": "state", "state": state}));
    }
    json!(t)
}

fn review(id: &str) -> serde_json::Value {
    let mut r = json!({"workItem": id, "title": format!("Ship {id}"), "holder": "a", "since": submitted_at(), "brief": null, "phase": "check", "proof": {"pass": submit().saturating_sub(1), "fail": 0, "pending": 0}});
    if submit() > 0 {
        r["submit"] = json!(submit());
    }
    r
}

fn in_review(id: &str) -> serde_json::Value {
    json!({"id": id, "text": format!("Ship {id}"), "state": "in_review", "phase": "check", "type": "task", "priority": "P2", "acceptance": "It ships", "timeline": [{"at": "2026-11-27T08:50:00Z", "actor": "a", "kind": "state", "state": "in_review"}]})
}

fn shown_texts(rt: &Runtime<App>) -> Vec<String> {
    rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text.clone()).collect()
}

fn needs_for(s: &App, key: &feed::derive::WorkKey) -> bool {
    s.ov.needs.iter().any(|n| n.target == crate::over::Target::Work(key.clone()))
}

fn sent(rt: &mut Runtime<App>) {
    until(rt, |s| s.ov.inbox.acting.is_empty());
}

type Verdicts = Arc<Mutex<Vec<(String, String)>>>;

fn reviewing_with(name: &str, reads_fail: Arc<std::sync::atomic::AtomicBool>) -> (Runtime<App>, Verdicts, Dir) {
    let dir = Dir::new(name);
    let mut raw = recorded(1, sessions(&["a"]));
    raw.projects = serde_json::from_value(json!([{"id": "p1", "displayName": "Alpha", "ledgerKey": "project:p1", "lastActive": at(1)}])).unwrap();
    raw.ledgers.insert("p1".into(), vec![serde_json::from_value(in_review("W1")).unwrap(), serde_json::from_value(in_review("W2")).unwrap()]);
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let verdicts = Arc::new(Mutex::new(Vec::new()));
    let base = review_api(verdicts.clone(), reads_fail);
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::inbox::refresh(s.hosts.client().unwrap(), &s.ov.inbox);
    });
    let (w1, w2) = (zk("project:p1", "W1"), zk("project:p1", "W2"));
    until(&mut rt, |s| s.ov.d.work.contains_key(&w1) && s.ov.d.work.contains_key(&w2) && crate::over::work_review(s, &w1).is_some() && crate::over::work_review(s, &w2).is_some());
    assert!(needs_for(&rt.state, &w1) && needs_for(&rt.state, &w2), "both reviews need you");
    (rt, verdicts, dir)
}

fn reviewing(name: &str, reads_fail: bool) -> (Runtime<App>, Verdicts, Dir) {
    reviewing_with(name, Arc::new(std::sync::atomic::AtomicBool::new(reads_fail)))
}

fn open(rt: &mut Runtime<App>, key: &feed::derive::WorkKey) -> feed::decisions::Decision {
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: key.clone() }));
    rt.frame(DT);
    assert!(shown_texts(rt).iter().any(|t| t == "Your move"));
    crate::over::work_review(&rt.state, key).unwrap()
}

#[test]
fn approving_on_the_work_page_shows_it_approved_at_once() {
    if !isolated("review_back::approving_on_the_work_page_shows_it_approved_at_once") {
        return;
    }
    let (mut rt, verdicts, _dir) = reviewing("review-approve", false);
    let (w1, w2) = (zk("project:p1", "W1"), zk("project:p1", "W2"));
    let d = open(&mut rt, &w1);
    let stale = std::time::Instant::now();
    rt.update(|s, _| crate::over::inbox::review(s, &d, feed::review::Verdict::Approve, ""));
    sent(&mut rt);
    rt.frame(DT);
    assert!(!needs_for(&rt.state, &w1), "its Needs you row goes as soon as the approval is confirmed");
    assert!(needs_for(&rt.state, &w2), "the other review still needs you");
    until(&mut rt, |s| s.ov.d.work[&w1].state == "done");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: w1.clone() }));
    rt.frame(DT);
    let texts = shown_texts(&rt);
    assert!(texts.iter().any(|t| t == "You approved it."), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Done. Nothing waits on you."), "{texts:?}");
    assert!(!texts.iter().any(|t| t == "Your move" || t == feed::review::UNLISTED), "{texts:?}");
    assert_eq!(verdicts.lock().unwrap().as_slice(), [("W1".to_string(), "approve".to_string())]);

    send(&rt, Bg::Ledger("p1".into(), stale, Ok(feed::derive::live::Ledger { rows: vec![Arc::new(serde_json::from_value(in_review("W1")).unwrap())], actors: Default::default(), asked: Vec::new(), actors_at: stale, steps: Default::default() })));
    rt.frame(DT);
    rt.frame(DT);
    assert_eq!(rt.state.ov.d.work[&w1].state, "done", "a ledger read that started before the approval doesn't bring the review back");
}

#[test]
fn asking_for_changes_on_the_work_page_shows_it_sent_back_at_once() {
    if !isolated("review_back::asking_for_changes_on_the_work_page_shows_it_sent_back_at_once") {
        return;
    }
    let (mut rt, verdicts, _dir) = reviewing("review-changes", false);
    let (w1, w2) = (zk("project:p1", "W1"), zk("project:p1", "W2"));
    let d = open(&mut rt, &w2);
    rt.update(|s, _| {
        crate::over::inbox::ask_changes(s, &d);
        s.ov.inbox.note.as_mut().expect("the note opens").text = rune::TextEdit::new("Please change the wording");
        crate::over::inbox::send_changes(s);
    });
    sent(&mut rt);
    rt.frame(DT);
    assert!(!needs_for(&rt.state, &w2), "its Needs you row goes as soon as it's confirmed");
    assert!(needs_for(&rt.state, &w1), "the other review still needs you");
    until(&mut rt, |s| s.ov.d.work[&w2].state == "in_progress");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: w2.clone() }));
    rt.frame(DT);
    let texts = shown_texts(&rt);
    assert!(texts.iter().any(|t| t == "You sent it back with your note."), "{texts:?}");
    assert!(!texts.iter().any(|t| t == "Your move" || t == feed::review::UNLISTED), "{texts:?}");
    assert_eq!(verdicts.lock().unwrap().as_slice(), [("W2".to_string(), "reject".to_string())]);
}

#[test]
fn a_confirmed_review_whose_item_cant_be_read_back_says_what_was_sent() {
    if !isolated("review_back::a_confirmed_review_whose_item_cant_be_read_back_says_what_was_sent") {
        return;
    }
    let (mut rt, _verdicts, _dir) = reviewing("review-unread", true);
    let w1 = zk("project:p1", "W1");
    let d = open(&mut rt, &w1);
    let taken = crate::over::worksearch::taken(&rt.state, &w1);
    rt.update(|s, _| crate::over::inbox::review(s, &d, feed::review::Verdict::Approve, ""));
    sent(&mut rt);
    until(&mut rt, |s| crate::over::worksearch::taken(s, &w1) > taken);
    rt.frame(DT);
    assert!(!needs_for(&rt.state, &w1), "a confirmed approval leaves Needs you even before the item is read again");
    assert_eq!(rt.state.ov.d.work[&w1].state, "in_review");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: w1.clone() }));
    rt.frame(DT);
    let texts = shown_texts(&rt);
    assert!(texts.iter().any(|t| t == "You approved it."), "the page shows what was sent before the item is read again: {texts:?}");
    assert!(texts.iter().any(|t| t == "Done. Nothing waits on you."), "{texts:?}");
    assert!(!texts.iter().any(|t| t == "Your move" || t == feed::review::UNLISTED), "{texts:?}");

    let now = std::time::Instant::now();
    let mut done: serde_json::Value = in_review("W1");
    done["state"] = json!("done");
    done["phase"] = json!("ship");
    send(&rt, Bg::Ledger("p1".into(), now, Ok(feed::derive::live::Ledger { rows: vec![Arc::new(serde_json::from_value(done).unwrap()), Arc::new(serde_json::from_value(in_review("W2")).unwrap())], actors: Default::default(), asked: Vec::new(), actors_at: now, steps: Default::default() })));
    rt.frame(DT);
    rt.frame(DT);
    let texts = shown_texts(&rt);
    assert!(texts.iter().any(|t| t == "You approved it."), "the next ledger read settles it: {texts:?}");
    assert!(texts.iter().any(|t| t == "Done. Nothing waits on you."), "{texts:?}");
    assert!(rt.state.ov.inbox.reviewed.is_empty(), "nothing is kept once it shows");

    send(&rt, Bg::Ledger("p1".into(), std::time::Instant::now(), Ok(feed::derive::live::Ledger { rows: vec![Arc::new(serde_json::from_value(in_review("W1")).unwrap())], actors: Default::default(), asked: Vec::new(), actors_at: now, steps: Default::default() })));
    rt.frame(DT);
    rt.frame(DT);
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Home));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: w1.clone() }));
    rt.frame(DT);
    let texts = shown_texts(&rt);
    assert!(!texts.iter().any(|t| t == "You approved it." || t == "Approved"), "a later review of the same item starts clean: {texts:?}");
}

#[test]
fn a_later_submit_brings_the_review_back_to_needs_you() {
    if !isolated("review_back::a_later_submit_brings_the_review_back_to_needs_you") {
        return;
    }
    let (mut rt, verdicts, _dir) = reviewing("review-again", true);
    let w1 = zk("project:p1", "W1");
    let d = open(&mut rt, &w1);
    rt.update(|s, _| crate::over::inbox::review(s, &d, feed::review::Verdict::Reject, "Please change the wording"));
    sent(&mut rt);
    rt.frame(DT);
    assert!(!needs_for(&rt.state, &w1));
    let now = std::time::Instant::now();
    let mut again = in_review("W1");
    again["timeline"] = json!([{"at": "2026-11-27T08:50:00Z", "actor": "a", "kind": "state", "state": "in_review"}, {"at": "2026-11-27T08:55:00Z", "actor": "a", "kind": "state", "state": "in_review"}]);
    send(&rt, Bg::Ledger("p1".into(), now, Ok(feed::derive::live::Ledger { rows: vec![Arc::new(serde_json::from_value(again).unwrap())], actors: Default::default(), asked: Vec::new(), actors_at: now, steps: Default::default() })));
    rt.frame(DT);
    rt.frame(DT);
    assert!(rt.state.ov.inbox.reviewed.is_empty());
    assert!(!needs_for(&rt.state, &w1), "until your reviews list it again, Now doesn't ask for it");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: w1.clone() }));
    rt.frame(DT);
    let texts = shown_texts(&rt);
    assert!(texts.iter().any(|t| t == "In review") && texts.iter().any(|t| t == feed::review::UNLISTED), "an unlisted review doesn't claim it waits on you: {texts:?}");
    assert!(!texts.iter().any(|t| t == "Asked for changes" || t == "You sent it back with your note." || t == "Your move"), "{texts:?}");
    let ink = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref() == Some(feed::review::UNLISTED)).and_then(|e| e.text_color);
    assert_eq!(ink, Some(agenthail_ui::theme::ink2()), "a note that isn't the person's move isn't amber");
    verdicts.lock().unwrap().clear();
    read_here(&mut rt);
    until(&mut rt, |s| s.ov.d.work.contains_key(&w1) && crate::over::work_review(s, &w1).is_some());
    rt.frame(DT);
    assert!(needs_for(&rt.state, &w1), "once your reviews list the new submit, Now asks for it");
    assert!(shown_texts(&rt).iter().any(|t| t == "Your move"), "and its page takes the review");
}

#[test]
fn a_review_listed_again_needs_you_again_from_the_inbox_alone() {
    if !isolated("review_back::a_review_listed_again_needs_you_again_from_the_inbox_alone") {
        return;
    }
    let (mut rt, verdicts, _dir) = reviewing("review-relisted", true);
    let w1 = zk("project:p1", "W1");
    let d = open(&mut rt, &w1);
    rt.update(|s, _| crate::over::inbox::review(s, &d, feed::review::Verdict::Approve, ""));
    sent(&mut rt);
    rt.frame(DT);
    assert!(!needs_for(&rt.state, &w1));
    verdicts.lock().unwrap().clear();
    read_here(&mut rt);
    rt.frame(DT);
    assert!(crate::over::work_review(&rt.state, &w1).is_some(), "the inbox lists it again");
    assert!(needs_for(&rt.state, &w1), "and Needs you shows it again without a ledger read");
}

#[test]
fn a_verdict_does_not_come_back_after_the_item_passes_through_check_again() {
    if !isolated("review_back::a_verdict_does_not_come_back_after_the_item_passes_through_check_again") {
        return;
    }
    let (mut rt, _verdicts, _dir) = reviewing("review-check-again", false);
    let w2 = zk("project:p1", "W2");
    let d = open(&mut rt, &w2);
    rt.update(|s, _| crate::over::inbox::review(s, &d, feed::review::Verdict::Reject, "Please change the wording"));
    sent(&mut rt);
    until(&mut rt, |s| s.ov.d.work[&w2].state == "in_progress");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: w2.clone() }));
    rt.frame(DT);
    assert!(shown_texts(&rt).iter().any(|t| t == "You sent it back with your note."));
    let rows = |state: &str, phase: &str| {
        let mut w = in_review("W2");
        w["state"] = json!(state);
        w["phase"] = json!(phase);
        w["timeline"] = json!([{"at": "2026-11-27T08:50:00Z", "actor": "a", "kind": "state", "state": "in_review"}, {"at": "2026-11-27T08:52:00Z", "actor": "agenthail-person", "kind": "state", "state": state}]);
        let at = std::time::Instant::now();
        Bg::Ledger("p1".into(), at, Ok(feed::derive::live::Ledger { rows: vec![Arc::new(serde_json::from_value(w).unwrap())], actors: Default::default(), asked: Vec::new(), actors_at: at, steps: Default::default() }))
    };
    send(&rt, rows("in_progress", "check"));
    rt.frame(DT);
    rt.frame(DT);
    send(&rt, rows("in_progress", "build"));
    rt.frame(DT);
    rt.frame(DT);
    let texts = shown_texts(&rt);
    assert!(!texts.iter().any(|t| t == "You sent it back with your note."), "{texts:?}");
}

#[test]
fn a_found_item_whose_read_back_fails_is_read_again_until_it_lands() {
    if !isolated("review_back::a_found_item_whose_read_back_fails_is_read_again_until_it_lands") {
        return;
    }
    let fail = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (mut rt, _verdicts, _dir) = reviewing_with("review-found", fail.clone());
    let w3 = zk("project:p1", "W3");
    rt.update(|s, _| crate::over::worksearch::open(s, &w3));
    until(&mut rt, |s| s.ov.d.work.contains_key(&w3) && crate::over::work_review(s, &w3).is_some());
    let d = crate::over::work_review(&rt.state, &w3).unwrap();
    fail.store(true, std::sync::atomic::Ordering::SeqCst);
    rt.update(|s, _| crate::over::inbox::review(s, &d, feed::review::Verdict::Approve, ""));
    sent(&mut rt);
    until(&mut rt, |s| crate::over::worksearch::note(s, &w3).is_some_and(|n| n.starts_with("Couldn't refresh")));
    assert_eq!(rt.state.ov.d.work[&w3].state, "in_review");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: w3.clone() }));
    rt.frame(DT);
    assert!(shown_texts(&rt).iter().any(|t| t == "You approved it."));
    fail.store(false, std::sync::atomic::Ordering::SeqCst);
    let started = std::time::Instant::now();
    while rt.state.ov.d.work[&w3].state != "done" {
        assert!(started.elapsed() < WAIT, "the read is asked again without another ledger change");
        let due = crate::over::worksearch::retry(&rt.state, &w3).map(|(at, _)| at).filter(|at| at.is_finite());
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(due.map_or(DT, |at| (at - rt.state.clock).max(DT)));
    }
    rt.frame(DT);
    assert!(shown_texts(&rt).iter().any(|t| t == "You approved it."));
}

#[test]
fn a_confirmation_that_lands_after_a_new_submit_does_not_hide_the_new_review() {
    if !isolated("review_back::a_confirmation_that_lands_after_a_new_submit_does_not_hide_the_new_review") {
        return;
    }
    let (mut rt, verdicts, _dir) = reviewing("review-late", true);
    let w1 = zk("project:p1", "W1");
    let d = open(&mut rt, &w1);
    let mut again = in_review("W1");
    again["timeline"] = json!([{"at": "2026-11-27T08:50:00Z", "actor": "a", "kind": "state", "state": "in_review"}, {"at": "2026-11-27T08:55:00Z", "actor": "a", "kind": "state", "state": "in_review"}]);
    rt.update(|s, _| crate::over::inbox::review(s, &d, feed::review::Verdict::Reject, "Please change the wording"));
    let now = std::time::Instant::now();
    rt.update(|s, _| {
        s.ov.live.take_ledger("p1", now, Ok(feed::derive::live::Ledger { rows: vec![Arc::new(serde_json::from_value(again.clone()).unwrap())], actors: Default::default(), asked: Vec::new(), actors_at: now, steps: Default::default() }));
    });
    sent(&mut rt);
    verdicts.lock().unwrap().clear();
    read_here(&mut rt);
    until(&mut rt, |s| s.ov.d.work.contains_key(&w1) && crate::over::work_review(s, &w1).is_some());
    rt.frame(DT);
    rt.frame(DT);
    assert!(needs_for(&rt.state, &w1), "the verdict belongs to the submit it answered, not the newer one");
}

#[test]
fn a_confirmed_review_follows_its_item_to_a_new_ledger_key() {
    if !isolated("review_back::a_confirmed_review_follows_its_item_to_a_new_ledger_key") {
        return;
    }
    let (mut rt, _verdicts, _dir) = reviewing("review-rekeyed", true);
    let w1 = zk("project:p1", "W1");
    let d = open(&mut rt, &w1);
    rt.update(|s, _| crate::over::inbox::review(s, &d, feed::review::Verdict::Approve, ""));
    sent(&mut rt);
    rt.frame(DT);
    let mut raw = recorded(2, sessions(&["a"]));
    raw.projects = serde_json::from_value(json!([{"id": "p1", "displayName": "Alpha", "ledgerKey": "shared:p1", "lastActive": at(2)}])).unwrap();
    send(&rt, Bg::Overview(Box::new(fetched(raw))));
    rt.frame(DT);
    rt.frame(DT);
    let moved = zk("shared:p1", "W1");
    assert!(rt.state.ov.d.work.contains_key(&moved), "the item moved to the project's new key");
    assert!(rt.state.ov.inbox.reviewed.contains_key(&moved), "its confirmed review moved with it");
    assert!(!needs_for(&rt.state, &moved), "so Needs you still leaves it out");
    let mut done = in_review("W1");
    done["state"] = json!("done");
    done["phase"] = json!("ship");
    done["timeline"] = timeline("done");
    rt.update(|s, _| crate::over::worksearch::fresh(s, &w1, std::time::Instant::now(), Ok(serde_json::from_value(done).unwrap())));
    rt.frame(DT);
    rt.frame(DT);
    assert_eq!(rt.state.ov.d.work[&moved].state, "done", "a read-back asked under the old key reaches the item");
    assert!(rt.state.ov.inbox.reviewed.is_empty(), "and settles the confirmed review");
}

#[test]
fn a_review_confirmed_after_its_project_was_rekeyed_reads_the_item_under_its_new_key() {
    if !isolated("review_back::a_review_confirmed_after_its_project_was_rekeyed_reads_the_item_under_its_new_key") {
        return;
    }
    let (mut rt, _verdicts, _dir) = reviewing("review-rekeyed-first", false);
    let w1 = zk("project:p1", "W1");
    let d = open(&mut rt, &w1);
    let mut raw = recorded(2, sessions(&["a"]));
    raw.projects = serde_json::from_value(json!([{"id": "p1", "displayName": "Alpha", "ledgerKey": "shared:p1", "lastActive": at(2)}])).unwrap();
    rt.update(|s, _| {
        crate::over::inbox::review(s, &d, feed::review::Verdict::Approve, "");
        s.ov.live.refresh(fetched(raw));
    });
    rt.frame(DT);
    let moved = zk("shared:p1", "W1");
    assert!(rt.state.ov.d.work.contains_key(&moved), "the project is rekeyed before the reply lands");
    sent(&mut rt);
    until(&mut rt, |s| s.ov.d.work.get(&moved).is_some_and(|w| w.state == "done"));
    assert!(!needs_for(&rt.state, &moved));
}

#[test]
fn an_open_work_page_follows_its_project_to_a_new_ledger_key() {
    if !isolated("review_back::an_open_work_page_follows_its_project_to_a_new_ledger_key") {
        return;
    }
    let (mut rt, _verdicts, _dir) = reviewing("work-rekeyed", false);
    let (w1, w3) = (zk("project:p1", "W1"), zk("project:p1", "W3"));
    rt.update(|s, _| crate::over::worksearch::open(s, &w3));
    until(&mut rt, |s| s.ov.d.work.contains_key(&w3));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: w1.clone() }));
    rt.frame(DT);
    let mut raw = recorded(2, sessions(&["a"]));
    raw.projects = serde_json::from_value(json!([{"id": "p1", "displayName": "Alpha", "ledgerKey": "shared:p1", "lastActive": at(2)}])).unwrap();
    send(&rt, Bg::Overview(Box::new(fetched(raw))));
    rt.frame(DT);
    rt.frame(DT);
    let (moved1, moved3) = (zk("shared:p1", "W1"), zk("shared:p1", "W3"));
    assert!((rt.state.route() == Some(&agenthail_ui::nav::Route::Work { key: moved1.clone() })), "the open page moves to the item's new key");
    assert!(shown_texts(&rt).iter().any(|t| t == "Ship W1"), "and still shows it");
    let back = rt.state.nav.state().back().to_vec();
    assert!(back.contains(&agenthail_ui::nav::Route::Work { key: moved3.clone() }) && !back.contains(&agenthail_ui::nav::Route::Work { key: w3.clone() }), "a page opened from search earlier moves too");

    rt.update(|s, _| {
        assert!(crate::over::nav::back(s), "an earlier page");
    });
    assert!((rt.state.route() == Some(&agenthail_ui::nav::Route::Work { key: moved3.clone() })), "Back returns to the earlier page under its new key");
    until(&mut rt, |s| s.ov.d.work.contains_key(&moved3));
    rt.frame(DT);
    assert!(!rt.state.ov.d.work.contains_key(&w3), "it is read under the new key and the old copy goes");
    assert!(shown_texts(&rt).iter().any(|t| t == "Ship W3"));
}

#[test]
fn a_work_page_not_read_yet_follows_its_project_to_a_new_ledger_key() {
    if !isolated("review_back::a_work_page_not_read_yet_follows_its_project_to_a_new_ledger_key") {
        return;
    }
    let reads_fail = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let (mut rt, _verdicts, _dir) = reviewing_with("work-rekeyed-unread", reads_fail.clone());
    let w3 = zk("project:p1", "W3");
    rt.update(|s, _| crate::over::worksearch::open(s, &w3));
    until(&mut rt, |s| crate::over::worksearch::note(s, &w3).is_some_and(|n| n.starts_with("Couldn't open")));
    assert!(!rt.state.ov.d.work.contains_key(&w3));
    reads_fail.store(false, std::sync::atomic::Ordering::SeqCst);
    let mut raw = recorded(2, sessions(&["a"]));
    raw.projects = serde_json::from_value(json!([{"id": "p1", "displayName": "Alpha", "ledgerKey": "shared:p1", "lastActive": at(2)}])).unwrap();
    send(&rt, Bg::Overview(Box::new(fetched(raw))));
    rt.frame(DT);
    let moved = zk("shared:p1", "W3");
    assert!((rt.state.route() == Some(&agenthail_ui::nav::Route::Work { key: moved.clone() })), "a page whose item never loaded still moves to the new key");
    until(&mut rt, |s| s.ov.d.work.contains_key(&moved));
    rt.frame(DT);
    assert!(!rt.state.ov.d.work.contains_key(&w3));
    assert!(shown_texts(&rt).iter().any(|t| t == "Ship W3"), "{:?}", shown_texts(&rt));
}

#[test]
fn a_search_result_listed_before_a_rekey_opens_under_the_new_key() {
    if !isolated("review_back::a_search_result_listed_before_a_rekey_opens_under_the_new_key") {
        return;
    }
    let (mut rt, _verdicts, _dir) = reviewing("search-rekeyed", false);
    rt.state.ov.jump = Some(rune::TextEdit::new("Ship"));
    rt.frame(DT);
    std::thread::sleep(std::time::Duration::from_millis(270));
    rt.frame(DT);
    until(&mut rt, |s| work_found(s).is_some_and(|f| f.is_ok_and(|ids| ids == ["W3"])));
    let mut raw = recorded(2, sessions(&["a"]));
    raw.projects = serde_json::from_value(json!([{"id": "p1", "displayName": "Alpha", "ledgerKey": "shared:p1", "lastActive": at(2)}])).unwrap();
    send(&rt, Bg::Overview(Box::new(fetched(raw))));
    rt.frame(DT);
    rt.frame(DT);
    let hit = crate::over::jump::hit_keys(&rt.state).into_iter().find(|k| k.contains("W3")).expect("the search result is still listed");
    assert!(hit.contains("shared:p1") && !hit.contains("project:p1"), "the listed result carries the new key: {hit}");
    let (x, y) = rt.find(&hit).expect("the result is on screen");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
    let moved = zk("shared:p1", "W3");
    assert!((rt.state.route() == Some(&agenthail_ui::nav::Route::Work { key: moved.clone() })), "pressing it opens the item under its new key");
    until(&mut rt, |s| s.ov.d.work.contains_key(&moved));
}

#[test]
fn a_search_answered_after_a_rekey_opens_under_the_new_key() {
    if !isolated("review_back::a_search_answered_after_a_rekey_opens_under_the_new_key") {
        return;
    }
    let (mut rt, _verdicts, _dir) = reviewing("search-rekeyed-late", false);
    SEARCH_HELD.store(true, std::sync::atomic::Ordering::SeqCst);
    rt.state.ov.jump = Some(rune::TextEdit::new("Ship"));
    until(&mut rt, |_| SEARCHES.load(std::sync::atomic::Ordering::SeqCst) > 0);
    rt.frame(DT);
    assert!(work_found(&rt.state).is_none(), "the search is still out");
    let mut raw = recorded(2, sessions(&["a"]));
    raw.projects = serde_json::from_value(json!([{"id": "p1", "displayName": "Alpha", "ledgerKey": "shared:p1", "lastActive": at(2)}])).unwrap();
    send(&rt, Bg::Overview(Box::new(fetched(raw))));
    rt.frame(DT);
    SEARCH_HELD.store(false, std::sync::atomic::Ordering::SeqCst);
    until(&mut rt, |s| work_found(s).is_some_and(|f| f.is_ok_and(|ids| ids == ["W3"])));
    rt.frame(DT);
    let hit = crate::over::jump::hit_keys(&rt.state).into_iter().find(|k| k.contains("W3")).expect("the search result is listed");
    assert!(hit.contains("shared:p1") && !hit.contains("project:p1"), "a result that answers after the move carries the new key: {hit}");
    crate::over::worksearch::open(&mut rt.state, &zk("project:p1", "W3"));
    assert!((rt.state.route() == Some(&agenthail_ui::nav::Route::Work { key: zk("shared:p1", "W3") })), "an item opened by its old key opens under the new one");
}

#[test]
fn a_work_page_follows_its_project_when_a_renamed_remote_changes_its_id_and_key() {
    if !isolated("review_back::a_work_page_follows_its_project_when_a_renamed_remote_changes_its_id_and_key") {
        return;
    }
    let (mut rt, _verdicts, _dir) = reviewing("work-renamed-remote", false);
    let w1 = zk("project:p1", "W1");
    let project = |seq: u64, id: &str, key: &str| {
        let mut raw = recorded(seq, sessions(&["a"]));
        raw.projects = serde_json::from_value(json!([{"id": id, "displayName": "Alpha", "ledgerKey": key, "lastActive": at(seq), "checkouts": [{"host": {"id": "h1"}, "projectId": "p-9", "rootPath": "/w/alpha"}]}])).unwrap();
        raw
    };
    send(&rt, Bg::Overview(Box::new(fetched(project(2, "p1", "project:p1")))));
    rt.frame(DT);
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: w1.clone() }));
    rt.frame(DT);
    assert!(shown_texts(&rt).iter().any(|t| t == "Ship W1"));
    send(&rt, Bg::Overview(Box::new(fetched(project(3, "repo:github.com/o/alpha-renamed", "shared:p1")))));
    rt.frame(DT);
    let moved = zk("shared:p1", "W1");
    assert!((rt.state.route() == Some(&agenthail_ui::nav::Route::Work { key: moved.clone() })), "the page follows the folder's project to its new key");
    until(&mut rt, |s| s.ov.d.work.contains_key(&moved));
    rt.frame(DT);
    assert!(shown_texts(&rt).iter().any(|t| t == "Ship W1"), "{:?}", shown_texts(&rt));
}

#[test]
fn approving_a_feature_marks_the_items_under_it_approved_too() {
    if !isolated("review_back::approving_a_feature_marks_the_items_under_it_approved_too") {
        return;
    }
    FEATURE.store(true, std::sync::atomic::Ordering::SeqCst);
    let (mut rt, verdicts, _dir) = reviewing("review-feature", false);
    let (w1, w2) = (zk("project:p1", "W1"), zk("project:p1", "W2"));
    let d = open(&mut rt, &w1);
    assert!(crate::over::work_review(&rt.state, &w2).is_some_and(|c| c.under == [d.id()]), "your reviews list W2 under W1");
    ITEMS_HELD.store(true, std::sync::atomic::Ordering::SeqCst);
    rt.update(|s, _| crate::over::inbox::review(s, &d, feed::review::Verdict::Approve, ""));
    sent(&mut rt);
    assert_eq!(verdicts.lock().unwrap().as_slice(), [("W1".to_string(), "approve".to_string())]);
    let st = &rt.state.ov.inbox;
    assert!(st.reviewed.contains_key(&w1) && st.reviewed.contains_key(&w2), "the item under the feature counts as approved until it is read back");
    assert!(!st.inbox.as_ref().unwrap().decisions.iter().any(|d| d.work_item == "W2"), "and leaves your reviews at once");
    ITEMS_HELD.store(false, std::sync::atomic::Ordering::SeqCst);
}

#[test]
fn a_note_for_a_submit_that_changed_underneath_stays_unsent_with_your_words() {
    if !isolated("review_back::a_note_for_a_submit_that_changed_underneath_stays_unsent_with_your_words") {
        return;
    }
    let (mut rt, verdicts, _dir) = reviewing("review-note-moved", false);
    let w1 = zk("project:p1", "W1");
    let d = open(&mut rt, &w1);
    rt.update(|s, _| {
        crate::over::inbox::ask_changes(s, &d);
        s.ov.inbox.note.as_mut().unwrap().text = rune::TextEdit::new("Please change the wording".to_string());
    });
    let now = std::time::Instant::now();
    let mut again = in_review("W1");
    again["timeline"] = json!([{"at": "2026-11-27T08:50:00Z", "actor": "a", "kind": "state", "state": "in_review"}, {"at": "2026-11-27T08:55:00Z", "actor": "a", "kind": "state", "state": "in_review"}]);
    rt.update(|s, _| {
        s.ov.live.take_ledger("p1", now, Ok(feed::derive::live::Ledger { rows: vec![Arc::new(serde_json::from_value(again).unwrap())], actors: Default::default(), asked: Vec::new(), actors_at: now, steps: Default::default() }));
    });
    rt.frame(DT);
    rt.frame(DT);
    rt.update(|s, _| crate::over::inbox::send_changes(s));
    rt.frame(DT);
    let note = rt.state.ov.inbox.note.as_ref().expect("the dialog stays open");
    assert!(note.gone && note.text.text == "Please change the wording", "your words stay, marked unsent");
    assert!(verdicts.lock().unwrap().is_empty() && rt.state.ov.inbox.acting.is_empty(), "nothing went to the newer submit");
}

#[test]
fn an_item_resubmitted_before_you_press_is_left_undecided_and_said_plainly() {
    if !isolated("review_back::an_item_resubmitted_before_you_press_is_left_undecided_and_said_plainly") {
        return;
    }
    SUBMIT.store(1, std::sync::atomic::Ordering::SeqCst);
    let (mut rt, verdicts, _dir) = reviewing("review-moved-on", false);
    let w1 = zk("project:p1", "W1");
    let seen = open(&mut rt, &w1);
    assert_eq!(seen.submit, Some(1));
    SUBMIT.store(2, std::sync::atomic::Ordering::SeqCst);
    rt.update(|s, _| crate::over::inbox::review(s, &seen, feed::review::Verdict::Approve, ""));
    sent(&mut rt);
    until(&mut rt, |s| crate::over::work_review(s, &w1).is_some_and(|d| d.submit == Some(2)) && s.ov.d.work[&w1].submitted_at() == submitted_at());
    rt.frame(DT);
    let note = feed::review::moved_note("W1 was sent back and submitted again");
    assert!(verdicts.lock().unwrap().is_empty(), "nothing was decided");
    assert_eq!(SENT.lock().unwrap().iter().map(|b| b["submits"].clone()).collect::<Vec<_>>(), [json!({"W1": 1})], "the verdict named the submit you saw and was not sent again");
    let newer = crate::over::work_review(&rt.state, &w1).unwrap();
    assert_eq!(newer.proof_line().as_deref(), Some("1 passed"), "the newer submit's proof is what's listed");
    let texts = shown_texts(&rt);
    assert!(texts.iter().any(|t| t == "Your move") && texts.contains(&note), "the Work page says it changed: {texts:?}");
    assert!(needs_for(&rt.state, &w1), "Now still asks for it");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Home));
    rt.frame(DT);
    rt.frame(DT);
    assert!(shown_texts(&rt).contains(&note), "Now says it changed too: {:?}", shown_texts(&rt));
    rt.update(|s, _| crate::over::inbox::review(s, &newer, feed::review::Verdict::Approve, ""));
    sent(&mut rt);
    rt.frame(DT);
    assert_eq!(verdicts.lock().unwrap().as_slice(), [("W1".to_string(), "approve".to_string())]);
    assert_eq!(SENT.lock().unwrap().last().unwrap()["submits"], json!({"W1": 2}));
    assert!(!needs_for(&rt.state, &w1) && !shown_texts(&rt).contains(&note));
}

#[test]
fn a_note_for_an_item_resubmitted_before_it_lands_keeps_your_words() {
    if !isolated("review_back::a_note_for_an_item_resubmitted_before_it_lands_keeps_your_words") {
        return;
    }
    SUBMIT.store(1, std::sync::atomic::Ordering::SeqCst);
    let (mut rt, verdicts, _dir) = reviewing("review-moved-note", false);
    let w2 = zk("project:p1", "W2");
    let seen = open(&mut rt, &w2);
    rt.update(|s, _| crate::over::inbox::ask_changes(s, &seen));
    rt.update(|s, _| s.ov.inbox.note.as_mut().unwrap().text = rune::TextEdit::new("Please change the wording"));
    SUBMIT.store(2, std::sync::atomic::Ordering::SeqCst);
    rt.update(|s, _| crate::over::inbox::send_changes(s));
    sent(&mut rt);
    until(&mut rt, |s| crate::over::work_review(s, &w2).is_some_and(|d| d.submit == Some(2)) && s.ov.d.work[&w2].submitted_at() == submitted_at());
    rt.frame(DT);
    assert!(verdicts.lock().unwrap().is_empty());
    let said = format!("{} Your note wasn't sent; it's kept for when you ask for changes again.", feed::review::moved_note("W2 was sent back and submitted again"));
    assert!(shown_texts(&rt).contains(&said), "{:?}", shown_texts(&rt));
    let back = rt.state.ov.inbox.note.as_ref().expect("your note comes back so you can copy it");
    assert!(back.gone && back.text.text == "Please change the wording");
    rt.update(|s, _| s.ov.inbox.note = None);
    let newer = crate::over::work_review(&rt.state, &w2).unwrap();
    rt.update(|s, _| crate::over::inbox::ask_changes(s, &newer));
    assert_eq!(rt.state.ov.inbox.note.as_ref().unwrap().text.text, "Please change the wording", "asking again starts from your words");
    rt.update(|s, _| crate::over::inbox::send_changes(s));
    sent(&mut rt);
    assert_eq!(verdicts.lock().unwrap().as_slice(), [("W2".to_string(), "reject".to_string())]);
    let last = SENT.lock().unwrap().last().unwrap().clone();
    assert_eq!((last["submits"].clone(), last["note"].clone()), (json!({"W2": 2}), json!("Please change the wording")));
}

#[test]
fn a_note_for_an_item_that_left_review_while_sending_comes_back_to_copy() {
    if !isolated("review_back::a_note_for_an_item_that_left_review_while_sending_comes_back_to_copy") {
        return;
    }
    SUBMIT.store(1, std::sync::atomic::Ordering::SeqCst);
    let (mut rt, verdicts, _dir) = reviewing("review-moved-gone", false);
    let w2 = zk("project:p1", "W2");
    let seen = open(&mut rt, &w2);
    rt.update(|s, _| crate::over::inbox::ask_changes(s, &seen));
    rt.update(|s, _| s.ov.inbox.note.as_mut().unwrap().text = rune::TextEdit::new("Please change the wording"));
    SUBMIT.store(3, std::sync::atomic::Ordering::SeqCst);
    rt.update(|s, _| crate::over::inbox::send_changes(s));
    let other = crate::over::work_review(&rt.state, &zk("project:p1", "W1")).unwrap();
    rt.update(|s, _| crate::over::inbox::ask_changes(s, &other));
    read_here(&mut rt);
    assert!(!rt.state.ov.inbox.acting.is_empty() && crate::over::work_review(&rt.state, &w2).is_none(), "the item left your reviews while the note was on its way");
    RELEASED.store(true, std::sync::atomic::Ordering::SeqCst);
    sent(&mut rt);
    rt.frame(DT);
    assert!(verdicts.lock().unwrap().is_empty());
    assert_eq!(rt.state.ov.inbox.note.as_ref().map(|n| n.decision.work_item.as_str()), Some("W1"), "the note you're writing stays open");
    for _ in 0..2 {
        read_here(&mut rt);
    }
    rt.update(|s, _| s.ov.inbox.note = None);
    rt.frame(DT);
    let back = rt.state.ov.inbox.note.as_ref().expect("once it closes, your refused note comes back so you can copy it");
    assert!(back.gone && back.decision.work_item == "W2" && back.text.text == "Please change the wording");
}

#[test]
fn an_approval_refused_after_the_item_left_review_says_so_on_its_page() {
    if !isolated("review_back::an_approval_refused_after_the_item_left_review_says_so_on_its_page") {
        return;
    }
    SUBMIT.store(1, std::sync::atomic::Ordering::SeqCst);
    let (mut rt, verdicts, _dir) = reviewing("review-moved-unlisted", false);
    let w2 = zk("project:p1", "W2");
    let seen = open(&mut rt, &w2);
    SUBMIT.store(3, std::sync::atomic::Ordering::SeqCst);
    rt.update(|s, _| crate::over::inbox::review(s, &seen, feed::review::Verdict::Approve, ""));
    read_here(&mut rt);
    assert!(!rt.state.ov.inbox.acting.is_empty() && crate::over::work_review(&rt.state, &w2).is_none(), "the item left your reviews while the approval was on its way");
    RELEASED.store(true, std::sync::atomic::Ordering::SeqCst);
    sent(&mut rt);
    for _ in 0..2 {
        read_here(&mut rt);
    }
    rt.frame(DT);
    assert!(verdicts.lock().unwrap().is_empty());
    let said = feed::review::moved_note("W2 was sent back and submitted again");
    assert!(shown_texts(&rt).contains(&said), "its page says the approval wasn't taken: {:?}", shown_texts(&rt));
    assert!(!needs_for(&rt.state, &w2), "and Now doesn't ask for a review it doesn't list");
}

fn press_key(rt: &mut Runtime<App>, key: &str) {
    rt.frame(DT);
    rt.settle_all();
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
}

#[test]
fn approving_shows_the_new_phase_and_moves_on_to_the_next_review_at_once() {
    if !isolated("review_back::approving_shows_the_new_phase_and_moves_on_to_the_next_review_at_once") {
        return;
    }
    let (mut rt, _verdicts, _dir) = reviewing("review-advance", false);
    let (w1, w2) = (zk("project:p1", "W1"), zk("project:p1", "W2"));
    let d = open(&mut rt, &w1);
    ITEMS_HELD.store(true, std::sync::atomic::Ordering::SeqCst);
    rt.update(|s, _| crate::over::inbox::review(s, &d, feed::review::Verdict::Approve, ""));
    sent(&mut rt);
    rt.frame(DT);
    assert!((rt.state.route() == Some(&agenthail_ui::nav::Route::Work { key: w2.clone() })), "the next review opens");
    assert!(rt.state.ov.notice.as_deref().is_some_and(|n| n.starts_with("Approved")), "{:?}", rt.state.ov.notice);
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: w1.clone() }));
    rt.frame(DT);
    assert_eq!(rt.state.ov.d.work[&w1].state, "in_review", "the item hasn't been read again yet");
    let texts = shown_texts(&rt);
    assert!(texts.iter().any(|t| t == "You approved it."), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Done. Nothing waits on you."), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Ship") && !texts.iter().any(|t| t == "Does this revision do what was agreed?"), "the page shows its new phase: {texts:?}");
    ITEMS_HELD.store(false, std::sync::atomic::Ordering::SeqCst);
    until(&mut rt, |s| s.ov.d.work[&w1].state == "done");
    rt.frame(DT);
    let texts = shown_texts(&rt);
    assert!(texts.iter().any(|t| t == "You approved it.") && texts.iter().any(|t| t == "Done. Nothing waits on you."), "the read back keeps it: {texts:?}");
}

#[test]
fn asking_for_changes_shows_it_back_in_build_and_moves_on() {
    if !isolated("review_back::asking_for_changes_shows_it_back_in_build_and_moves_on") {
        return;
    }
    let (mut rt, _verdicts, _dir) = reviewing("review-changes-advance", false);
    let w2 = zk("project:p1", "W2");
    let d = open(&mut rt, &w2);
    ITEMS_HELD.store(true, std::sync::atomic::Ordering::SeqCst);
    rt.update(|s, _| {
        crate::over::inbox::ask_changes(s, &d);
        s.ov.inbox.note.as_mut().expect("the note opens").text = rune::TextEdit::new("Please change the wording");
        crate::over::inbox::send_changes(s);
    });
    sent(&mut rt);
    rt.frame(DT);
    assert!(rt.state.route() != Some(&agenthail_ui::nav::Route::Work { key: w2.clone() }), "the next thing that needs you opens");
    assert!(rt.state.ov.notice.as_deref().is_some_and(|n| n.starts_with("Asked for changes")), "{:?}", rt.state.ov.notice);
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: w2.clone() }));
    rt.frame(DT);
    let texts = shown_texts(&rt);
    assert!(texts.iter().any(|t| t == "You sent it back with your note."), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Build") && !texts.iter().any(|t| t == "Does this revision do what was agreed?"), "{texts:?}");
    ITEMS_HELD.store(false, std::sync::atomic::Ordering::SeqCst);
}

#[test]
fn approving_a_feature_skips_the_items_it_covered_even_when_they_were_never_read() {
    if !isolated("review_back::approving_a_feature_skips_the_items_it_covered_even_when_they_were_never_read") {
        return;
    }
    let (mut rt, _verdicts, _dir) = reviewing("review-feature-unread", false);
    let (w1, w2, w3) = (zk("project:p1", "W1"), zk("project:p1", "W2"), zk("project:p1", "W3"));
    FEATURE.store(true, std::sync::atomic::Ordering::SeqCst);
    UNREAD_CHILD.store(true, std::sync::atomic::Ordering::SeqCst);
    read_here(&mut rt);
    until(&mut rt, |s| crate::over::work_review(s, &w2).is_none() && crate::over::work_review(s, &w3).is_some());
    let d = open(&mut rt, &w1);
    assert!(!rt.state.ov.d.work.contains_key(&w3), "W3 was never read");
    assert!(crate::over::work_review(&rt.state, &w3).is_some_and(|c| c.under == [d.id()]), "your reviews list W3 under W1");
    let order: Vec<crate::over::Target> = rt.state.ov.needs.iter().map(|n| n.target.clone()).collect();
    let at = order.iter().position(|t| *t == crate::over::Target::Work(w1.clone())).expect("W1 needs you");
    assert!(order.get(at + 1) == Some(&crate::over::Target::Work(w3.clone())), "W3 is the next need after W1: {order:?}");
    rt.update(|s, _| crate::over::inbox::review(s, &d, feed::review::Verdict::Approve, ""));
    sent(&mut rt);
    rt.frame(DT);
    assert!((rt.state.route() == Some(&agenthail_ui::nav::Route::Work { key: w1.clone() })), "the approval covered W3, so nothing else opens");
    assert_eq!(rt.state.ov.notice.as_deref(), Some("Approved. Nothing else needs you."));
}

#[test]
fn approving_a_feature_still_moves_on_to_a_covered_item_submitted_again_since() {
    if !isolated("review_back::approving_a_feature_still_moves_on_to_a_covered_item_submitted_again_since") {
        return;
    }
    FEATURE.store(true, std::sync::atomic::Ordering::SeqCst);
    let (mut rt, _verdicts, _dir) = reviewing("review-feature-again", false);
    let (w1, w2) = (zk("project:p1", "W1"), zk("project:p1", "W2"));
    let d = open(&mut rt, &w1);
    assert!(crate::over::work_review(&rt.state, &w2).is_some_and(|c| c.under == [d.id()]), "your reviews list W2 under W1");
    let mut again = in_review("W2");
    again["timeline"] = json!([{"at": "2026-11-27T08:50:00Z", "actor": "a", "kind": "state", "state": "in_review"}, {"at": "2026-11-27T08:55:00Z", "actor": "a", "kind": "state", "state": "in_review"}]);
    rt.update(|s, _| crate::over::inbox::review(s, &d, feed::review::Verdict::Approve, ""));
    let now = std::time::Instant::now();
    rt.update(|s, _| {
        s.ov.live.take_ledger("p1", now, Ok(feed::derive::live::Ledger { rows: vec![Arc::new(serde_json::from_value(in_review("W1")).unwrap()), Arc::new(serde_json::from_value(again.clone()).unwrap())], actors: Default::default(), asked: Vec::new(), actors_at: now, steps: Default::default() }));
    });
    rt.frame(DT);
    sent(&mut rt);
    rt.frame(DT);
    assert!((rt.state.route() == Some(&agenthail_ui::nav::Route::Work { key: w2.clone() })), "W2 was submitted again after the approval it was covered by, so it opens next: {:?}", rt.state.ov.notice);
}

#[test]
fn deciding_with_nothing_else_waiting_says_so_and_stays() {
    if !isolated("review_back::deciding_with_nothing_else_waiting_says_so_and_stays") {
        return;
    }
    let (mut rt, _verdicts, _dir) = reviewing("review-last", false);
    let w1 = zk("project:p1", "W1");
    open(&mut rt, &w1);
    rt.update(|s, _| {
        s.ov.needs.retain(|n| n.target == crate::over::Target::Work(w1.clone()));
        crate::over::advance(s, &[crate::over::Target::Work(w1.clone())], "Approved".into());
    });
    assert!((rt.state.route() == Some(&agenthail_ui::nav::Route::Work { key: w1.clone() })));
    assert_eq!(rt.state.ov.notice.as_deref(), Some("Approved. Nothing else needs you."));
}

#[test]
fn the_review_card_has_next_waiting_by_click_and_shortcut() {
    if !isolated("review_back::the_review_card_has_next_waiting_by_click_and_shortcut") {
        return;
    }
    let (mut rt, _verdicts, _dir) = reviewing("review-next", false);
    let (w1, w2) = (zk("project:p1", "W1"), zk("project:p1", "W2"));
    open(&mut rt, &w1);
    press_key(&mut rt, "work-next");
    assert!((rt.state.route() == Some(&agenthail_ui::nav::Route::Work { key: w2.clone() })), "Next waiting opens the next review");
    rt.key(rune::KeyEvent { key: rune::Key::Command('j'), mods: rune::Mods { cmd: true, ..rune::Mods::default() } });
    rt.frame(DT);
    assert!(matches!(rt.state.route(), Some(agenthail_ui::nav::Route::Work { key }) if key.id != "W2"), "and so does its shortcut");
}

fn render(rt: &mut Runtime<App>, path: &std::path::Path) {
    let gpu = rune::render::Gpu::headless();
    let mut renderer = rune::render::Renderer::new(&gpu.device, rune::render::OFFSCREEN_FORMAT);
    let target = rune::render::Offscreen::new(&gpu.device, 1440, 900);
    rt.frame(DT);
    rt.settle_all();
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, rt);
    rune::render::write_png(path, 1440, 900, &target.read(&gpu.device)).unwrap();
}

#[test]
fn shot() {
    let Some(out) = std::env::var_os("AGENTHAIL_SHOT_DIR") else { return };
    if !isolated("review_back::shot") {
        return;
    }
    let out = std::path::PathBuf::from(out);
    let (mut rt, _verdicts, _dir) = reviewing("review-shot", false);
    let w1 = zk("project:p1", "W1");
    let d = open(&mut rt, &w1);
    render(&mut rt, &out.join("1-review-card.png"));
    ITEMS_HELD.store(true, std::sync::atomic::Ordering::SeqCst);
    rt.update(|s, _| crate::over::inbox::review(s, &d, feed::review::Verdict::Approve, ""));
    sent(&mut rt);
    render(&mut rt, &out.join("2-after-approve.png"));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: w1.clone() }));
    render(&mut rt, &out.join("3-approved-item-before-reread.png"));
    ITEMS_HELD.store(false, std::sync::atomic::Ordering::SeqCst);
}
