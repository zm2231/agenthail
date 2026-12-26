use super::rows_memo_lines::{people, settle};
use super::*;

pub(super) fn asking(dir: &Dir) -> Runtime<App> {
    let mut sessions = people();
    sessions[2] = session("c", 2, json!({"name": "Charlie three", "attention": {"kind": "ask", "reason": "Which branch should this land on?"}, "ask": {"askedAt": "2026-11-27T08:57:00Z"}}));
    let mut raw: Recorded = serde_json::from_value(json!({"updatedAt": "2026-11-27T10:00:00Z", "hostEpoch": EPOCH, "catalogSeq": 1, "projects": [{"id": "p1", "displayName": "Alpha", "lastActive": "2026-11-27T10:00:00Z"}]})).unwrap();
    raw.sessions = sessions;
    let mut app = crate::empty(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    app.now = app.ov.d.now;
    app.fixtures = Some(Fixtures { dir: dir.path(), streams: HashMap::new(), speed: 1.0 });
    app.status = "fixtures".into();
    runtime(app, (1440.0, 900.0))
}

fn next_need(rt: &mut Runtime<App>) {
    let button = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.ends_with("need you") || t.ends_with("needs you"))).expect("the toolbar offers what needs you");
    let (x, y) = (button.rect[0] + button.rect[2] / 2.0, button.rect[1] + button.rect[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn says(rt: &Runtime<App>, words: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(words)))
}

#[test]
fn a_needs_row_for_the_open_session_shows_what_it_wants() {
    if !isolated("open_need::a_needs_row_for_the_open_session_shows_what_it_wants") {
        return;
    }
    let dir = Dir::new("open-need");
    let mut rt = asking(&dir);
    assert_eq!(rt.state.ov.needs.iter().map(|n| n.target.clone()).collect::<Vec<_>>(), [crate::over::Target::Session("c".into())]);
    rt.update(|s, _| {
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("c"));
        s.chat_mut().composer.focused = false;
    });
    settle(&mut rt);
    assert!(!says(&rt, "is already open"));
    next_need(&mut rt);
    assert!(rt.state.selected().is_some() && rt.state.selected() == Some("c"), "it stays on the chat");
    assert!(rt.state.chat().composer.focused, "the reply box takes the keyboard");
    assert!(says(&rt, "Charlie three is already open. Wants your answer: Which branch should this land on?"), "it says what the chat wants");
}

#[test]
fn a_needs_row_for_another_session_opens_it() {
    if !isolated("open_need::a_needs_row_for_another_session_opens_it") {
        return;
    }
    let dir = Dir::new("open-other-need");
    let mut rt = asking(&dir);
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("a")));
    settle(&mut rt);
    next_need(&mut rt);
    assert_eq!(rt.state.selected(), Some("c"));
    assert!(!says(&rt, "is already open"));
}

type Actions = std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>;

fn decisions_api(dismissed: std::sync::Arc<std::sync::atomic::AtomicBool>, failing: std::sync::Arc<std::sync::atomic::AtomicBool>) -> String {
    recording_api(dismissed, failing, Actions::default())
}

fn recording_api(dismissed: std::sync::Arc<std::sync::atomic::AtomicBool>, failing: std::sync::Arc<std::sync::atomic::AtomicBool>, actions: Actions) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (dismissed, failing, actions) = (dismissed.clone(), failing.clone(), actions.clone());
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
            let listed = if dismissed.load(std::sync::atomic::Ordering::SeqCst) {
                json!([])
            } else {
                json!([{"key": "stopped:a", "group": "stopped", "sessionId": "a", "projectId": "p1", "kind": "stopped", "reason": "Stopped after an error", "since": "2026-11-27T08:50:00Z"}])
            };
            let (status, body) = match path.as_str() {
                "/api/v1/decisions" if failing.load(std::sync::atomic::Ordering::SeqCst) => (500, json!({"error": {"code": "internal", "message": "busy"}})),
                "/api/v1/decisions" => (200, json!({"decisions": listed, "leadHandling": []})),
                "/api/v1/actions" => {
                    actions.lock().unwrap().push(serde_json::from_slice(&sent).unwrap_or_default());
                    dismissed.store(true, std::sync::atomic::Ordering::SeqCst);
                    (200, json!({"ok": true}))
                }
                "/api/v1/hosts" => (200, json!({"host": {"id": "h1", "name": "here"}, "hosts": []})),
                _ => (404, json!({"error": {"code": "unknown_route", "message": "no"}})),
            };
            let body = body.to_string();
            let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    base
}

