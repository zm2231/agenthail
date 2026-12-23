use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::rows_memo_lines::settle;
use super::*;

type Actions = Arc<Mutex<Vec<serde_json::Value>>>;

fn ask() -> serde_json::Value {
    json!({"id": "ask-1", "kind": "ask", "title": "Rubio first?", "questions": [{"question": "Which story goes first?", "options": [{"id": "o0", "label": "Rubio"}, {"id": "o1", "label": "Someone else"}], "suggested": 0}], "actions": [{"id": "o0", "title": "Rubio"}, {"id": "o1", "title": "Someone else"}]})
}

fn daemon(answered: Arc<AtomicBool>, actions: Actions) -> String {
    daemon_with(ask(), answered, actions)
}

fn daemon_with(request: serde_json::Value, answered: Arc<AtomicBool>, actions: Actions) -> String {
    daemon_listing(request, None, answered, actions)
}

fn daemon_listing(request: serde_json::Value, decisions: Option<serde_json::Value>, answered: Arc<AtomicBool>, actions: Actions) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (request, decisions) = (request.clone(), decisions.clone());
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
            let open = !answered.load(Ordering::SeqCst);
            let (status, body) = match path.split('?').next().unwrap_or_default() {
                "/api/v1/requests" if (path.contains("sessionId=lead") || path.contains("s9")) && open && !request.is_null() => (200, json!({"requests": [request]})),
                "/api/v1/requests" => (200, json!({"requests": []})),
                "/api/v1/decisions" if decisions.is_some() => (200, json!({"decisions": if open { decisions.unwrap() } else { json!([]) }, "leadHandling": []})),
                "/api/v1/actions" => {
                    actions.lock().unwrap().push(serde_json::from_slice(&sent).unwrap_or_default());
                    answered.store(true, Ordering::SeqCst);
                    (200, json!({"ok": true}))
                }
                _ => (404, json!({"error": {"code": "unknown_route", "message": "no"}})),
            };
            let body = body.to_string();
            let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    base
}

fn press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn open_decisions(rt: &mut Runtime<App>) {
    press(rt, "question-line");
    calm(rt);
}

fn next_need(rt: &mut Runtime<App>) {
    let button = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.ends_with("need you") || t.ends_with("needs you"))).expect("the toolbar offers what needs you");
    let (x, y) = (button.rect[0] + button.rect[2] / 2.0, button.rect[1] + button.rect[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn shown(rt: &Runtime<App>, key: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some(key))
}

fn says(rt: &Runtime<App>, words: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.text.as_deref() == Some(words))
}

#[test]
fn the_leads_open_ask_is_answered_from_the_project_lead_chat() {
    if !isolated("lead_ask::the_leads_open_ask_is_answered_from_the_project_lead_chat") {
        return;
    }
    let dir = Dir::new("lead-ask");
    let lead = session("lead", 0, json!({"attention": {"kind": "ask", "reason": "Rubio first?"}, "ask": {"id": "ask-1", "routedTo": "person", "askedAt": "2026-11-27T08:58:00Z"}, "turnState": {"state": "waiting_person", "source": "facts"}}));
    let mut raw = recorded(1, vec![session("other", 1, json!({})), lead]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let (answered, actions) = (Arc::new(AtomicBool::new(false)), Actions::default());
    let base = daemon(answered.clone(), actions.clone());
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("other"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("lead"));
    });
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| !r.is_empty()));
    settle(&mut rt);
    open_decisions(&mut rt);
    assert!(shown(&rt, "waiting-card"), "the lead's question shows in the Decisions tab");
    assert!(says(&rt, "Rubio"), "with its options");

    press(&mut rt, "pick-o0");
    press(&mut rt, "pick-submit");
    until(&mut rt, |s| s.answering.is_none() && s.requests.get("lead").is_some_and(|r| r.is_empty()));
    settle(&mut rt);
    let sent = actions.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "one answer goes out: {sent:?}");
    assert_eq!((sent[0]["sessionId"].as_str(), sent[0]["requestId"].as_str()), (Some("lead"), Some("ask-1")), "to the lead: {sent:?}");
    assert!(!says(&rt, "Rubio"), "the question leaves the lead chat once answered");
    assert_eq!(rt.state.status_line.get("lead").map(String::as_str), Some("Answered"));
    let next: feed::catalog::OpenRequest = serde_json::from_value(json!({"id": "ask-2", "kind": "ask", "questions": [{"question": "Which governor?", "options": [{"id": "o0", "label": "Newsom"}]}]})).unwrap();
    rt.update(|s, _| {
        s.status_line.insert("lead".into(), "Not answered: the daemon refused it".into());
        s.answer_status.insert("ask-1".into(), "Not answered: the daemon refused it".into());
        s.settled.remove("ask-1");
    });
    let same: feed::catalog::OpenRequest = serde_json::from_value(ask()).unwrap();
    send(&rt, Bg::Requests("lead".into(), vec![same.clone()], std::time::Instant::now()));
    rt.frame(DT);
    assert_eq!(rt.state.status_line.get("lead").map(String::as_str), Some("Not answered: the daemon refused it"), "a failed answer's reason stays while its question is still open");
    send(&rt, Bg::Requests("lead".into(), vec![same, next], std::time::Instant::now()));
    rt.frame(DT);
    assert_eq!(rt.state.status_line.get("lead"), None, "a new question clears the last answer's note");
}

#[test]
fn the_lead_chat_catches_up_on_asks_raised_and_closed_while_disconnected() {
    if !isolated("lead_ask::the_lead_chat_catches_up_on_asks_raised_and_closed_while_disconnected") {
        return;
    }
    let dir = Dir::new("lead-ask-reopen");
    let lead = || session("lead", 0, json!({"attention": {"kind": "ask", "reason": "Rubio first?"}, "turnState": {"state": "waiting_person", "source": "facts"}}));
    let mut raw = recorded(1, vec![session("other", 1, json!({})), lead()]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let answered = Arc::new(AtomicBool::new(true));
    let base = daemon(answered.clone(), Actions::default());
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("other"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("lead"));
    });
    until(&mut rt, |s| s.requests.contains_key("lead"));
    settle(&mut rt);
    assert!(!shown(&rt, "waiting-card") || !says(&rt, "Rubio"), "no question before the lead asks");
    answered.store(false, Ordering::SeqCst);
    send(&rt, Bg::Reopened);
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| !r.is_empty()));
    settle(&mut rt);
    open_decisions(&mut rt);
    assert!(says(&rt, "Rubio"), "a question raised while the link was down shows once it is back");
    answered.store(true, Ordering::SeqCst);
    send(&rt, snapshot(2, vec![session("other", 1, json!({})), lead()], None));
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| r.is_empty()));
    settle(&mut rt);
    assert!(!says(&rt, "Rubio"), "and one closed elsewhere leaves with the next full read");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::project("p1")));
    settle(&mut rt);
    answered.store(false, Ordering::SeqCst);
    send(&rt, snapshot(3, vec![session("other", 1, json!({})), lead()], None));
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| !r.is_empty()));
    rt.update(|s, _| assert!(crate::over::nav::back(s)));
    settle(&mut rt);
    assert!(says(&rt, "Rubio"), "one raised while the Overview was showing is there on coming back to the lead chat");
}

#[test]
fn something_else_answers_the_leads_ask_in_its_own_words() {
    if !isolated("lead_ask::something_else_answers_the_leads_ask_in_its_own_words") {
        return;
    }
    let dir = Dir::new("lead-ask-words");
    let lead = session("lead", 0, json!({"attention": {"kind": "ask", "reason": "Rubio first?"}, "turnState": {"state": "waiting_person", "source": "facts"}}));
    let mut raw = recorded(1, vec![session("other", 1, json!({})), lead]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let actions = Actions::default();
    let base = daemon(Arc::new(AtomicBool::new(false)), actions.clone());
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("lead"));
    });
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| !r.is_empty()));
    settle(&mut rt);
    open_decisions(&mut rt);
    press(&mut rt, "waiting-reply");
    assert!(!rt.state.composer.focused, "the reply box below gives up the keyboard");
    rt.paste("Start with the governor instead");
    settle(&mut rt);
    assert!(rt.state.composer.text.is_empty(), "the words go into the question, not a message: {:?}", rt.state.composer.text);
    press(&mut rt, "pick-submit");
    until(&mut rt, |s| s.answering.is_none() && s.requests.get("lead").is_some_and(|r| r.is_empty()));
    let sent = actions.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "one answer goes out: {sent:?}");
    assert_eq!((sent[0]["sessionId"].as_str(), sent[0]["requestId"].as_str()), (Some("lead"), Some("ask-1")), "{sent:?}");
    assert!(sent[0].to_string().contains("Start with the governor instead"), "with the words: {sent:?}");
}

#[test]
fn its_waiting_row_takes_an_answer_to_the_leads_ask() {
    if !isolated("lead_ask::its_waiting_row_takes_an_answer_to_the_leads_ask") {
        return;
    }
    let dir = Dir::new("lead-ask-row");
    let lead = session("lead", 0, json!({"attention": {"kind": "ask", "reason": "Rubio first?"}, "turnState": {"state": "waiting_person", "source": "facts"}}));
    let mut raw = recorded(1, vec![session("other", 1, json!({})), lead]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let actions = Actions::default();
    let base = daemon(Arc::new(AtomicBool::new(false)), actions.clone());
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("lead"));
    });
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| !r.is_empty()));
    settle(&mut rt);
    next_need(&mut rt);
    assert_eq!(rt.state.selected(), Some("lead"), "the lead chat stays");
    assert!(!rt.state.composer.focused, "the question takes the keyboard, not the message box");
    rt.paste("Start with the governor instead");
    settle(&mut rt);
    assert!(rt.state.composer.text.is_empty(), "the words go into the question, not a message: {:?}", rt.state.composer.text);
    press(&mut rt, "pick-submit");
    until(&mut rt, |s| s.answering.is_none() && s.requests.get("lead").is_some_and(|r| r.is_empty()));
    let sent = actions.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "one answer goes out: {sent:?}");
    assert_eq!((sent[0]["sessionId"].as_str(), sent[0]["requestId"].as_str()), (Some("lead"), Some("ask-1")), "{sent:?}");
    assert!(sent[0].to_string().contains("Start with the governor instead"), "with the words: {sent:?}");
}

