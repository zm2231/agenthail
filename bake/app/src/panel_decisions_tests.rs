use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use super::rows_memo_lines::settle;
use super::*;

const DECISIONS_TAB: &str = "panel-tab-decisions";

fn ask(session: &str, question: &str) -> serde_json::Value {
    let (yes, no) = (format!("{session}-yes"), format!("{session}-no"));
    json!({"id": format!("ask-{session}"), "kind": "ask", "title": question, "questions": [{"question": question, "options": [{"id": yes, "label": "Yes"}, {"id": no, "label": "No"}]}], "actions": [{"id": yes, "title": "Yes"}, {"id": no, "title": "No"}]})
}

fn listed(session: &str, question: &str) -> serde_json::Value {
    json!({"group": "waiting", "key": format!("ask:ask-{session}"), "sessionId": session, "projectId": "p1", "kind": "ask", "reason": question, "since": "2026-12-19T08:58:00Z", "answerable": true, "requests": [ask(session, question)]})
}

fn asking(id: &str, minutes_ago: u64, question: &str) -> Session {
    session(id, minutes_ago, json!({"attention": {"kind": "ask", "reason": question}, "ask": {"id": format!("ask-{id}"), "routedTo": "person", "askedAt": "2026-12-19T08:58:00Z"}, "turnState": {"state": "waiting_person", "source": "facts"}}))
}

fn approval() -> serde_json::Value {
    json!({"id": "perm-1", "kind": "approval", "tool": "Bash", "title": "Run git push", "actions": [{"id": "allow", "title": "Allow"}, {"id": "deny", "title": "Deny"}]})
}

const ASKS: [(&str, &str); 2] = [("w1", "Ship the parser first?"), ("w2", "Drop the old flag?")];

pub(super) type Answered = Arc<Mutex<HashSet<String>>>;

fn daemon(answered: Answered) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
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
            let open: Vec<(&str, &str)> = ASKS.into_iter().filter(|(id, _)| !answered.lock().unwrap().contains(*id)).collect();
            let (status, body) = match path.split('?').next().unwrap_or_default() {
                "/api/v1/requests" if path.contains("sessionId=lead") && !answered.lock().unwrap().contains("lead") => (200, json!({"requests": [approval()]})),
                "/api/v1/requests" => (200, json!({"requests": open.iter().filter(|(id, _)| path.contains(&format!("sessionId={id}"))).map(|(id, q)| ask(id, q)).collect::<Vec<_>>()})),
                "/api/v1/decisions" => (200, json!({"decisions": open.iter().map(|(id, q)| listed(id, q)).collect::<Vec<_>>(), "leadHandling": []})),
                "/api/v1/actions" => {
                    let action: serde_json::Value = serde_json::from_slice(&sent).unwrap_or_default();
                    answered.lock().unwrap().insert(action["sessionId"].as_str().unwrap_or_default().to_string());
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

fn crew(dir: &Dir) -> (Runtime<App>, Answered) {
    crew_in(dir, (1440.0, 900.0))
}

pub(super) fn crew_in(dir: &Dir, size: (f32, f32)) -> (Runtime<App>, Answered) {
    let mut raw = recorded(1, vec![session("lead", 0, json!({})), asking("w1", 1, ASKS[0].1), asking("w2", 2, ASKS[1].1), session("quiet", 3, json!({}))]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = app(Vec::new(), dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, size);
    let answered = Answered::default();
    let base = daemon(answered.clone());
    let decisions: Vec<feed::decisions::Decision> = ASKS.iter().map(|(id, q)| serde_json::from_value(listed(id, q)).unwrap()).collect();
    rt.update(move |s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        let here = feed::decisions::Part { read: true, decided: true, ..Default::default() };
        s.ov.inbox.inbox = Some(feed::decisions::Inbox { read: vec![String::new()], decided: vec![String::new()], parts: vec![here], decisions, ..Default::default() });
        let now = std::time::Instant::now();
        s.ov.inbox.read_here = Some(now);
        s.ov.inbox.decided.insert(String::new(), now);
        crate::rebuild(s);
    });
    settle(&mut rt);
    (rt, answered)
}

pub(super) fn open_panel(rt: &mut Runtime<App>, id: &str) {
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session(id)));
    settle(rt);
    rt.update(|s, _| s.ov.inspector.set_open(true));
    settle(rt);
}

fn card(rt: &Runtime<App>, session: &str) -> String {
    let d = rt.state.ov.inbox.inbox.as_ref().unwrap().decisions.iter().find(|d| d.session_id == session).unwrap_or_else(|| panic!("{session} has a listed decision"));
    format!("ask-card-{}", d.id())
}