#[test]
fn needs_you_follows_the_inbox_once_it_is_read() {
    if !isolated("open_need::needs_you_follows_the_inbox_once_it_is_read") {
        return;
    }
    let dir = Dir::new("need-inbox");
    let quiet = session("quiet", 1, json!({"attention": {"kind": "ask", "reason": "Answered on another screen"}}));
    let raw = recorded(1, vec![session("a", 0, json!({})), quiet]);
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let targets = |s: &App| s.ov.needs.iter().map(|n| n.target.clone()).collect::<Vec<_>>();
    assert_eq!(targets(&rt.state), [crate::over::Target::Session("quiet".into())], "before the inbox is read, the chat's own signals decide");
    let base = decisions_api(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)), std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::inbox::refresh(s.hosts.client().unwrap(), &s.ov.inbox);
    });
    until(&mut rt, |s| s.ov.inbox.inbox.is_some());
    until(&mut rt, |s| targets(s) == [crate::over::Target::Session("a".into())]);
    let n = &rt.state.ov.needs[0];
    assert_eq!((n.kind, n.title.as_str()), (crate::over::NeedKind::Stopped, "Stopped after an error"));
    let d = rt.state.ov.inbox.inbox.as_ref().unwrap().decisions[0].clone();
    rt.update(|s, _| crate::over::inbox::not_now(s, &d));
    until(&mut rt, |s| s.ov.inbox.acting.is_empty() && s.ov.needs.is_empty());
    for _ in 0..20 {
        rt.frame(DT);
    }
    assert!(rt.state.ov.needs.is_empty(), "Not now takes it off Needs you and it stays off");
}

#[test]
fn needs_you_follows_this_computers_inbox_once_it_has_been_read() {
    if !isolated("open_need::needs_you_follows_this_computers_inbox_once_it_has_been_read") {
        return;
    }
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = Dir::new("need-unread");
    let quiet = session("quiet", 1, json!({"attention": {"kind": "ask", "reason": "Answered on another screen"}}));
    let raw = recorded(1, vec![quiet]);
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let (dismissed, failing) = (std::sync::Arc::new(AtomicBool::new(true)), std::sync::Arc::new(AtomicBool::new(true)));
    let base = decisions_api(dismissed, failing.clone());
    let read = |rt: &mut Runtime<App>| {
        read_here(rt);
        settle(rt);
    };
    rt.update(|s, _| s.hosts.connected(feed::catalog::Client::new(&base, "t")));
    read(&mut rt);
    assert_eq!(rt.state.ov.needs.len(), 1, "an unread inbox leaves the chat's own ask");
    failing.store(false, Ordering::SeqCst);
    read(&mut rt);
    assert!(rt.state.ov.needs.is_empty(), "a read inbox with nothing for it takes it off");
    failing.store(true, Ordering::SeqCst);
    read(&mut rt);
    assert!(rt.state.ov.needs.is_empty(), "and a failed read keeps what the daemon last said rather than the chat's own signal");
}

#[test]
fn home_answers_a_form_in_its_decision_card_and_shows_it_once() {
    if !isolated("open_need::home_answers_a_form_in_its_decision_card_and_shows_it_once") {
        return;
    }
    let dir = Dir::new("need-form");
    let mut rt = asking(&dir);
    let waiting: feed::decisions::Decision = serde_json::from_value(json!({"group": "waiting", "sessionId": "c", "kind": "request", "reason": "Answer in Agenthail", "since": "2026-11-27T08:57:00Z", "answerable": true, "requests": [{"id": "ask-1", "kind": "input", "elicitation": {"server": "deploy", "message": "Where should this deploy?", "mode": "form", "fields": [{"name": "env", "title": "Environment", "type": "string", "required": true, "options": [{"value": "staging", "label": "Staging"}, {"value": "prod", "label": "Production"}]}]}, "prompt": "Where should this deploy?", "actions": [{"id": "deny", "title": "Decline"}]}]})).unwrap();
    let id = waiting.id();
    rt.update(|s, _| {
        s.ov.inbox.inbox = Some(feed::decisions::Inbox { decisions: vec![waiting], ..Default::default() });
        crate::over::nav::go(s, agenthail_ui::nav::Route::home());
    });
    settle(&mut rt);
    assert_eq!(rt.state.ov.needs.iter().map(|n| n.target.clone()).collect::<Vec<_>>(), [crate::over::Target::Session("c".into())]);
    let cards = rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref() == Some(format!("ask-card-{id}").as_str())).count();
    assert_eq!(cards, 1, "the need and its decision show as one card");
    assert!(rt.find("field-env-prod").is_some() && rt.find("input-submit").is_some(), "with its fields and Submit, answerable in place");
    assert!(says(&rt, "Your move"), "under Your move");
}