#[test]
fn its_waiting_row_opens_the_reply_box_of_an_approval() {
    if !isolated("lead_ask::its_waiting_row_opens_the_reply_box_of_an_approval") {
        return;
    }
    let dir = Dir::new("lead-ask-approval");
    let lead = session("lead", 0, json!({"attention": {"kind": "request", "reason": "Run the migration"}, "waitingOn": {"kind": "approval", "id": "ask-1"}}));
    let mut raw = recorded(1, vec![session("other", 1, json!({})), lead]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let approval = json!({"id": "ask-1", "kind": "approval", "tool": "Bash", "title": "Run the migration", "actions": [{"id": "allow", "title": "Allow"}, {"id": "deny", "title": "Deny"}, {"id": "reply", "title": "Reply…"}]});
    let listed: feed::decisions::Decision = serde_json::from_value(json!({"group": "waiting", "key": "request:lead", "sessionId": "lead", "projectId": "p1", "kind": "request", "reason": "Run the migration", "since": "2026-11-27T08:57:00Z", "answerable": true, "requests": [approval.clone()]})).unwrap();
    let base = daemon_with(approval, Arc::new(AtomicBool::new(false)), Actions::default());
    rt.update(move |s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        decided(s);
        s.ov.inbox.inbox.as_mut().unwrap().decisions = vec![listed];
        crate::rebuild(s);
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("lead"));
    });
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| !r.is_empty()));
    settle(&mut rt);
    assert!(!shown(&rt, "other-ask-1|reply"), "the reply box starts closed");
    next_need(&mut rt);
    assert!(!rt.state.composer.focused, "the message box gives up the keyboard");
    assert!(shown(&rt, "other-ask-1|reply"), "the approval's reply box opens to take it");
}

fn grant() -> serde_json::Value {
    json!({"id": "ask-g1", "kind": "ask", "title": "Approve Claude account pool", "optionsOnly": true, "questions": [{"question": "Approve Claude account pool? It asks to send to any session.", "options": [{"id": "approve", "label": "Approve"}, {"id": "decline", "label": "Decline"}], "suggested": 1}], "actions": [{"id": "approve", "title": "Approve"}, {"id": "decline", "title": "Decline"}]})
}

#[test]
fn a_workers_ask_is_answered_from_the_lead_chat_without_opening_the_worker() {
    if !isolated("lead_ask::a_workers_ask_is_answered_from_the_lead_chat_without_opening_the_worker") {
        return;
    }
    let dir = Dir::new("lead-ask-worker");
    let worker = session("w", 2, json!({"status": "offline", "ended": true, "display": {"kind": "offline", "label": "Offline"}, "attention": {"kind": "ask", "reason": "Approve Claude account pool"}, "ask": {"id": "ask-g1", "origin": "extension-grant", "routedTo": "person", "askedAt": "2026-11-27T08:58:00Z"}}));
    let mut raw = recorded(1, vec![session("other", 1, json!({})), session("lead", 0, json!({})), worker]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let listed = json!([{"group": "waiting", "key": "ask:ask-g1", "sessionId": "w", "projectId": "p1", "kind": "ask", "reason": "Approve Claude account pool", "since": "2026-11-27T08:58:00Z", "answerable": true, "requests": [grant()]}]);
    let decision: feed::decisions::Decision = serde_json::from_value(listed[0].clone()).unwrap();
    let (answered, actions) = (Arc::new(AtomicBool::new(false)), Actions::default());
    let base = daemon_listing(grant(), Some(listed), answered, actions.clone());
    rt.update(move |s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        decided(s);
        s.ov.inbox.inbox.as_mut().unwrap().decisions = vec![decision];
        crate::rebuild(s);
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("other"));
    });
    settle(&mut rt);
    let tabs = |s: &App| s.nav.tabs().len();
    let before = tabs(&rt.state);
    let card = format!("ask-card-{}", rt.state.ov.inbox.inbox.as_ref().unwrap().decisions[0].id());
    next_need(&mut rt);
    assert_eq!(rt.state.selected(), Some("lead"), "the row opens the lead chat");
    assert!(shown(&rt, &card), "with the worker's ask as a card");
    assert!(says(&rt, "Approve") && says(&rt, "Decline"), "offering its choices");
    assert_eq!(tabs(&rt.state), before, "the worker's chat isn't opened and no tab opens or closes");

    press(&mut rt, "pick-approve");
    press(&mut rt, "pick-submit");
    until(&mut rt, |_| !actions.lock().unwrap().is_empty());
    let sent = actions.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "one answer goes out: {sent:?}");
    assert_eq!((sent[0]["action"].as_str(), sent[0]["sessionId"].as_str(), sent[0]["requestId"].as_str()), (Some("respond"), Some("w"), Some("ask-g1")), "to the worker's ask: {sent:?}");
    assert_eq!(sent[0]["decision"]["choices"], json!(["approve"]), "approving it: {sent:?}");
    until(&mut rt, |s| s.ov.needs.iter().all(|n| n.target != crate::over::Target::Session("w".into())));
    settle(&mut rt);
    assert!(!shown(&rt, &card), "the card leaves once it is answered");
}

fn decided(app: &mut App) {
    if app.ov.inbox.inbox.is_none() {
        let here = feed::decisions::Part { read: true, decided: true, ..Default::default() };
        app.ov.inbox.inbox = Some(feed::decisions::Inbox { read: vec![String::new()], decided: vec![String::new()], parts: vec![here], ..Default::default() });
    }
    let now = std::time::Instant::now();
    app.ov.inbox.read_here = Some(now);
    app.ov.inbox.decided.insert(String::new(), now);
}

fn lead_needs(s: &App) -> Vec<(crate::over::NeedKind, String)> {
    s.ov.needs.iter().filter(|n| n.target == crate::over::Target::Session("lead".into())).map(|n| (n.kind, n.title.clone())).collect()
}

fn counting(dir: &Dir, answered: Option<Arc<AtomicBool>>) -> Runtime<App> {
    counting_with(dir, answered, ask())
}

fn counting_with(dir: &Dir, answered: Option<Arc<AtomicBool>>, request: serde_json::Value) -> Runtime<App> {
    let mut raw = recorded(1, vec![session("other", 1, json!({})), session("lead", 0, json!({})), session("h2::s9", 2, json!({"host": {"id": "h2", "name": "studio", "state": "connected"}})), session("w", 3, json!({"startedBy": "lead"}))]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = app(Vec::new(), dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let base = answered.map(|a| daemon_with(request, a, Actions::default()));
    rt.update(move |s, _| {
        if let Some(b) = base {
            s.hosts.connected(feed::catalog::Client::new(&b, "t"));
        }
        decided(s);
        crate::rebuild(s);
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("lead"));
        s.requests.clear();
        s.requests_at.clear();
    });
    settle(&mut rt);
    rt
}

#[test]
fn a_new_question_counts_from_the_same_read_that_draws_its_card() {
    if !isolated("lead_ask::a_new_question_counts_from_the_same_read_that_draws_its_card") {
        return;
    }
    let dir = Dir::new("lead-ask-count");
    let answered = Arc::new(AtomicBool::new(true));
    let mut rt = counting(&dir, Some(answered.clone()));
    assert_eq!((lead_needs(&rt.state).len(), crate::over::needs_count(&rt.state)), (0, Some(0)), "the decisions read had nothing");

    let open = || -> feed::catalog::OpenRequest { serde_json::from_value(ask()).unwrap() };
    let before = rt.state.ov.inbox.decided[""] - std::time::Duration::from_millis(5);
    send(&rt, Bg::Requests("lead".into(), vec![open()], before));
    settle(&mut rt);
    assert!(lead_needs(&rt.state).is_empty(), "a request read older than the decisions read doesn't add a need");

    send(&rt, Bg::Requests("lead".into(), vec![open()], std::time::Instant::now()));
    settle(&mut rt);
    assert!(shown(&rt, "question-line"), "the question shows");
    assert_eq!((lead_needs(&rt.state).len(), crate::over::needs_count(&rt.state)), (1, Some(1)), "and the same read counts it");
    assert!(says(&rt, "1 needs you"), "the toolbar counts it with the rest of what needs you");

    rt.update(|s, _| {
        crate::rebuild(s);
    });
    settle(&mut rt);
    assert_eq!(lead_needs(&rt.state).len(), 1, "a rebuild before the next decisions read keeps it");

    rt.update(|s, _| {
        s.ov.inbox.read_here = Some(std::time::Instant::now());
        crate::rebuild(s);
    });
    settle(&mut rt);
    assert_eq!(lead_needs(&rt.state).len(), 1, "a decisions read that failed doesn't override the request read");

    rt.update(|s, _| {
        decided(s);
        crate::over::inbox::decided_moved(s);
    });
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| r.is_empty()));
    settle(&mut rt);
    assert!(lead_needs(&rt.state).is_empty(), "a newer decisions read without it takes it off");
    assert!(!shown(&rt, "waiting-card"), "and the card, read again, goes with it");
    assert_eq!(crate::over::needs_count(&rt.state), Some(0));
}