fn within(rt: &Runtime<App>, scope: &str, key: &str) -> Option<(f32, f32)> {
    rt.elements().iter().find(|e| !e.exiting && e.path.contains(&format!("{scope}/")) && e.key.as_deref() == Some(key)).map(|e| (e.rect[0] + e.rect[2] / 2.0, e.rect[1] + e.rect[3] / 2.0))
}

fn shown_in(rt: &Runtime<App>, scope: &str, key: &str) -> bool {
    within(rt, scope, key).is_some()
}

fn press_in(rt: &mut Runtime<App>, scope: &str, key: &str) {
    let (x, y) = within(rt, scope, key).unwrap_or_else(|| panic!("{key} is on screen inside {scope}"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn tab_title(rt: &Runtime<App>) -> Option<String> {
    let x = crate::session(&rt.state, rt.state.selected()?)?;
    crate::ui::panel::entries(&rt.state, x).into_iter().find(|e| e.id == crate::ui::panel_decisions::DECISIONS).map(|e| e.title)
}

#[test]
fn a_leads_decisions_tab_lists_its_crews_asks_and_an_answer_anywhere_clears_both_places() {
    if !isolated("panel_decisions::a_leads_decisions_tab_lists_its_crews_asks_and_an_answer_anywhere_clears_both_places") {
        return;
    }
    let dir = Dir::new("panel-decisions-lead");
    let (mut rt, answered) = crew(&dir);
    let (w1, w2) = (card(&rt, "w1"), card(&rt, "w2"));
    open_panel(&mut rt, "lead");
    assert_eq!(tab_title(&rt).as_deref(), Some("Decisions · 2"), "the lead's tab counts both routed crew asks");
    rt.update(|s, _| crate::ui::panel::select(s, crate::ui::panel_decisions::DECISIONS));
    settle(&mut rt);
    assert!(shown_in(&rt, "panel-decisions", &w1) && shown_in(&rt, "panel-decisions", &w2), "both asks are cards in the tab");

    press_in(&mut rt, &w1, "pick-w1-yes");
    press_in(&mut rt, &w1, "pick-submit");
    until(&mut rt, |s| s.ov.inbox.inbox.as_ref().is_some_and(|i| i.decisions.iter().all(|d| d.session_id != "w1")));
    settle(&mut rt);
    assert_eq!(*answered.lock().unwrap(), HashSet::from(["w1".to_string()]), "the answer went to w1's ask");
    assert!(!shown_in(&rt, "panel-decisions", &w1), "the answered ask leaves the tab");
    assert!(shown_in(&rt, "panel-decisions", &w2), "the other ask stays");
    assert_eq!(tab_title(&rt).as_deref(), Some("Decisions · 1"));

    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::project("p1")));
    settle(&mut rt);
    assert!(rt.find(&w1).is_none(), "the project page no longer shows the ask answered from the tab");
    assert!(rt.find(&w2).is_some(), "and still shows the open one");
    press_in(&mut rt, &w2, "pick-w2-no");
    press_in(&mut rt, &w2, "pick-submit");
    until(&mut rt, |s| s.ov.inbox.inbox.as_ref().is_some_and(|i| i.decisions.is_empty()));

    open_panel(&mut rt, "lead");
    assert_eq!(tab_title(&rt).as_deref(), Some("Decisions"), "answered on the project page, the tab stays without a count");
    assert!(rt.find(DECISIONS_TAB).is_some());
    rt.update(|s, _| crate::ui::panel::select(s, crate::ui::panel_decisions::DECISIONS));
    settle(&mut rt);
    assert!(rt.elements().iter().any(|e| !e.exiting && e.text.as_deref() == Some("Nothing waiting on you")), "and says nothing is waiting");
}

fn line(rt: &Runtime<App>) -> Option<String> {
    rt.elements().into_iter().find(|e| !e.exiting && e.path.contains("question-line/") && e.text.is_some()).and_then(|e| e.text)
}

fn in_chat(rt: &Runtime<App>, key: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some(key) && !e.path.contains("/panel/"))
}