#[test]
fn a_reply_to_a_session_in_needs_you_takes_it_off_without_waiting_for_the_next_paced_read() {
    if !isolated("open_need::a_reply_to_a_session_in_needs_you_takes_it_off_without_waiting_for_the_next_paced_read") {
        return;
    }
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = Dir::new("need-reply");
    let raw = recorded(1, vec![session("a", 0, json!({}))]);
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let dismissed = Arc::new(AtomicBool::new(false));
    let base = decisions_api(dismissed.clone(), Arc::new(AtomicBool::new(false)));
    rt.update(|s, _| {
        let client = feed::catalog::Client::new(&base, "t");
        crate::over::inbox::start(&mut s.ov.inbox, &client);
        s.hosts.connected(client);
    });
    until(&mut rt, |s| s.ov.needs.len() == 1);
    let pending = crate::fresh(&rt.state, "a", "Call it Aurora".into(), Vec::new());
    send(&rt, Bg::Sent("a".into(), pending, false, Ok((feed::composer::Delivered::Sent, json!({})))));
    rt.frame(DT);
    let asked = std::time::Instant::now();
    until(&mut rt, |s| s.ov.inbox.read_here.is_some_and(|at| at >= asked));
    assert_eq!(rt.state.ov.needs.len(), 1, "the read the reply asked for came before the daemon cleared it");
    dismissed.store(true, Ordering::SeqCst);
    let due = paced(&rt);
    until(&mut rt, |s| s.ov.needs.is_empty());
    assert!(cleared_by(&rt) < due, "it leaves Needs you on a read that started before the next paced read, with no change event");
    dismissed.store(false, Ordering::SeqCst);
    let last = rt.state.ov.inbox.read_here;
    let due = paced(&rt);
    rt.update(|s, _| crate::over::inbox::changed(s));
    let quiet = std::time::Instant::now();
    while quiet.elapsed() < std::time::Duration::from_secs(1) {
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
        let read = rt.state.ov.inbox.read_here;
        assert!(read == last || read.is_some_and(|at| at >= due), "once it has settled, later changes wait for the paced read again");
        assert!(read != last || rt.state.ov.needs.is_empty(), "with no read since, it stays off Needs you");
    }
}

fn waiting_on_the_person(name: &str) -> (Runtime<App>, Actions) {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    let dir = Dir::new(name);
    let raw = recorded(1, vec![session("a", 0, json!({}))]);
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let actions = Actions::default();
    let base = recording_api(Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)), actions.clone());
    rt.update(|s, _| {
        let client = feed::catalog::Client::new(&base, "t");
        crate::over::inbox::start(&mut s.ov.inbox, &client);
        s.hosts.connected(client);
    });
    until(&mut rt, |s| s.ov.needs.len() == 1);
    (rt, actions)
}

fn paced(rt: &Runtime<App>) -> std::time::Instant {
    cleared_by(rt) + feed::watch::DECISIONS_GAP - feed::watch::ACTED_GAP
}

fn cleared_by(rt: &Runtime<App>) -> std::time::Instant {
    rt.state.ov.inbox.read_here.expect("this computer's decisions were read")
}