#[test]
fn a_newer_request_read_corrects_what_an_older_decisions_read_listed() {
    if !isolated("lead_ask::a_newer_request_read_corrects_what_an_older_decisions_read_listed") {
        return;
    }
    let dir = Dir::new("lead-ask-correct");
    let mut rt = counting(&dir, None);
    let listed: feed::decisions::Decision = serde_json::from_value(json!({"group": "waiting", "key": "ask:old", "sessionId": "lead", "projectId": "p1", "kind": "ask", "reason": "Rubio first?", "since": "2026-11-27T08:57:00Z", "answerable": true, "requests": [ask()]})).unwrap();
    let other: feed::decisions::Decision = serde_json::from_value(json!({"group": "waiting", "key": "turn:other", "sessionId": "other", "projectId": "p1", "kind": "turn", "reason": "Send the reply", "since": "2026-11-27T08:58:00Z"})).unwrap();
    rt.update(move |s, _| {
        decided(s);
        s.ov.inbox.inbox.as_mut().unwrap().decisions = vec![listed, other];
        crate::rebuild(s);
    });
    settle(&mut rt);
    assert_eq!(lead_needs(&rt.state), [(crate::over::NeedKind::Question, "Rubio first?".to_string())]);

    rt.update(|s, _| s.ov.need_ix = s.ov.needs.iter().position(|n| n.target == crate::over::Target::Session("other".into())).unwrap());
    let next: feed::catalog::OpenRequest = serde_json::from_value(json!({"id": "ask-2", "kind": "ask", "questions": [{"question": "Which governor?", "options": [{"id": "o0", "label": "Newsom"}]}]})).unwrap();
    send(&rt, Bg::Requests("lead".into(), vec![next], std::time::Instant::now()));
    settle(&mut rt);
    assert_eq!(lead_needs(&rt.state), [(crate::over::NeedKind::Question, "Which governor?".to_string())], "the newer read's question replaces the listed one, once, titled by its question");
    let need = rt.state.ov.needs.iter().find(|n| n.target == crate::over::Target::Session("lead".into())).unwrap().clone();
    assert!(crate::over::need_acts::answering(&rt.state, &need).is_none(), "its answer doesn't go through the listed decision for the old question");
    rt.update(|s, _| {
        crate::rebuild(s);
    });
    settle(&mut rt);
    let focused = |s: &App| s.ov.needs.get(s.ov.need_ix).map(|n| n.target.clone());
    assert_eq!(focused(&rt.state), Some(crate::over::Target::Session("other".into())), "focus stays on the need it was on through a request read and a rebuild");

    send(&rt, Bg::Requests("lead".into(), Vec::new(), std::time::Instant::now()));
    settle(&mut rt);
    assert!(lead_needs(&rt.state).is_empty(), "answered elsewhere, a newer empty read takes the listed question off");
    assert_eq!(focused(&rt.state), Some(crate::over::Target::Session("other".into())));
}

#[test]
fn a_newer_decisions_read_settles_the_card_and_keeps_the_focused_need() {
    if !isolated("lead_ask::a_newer_decisions_read_settles_the_card_and_keeps_the_focused_need") {
        return;
    }
    let dir = Dir::new("lead-ask-decided");
    let answered = Arc::new(AtomicBool::new(false));
    let mut rt = counting(&dir, Some(answered.clone()));
    let listed = || -> feed::decisions::Decision { serde_json::from_value(json!({"group": "waiting", "key": "ask:ask-1", "sessionId": "lead", "projectId": "p1", "kind": "ask", "reason": "Rubio first?", "since": "2026-11-27T08:57:00Z", "answerable": true, "requests": [ask()]})).unwrap() };
    let other = || -> feed::decisions::Decision { serde_json::from_value(json!({"group": "waiting", "key": "turn:other", "sessionId": "other", "projectId": "p1", "kind": "turn", "reason": "Send the reply", "since": "2026-11-27T08:50:00Z"})).unwrap() };
    let at = |rt: &Runtime<App>, id: &str| rt.state.ov.needs.iter().position(|n| n.target == crate::over::Target::Session(id.into())).unwrap();
    let focused = |s: &App| s.ov.needs.get(s.ov.need_ix).map(|n| n.target.clone());

    let fresh: feed::catalog::OpenRequest = serde_json::from_value(ask()).unwrap();
    rt.update(move |s, _| {
        s.ov.inbox.inbox.as_mut().unwrap().decisions = vec![other()];
        decided(s);
        crate::rebuild(s);
    });
    send(&rt, Bg::Requests("lead".into(), vec![fresh], std::time::Instant::now()));
    settle(&mut rt);
    let lead_at = at(&rt, "lead");
    rt.update(move |s, _| s.ov.need_ix = lead_at);
    rt.update(move |s, _| {
        s.ov.inbox.inbox.as_mut().unwrap().decisions = vec![other(), listed()];
        decided(s);
        crate::over::inbox::decided_moved(s);
    });
    settle(&mut rt);
    assert_eq!(rt.state.ov.listed.iter().filter(|n| n.target == crate::over::Target::Session("lead".into())).count(), 1, "the decisions read lists it");
    assert_eq!(focused(&rt.state), Some(crate::over::Target::Session("lead".into())), "a newer decisions read that lists the focused question keeps focus on it");

    answered.store(true, Ordering::SeqCst);
    rt.update(move |s, _| {
        s.ov.inbox.inbox.as_mut().unwrap().decisions = vec![other()];
        decided(s);
        crate::over::inbox::decided_moved(s);
    });
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| r.is_empty()));
    settle(&mut rt);
    assert!(lead_needs(&rt.state).is_empty(), "a newer decisions read without it takes the need off");
    assert!(!shown(&rt, "waiting-card"), "and the card, read again, settles with it");
    assert_eq!(crate::over::needs_count(&rt.state), Some(1));
}

#[test]
fn the_card_follows_a_newer_decisions_read_that_lists_another_question() {
    if !isolated("lead_ask::the_card_follows_a_newer_decisions_read_that_lists_another_question") {
        return;
    }
    let dir = Dir::new("lead-ask-other-question");
    let mut rt = counting(&dir, Some(Arc::new(AtomicBool::new(false))));
    let held: feed::catalog::OpenRequest = serde_json::from_value(json!({"id": "ask-0", "kind": "ask", "title": "Which governor?", "questions": [{"question": "Which governor?", "options": [{"id": "o0", "label": "Newsom"}]}]})).unwrap();
    let before = rt.state.ov.inbox.decided[""] - std::time::Duration::from_millis(5);
    send(&rt, Bg::Requests("lead".into(), vec![held], before));
    settle(&mut rt);
    let listed: feed::decisions::Decision = serde_json::from_value(json!({"group": "waiting", "key": "ask:ask-1", "sessionId": "lead", "projectId": "p1", "kind": "ask", "reason": "Rubio first?", "since": "2026-11-27T08:57:00Z", "answerable": true, "requests": [ask()]})).unwrap();
    rt.update(move |s, _| {
        s.ov.inbox.inbox.as_mut().unwrap().decisions = vec![listed];
        decided(s);
        crate::over::inbox::decided_moved(s);
    });
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| r.iter().any(|r| r.id == "ask-1")));
    settle(&mut rt);
    let held: Vec<String> = rt.state.requests["lead"].iter().map(|r| r.id.clone()).collect();
    assert_eq!(held, ["ask-1"], "the card is read again and shows the listed question");
    assert_eq!(lead_needs(&rt.state), [(crate::over::NeedKind::Question, "Rubio first?".to_string())], "and Needs you agrees with it");
}

#[test]
fn a_card_holding_a_permission_beside_the_listed_question_answers_that_question() {
    if !isolated("lead_ask::a_card_holding_a_permission_beside_the_listed_question_answers_that_question") {
        return;
    }
    let dir = Dir::new("lead-ask-superset");
    let mut rt = counting(&dir, None);
    let listed: feed::decisions::Decision = serde_json::from_value(json!({"group": "waiting", "key": "ask:ask-1", "sessionId": "lead", "projectId": "p1", "kind": "ask", "reason": "Rubio first?", "since": "2026-11-27T08:57:00Z", "answerable": true, "requests": [ask()]})).unwrap();
    rt.update(move |s, _| {
        s.ov.inbox.inbox.as_mut().unwrap().decisions = vec![listed];
        decided(s);
        crate::rebuild(s);
    });
    let permission: feed::catalog::OpenRequest = serde_json::from_value(json!({"id": "perm-1", "kind": "approval", "tool": "Bash", "title": "Run git push", "actions": [{"id": "allow", "title": "Allow"}]})).unwrap();
    let still: feed::catalog::OpenRequest = serde_json::from_value(ask()).unwrap();
    send(&rt, Bg::Requests("lead".into(), vec![permission, still], std::time::Instant::now()));
    settle(&mut rt);
    let need = rt.state.ov.needs.iter().find(|n| n.target == crate::over::Target::Session("lead".into())).unwrap().clone();
    assert_eq!((need.kind, need.title.as_str()), (crate::over::NeedKind::Question, "Rubio first?"), "the need is the card's question; the permission's route is the daemon's to say");
    let through = crate::over::need_acts::answering(&rt.state, &need).map(|d| d.requests.iter().map(|r| r.id.clone()).collect::<Vec<_>>());
    assert_eq!(through, Some(vec!["ask-1".to_string()]), "so its answer opens that same question");

    let other: feed::catalog::OpenRequest = serde_json::from_value(json!({"id": "ask-2", "kind": "ask", "title": "Which governor?"})).unwrap();
    let still: feed::catalog::OpenRequest = serde_json::from_value(ask()).unwrap();
    send(&rt, Bg::Requests("lead".into(), vec![still, other], std::time::Instant::now()));
    settle(&mut rt);
    let need = rt.state.ov.needs.iter().find(|n| n.target == crate::over::Target::Session("lead".into())).unwrap().clone();
    assert_eq!(need.wanted(), "Answer 2 questions");
    assert!(crate::over::need_acts::answering(&rt.state, &need).is_none(), "a decision holding only one of the card's questions doesn't answer for both");
    let listed = rt.state.ov.inbox.inbox.as_ref().unwrap().decisions[0].clone();
    assert!(crate::over::need_acts::stale(&rt.state, &listed), "it isn't listed on Home's Your move either");
}