#[test]
fn the_decisions_tab_is_always_there_and_holds_the_chats_own_question() {
    if !isolated("panel_decisions::the_decisions_tab_is_always_there_and_holds_the_chats_own_question") {
        return;
    }
    let dir = Dir::new("panel-decisions-own");
    let (mut rt, _) = crew(&dir);
    open_panel(&mut rt, "quiet");
    assert_eq!(tab_title(&rt).as_deref(), Some("Decisions"), "a chat with nothing open still has the tab, without a count");
    rt.update(|s, _| crate::ui::panel::select(s, crate::ui::panel_decisions::DECISIONS));
    settle(&mut rt);
    assert!(rt.elements().iter().any(|e| !e.exiting && e.text.as_deref() == Some("Nothing waiting on you")), "its empty tab says so");

    open_panel(&mut rt, "w2");
    until(&mut rt, |s| s.requests.get("w2").is_some_and(|r| !r.is_empty()));
    settle(&mut rt);
    assert_eq!(tab_title(&rt).as_deref(), Some("Decisions · 1"), "a worker's tab counts its own ask");
    rt.update(|s, _| crate::ui::panel::select(s, crate::ui::panel_decisions::DECISIONS));
    settle(&mut rt);
    assert!(shown_in(&rt, "panel-decisions", "waiting-card"), "its question is answered in the tab");
    assert!(shown_in(&rt, "panel-decisions", "pick-w2-yes"), "with its options");
    assert!(!shown_in(&rt, "panel-decisions", &card(&rt, "w1")), "and not another worker's");
}

#[test]
fn a_question_in_the_chat_is_one_line_that_opens_the_decisions_tab() {
    if !isolated("panel_decisions::a_question_in_the_chat_is_one_line_that_opens_the_decisions_tab") {
        return;
    }
    let dir = Dir::new("panel-decisions-line");
    let (mut rt, _) = crew(&dir);
    rt.update(|s, _| {
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("w2"));
        s.ov.inspector.set_open(false);
    });
    until(&mut rt, |s| s.requests.get("w2").is_some_and(|r| !r.is_empty()));
    settle(&mut rt);
    assert_eq!(line(&rt).as_deref(), Some("Waiting on you · 1 question"), "the chat shows one amber line");
    assert!(!in_chat(&rt, "waiting-card"), "and no question card");
    rt.update(|s, _| s.ov.inspector.set_open(true));
    settle(&mut rt);
    assert!(line(&rt).is_some() && !in_chat(&rt, "waiting-card"), "with the panel open on Overview it is still one line");

    rt.update(|s, _| s.ov.inspector.set_open(false));
    settle(&mut rt);
    let (x, y) = rt.find("question-line").expect("the line is shown");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert!(rt.state.ov.inspector.is_open() && rt.state.tab == crate::ui::panel_decisions::DECISIONS, "pressing it opens the panel on Decisions");
    assert!(shown_in(&rt, "panel-decisions", "waiting-card"), "where the question is");
}

#[test]
fn a_decisions_link_to_a_waiting_chat_opens_its_question_in_the_tab() {
    if !isolated("panel_decisions::a_decisions_link_to_a_waiting_chat_opens_its_question_in_the_tab") {
        return;
    }
    let dir = Dir::new("panel-decisions-link");
    let (mut rt, _) = crew(&dir);
    rt.update(|s, tx| crate::link::on_open_url(s, &format!("{}://session/w2/decisions", crate::link::SCHEME), tx));
    until(&mut rt, |s| s.requests.get("w2").is_some_and(|r| !r.is_empty()));
    settle(&mut rt);
    assert_eq!(rt.state.selected(), Some("w2"));
    assert!(shown_in(&rt, "panel-decisions", "waiting-card"), "the link opens the question in the Decisions tab");
    assert!(line(&rt).is_some() && !in_chat(&rt, "waiting-card"), "and the chat keeps its one line");
}

#[test]
fn a_permission_approval_stays_in_the_chat() {
    if !isolated("panel_decisions::a_permission_approval_stays_in_the_chat") {
        return;
    }
    let dir = Dir::new("panel-decisions-approval");
    let (mut rt, _) = crew(&dir);
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("quiet")));
    settle(&mut rt);
    let approval: feed::catalog::OpenRequest = serde_json::from_value(json!({"id": "perm-1", "kind": "approval", "tool": "Bash", "title": "Run git push", "actions": [{"id": "allow", "title": "Allow"}, {"id": "deny", "title": "Deny"}]})).unwrap();
    send(&rt, Bg::Requests("quiet".into(), vec![approval], std::time::Instant::now() + std::time::Duration::from_secs(60)));
    settle(&mut rt);
    assert!(in_chat(&rt, "waiting-card"), "an approval holding the turn keeps its card in the chat");
    assert!(line(&rt).is_none(), "and is not a question line");
}