#[test]
fn a_reply_from_a_notification_takes_the_session_off_needs_you_without_waiting_for_the_next_paced_read() {
    if !isolated("open_need::a_reply_from_a_notification_takes_the_session_off_needs_you_without_waiting_for_the_next_paced_read") {
        return;
    }
    let (mut rt, actions) = waiting_on_the_person("need-notify-reply");
    let due = paced(&rt);
    rt.update(|s, tx| crate::notify::act(s, feed::notify::Route::Reply { session: "a".into(), text: "Call it Aurora".into() }, std::time::Instant::now(), tx));
    until(&mut rt, |s| s.ov.needs.is_empty());
    let sent = actions.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!((&sent[0]["action"], &sent[0]["sessionId"], &sent[0]["message"]), (&json!("send"), &json!("a"), &json!("Call it Aurora")), "the reply went to the chat with its words: {}", sent[0]);
    assert!(cleared_by(&rt) < due, "it left Needs you without a read that started at the next paced read");
}

#[test]
fn an_answer_from_a_notification_takes_the_session_off_needs_you_without_waiting_for_the_next_paced_read() {
    if !isolated("open_need::an_answer_from_a_notification_takes_the_session_off_needs_you_without_waiting_for_the_next_paced_read") {
        return;
    }
    let (mut rt, actions) = waiting_on_the_person("need-notify-answer");
    let due = paced(&rt);
    rt.update(|s, tx| crate::notify::act(s, feed::notify::Route::Answer { session: "a".into(), request: "r1".into(), choice: "allow".into(), text: None }, std::time::Instant::now(), tx));
    until(&mut rt, |s| s.ov.needs.is_empty());
    let sent = actions.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!((&sent[0]["action"], &sent[0]["sessionId"], &sent[0]["requestId"]), (&json!("respond"), &json!("a"), &json!("r1")), "the answer went to the chat's request: {}", sent[0]);
    assert_eq!(sent[0]["decision"], json!({"choices": ["allow"], "answers": {}}), "with the chosen option and nothing else");
    assert!(cleared_by(&rt) < due, "it left Needs you without a read that started at the next paced read");
}

#[test]
fn home_lists_each_decision_once_with_the_computers_notes() {
    if !isolated("open_need::home_lists_each_decision_once_with_the_computers_notes") {
        return;
    }
    let dir = Dir::new("need-once");
    let mut rt = asking(&dir);
    let decision = |v: serde_json::Value| -> feed::decisions::Decision { serde_json::from_value(v).unwrap() };
    let charlie = decision(json!({"group": "waiting", "sessionId": "c", "kind": "turn", "reason": "Which branch should this land on?", "since": "2026-11-27T08:57:00Z"}));
    let alice = decision(json!({"group": "stopped", "sessionId": "a", "projectId": "p1", "kind": "stopped", "reason": "Stopped after an error", "since": "2026-11-27T08:50:00Z"}));
    let loose = decision(json!({"group": "waiting", "kind": "turn", "reason": "A computer wants to pair", "since": "2026-11-27T08:40:00Z"}));
    let ids = [charlie.id(), alice.id(), loose.id()];
    rt.update(|s, _| {
        s.ov.inbox.inbox = Some(feed::decisions::Inbox { decisions: vec![charlie, alice, loose], read: vec![String::new()], decided: vec![String::new()], ..Default::default() });
        crate::over::nav::go(s, agenthail_ui::nav::Route::home());
    });
    crate::rebuild(&mut rt.state);
    settle(&mut rt);
    assert_eq!(rt.state.ov.needs.len(), 2, "one need for each session that asks");
    let cards = |rt: &Runtime<App>, id: &str| rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref() == Some(format!("ask-card-{id}").as_str())).count();
    for id in &ids {
        assert_eq!(cards(&rt, id), 1, "{id} shows once, a need's decision and one no need covers alike");
    }
    rt.update(|s, _| {
        let inbox = s.ov.inbox.inbox.as_mut().unwrap();
        inbox.decisions.retain(|d| d.session_id == "c");
        inbox.decisions[0].request_error = "Its open requests couldn't be read".into();
        inbox.notes = vec!["The computer forge didn't answer.".into(), LONG_NOTE.into()];
    });
    crate::rebuild(&mut rt.state);
    settle(&mut rt);
    let els = rt.elements();
    let page = els.iter().find(|e| !e.exiting && e.key.as_deref() == Some("home-your-move")).expect("Your move").rect;
    let note = els.iter().find(|e| !e.exiting && e.text.as_deref() == Some(LONG_NOTE)).expect("the long note").rect;
    assert!(note[0] + note[2] <= page[0] + page[2] + 0.5, "a long computer note ends inside Your move: {note:?} vs {page:?}");
    assert!(says(&rt, "The computer forge didn't answer."));
    let charlie = rt.state.ov.inbox.inbox.as_ref().unwrap().decisions[0].clone();
    rt.update(|s, _| { s.ov.inbox.notes.insert(charlie.id(), (charlie.hold_key(), "Not now didn't go through".into())); });
    settle(&mut rt);
    assert!(says(&rt, "Its open requests couldn't be read") && says(&rt, "Not now didn't go through"), "a failed action's note and the decision's own error both show");
}