#[test]
fn a_newer_decisions_read_fills_an_empty_card() {
    if !isolated("lead_ask::a_newer_decisions_read_fills_an_empty_card") {
        return;
    }
    let dir = Dir::new("lead-ask-empty-card");
    let answered = Arc::new(AtomicBool::new(true));
    let mut rt = counting(&dir, Some(answered.clone()));
    rt.update(|s, _| crate::fetch_requests(s, "lead"));
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| r.is_empty()));
    settle(&mut rt);
    assert!(!shown(&rt, "question-line"), "the card's read holds nothing");
    answered.store(false, Ordering::SeqCst);
    let listed: feed::decisions::Decision = serde_json::from_value(json!({"group": "waiting", "key": "ask:ask-1", "sessionId": "lead", "projectId": "p1", "kind": "ask", "reason": "Rubio first?", "since": "2026-11-27T08:57:00Z", "answerable": true, "requests": [ask()]})).unwrap();
    rt.update(move |s, _| {
        s.ov.inbox.inbox.as_mut().unwrap().decisions = vec![listed];
        decided(s);
        crate::over::inbox::decided_moved(s);
    });
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| !r.is_empty()));
    settle(&mut rt);
    assert!(shown(&rt, "question-line"), "the question a newer decisions read lists is read and shows");
    assert_eq!(lead_needs(&rt.state).len(), 1, "and counts once");
}

#[test]
fn a_paired_hosts_newer_decisions_read_settles_its_sessions_card() {
    if !isolated("lead_ask::a_paired_hosts_newer_decisions_read_settles_its_sessions_card") {
        return;
    }
    let dir = Dir::new("lead-ask-paired");
    let answered = Arc::new(AtomicBool::new(true));
    let mut rt = counting(&dir, Some(answered.clone()));
    rt.update(|s, _| crate::fetch_requests(s, "h2::s9"));
    until(&mut rt, |s| s.requests.get("h2::s9").is_some_and(|r| r.is_empty()));
    settle(&mut rt);
    let remote = |s: &App| s.ov.needs.iter().filter(|n| n.target == crate::over::Target::Session("h2::s9".into())).count();
    assert_eq!(remote(&rt.state), 0);
    answered.store(false, Ordering::SeqCst);
    let listed: feed::decisions::Decision = serde_json::from_value(json!({"group": "waiting", "key": "ask:ask-1", "sessionId": "h2::s9", "projectId": "p1", "kind": "ask", "reason": "Rubio first?", "since": "2026-11-27T08:57:00Z", "answerable": true, "requests": [ask()]})).unwrap();
    rt.update(move |s, _| {
        s.ov.inbox.inbox.as_mut().unwrap().decisions = vec![listed];
        s.ov.inbox.decided.insert("h2".into(), std::time::Instant::now());
        crate::over::inbox::decided_moved(s);
    });
    until(&mut rt, |s| s.requests.get("h2::s9").is_some_and(|r| !r.is_empty()));
    settle(&mut rt);
    assert_eq!(remote(&rt.state), 1, "the paired host's newer read rereads its session's card, and the card and count agree");
}

#[test]
fn a_workers_permission_its_lead_holds_stays_off_needs_you_without_rereads() {
    if !isolated("lead_ask::a_workers_permission_its_lead_holds_stays_off_needs_you_without_rereads") {
        return;
    }
    let dir = Dir::new("lead-ask-worker");
    let mut rt = counting(&dir, None);
    let permission: feed::catalog::OpenRequest = serde_json::from_value(json!({"id": "perm-1", "kind": "approval", "tool": "Bash", "title": "Run the migration", "actions": [{"id": "allow", "title": "Allow"}]})).unwrap();
    send(&rt, Bg::Requests("w".into(), vec![permission], std::time::Instant::now()));
    settle(&mut rt);
    let worker = |s: &App| s.ov.needs.iter().filter(|n| n.target == crate::over::Target::Session("w".into())).count();
    assert_eq!(worker(&rt.state), 0, "its lead holds it");
    let read_at = rt.state.requests_at["w"];
    for _ in 0..2 {
        rt.update(|s, _| {
            decided(s);
            crate::over::inbox::decided_moved(s);
        });
        settle(&mut rt);
        assert_eq!(worker(&rt.state), 0, "a decisions read that leaves it to the lead keeps it off");
    }
    assert_eq!(rt.state.requests_at["w"], read_at, "and doesn't read its card again each time");
}

fn permission() -> serde_json::Value {
    json!({"id": "perm-1", "kind": "approval", "tool": "Bash", "title": "Run git push", "actions": [{"id": "allow", "title": "Allow"}]})
}

#[test]
fn a_newer_card_with_only_a_question_shows_it_over_an_approval_that_has_gone() {
    if !isolated("lead_ask::a_newer_card_with_only_a_question_shows_it_over_an_approval_that_has_gone") {
        return;
    }
    let dir = Dir::new("lead-ask-approval-gone");
    let mut rt = counting(&dir, None);
    let listed: feed::decisions::Decision = serde_json::from_value(json!({"group": "waiting", "key": "request:lead", "sessionId": "lead", "projectId": "p1", "kind": "request", "reason": "Run git push", "since": "2026-11-27T08:57:00Z", "answerable": true, "requests": [permission()]})).unwrap();
    rt.update(move |s, _| {
        s.ov.inbox.inbox.as_mut().unwrap().decisions = vec![listed];
        decided(s);
        crate::rebuild(s);
    });
    settle(&mut rt);
    assert_eq!(lead_needs(&rt.state), [(crate::over::NeedKind::Approval, "Run git push".to_string())]);
    let only: feed::catalog::OpenRequest = serde_json::from_value(ask()).unwrap();
    send(&rt, Bg::Requests("lead".into(), vec![only], std::time::Instant::now()));
    settle(&mut rt);
    assert_eq!(lead_needs(&rt.state), [(crate::over::NeedKind::Question, "Rubio first?".to_string())], "the card no longer holds the permission, so its question shows");
    assert_eq!(crate::over::needs_count(&rt.state), Some(1));

    let both = [serde_json::from_value::<feed::catalog::OpenRequest>(permission()).unwrap(), serde_json::from_value(ask()).unwrap()];
    send(&rt, Bg::Requests("lead".into(), both.to_vec(), std::time::Instant::now()));
    settle(&mut rt);
    assert_eq!(lead_needs(&rt.state), [(crate::over::NeedKind::Approval, "Run git push".to_string())], "with the permission open again, the listed approval stays its one row");
}

#[test]
fn a_decision_holding_a_question_and_a_permission_acts_only_while_its_card_holds_both() {
    if !isolated("lead_ask::a_decision_holding_a_question_and_a_permission_acts_only_while_its_card_holds_both") {
        return;
    }
    let dir = Dir::new("lead-ask-mixed");
    let mut rt = counting(&dir, None);
    let listed: feed::decisions::Decision = serde_json::from_value(json!({"group": "waiting", "key": "request:lead", "sessionId": "lead", "projectId": "p1", "kind": "request", "reason": "Run git push", "since": "2026-11-27T08:57:00Z", "answerable": true, "requests": [ask(), permission()]})).unwrap();
    rt.update(move |s, _| {
        s.ov.inbox.inbox.as_mut().unwrap().decisions = vec![listed];
        decided(s);
        crate::rebuild(s);
    });
    let both = [serde_json::from_value::<feed::catalog::OpenRequest>(ask()).unwrap(), serde_json::from_value(permission()).unwrap()];
    send(&rt, Bg::Requests("lead".into(), both.to_vec(), std::time::Instant::now()));
    settle(&mut rt);
    let acts = |s: &App| {
        let d = s.ov.inbox.inbox.as_ref().unwrap().decisions[0].clone();
        let need = s.ov.needs.iter().find(|n| n.target == crate::over::Target::Session("lead".into())).cloned();
        (need.map(|n| (n.kind, crate::over::need_acts::backing(s, &n).is_some())), crate::over::need_acts::stale(s, &d))
    };
    assert_eq!(acts(&rt.state), (Some((crate::over::NeedKind::Approval, true)), false), "with both open, the need and the listing both act on the decision");

    let only: feed::catalog::OpenRequest = serde_json::from_value(ask()).unwrap();
    send(&rt, Bg::Requests("lead".into(), vec![only], std::time::Instant::now()));
    settle(&mut rt);
    assert_eq!(acts(&rt.state), (Some((crate::over::NeedKind::Question, false)), true), "with the permission gone, neither acts on the decision that still holds it");

    let other: feed::catalog::OpenRequest = serde_json::from_value(json!({"id": "perm-2", "kind": "approval", "tool": "Bash", "title": "Run git tag", "actions": [{"id": "allow", "title": "Allow"}]})).unwrap();
    let still: feed::catalog::OpenRequest = serde_json::from_value(ask()).unwrap();
    send(&rt, Bg::Requests("lead".into(), vec![still, other], std::time::Instant::now()));
    settle(&mut rt);
    assert_eq!(acts(&rt.state), (Some((crate::over::NeedKind::Question, false)), true), "a different permission doesn't bring back the listed one's row");
    assert_eq!(lead_needs(&rt.state), [(crate::over::NeedKind::Question, "Rubio first?".to_string())]);
}

