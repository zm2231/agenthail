//! One question on two cards: its chat's own, in the panel, and its decision's, on Home.
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agenthail_ui::nav::Route;
use feed::request::Response;

use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Reply {
    Ok,
    Refused,
    /// It may have got there.
    Lost,
}

/// A server that has questions, answers as it's told to, and can be made to hold what it's asked.
#[derive(Clone)]
struct Server {
    client: feed::catalog::Client,
    open: Arc<Mutex<Vec<serde_json::Value>>>,
    sent: Arc<Mutex<Vec<serde_json::Value>>>,
    reply: Arc<Mutex<Reply>>,
    holds: Arc<AtomicBool>,
    /// What it answered to each key, which it answers again.
    receipts: Arc<Mutex<HashMap<String, (u16, serde_json::Value)>>>,
    comments: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn new(open: Vec<serde_json::Value>) -> Server {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = feed::catalog::Client::new(&format!("http://{}", listener.local_addr().unwrap()), "t");
        let server = Server { client, open: Arc::new(Mutex::new(open)), sent: Arc::default(), reply: Arc::new(Mutex::new(Reply::Ok)), holds: Arc::default(), receipts: Arc::default(), comments: Arc::default() };
        let theirs = server.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let server = theirs.clone();
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    let _ = reader.read_line(&mut line);
                    let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
                    let mut length = 0usize;
                    let mut key = String::new();
                    loop {
                        let mut header = String::new();
                        if reader.read_line(&mut header).unwrap_or(0) < 3 {
                            break;
                        }
                        if let Some((_, k)) = header.trim_end().split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("idempotency-key")) {
                            key = k.trim().to_string();
                        }
                        if let Some((_, n)) = header.trim_end().split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("content-length")) {
                            length = n.trim().parse().unwrap_or(0);
                        }
                    }
                    let mut body = vec![0; length];
                    let _ = std::io::Read::read_exact(&mut reader, &mut body);
                    let acts = path.starts_with("/api/v1/actions");
                    if acts {
                        server.sent.lock().unwrap().push(serde_json::from_slice(&body).unwrap_or_default());
                    }
                    while server.holds.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    let (status, reply) = if acts { server.act(&key, &body) } else { server.answer(&path) };
                    let reply = reply.to_string();
                    let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
                });
            }
        });
        server
    }

    fn act(&self, key: &str, body: &[u8]) -> (u16, serde_json::Value) {
        let reply = *self.reply.lock().unwrap();
        if let Some(before) = self.receipts.lock().unwrap().get(key) {
            return before.clone();
        }
        let action: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
        let ok = (200, json!({"ok": true}));
        let (kept, said) = match reply {
            Reply::Refused => (None, (400, json!({"error": {"code": "invalid_request", "message": "pick another"}}))),
            Reply::Lost => (Some(ok), (504, json!({"error": {"code": "timeout", "message": "no reply yet"}}))),
            Reply::Ok => (None, ok),
        };
        if action["action"] == "decision-comment" {
            if matches!(reply, Reply::Ok | Reply::Lost) {
                self.comments.lock().unwrap().push(action["message"].as_str().unwrap().to_string());
            }
        } else if reply == Reply::Ok {
            let mut open = self.open.lock().unwrap();
            open.iter_mut().for_each(|d| d["requests"].as_array_mut().unwrap().retain(|r| r["id"] != action["requestId"]));
            open.retain(|d| !d["requests"].as_array().unwrap().is_empty());
        }
        self.receipts.lock().unwrap().insert(key.to_string(), kept.unwrap_or_else(|| said.clone()));
        said
    }

    fn answer(&self, path: &str) -> (u16, serde_json::Value) {
        let open = self.open.lock().unwrap();
        if path.starts_with("/api/v1/decisions") {
            return (200, json!({"decisions": *open, "leadHandling": []}));
        }
        if path.starts_with("/api/v1/requests") {
            let of = |d: &&serde_json::Value| path.contains(&format!("sessionId={}", d["sessionId"].as_str().unwrap()));
            let asked: Vec<_> = open.iter().filter(of).flat_map(|d| d["requests"].as_array().unwrap().clone()).collect();
            return (200, json!({"requests": asked}));
        }
        (404, json!({"error": {"code": "unknown_route", "message": "no"}}))
    }

    fn sent(&self) -> usize {
        self.sent.lock().unwrap().len()
    }
}