#[test]
fn answering_the_tab_or_the_chats_own_approval_leaves_the_other_waiting() {
    if !isolated("panel_decisions::answering_the_tab_or_the_chats_own_approval_leaves_the_other_waiting") {
        return;
    }
    let dir = Dir::new("panel-decisions-beside");
    let (mut rt, answered) = crew(&dir);
    let (w1, w2) = (card(&rt, "w1"), card(&rt, "w2"));
    open_panel(&mut rt, "lead");
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| !r.is_empty()));
    rt.update(|s, _| crate::ui::panel::select(s, crate::ui::panel_decisions::DECISIONS));
    settle(&mut rt);
    assert!(in_chat(&rt, "waiting-card") && shown_in(&rt, "panel-decisions", &w1), "the lead's approval is in its chat, beside the tab with its crew's asks");

    press_in(&mut rt, &w1, "pick-w1-yes");
    press_in(&mut rt, &w1, "pick-submit");
    until(&mut rt, |s| s.ov.inbox.inbox.as_ref().is_some_and(|i| i.decisions.iter().all(|d| d.session_id != "w1")));
    settle(&mut rt);
    assert_eq!(*answered.lock().unwrap(), HashSet::from(["w1".to_string()]), "the tab's answer went only to w1");
    assert!(in_chat(&rt, "waiting-card") && rt.state.requests.get("lead").is_some_and(|r| !r.is_empty()), "the chat's own approval still waits");

    let (x, y) = rt.elements().iter().find(|e| !e.exiting && e.key.as_deref() == Some("choice-0") && e.path.contains("waiting-card/") && !e.path.contains("/panel/")).map(|e| (e.rect[0] + e.rect[2] / 2.0, e.rect[1] + e.rect[3] / 2.0)).expect("the approval's Allow is in the chat");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    until(&mut rt, |s| s.requests.get("lead").is_none_or(|r| r.is_empty()));
    settle(&mut rt);
    assert_eq!(*answered.lock().unwrap(), HashSet::from(["w1".to_string(), "lead".to_string()]), "Allow went only to the lead's approval");
    assert!(shown_in(&rt, "panel-decisions", &w2), "and the tab still holds w2's ask");
    assert!(rt.state.ov.inbox.inbox.as_ref().is_some_and(|i| i.decisions.iter().any(|d| d.session_id == "w2")), "which is still listed as waiting");
}

#[test]
fn a_chat_that_ended_waiting_on_you_shows_its_reason_on_the_card_and_the_line() {
    if !isolated("panel_decisions::a_chat_that_ended_waiting_on_you_shows_its_reason_on_the_card_and_the_line") {
        return;
    }
    let dir = Dir::new("panel-decisions-reason");
    let reason = "Zain: the 11 go-live decisions in the launch plan, starting with model routing";
    let ended = session("ended", 1, json!({"endTurn": {"headline": reason, "at": "2026-12-19T08:58:00Z"}, "attention": {"kind": "ask", "reason": reason}, "turnState": {"state": "waiting_person", "source": "facts"}}));
    let mut app = app(Vec::new(), &dir);
    app.ov = crate::over::Over::new(Overview::recorded(recorded(1, vec![ended])), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    rt.update(|s, _| {
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("ended"));
        crate::load_pane(s, "ended");
        let items: Vec<feed::Item> = serde_json::from_value(json!([
            {"id": "u1", "kind": "message", "role": "user", "text": "Get the launch ready."},
            {"id": "a1", "kind": "message", "role": "assistant", "text": "The plan is written up.\n\nTwo things about how it ran:\n\n- No update was needed\n- The checks passed"},
        ]))
        .unwrap();
        if let Some(pane) = s.panes.get_mut("ended") {
            pane.transcript.prepend(items);
            pane.rebuild(&mut 0);
        }
        s.ov.inspector.set_open(false);
    });
    settle(&mut rt);
    assert_eq!(line(&rt), Some(format!("Waiting on you · {reason}")), "the chat's line names what it waits on");
    open_panel(&mut rt, "ended");
    rt.update(|s, _| crate::ui::panel::select(s, crate::ui::panel_decisions::DECISIONS));
    settle(&mut rt);
    let card: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("own-asks/") && e.text.is_some()).filter_map(|e| e.text).collect();
    assert!(card.iter().any(|t| t == reason), "the card says the same words: {card:?}");
    assert!(!card.iter().any(|t| t.contains("Two things") || t.contains("- No update")), "and not the last paragraph of the reply: {card:?}");
}