#[test]
fn a_newer_decisions_read_brings_a_permission_to_its_card_and_takes_it_off() {
    if !isolated("lead_ask::a_newer_decisions_read_brings_a_permission_to_its_card_and_takes_it_off") {
        return;
    }
    let dir = Dir::new("lead-ask-permission-card");
    let answered = Arc::new(AtomicBool::new(true));
    let mut rt = counting_with(&dir, Some(answered.clone()), permission());
    rt.update(|s, _| crate::fetch_requests(s, "lead"));
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| r.is_empty()));
    settle(&mut rt);
    answered.store(false, Ordering::SeqCst);
    let listed = || -> feed::decisions::Decision { serde_json::from_value(json!({"group": "waiting", "key": "request:lead", "sessionId": "lead", "projectId": "p1", "kind": "request", "reason": "Run git push", "since": "2026-11-27T08:57:00Z", "answerable": true, "requests": [permission()]})).unwrap() };
    rt.update(move |s, _| {
        s.ov.inbox.inbox.as_mut().unwrap().decisions = vec![listed()];
        decided(s);
        crate::over::inbox::decided_moved(s);
    });
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| r.iter().any(|r| r.id == "perm-1")));
    settle(&mut rt);
    assert_eq!(lead_needs(&rt.state), [(crate::over::NeedKind::Approval, "Run git push".to_string())], "the listed permission is on its card and in Needs you");

    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new("http://127.0.0.1:9", "t"));
        s.ov.inbox.inbox.as_mut().unwrap().decisions = Vec::new();
        decided(s);
        crate::over::inbox::decided_moved(s);
    });
    settle(&mut rt);
    assert!(rt.state.requests["lead"].iter().any(|r| r.id == "perm-1"), "the card read fails and keeps what it had");
    answered.store(true, Ordering::SeqCst);
    let base = daemon_with(permission(), answered.clone(), Actions::default());
    rt.update(move |s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        decided(s);
        crate::over::inbox::decided_moved(s);
    });
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| r.is_empty()));
    settle(&mut rt);
    assert!(lead_needs(&rt.state).is_empty() && !shown(&rt, "waiting-card"), "a decisions read that drops it reads the card again and both clear");
    let read_at = rt.state.requests_at["lead"];
    rt.update(|s, _| {
        decided(s);
        crate::over::inbox::decided_moved(s);
    });
    settle(&mut rt);
    assert_eq!(rt.state.requests_at["lead"], read_at, "and an unchanged read doesn't read it again");
}

#[test]
fn a_permission_listed_before_its_card_was_read_still_clears_when_dropped() {
    if !isolated("lead_ask::a_permission_listed_before_its_card_was_read_still_clears_when_dropped") {
        return;
    }
    let dir = Dir::new("lead-ask-permission-first");
    let answered = Arc::new(AtomicBool::new(false));
    let mut rt = counting_with(&dir, Some(answered.clone()), permission());
    let listed: feed::decisions::Decision = serde_json::from_value(json!({"group": "waiting", "key": "request:lead", "sessionId": "lead", "projectId": "p1", "kind": "request", "reason": "Run git push", "since": "2026-11-27T08:57:00Z", "answerable": true, "requests": [permission()]})).unwrap();
    rt.update(move |s, _| {
        s.requests.clear();
        s.requests_at.clear();
        s.ov.inbox.inbox.as_mut().unwrap().decisions = vec![listed];
        decided(s);
        crate::over::inbox::decided_moved(s);
    });
    settle(&mut rt);
    rt.update(|s, _| crate::fetch_requests(s, "lead"));
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| r.iter().any(|r| r.id == "perm-1")));
    settle(&mut rt);
    answered.store(true, Ordering::SeqCst);
    rt.update(|s, _| {
        s.ov.inbox.inbox.as_mut().unwrap().decisions = Vec::new();
        decided(s);
        crate::over::inbox::decided_moved(s);
    });
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| r.is_empty()));
    settle(&mut rt);
    assert!(lead_needs(&rt.state).is_empty() && !shown(&rt, "waiting-card"), "the card read after the permission was listed is read again when it's dropped");
}

#[test]
fn a_card_read_that_started_before_its_permission_was_dropped_is_read_again() {
    if !isolated("lead_ask::a_card_read_that_started_before_its_permission_was_dropped_is_read_again") {
        return;
    }
    let dir = Dir::new("lead-ask-permission-race");
    let mut rt = counting_with(&dir, Some(Arc::new(AtomicBool::new(true))), permission());
    let listed: feed::decisions::Decision = serde_json::from_value(json!({"group": "waiting", "key": "request:lead", "sessionId": "lead", "projectId": "p1", "kind": "request", "reason": "Run git push", "since": "2026-11-27T08:57:00Z", "answerable": true, "requests": [permission()]})).unwrap();
    rt.update(move |s, _| {
        s.requests.clear();
        s.requests_at.clear();
        s.ov.inbox.inbox.as_mut().unwrap().decisions = vec![listed];
        decided(s);
        crate::over::inbox::decided_moved(s);
    });
    settle(&mut rt);
    let started = std::time::Instant::now();
    std::thread::sleep(std::time::Duration::from_millis(5));
    rt.update(|s, _| {
        s.ov.inbox.inbox.as_mut().unwrap().decisions = Vec::new();
        decided(s);
        crate::over::inbox::decided_moved(s);
    });
    settle(&mut rt);
    let late: feed::catalog::OpenRequest = serde_json::from_value(permission()).unwrap();
    send(&rt, Bg::Requests("lead".into(), vec![late], started));
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| r.is_empty()));
    settle(&mut rt);
    assert!(lead_needs(&rt.state).is_empty() && !shown(&rt, "waiting-card"), "the late read holding the dropped permission is read again, and card and count agree");
    assert!(!rt.state.ov.inbox.permissions.contains_key("lead"), "and nothing is kept for it once its card no longer holds the permission");
    rt.update(|s, _| {
        decided(s);
        crate::over::inbox::decided_moved(s);
    });
    assert!(rt.state.ov.inbox.permissions.is_empty(), "sessions with no permission keep no entry");
}

const LONG_QUESTIONS: [&str; 3] = [
    "Rubio headline: keep \"On Iran, he says they ended\" or switch to \"On Iran, he backs the claim they ended\" before the preview goes out?",
    "Reader wording notes: cut \"The two claims are not the same.\" and rewrite the \"that is correct. But...\" line, or publish as is?",
    "Publish now, or hold the story until the subhead and the hostilities line are checked against the transcript again?",
];

fn long_questions(count: usize) -> serde_json::Value {
    let question = |q: &str, n: usize| json!({"question": q, "options": [{"id": format!("q{n}a"), "label": "Keep current, because his \"concluded\" quote sits right below and the claim check already passes it", "description": "His \"concluded\" quote sits right below the headline, the claim check passes it, and the subhead already says the hostilities ended in March"}, {"id": format!("q{n}b"), "label": "Switch to exact", "description": "Safer wording, a little clunkier"}], "suggested": 0});
    json!({"id": "ask-3", "kind": "ask", "title": "Rubio war-powers story: headline and wording before publish", "questions": LONG_QUESTIONS.iter().take(count).enumerate().map(|(n, q)| question(q, n)).collect::<Vec<_>>()})
}

fn lead_chat_with_questions(dir: &Dir, size: (f32, f32), count: usize) -> Runtime<App> {
    let lead = session("lead", 0, json!({"attention": {"kind": "ask", "reason": "Rubio war-powers story"}, "ask": {"id": "ask-3", "routedTo": "person", "askedAt": "2026-12-02T08:58:00Z"}, "turnState": {"state": "waiting_person", "source": "facts"}}));
    let mut raw = recorded(1, vec![session("other", 1, json!({})), lead]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = app(Vec::new(), dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, size);
    let base = daemon_with(long_questions(count), Arc::new(AtomicBool::new(false)), Actions::default());
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("lead"));
    });
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| !r.is_empty()));
    settle(&mut rt);
    open_decisions(&mut rt);
    rt
}

fn card_overflow(rt: &Runtime<App>, count: usize) -> Vec<String> {
    let els = rt.elements();
    let card = els.iter().find(|e| !e.exiting && e.key.as_deref() == Some("waiting-card")).expect("the waiting card is shown").rect;
    let right = card[0] + card[2];
    let mut out = Vec::new();
    for (n, q) in LONG_QUESTIONS.iter().take(count).enumerate() {
        if count > 1 && !els.iter().any(|e| !e.exiting && e.text.as_deref() == Some(format!("{}/{count}", n + 1).as_str()) && e.rect[0] + e.rect[2] <= right) {
            out.push(format!("step {}/{count} isn't shown inside the card", n + 1));
        }
        let title = els.iter().find(|e| !e.exiting && e.text.as_deref() == Some(*q)).unwrap_or_else(|| panic!("question {} is shown", n + 1));
        if title.rect[0] + title.rect[2] > right + 0.5 {
            out.push(format!("question {} ends at {} past the card's {right}", n + 1, title.rect[0] + title.rect[2]));
        }
        let size = title.text_size.unwrap_or_default();
        if size[1] < 2.0 * title.text_style.as_ref().map_or(10.0, |t| t.size) {
            out.push(format!("question {} is one line ({size:?})", n + 1));
        }
    }
    for e in els.iter().filter(|e| !e.exiting && e.text.is_some() && e.rect[0] >= card[0] && e.rect[0] < right && e.rect[1] >= card[1] && e.rect[1] < card[1] + card[3]) {
        if e.rect[0] + e.rect[2] > right + 0.5 {
            out.push(format!("{:?} ends at {} past the card's {right}", e.text.as_deref().unwrap_or_default().chars().take(40).collect::<String>(), e.rect[0] + e.rect[2]));
        }
    }
    let hints: Vec<_> = els.iter().filter(|e| !e.exiting && e.text.as_deref() == Some("Pick one")).collect();
    if hints.len() != count {
        out.push(format!("{} of {count} hints shown", hints.len()));
    }
    for h in hints {
        if h.rect[0] + h.rect[2] > right + 0.5 {
            out.push(format!("a hint ends at {} past the card's {right}", h.rect[0] + h.rect[2]));
        }
    }
    out
}