fn ask(id: &str) -> serde_json::Value {
    json!({"id": id, "kind": "question", "tool": "request_user_input", "title": "Which region?", "questions": [{"question": "Which region?", "options": [{"id": "east", "label": "East"}, {"id": "west", "label": "West"}]}]})
}

fn listed(chat: &str, asks: &[&str]) -> serde_json::Value {
    json!({"key": format!("ask:{chat}"), "group": "waiting", "sessionId": chat, "sessionAlias": chat, "projectId": "p1", "kind": "question", "reason": "Which region?", "since": "2026-11-27T08:58:00Z", "answerable": true, "requests": asks.iter().map(|id| ask(id)).collect::<Vec<_>>()})
}

fn opened(dir: &Dir, chats: &[&str], open: Vec<serde_json::Value>) -> (Runtime<App>, Server) {
    let waits = |id: &&str| session(id, 0, json!({"attention": {"kind": "question", "reason": "Which region?"}}));
    let mut rt = runtime(app(chats.iter().map(waits).collect(), dir), (1440.0, 900.0));
    let server = Server::new(open);
    let (client, first) = (server.client.clone(), chats[0].to_string());
    rt.update(move |s, _| {
        s.hosts.connected(client);
        crate::over::nav::go(s, Route::Session { id: first });
        crate::over::inbox::refresh(s.hosts.client().unwrap(), &s.ov.inbox);
    });
    let chats: Vec<String> = chats.iter().map(|x| x.to_string()).collect();
    rt.update(|s, _| chats.iter().for_each(|id| crate::fetch_requests(s, id)));
    until(&mut rt, |s| s.ov.inbox.inbox.is_some() && chats.iter().all(|id| s.requests.get(id).is_some_and(|r| !r.is_empty())));
    settle(&mut rt);
    (rt, server)
}

fn east() -> Response {
    Response::picks(vec!["east".into()], Default::default())
}

fn on_its_card(s: &mut App, chat: &str, request: &str) {
    crate::answer_request(s, chat, request, east());
}

fn decision(s: &App, chat: &str) -> Option<feed::decisions::Decision> {
    s.ov.inbox.inbox.as_ref()?.decisions.iter().find(|d| d.session_id == chat).cloned()
}

fn on_the_decision(s: &mut App, chat: &str, request: &str) {
    if let Some(d) = decision(s, chat) {
        crate::over::inbox::answer(s, &d, request, east());
    }
}

/// Until nothing is on its way.
fn done(rt: &mut Runtime<App>) {
    until(rt, |s| s.answering.is_none() && s.ov.inbox.acting.is_empty());
    rt.frame(DT);
}

fn a_moment(rt: &mut Runtime<App>) {
    std::thread::sleep(Duration::from_millis(120));
    rt.frame(DT);
}

fn on_a_card(s: &mut App, own: bool) {
    if own { on_its_card(s, "a", "ask-1") } else { on_the_decision(s, "a", "ask-1") }
}

#[test]
fn a_question_answered_on_one_card_isnt_answered_again_on_the_other() {
    if !isolated("answers::a_question_answered_on_one_card_isnt_answered_again_on_the_other") {
        return;
    }
    for own_first in [true, false] {
        for reply in [Reply::Ok, Reply::Lost, Reply::Refused] {
            let dir = Dir::new("answered-once");
            let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
            *server.reply.lock().unwrap() = reply;
            server.holds.store(true, Ordering::SeqCst);
            rt.update(|s, _| on_a_card(s, own_first));
            rt.update(|s, _| on_a_card(s, !own_first));
            a_moment(&mut rt);
            assert_eq!(server.sent(), 1, "one is on its way, own card first: {own_first}");
            server.holds.store(false, Ordering::SeqCst);
            done(&mut rt);
            rt.update(|s, _| on_a_card(s, !own_first));
            a_moment(&mut rt);
            assert_eq!(server.sent(), if reply == Reply::Refused { 2 } else { 1 }, "only a refused one is sent again, own card first: {own_first}");
        }
    }
}