#[test]
fn a_need_acts_on_the_decision_it_shows_and_names_what_a_group_covers() {
    if !isolated("open_need::a_need_acts_on_the_decision_it_shows_and_names_what_a_group_covers") {
        return;
    }
    let dir = Dir::new("need-shows-acts");
    let mut rt = asking(&dir);
    let decision = |v: serde_json::Value| -> feed::decisions::Decision { serde_json::from_value(v).unwrap() };
    let mut parked = decision(json!({"group": "holding", "kind": "parked", "sessionId": "c", "projectId": "p1", "workItem": "W5", "workTitle": "Rotate the password", "reason": "Parked until you say", "since": "2026-11-27T08:40:00Z"}));
    parked.covers = vec![decision(json!({"group": "holding", "kind": "parked", "sessionId": "c", "workItem": "W6", "workTitle": "Renew the certificate"}))];
    let ask = decision(json!({"group": "waiting", "sessionId": "c", "kind": "request", "reason": "Where should this deploy?", "since": "2026-11-27T08:57:00Z", "answerable": true, "requests": [{"id": "ask-1", "kind": "input", "prompt": "Where should this deploy?", "actions": [{"id": "deny", "title": "Decline"}]}]}));
    let ids = [parked.id(), ask.id()];
    rt.update(|s, _| {
        s.ov.inbox.inbox = Some(feed::decisions::Inbox { decisions: vec![parked, ask], read: vec![String::new()], decided: vec![String::new()], ..Default::default() });
        crate::over::nav::go(s, agenthail_ui::nav::Route::home());
    });
    crate::rebuild(&mut rt.state);
    settle(&mut rt);
    let n = rt.state.ov.needs.first().cloned().expect("a need for c");
    assert_eq!(crate::over::need_acts::backing(&rt.state, &n).map(|d| d.id()), Some(ids[0].clone()), "the need acts on the decision it was built from");
    let cards = |rt: &Runtime<App>, id: &str| rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref() == Some(format!("ask-card-{id}").as_str())).count();
    assert_eq!((cards(&rt, &ids[0]), cards(&rt, &ids[1])), (1, 1), "the parked item and the ask each show once, in their own cards");
    assert!(says(&rt, "Covers 1 items"), "the card says how many items Not now would set aside");
    assert!(says(&rt, "W6 · Renew the certificate"), "and names them");
    let mut later = decision(json!({"group": "holding", "kind": "parked", "sessionId": "c", "projectId": "p1", "workItem": "p1-W7", "workTitle": "Move the backups", "reason": "Parked until you say", "since": "2026-11-27T08:45:00Z"}));
    later.covers = vec![decision(json!({"group": "holding", "kind": "parked", "sessionId": "c", "workItem": "p1-W8", "workTitle": "Prune old logs"}))];
    rt.update(|s, _| {
        s.ov.inbox.inbox.as_mut().unwrap().decisions.push(later);
        s.ov.open_lanes.insert("home/your-move".into());
    });
    crate::rebuild(&mut rt.state);
    settle(&mut rt);
    assert!(says(&rt, "Move the backups") && says(&rt, "W8 · Prune old logs") && !says(&rt, "p1-W8") && !says(&rt, "p1-W7"), "a leftover decision names its items the way the app does, never by their full ids");
}

const LONG_NOTE: &str = "The computer buildbox-in-the-closet didn't answer the last three reads, so its decisions may be missing from this list until it is back on the network and reachable again.";