#[test]
fn long_question_titles_wrap_inside_the_waiting_card_with_their_hints_shown() {
    if !isolated("lead_ask::long_question_titles_wrap_inside_the_waiting_card_with_their_hints_shown") {
        return;
    }
    let shots = std::env::var_os("AGENTHAIL_SHOT_DIR").map(std::path::PathBuf::from);
    let mut over = Vec::new();
    for (size, tag, count) in [((1100.0, 700.0), "narrow", 3), ((1440.0, 900.0), "wide", 3), ((1100.0, 700.0), "narrow-one", 1)] {
        let dir = Dir::new(&format!("lead-ask-long-{tag}"));
        let mut rt = lead_chat_with_questions(&dir, size, count);
        for dark in [true, false] {
            rt.set_system_dark(dark);
            settle(&mut rt);
            if let Some(out) = &shots {
                shot(&mut rt, size, &out.join(format!("questions-{tag}-{}.png", if dark { "dark" } else { "light" })));
            }
            over.extend(card_overflow(&rt, count).into_iter().map(|o| format!("{tag} {}: {o}", if dark { "dark" } else { "light" })));
        }
    }
    assert!(over.is_empty(), "{over:#?}");
}

fn shot(rt: &mut Runtime<App>, size: (f32, f32), path: &std::path::Path) {
    let gpu = rune::render::Gpu::headless();
    let mut renderer = rune::render::Renderer::new(&gpu.device, rune::render::OFFSCREEN_FORMAT);
    let target = rune::render::Offscreen::new(&gpu.device, size.0 as u32, size.1 as u32);
    rt.frame(DT);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, rt);
    rune::render::write_png(path, size.0 as u32, size.1 as u32, &target.read(&gpu.device)).unwrap();
}

#[test]
fn a_question_is_dismissed_only_once_its_decision_has_arrived() {
    if !isolated("lead_ask::a_question_is_dismissed_only_once_its_decision_has_arrived") {
        return;
    }
    let dir = Dir::new("ask-dismiss");
    let lead = session("lead", 0, json!({"attention": {"kind": "ask", "reason": "Rubio first?"}, "ask": {"id": "ask-1", "routedTo": "person", "askedAt": "2026-11-27T08:58:00Z"}, "turnState": {"state": "waiting_person", "source": "facts"}}));
    let raw = recorded(1, vec![session("other", 1, json!({})), lead]);
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let (answered, actions) = (Arc::new(AtomicBool::new(false)), Actions::default());
    let base = daemon(answered, actions.clone());
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("lead"));
    });
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| !r.is_empty()));
    settle(&mut rt);
    open_decisions(&mut rt);
    let dismiss = |rt: &Runtime<App>| rt.elements().iter().find(|e| !e.exiting && e.key.as_deref() == Some("question-dismiss")).map(|e| e.opacity).expect("the question offers Dismiss");
    assert!(dismiss(&rt) < 0.9, "Dismiss is dimmed while the inbox has no decision for the question");
    press(&mut rt, "question-dismiss");
    assert!(actions.lock().unwrap().is_empty(), "and pressing it sends nothing");

    let decision: feed::decisions::Decision = serde_json::from_value(json!({"group": "waiting", "sessionId": "lead", "kind": "request", "reason": "Rubio first?", "answerable": true, "requests": [ask()]})).unwrap();
    rt.update(|s, _| s.ov.inbox.inbox = Some(feed::decisions::Inbox { decisions: vec![decision], ..Default::default() }));
    settle(&mut rt);
    assert!(dismiss(&rt) > 0.9, "once the decision arrives Dismiss is live");
    press(&mut rt, "question-dismiss");
    until(&mut rt, |_| !actions.lock().unwrap().is_empty());
    let sent = actions.lock().unwrap().clone();
    assert_eq!(sent[0]["action"], "dismiss-decision", "it dismisses the decision: {sent:?}");
    assert_eq!(sent[0]["requestId"], "ask-1", "for this question: {sent:?}");
}

#[test]
fn a_question_from_a_session_holding_an_item_is_dismissed_after_a_real_decisions_read() {
    if !isolated("lead_ask::a_question_from_a_session_holding_an_item_is_dismissed_after_a_real_decisions_read") {
        return;
    }
    let dir = Dir::new("ask-dismiss-held");
    let lead = session("lead", 0, json!({"attention": {"kind": "ask", "reason": "Rubio first?"}, "ask": {"id": "ask-1", "routedTo": "person", "askedAt": "2026-11-27T08:58:00Z"}, "turnState": {"state": "running", "source": "facts"}}));
    let raw = recorded(1, vec![session("other", 1, json!({})), lead]);
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let (answered, actions) = (Arc::new(AtomicBool::new(false)), Actions::default());
    let listed = json!([{"key": "ask:ask-1", "group": "waiting", "sessionId": "lead", "sessionAlias": "lead", "projectId": "p1", "kind": "ask", "reason": "Rubio first?", "since": "2026-11-27T08:58:00Z", "answerable": true, "requests": [ask()], "workItem": "p1-W1", "workTitle": "The lead's item", "ledgerKey": "p1"}]);
    let base = daemon_listing(ask(), Some(listed), answered, actions.clone());
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("lead"));
        crate::over::inbox::refresh(s.hosts.client().unwrap(), &s.ov.inbox);
    });
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| !r.is_empty()) && s.ov.inbox.inbox.as_ref().is_some_and(|i| !i.decisions.is_empty()));
    settle(&mut rt);
    open_decisions(&mut rt);
    let dismiss = rt.elements().iter().find(|e| !e.exiting && e.key.as_deref() == Some("question-dismiss")).map(|e| e.opacity).expect("the question offers Dismiss");
    assert!(dismiss > 0.9, "the daemon's decision for the question makes Dismiss live, though the asking session holds a work item");
    press(&mut rt, "question-dismiss");
    until(&mut rt, |_| !actions.lock().unwrap().is_empty());
    let sent = actions.lock().unwrap().clone();
    assert_eq!(sent[0]["action"], "dismiss-decision", "it dismisses the decision: {sent:?}");
    assert_eq!(sent[0]["requestId"], "ask-1", "for this question: {sent:?}");
}

#[test]
fn a_workers_ask_card_fits_its_content_and_leaves_the_line_and_composer_clear() {
    if !isolated("lead_ask::a_workers_ask_card_fits_its_content_and_leaves_the_line_and_composer_clear") {
        return;
    }
    for (w, h) in [(900.0f32, 900.0f32), (1440.0, 900.0), (1800.0, 900.0), (1440.0, 560.0)] {
        let dir = Dir::new(&format!("lead-ask-fit-{w}-{h}"));
        let worker = session("w", 2, json!({"attention": {"kind": "ask", "reason": "Which story goes first?"}, "ask": {"id": "ask-1", "routedTo": "person", "askedAt": "2026-11-27T08:58:00Z"}}));
        let lead = session("lead", 0, json!({"display": {"kind": "waiting", "label": "Waiting on w"}}));
        let mut raw = recorded(1, vec![session("other", 1, json!({})), lead, worker]);
        raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
        let mut app = app(Vec::new(), &dir);
        app.ov = crate::over::Over::new(Overview::recorded(raw), false);
        app.sessions = app.ov.d.sessions.clone();
        let mut rt = runtime(app, (w, h));
        let listed: feed::decisions::Decision = serde_json::from_value(json!({"group": "waiting", "key": "ask:ask-1", "sessionId": "w", "projectId": "p1", "kind": "ask", "reason": "Which story goes first?", "since": "2026-11-27T08:58:00Z", "answerable": true, "requests": [ask()]})).unwrap();
        rt.update(move |s, _| {
            decided(s);
            s.ov.inbox.inbox.as_mut().unwrap().decisions = vec![listed];
            crate::rebuild(s);
            crate::over::nav::go(s, agenthail_ui::nav::Route::session("lead"));
        });
        settle(&mut rt);
        let els: Vec<rune::ElementInfo> = rt.elements().into_iter().filter(|e| !e.exiting).collect();
        let rect = |key: &str| els.iter().find(|e| e.key.as_deref() == Some(key)).map(|e| e.rect).unwrap_or_else(|| panic!("{key} is laid out at {w}x{h}"));
        let card = rect("ask-card-ask:ask-1");
        let out: Vec<_> = els.iter().filter(|e| e.path.contains("ask-card-ask:ask-1/") && e.rect[0] + e.rect[2] > card[0] + card[2] + 0.5).map(|e| (e.key.clone(), e.text.clone(), e.rect)).collect();
        assert!(out.is_empty(), "at {w}x{h} nothing in the card {card:?} reaches past its right edge: {out:?}");
        let asks = rect("crew-asks");
        let line = els.iter().find(|e| e.text.as_deref() == Some("Waiting on")).map(|e| e.rect).expect("the line above the composer");
        let composer = rect("composer");
        assert!(asks[1] + asks[3] <= line[1] + 0.5, "at {w}x{h} the cards {asks:?} end above the line {line:?}");
        assert!(line[1] + line[3] <= composer[1] + 0.5 && composer[1] + composer[3] <= h, "at {w}x{h} the line {line:?} and composer {composer:?} stay in the window");
    }
}

fn four_questions() -> serde_json::Value {
    let q = |n: usize, a: &str, b: &str| json!({"question": format!("Question {n}?"), "options": [{"id": format!("q{n}a"), "label": a}, {"id": format!("q{n}b"), "label": b}]});
    json!({"id": "ask-4", "kind": "ask", "title": "Four things", "questions": [q(1, "Ship it", "Hold it"), q(2, "Forge", "Mac"), q(3, "GitHub", "Codeberg"), q(4, "Yes, close it", "Leave it open")]})
}