#[test]
fn an_answer_not_confirmed_can_be_given_again_once_a_later_read_still_lists_its_question() {
    if !isolated("answers::an_answer_not_confirmed_can_be_given_again_once_a_later_read_still_lists_its_question") {
        return;
    }
    let later = |secs| std::time::Instant::now() + Duration::from_secs(secs);
    // By the read of everyone's decisions, and by the read of the chat's own questions.
    for everyones in [true, false] {
        let dir = Dir::new("given-again");
        let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
        let d = decision(&rt.state, "a").unwrap();
        *server.reply.lock().unwrap() = Reply::Lost;
        rt.update(|s, _| on_the_decision(s, "a", "ask-1"));
        done(&mut rt);
        let read = |rt: &mut Runtime<App>, secs| {
            let d = d.clone();
            rt.update(move |s, _| match everyones {
                true => crate::over::inbox::read_for_test(s, later(secs), vec![d]),
                false => {
                    let _ = s.outbox.send(Bg::Requests("a".into(), d.requests, later(secs)));
                }
            });
            settle(rt);
        };
        read(&mut rt, 2);
        assert!(crate::over::inbox::held(&rt.state, &d, "ask-1"), "a read just after may not know of the answer yet");
        assert!(rt.state.status_line.get("a").is_some_and(|said| said.starts_with("Sent, not confirmed")));
        read(&mut rt, 30);
        assert!(!crate::over::inbox::held(&rt.state, &d, "ask-1"), "it's still open, by everyone's read: {everyones}");
        assert!(rt.state.ov.inbox.notes.is_empty() && !rt.state.status_line.contains_key("a"), "and nothing says it was sent");
        for own in [true, false] {
            let sent = server.sent();
            *server.reply.lock().unwrap() = Reply::Refused;
            rt.update(|s, _| on_a_card(s, own));
            done(&mut rt);
            assert_eq!(server.sent(), sent + 1, "either card takes it again, own: {own}");
        }
    }
}

fn commentable() -> serde_json::Value {
    let mut row = listed("a", &["ask-1"]);
    row["requests"][0]["kind"] = json!("ask");
    row["requests"][0]["ask"] = json!({"decision": {"ledgerKey": "p1", "questionId": "Q1", "revision": 1, "current": true}});
    row
}

fn press_comment(rt: &mut Runtime<App>, client: feed::catalog::Client, row: &serde_json::Value, words: &str) {
    let d: feed::decisions::Decision = serde_json::from_value(row.clone()).unwrap();
    rt.update(|s, _| crate::over::inbox::read_for_test(s, std::time::Instant::now(), vec![d]));
    rt.frame(DT);
    rt.update(|s, _| {
        s.hosts.connected(client);
        s.typed.insert(crate::over::inbox::comment_key("ask-1"), rune::TextEdit::new(words));
        crate::over::inbox::comment(s, "a", "ask-1");
    });
    done(rt);
}

#[test]
fn a_comment_pressed_again_is_posted_once_while_it_may_be_there_already() {
    if !isolated("answers::a_comment_pressed_again_is_posted_once_while_it_may_be_there_already") {
        return;
    }
    let nobody = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        feed::catalog::Client::new(&format!("http://{}", listener.local_addr().unwrap()), "t")
    };
    // What's typed each time it's pressed, and what comes of it: nothing where the server can't be reached.
    let presses: [(&[(&str, Option<Reply>)], &[&str]); 4] = [
        (&[("Why?", Some(Reply::Lost)), ("Why? ", Some(Reply::Ok))], &["Why?"]),
        (&[("Why?", Some(Reply::Lost)), ("Why east?", None), ("Why?", Some(Reply::Ok))], &["Why?"]),
        (&[("Why?", Some(Reply::Ok)), ("Why?", Some(Reply::Ok))], &["Why?", "Why?"]),
        (&[("Why?", Some(Reply::Refused)), ("Why?", Some(Reply::Ok))], &["Why?"]),
    ];
    for (at, (presses, posted)) in presses.into_iter().enumerate() {
        let dir = Dir::new("commented-again");
        let row = commentable();
        let (mut rt, server) = opened(&dir, &["a"], vec![row.clone()]);
        for (words, reply) in presses {
            if let Some(reply) = reply {
                *server.reply.lock().unwrap() = *reply;
            }
            let client = if reply.is_some() { server.client.clone() } else { nobody.clone() };
            press_comment(&mut rt, client, &row, words);
        }
        assert_eq!(*server.comments.lock().unwrap(), posted, "case {at}");
        assert!(!rt.state.typed.contains_key(&crate::over::inbox::comment_key("ask-1")), "the last one went, case {at}");
    }
}