fn calm(rt: &mut Runtime<App>) {
    for _ in 0..120 {
        rt.frame(DT);
    }
}

fn scroll_questions(rt: &mut Runtime<App>, dy: f32) {
    let (x, y) = rt.find("compound-scroll").or_else(|| rt.find("panel-decisions")).expect("the questions scroll");
    rt.wheel_xy(x, y, 0.0, dy);
    rt.wheel_ended();
    calm(rt);
}

fn answer_three_and_type_the_third(rt: &mut Runtime<App>, actions: &Actions) {
    for pick in ["pick-q1a", "pick-q2a"] {
        press(rt, pick);
        calm(rt);
    }
    scroll_questions(rt, -200.0);
    press(rt, "other-ask-4|2");
    for c in "check gitlab instead".chars() {
        rt.key(rune::KeyEvent { key: rune::Key::Text(c.to_string()), mods: rune::Mods::default() });
        rt.frame(DT);
    }
    assert_eq!(rt.state.typed.get("ask-4|2").map(|t| t.text.as_str()), Some("check gitlab instead"), "the words go into the third question");
    scroll_questions(rt, -800.0);
    press(rt, "pick-submit");
    calm(rt);
    assert!(rt.state.answering.is_none() && actions.lock().unwrap().is_empty(), "Send answers does nothing while the fourth question is open");
    press(rt, "pick-q4a");
    calm(rt);
    scroll_questions(rt, -800.0);
    press(rt, "pick-submit");
}

fn sent_the_words(actions: &Actions) {
    let sent = actions.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "one answer goes out: {sent:?}");
    assert_eq!(sent[0]["decision"]["choices"], json!(["q1a", "q2a", "q4a"]), "with the three picks: {sent:?}");
    assert_eq!(sent[0]["decision"]["answers"]["Question 3?"], json!("check gitlab instead"), "and the third question's words: {sent:?}");
}

#[test]
fn send_answers_takes_words_typed_for_one_of_several_questions() {
    if !isolated("lead_ask::send_answers_takes_words_typed_for_one_of_several_questions") {
        return;
    }
    let dir = Dir::new("lead-ask-four");
    let lead = session("lead", 0, json!({"attention": {"kind": "ask", "reason": "Four things"}, "turnState": {"state": "waiting_person", "source": "facts"}}));
    let mut raw = recorded(1, vec![session("other", 1, json!({})), lead]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let actions = Actions::default();
    let base = daemon_with(four_questions(), Arc::new(AtomicBool::new(false)), actions.clone());
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("lead"));
    });
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| !r.is_empty()));
    calm(&mut rt);
    open_decisions(&mut rt);
    answer_three_and_type_the_third(&mut rt, &actions);
    until(&mut rt, |_| !actions.lock().unwrap().is_empty());
    sent_the_words(&actions);
}

#[test]
fn send_answers_takes_words_typed_for_a_workers_question_in_the_lead_chat() {
    if !isolated("lead_ask::send_answers_takes_words_typed_for_a_workers_question_in_the_lead_chat") {
        return;
    }
    let dir = Dir::new("lead-ask-worker-four");
    let worker = session("w", 2, json!({"attention": {"kind": "ask", "reason": "Four things"}, "ask": {"id": "ask-4", "origin": "session", "routedTo": "person", "askedAt": "2026-11-27T08:58:00Z"}}));
    let mut raw = recorded(1, vec![session("other", 1, json!({})), session("lead", 0, json!({})), worker]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let listed = json!([{"group": "waiting", "key": "ask:ask-4", "sessionId": "w", "projectId": "p1", "kind": "ask", "reason": "Four things", "since": "2026-11-27T08:58:00Z", "answerable": true, "requests": [four_questions()]}]);
    let decision: feed::decisions::Decision = serde_json::from_value(listed[0].clone()).unwrap();
    let actions = Actions::default();
    let base = daemon_listing(serde_json::Value::Null, Some(listed), Arc::new(AtomicBool::new(false)), actions.clone());
    rt.update(move |s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        decided(s);
        s.ov.inbox.inbox.as_mut().unwrap().decisions = vec![decision];
        crate::rebuild(s);
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("other"));
    });
    settle(&mut rt);
    next_need(&mut rt);
    calm(&mut rt);
    answer_three_and_type_the_third(&mut rt, &actions);
    until(&mut rt, |_| !actions.lock().unwrap().is_empty());
    sent_the_words(&actions);
}

const FAKE: &str = "fake-value\n  second line";

fn secret_ask(secret: serde_json::Value) -> serde_json::Value {
    json!({"id": "ask-s", "kind": "question", "tool": "request_user_input", "title": "Deploy", "questions": [
        {"question": "What is the token?", "options": [], "secret": secret},
        {"question": "Which region?", "options": [{"id": "east", "label": "East"}, {"id": "west", "label": "West"}], "secret": false},
    ]})
}

fn asked_for_a_secret(dir: &Dir, secret: serde_json::Value, answered: Arc<AtomicBool>, actions: &Actions) -> Runtime<App> {
    asked_as(dir, secret_ask(secret), answered, actions)
}

fn asked_as(dir: &Dir, ask: serde_json::Value, answered: Arc<AtomicBool>, actions: &Actions) -> Runtime<App> {
    let lead = session("lead", 0, json!({"attention": {"kind": "question", "reason": "What is the token?"}}));
    let mut raw = recorded(1, vec![session("other", 1, json!({})), lead]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "codex"}])).unwrap();
    let mut app = app(Vec::new(), dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let base = daemon_listing(ask, None, answered, actions.clone());
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("lead"));
    });
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| !r.is_empty()));
    settle(&mut rt);
    open_decisions(&mut rt);
    rt.update(|_, tx| tx.focus("other-ask-s|0", true));
    settle(&mut rt);
    rt
}

fn seen(rt: &Runtime<App>, words: &str) -> bool {
    rt.elements().iter().any(|e| format!("{e:?}").contains(words))
}

#[test]
fn a_secret_answer_is_hidden_kept_nowhere_and_sent_whole() {
    if !isolated("lead_ask::a_secret_answer_is_hidden_kept_nowhere_and_sent_whole") {
        return;
    }
    let dir = Dir::new("secret-answer");
    let actions = Actions::default();
    let mut rt = asked_for_a_secret(&dir, json!(true), Arc::new(AtomicBool::new(false)), &actions);
    rt.paste(FAKE);
    settle(&mut rt);
    assert!(rt.state.typed.is_empty() && rt.state.composer.text.is_empty(), "the words go into neither the ordinary answers nor the message box");
    assert!(!seen(&rt, "fake-value"), "nothing on screen, or read out, shows it");
    assert!(!crate::over::layout::encode(&rt.state).contains("fake-value"), "and the saved layout doesn't hold it");
    let eye = |rt: &Runtime<App>| rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("reveal-ask-s|0")).and_then(|e| e.label.map(|l| l.to_string()));
    assert_eq!(eye(&rt).as_deref(), Some("Show answer"));
    press(&mut rt, "reveal-ask-s|0");
    settle(&mut rt);
    assert_eq!(eye(&rt).as_deref(), Some("Hide answer"), "the button shows it and offers to hide it again");
    press(&mut rt, "reveal-ask-s|0");
    settle(&mut rt);
    assert_eq!(eye(&rt).as_deref(), Some("Show answer"));
    press(&mut rt, "pick-east");
    calm(&mut rt);
    scroll_questions(&mut rt, -800.0);
    press(&mut rt, "pick-submit");
    until(&mut rt, |s| s.answering.is_none() && s.requests.get("lead").is_some_and(|r| r.is_empty()));
    settle(&mut rt);
    let sent = actions.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "one answer goes out: {sent:?}");
    assert_eq!((&sent[0]["decision"]["answers"]["What is the token?"], &sent[0]["decision"]["choices"]), (&json!(FAKE), &json!(["east"])), "with every line as it was pasted");
    assert!(!rt.state.secrets.holds_words(), "and the app forgets it once it is sent");
}

#[test]
fn return_sends_a_secret_answer_when_it_is_the_only_question() {
    if !isolated("lead_ask::return_sends_a_secret_answer_when_it_is_the_only_question") {
        return;
    }
    for revealed in [false, true] {
        let dir = Dir::new("secret-only");
        let actions = Actions::default();
        let mut only = secret_ask(json!(true));
        only["questions"].as_array_mut().unwrap().truncate(1);
        let mut rt = asked_as(&dir, only, Arc::new(AtomicBool::new(false)), &actions);
        rt.paste("one-line");
        settle(&mut rt);
        if revealed {
            press(&mut rt, "reveal-ask-s|0");
            rt.update(|_, tx| tx.focus("other-ask-s|0", true));
            settle(&mut rt);
        }
        rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods::default() });
        until(&mut rt, |_| actions.lock().unwrap().len() == 1);
        assert_eq!(actions.lock().unwrap()[0]["decision"]["answers"]["What is the token?"], json!("one-line"));
        settle(&mut rt);
        assert!(!rt.state.secrets.holds_words());
    }
}

#[test]
fn a_secret_answer_is_forgotten_when_its_question_closes_elsewhere_and_an_ordinary_one_is_shown() {
    if !isolated("lead_ask::a_secret_answer_is_forgotten_when_its_question_closes_elsewhere_and_an_ordinary_one_is_shown") {
        return;
    }
    let dir = Dir::new("secret-closed");
    let answered = Arc::new(AtomicBool::new(false));
    let mut rt = asked_for_a_secret(&dir, json!(true), answered.clone(), &Actions::default());
    rt.paste(FAKE);
    settle(&mut rt);
    assert!(rt.state.secrets.holds_words());
    answered.store(true, Ordering::SeqCst);
    send(&rt, snapshot(2, vec![session("other", 1, json!({})), session("lead", 0, json!({}))], None));
    until(&mut rt, |s| s.requests.get("lead").is_none_or(|r| r.is_empty()));
    settle(&mut rt);
    assert!(!rt.state.secrets.holds_words(), "nothing typed outlives the question");
    for ordinary in [json!(false), json!(null)] {
        let dir = Dir::new("secret-not");
        let mut rt = asked_for_a_secret(&dir, ordinary, Arc::new(AtomicBool::new(false)), &Actions::default());
        rt.paste("eu-1");
        settle(&mut rt);
        assert_eq!(rt.state.typed.get("ask-s|0").map(|t| t.text.as_str()), Some("eu-1"), "an answer nobody marked secret is an ordinary one");
        assert!(rt.find("reveal-ask-s|0").is_none());
    }
}

#[test]
fn a_secret_answer_outlasts_a_question_list_read_without_the_agent() {
    if !isolated("lead_ask::a_secret_answer_outlasts_a_question_list_read_without_the_agent") {
        return;
    }
    let dir = Dir::new("secret-partial");
    let mut rt = asked_for_a_secret(&dir, json!(true), Arc::new(AtomicBool::new(false)), &Actions::default());
    rt.paste(FAKE);
    settle(&mut rt);
    rt.update(|s, _| s.hosts.connected(feed::catalog::Client::new("http://127.0.0.1:1", "t")));
    let later = |secs| std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let open: feed::catalog::OpenRequest = serde_json::from_value(secret_ask(json!(true))).unwrap();
    send(&rt, Bg::RequestsInPart("lead".into(), Vec::new(), later(1)));
    settle(&mut rt);
    assert!(!shown(&rt, "other-ask-s|0"));
    assert!(rt.state.secrets.holds_words(), "the agent couldn't be read, so the question may still be open");
    send(&rt, Bg::Requests("lead".into(), vec![open], later(2)));
    settle(&mut rt);
    open_decisions(&mut rt);
    assert!(shown(&rt, "other-ask-s|0") && rt.state.secrets.holds_words(), "it is back with what was typed");
    send(&rt, Bg::RequestsInPart("lead".into(), Vec::new(), later(3)));
    settle(&mut rt);
    send(&rt, Bg::Requests("lead".into(), Vec::new(), later(2)));
    settle(&mut rt);
    assert!(rt.state.secrets.holds_words(), "an older list says nothing");
    send(&rt, Bg::Requests("lead".into(), Vec::new(), later(4)));
    settle(&mut rt);
    assert!(!rt.state.secrets.holds_words(), "a whole list without it means it is closed");
}

#[test]
fn a_secret_answer_follows_its_chat_to_a_new_id() {
    if !isolated("lead_ask::a_secret_answer_follows_its_chat_to_a_new_id") {
        return;
    }
    let dir = Dir::new("secret-rekeyed");
    let answered = Arc::new(AtomicBool::new(false));
    let mut rt = asked_for_a_secret(&dir, json!(true), answered.clone(), &Actions::default());
    rt.paste(FAKE);
    settle(&mut rt);
    let later = |secs| std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let open: feed::catalog::OpenRequest = serde_json::from_value(secret_ask(json!(true))).unwrap();
    let reads = rt.state.request_reads.asked();
    rt.update(|s, _| {
        s.rekeyed.insert("lead".into(), "lead-2".into());
        s.requests.remove("lead");
    });
    send(&rt, Bg::Requests("lead-2".into(), vec![open], later(5)));
    send(&rt, Bg::Requests("lead".into(), Vec::new(), later(4)));
    settle(&mut rt);
    assert!(rt.state.secrets.holds_words(), "an older list under the old id says nothing");
    assert_eq!(rt.state.request_reads.asked(), reads);
    answered.store(true, Ordering::SeqCst);
    send(&rt, Bg::RequestsInPart("lead-2".into(), Vec::new(), later(6)));
    settle(&mut rt);
    assert!(rt.state.secrets.holds_words() && rt.state.request_reads.asked() > reads, "the app asks whether it is closed");
    send(&rt, Bg::Requests("lead-2".into(), Vec::new(), later(7)));
    settle(&mut rt);
    assert!(!rt.state.secrets.holds_words());
}

#[test]
fn a_secret_answer_stays_behind_when_switching_computers() {
    if !isolated("lead_ask::a_secret_answer_stays_behind_when_switching_computers") {
        return;
    }
    let dir = Dir::new("secret-switch");
    let mut rt = asked_for_a_secret(&dir, json!(true), Arc::new(AtomicBool::new(false)), &Actions::default());
    rt.paste(FAKE);
    settle(&mut rt);
    assert!(rt.state.secrets.holds_words());
    rt.update(|s, _| {
        s.typed.insert("ask-1|0".into(), rune::TextEdit::new("ordinary"));
        crate::pairing::switch::signed_out(s);
    });
    assert_eq!(rt.state.typed.values().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["ordinary"], "only the ordinary answer goes along");
    assert!(!rt.state.secrets.holds_words());
    assert!(rt.state.composer.text.is_empty() && !crate::over::layout::encode(&rt.state).contains("fake-value"));
}

#[test]
fn a_secret_question_the_daemon_never_delivered_is_open_again_with_an_empty_field() {
    if !isolated("lead_ask::a_secret_question_the_daemon_never_delivered_is_open_again_with_an_empty_field") {
        return;
    }
    let dir = Dir::new("secret-undelivered");
    let actions = Actions::default();
    let mut rt = asked_for_a_secret(&dir, json!(true), Arc::new(AtomicBool::new(false)), &actions);
    rt.paste(FAKE);
    settle(&mut rt);
    press(&mut rt, "pick-east");
    calm(&mut rt);
    scroll_questions(&mut rt, -800.0);
    press(&mut rt, "pick-submit");
    until(&mut rt, |s| s.answering.is_none() && s.settled.get("ask-s").is_some_and(Option::is_some));
    settle(&mut rt);
    assert!(!rt.state.secrets.holds_words(), "the words are gone once the daemon takes them");
    let again: feed::catalog::OpenRequest = serde_json::from_value(secret_ask(json!(true))).unwrap();
    let later = |secs| std::time::Instant::now() + std::time::Duration::from_secs(secs);
    send(&rt, Bg::Requests("lead".into(), vec![again.clone()], later(1)));
    settle(&mut rt);
    assert!(!shown(&rt, "other-ask-s|0"), "a list read just after the answer may still hold the question");
    send(&rt, Bg::Requests("lead".into(), vec![again], later(20)));
    settle(&mut rt);
    open_decisions(&mut rt);
    assert!(shown(&rt, "other-ask-s|0"), "but one that is still there later was never answered");
    assert!(!shown(&rt, "answer-sent") && rt.state.status_line.get("lead").is_none() && !says(&rt, "Sending"), "so nothing says it was sent: {:?}", rt.state.status_line);
    assert!(!seen(&rt, "fake-value"));
    assert!(!rt.state.secrets.holds_words(), "and its field starts empty");
    rt.update(|_, tx| tx.focus("other-ask-s|0", true));
    rt.paste("again");
    settle(&mut rt);
    scroll_questions(&mut rt, -800.0);
    press(&mut rt, "pick-submit");
    until(&mut rt, |_| actions.lock().unwrap().len() == 2);
    assert_eq!(actions.lock().unwrap()[1]["decision"]["answers"]["What is the token?"], json!("again"), "and it takes a new answer");
}

#[test]
fn a_secret_answer_in_the_decisions_list_that_never_arrived_can_be_given_again() {
    if !isolated("lead_ask::a_secret_answer_in_the_decisions_list_that_never_arrived_can_be_given_again") {
        return;
    }
    let dir = Dir::new("secret-decision");
    let mut rt = asked_for_a_secret(&dir, json!(true), Arc::new(AtomicBool::new(false)), &Actions::default());
    rt.paste(FAKE);
    settle(&mut rt);
    let listed = |request: serde_json::Value| -> feed::decisions::Decision {
        let id = request["id"].as_str().unwrap().to_string();
        serde_json::from_value(json!({"key": format!("request:lead:{id}"), "group": "waiting", "sessionId": "lead", "projectId": "p1", "kind": "question", "reason": "?", "since": "2026-11-27T08:40:00Z", "answerable": true, "requests": [request]})).unwrap()
    };
    let (secret, ordinary) = (listed(secret_ask(json!(true))), listed(ask()));
    let both = vec![secret.clone(), ordinary.clone()];
    let later = |secs| std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let read = |rt: &mut Runtime<App>, at| {
        let both = both.clone();
        rt.update(move |s, _| crate::over::inbox::read_for_test(s, at, both));
        settle(rt);
    };
    read(&mut rt, later(0));
    rt.update({
        let (secret, ordinary) = (secret.clone(), ordinary.clone());
        move |s, _| {
            crate::over::inbox::unsure_for_test(s, &secret, "ask-s");
            crate::over::inbox::unsure_for_test(s, &ordinary, "ask-1");
        }
    });
    settle(&mut rt);
    let held = |rt: &Runtime<App>| (crate::over::inbox::held(&rt.state, &secret, "ask-s"), crate::over::inbox::held(&rt.state, &ordinary, "ask-1"));
    assert!(!rt.state.secrets.holds_words(), "the words are gone once they may have been sent");
    assert_eq!(held(&rt), (true, true));
    read(&mut rt, later(2));
    assert_eq!(held(&rt), (true, true), "a list read just after may not know of the answer yet");
    read(&mut rt, later(20));
    assert_eq!(held(&rt), (false, true), "one still listed later never got its answer, so it can be given again");
    let notes: Vec<&String> = rt.state.ov.inbox.notes.keys().collect();
    assert_eq!(notes, vec![&ordinary.id()], "and nothing says it was sent");
}
