//! One question on two cards: its chat's own, in the panel, and its decision's, on Home.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agenthail_ui::nav::Route;
use feed::request::Response;

use super::*;
use crate::ui::answers;
use crate::ui::chat_pane;

#[derive(Clone, Copy, PartialEq)]
enum Reply {
    Ok,
    Refused,
    /// It may have got there.
    Lost,
    /// The computer it goes to can't be reached.
    Away,
    Says(u16, &'static str),
    /// It was taken, and nobody knows more.
    Taken,
}

/// A server that has questions, answers as it's told to, and can be made to hold what it's asked.
#[derive(Clone)]
struct Server {
    client: feed::catalog::Client,
    open: Arc<Mutex<Vec<serde_json::Value>>>,
    sent: Arc<Mutex<Vec<serde_json::Value>>>,
    reply: Arc<Mutex<Reply>>,
    holds: Arc<AtomicBool>,
    /// Questions it refuses anything for.
    refuses: Arc<Mutex<Vec<String>>>,
    base: String,
    /// Everyone's list has none of its questions, as when a lead sees to them, or no list can be read.
    led: Arc<AtomicBool>,
    unread: Arc<AtomicBool>,
    /// The chats whose own questions were read.
    read: Arc<Mutex<Vec<String>>>,
    /// Does what it's asked, and doesn't say so yet.
    silent: Arc<AtomicBool>,
    /// The comments it posted, and what it has of each key: who asked, for what, and whether it knows how that ended.
    posted: Arc<Mutex<Vec<serde_json::Value>>>,
    keys: Arc<Mutex<std::collections::HashMap<(String, String), (serde_json::Value, bool)>>>,
}

impl Server {
    fn new(open: Vec<serde_json::Value>) -> Server {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let client = feed::catalog::Client::new(&base, "t");
        let server = Server { client, base, silent: Arc::default(), led: Arc::default(), unread: Arc::default(), read: Arc::default(), posted: Arc::default(), keys: Arc::default(), open: Arc::new(Mutex::new(open)), sent: Arc::default(), reply: Arc::new(Mutex::new(Reply::Ok)), holds: Arc::default(), refuses: Arc::default() };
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
                    let (mut key, mut who) = (String::new(), String::new());
                    loop {
                        let mut header = String::new();
                        if reader.read_line(&mut header).unwrap_or(0) < 3 {
                            break;
                        }
                        if let Some((_, n)) = header.trim_end().split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("content-length")) {
                            length = n.trim().parse().unwrap_or(0);
                        }
                        if let Some((name, value)) = header.trim_end().split_once(':') {
                            match name.to_ascii_lowercase().as_str() {
                                "idempotency-key" => key = value.trim().into(),
                                "authorization" => who = value.trim().into(),
                                _ => {}
                            }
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
                    let (status, reply) = server.posts(&body, acts, (who, key)).unwrap_or_else(|| server.answer(&path, &body, acts));
                    while acts && server.silent.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    let reply = reply.to_string();
                    let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
                });
            }
        });
        server
    }

    /// A comment or a reply, posted once for each key, as internal/daemon/action_idempotency.go does.
    fn posts(&self, body: &[u8], acts: bool, key: (String, String)) -> Option<(u16, serde_json::Value)> {
        let action: serde_json::Value = serde_json::from_slice(body).ok().filter(|a: &serde_json::Value| acts && (a["action"] == "decision-comment" || a["action"] == "send"))?;
        let reply = *self.reply.lock().unwrap();
        let mut keys = self.keys.lock().unwrap();
        match keys.get(&key) {
            Some((was, _)) if *was != action => return Some((409, json!({"error": {"code": "action_idempotency_mismatch", "message": "used already"}}))),
            Some((_, false)) => return Some((409, json!({"error": {"code": "action_outcome_unknown", "message": "it was interrupted"}}))),
            Some(_) if reply == Reply::Ok => return Some((200, json!({"ok": true}))),
            None if matches!(reply, Reply::Ok | Reply::Lost) => {
                self.posted.lock().unwrap().push(action.clone());
                keys.insert(key, (action, true));
            }
            _ => {}
        }
        None
    }

    fn answer(&self, path: &str, body: &[u8], acts: bool) -> (u16, serde_json::Value) {
        let mut open = self.open.lock().unwrap();
        if acts {
            let action: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
            let reply = if self.refuses.lock().unwrap().iter().any(|id| action["requestId"] == *id) { Reply::Refused } else { *self.reply.lock().unwrap() };
            let there = open.iter().any(|d| d["requests"].as_array().unwrap().iter().any(|r| r["id"] == action["requestId"]));
            return match reply {
                Reply::Ok if action["requestId"].is_string() && !there => (409, json!({"error": {"code": "stale", "message": "already answered"}})),
                Reply::Ok if action["action"] == "decision-comment" || action["action"] == "send" => (200, json!({"ok": true})),
                Reply::Ok => {
                    open.iter_mut().for_each(|d| d["requests"].as_array_mut().unwrap().retain(|r| r["id"] != action["requestId"]));
                    open.retain(|d| !d["requests"].as_array().unwrap().is_empty());
                    (200, json!({"ok": true}))
                }
                Reply::Refused => (400, json!({"error": {"code": "invalid_request", "message": "pick another"}})),
                Reply::Away => (503, json!({"error": {"code": "host_unreachable", "message": "it is unreachable"}})),
                Reply::Taken => (200, json!({"ok": true, "status": "submitted"})),
                Reply::Says(status, code) => (status, json!({"error": {"code": code, "message": "no"}})),
                Reply::Lost => (504, json!({"error": {"code": "timeout", "message": "no reply yet"}})),
            };
        }
        if path.starts_with("/api/v1/requests") {
            self.read.lock().unwrap().push(path.to_string());
        }
        if self.unread.load(Ordering::SeqCst) {
            return (503, json!({"error": {"code": "unavailable", "message": "not now"}}));
        }
        if self.led.load(Ordering::SeqCst) && path.starts_with("/api/v1/decisions") {
            return (200, json!({"decisions": [], "leadHandling": []}));
        }
        if path.starts_with("/api/v1/decisions") {
            return (200, json!({"decisions": *open, "leadHandling": []}));
        }
        if path.starts_with("/api/v1/requests") {
            let path = path.replace("%3A", ":");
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
        crate::over::nav::go(s, Route::session(first));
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

/// Until nothing is on its way, and what failed was told of.
fn done(rt: &mut Runtime<App>) {
    until(rt, |s| s.answering.is_none() && s.ov.inbox.acting.is_empty());
    rt.frame(DT);
    until(rt, |s| s.ov.inbox.telling.is_empty());
}

fn a_moment(rt: &mut Runtime<App>) {
    std::thread::sleep(Duration::from_millis(120));
    rt.frame(DT);
}

#[test]
fn a_question_is_answered_once_whichever_card_comes_first() {
    if !isolated("answers::a_question_is_answered_once_whichever_card_comes_first") {
        return;
    }
    type Answer = fn(&mut App, &str, &str);
    let cards: [(&str, Answer); 2] = [("its own card", on_its_card), ("the decision", on_the_decision)];
    for (i, (first, one)) in cards.iter().enumerate() {
        let (second, other) = &cards[1 - i];
        for (again, answer) in [(second, other), (first, one)] {
            let dir = Dir::new("answers-once");
            let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
            let was = decision(&rt.state, "a").unwrap();
            server.holds.store(true, Ordering::SeqCst);
            rt.update(|s, _| {
                one(s, "a", "ask-1");
                answer(s, "a", "ask-1");
                assert!(answers::busy(s, "a", "ask-1"));
            });
            a_moment(&mut rt);
            assert_eq!(server.sent(), 1, "{first}, then {again} while it's on its way");
            server.holds.store(false, Ordering::SeqCst);
            done(&mut rt);
            // A card drawn before the answer landed still has the decision as it was.
            rt.update(|s, _| {
                answer(s, "a", "ask-1");
                crate::over::inbox::answer(s, &was, "ask-1", east());
                crate::over::inbox::not_now(s, &was);
                on_its_card(s, "a", "ask-1");
                crate::withdraw_request(s, "a", "ask-1");
            });
            a_moment(&mut rt);
            assert_eq!(server.sent(), 1, "{first}, then {again} once it's sent");
            assert!(decision(&rt.state, "a").is_none() && rt.state.ov.notice.is_none());
        }
    }
}

#[test]
fn a_refused_answer_opens_the_question_on_every_card_with_its_words_kept() {
    if !isolated("answers::a_refused_answer_opens_the_question_on_every_card_with_its_words_kept") {
        return;
    }
    for own in [true, false] {
        let dir = Dir::new("answers-refused");
        let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
        *server.reply.lock().unwrap() = Reply::Refused;
        rt.update(|s, _| {
            s.typed.insert("a|ask-1|0".into(), rune::TextEdit::new("somewhere else"));
            if own { on_its_card(s, "a", "ask-1") } else { on_the_decision(s, "a", "ask-1") }
        });
        done(&mut rt);
        assert!(!answers::busy(&rt.state, "a", "ask-1") && decision(&rt.state, "a").is_some(), "own {own}");
        assert_eq!(rt.state.typed.get("a|ask-1|0").map(|t| t.text.as_str()), Some("somewhere else"));
        let said = rt.state.status_line.get("a").cloned().unwrap_or_default();
        assert!(said.contains("pick another"), "own {own}: the chat says why: {said}");
        *server.reply.lock().unwrap() = Reply::Ok;
        rt.update(|s, _| if own { on_the_decision(s, "a", "ask-1") } else { on_its_card(s, "a", "ask-1") });
        done(&mut rt);
        assert_eq!(server.sent(), 2, "own {own}: the other card can answer it");
        assert!(rt.state.status_line.get("a").is_none_or(|l| l == "Answered"), "and the refusal isn't said any more: {:?}", rt.state.status_line);
    }
}

#[test]
fn an_answer_that_isnt_confirmed_says_so_everywhere_and_isnt_sent_again_until_its_read_as_open() {
    if !isolated("answers::an_answer_that_isnt_confirmed_says_so_everywhere_and_isnt_sent_again_until_its_read_as_open") {
        return;
    }
    for own in [true, false] {
        let dir = Dir::new("answers-lost");
        let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
        *server.reply.lock().unwrap() = Reply::Lost;
        rt.update(|s, _| if own { on_its_card(s, "a", "ask-1") } else { on_the_decision(s, "a", "ask-1") });
        done(&mut rt);
        rt.update(|s, _| {
            on_its_card(s, "a", "ask-1");
            on_the_decision(s, "a", "ask-1");
            let d = decision(s, "a").expect("it's still listed");
            crate::over::inbox::not_now(s, &d);
            assert!(crate::over::inbox::note_of(&s.ov.inbox, &d).is_some_and(|n| n.starts_with("Sent, not confirmed")), "own {own}: its decision says so");
            assert!(s.status_line.get("a").is_some_and(|l| l.starts_with("Sent, not confirmed")), "own {own}: and its chat: {:?}", s.status_line);
        });
        a_moment(&mut rt);
        assert_eq!(server.sent(), 1, "own {own}");
        // Nothing says it was answered.
        let said: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).filter(|t| t == "Answered" || t.starts_with("Answer sent, waiting")).collect();
        assert!(said.is_empty(), "own {own}: {said:?}");
        // Read as open long enough after, it never got there.
        let open: Vec<feed::catalog::OpenRequest> = vec![serde_json::from_value(ask("ask-1")).unwrap()];
        send(&rt, Bg::Requests("a".into(), open, Instant::now() + Duration::from_secs(7)));
        rt.frame(DT);
        *server.reply.lock().unwrap() = Reply::Ok;
        rt.update(|s, _| if own { on_the_decision(s, "a", "ask-1") } else { on_its_card(s, "a", "ask-1") });
        done(&mut rt);
        assert_eq!(server.sent(), 2, "own {own}: then it can be answered");
    }
}

#[test]
fn the_same_request_id_in_another_chat_is_another_question() {
    if !isolated("answers::the_same_request_id_in_another_chat_is_another_question") {
        return;
    }
    let dir = Dir::new("answers-same-id");
    let (mut rt, server) = opened(&dir, &["a", "b"], vec![listed("a", &["ask-1"]), listed("b", &["ask-1"])]);
    rt.update(|s, _| {
        on_the_decision(s, "a", "ask-1");
        assert!(!answers::busy(s, "b", "ask-1"));
        on_its_card(s, "b", "ask-1");
    });
    done(&mut rt);
    let mut to: Vec<String> = server.sent.lock().unwrap().iter().map(|a| a["sessionId"].as_str().unwrap().to_string()).collect();
    to.sort();
    assert_eq!(to, ["a", "b"]);
}

#[test]
fn an_answer_on_its_way_or_not_confirmed_holds_through_a_new_chat_id() {
    if !isolated("answers::an_answer_on_its_way_or_not_confirmed_holds_through_a_new_chat_id") {
        return;
    }
    for own in [true, false] {
        for lost in [false, true] {
            let dir = Dir::new("answers-rekeyed");
            let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
            let was = decision(&rt.state, "a").unwrap();
            let now = feed::decisions::Decision { session_id: "a2".into(), ..was.clone() };
            if lost {
                *server.reply.lock().unwrap() = Reply::Lost;
            }
            server.holds.store(!lost, Ordering::SeqCst);
            rt.update(|s, _| if own { on_its_card(s, "a", "ask-1") } else { on_the_decision(s, "a", "ask-1") });
            if lost {
                done(&mut rt);
            }
            rt.update(|s, _| {
                crate::follow_rekeys(s, [("a".to_string(), "a2".to_string())]);
                for d in [&was, &now] {
                    assert!(answers::busy(s, &d.session_id, "ask-1"), "own {own}, lost {lost}: {}", d.session_id);
                    crate::over::inbox::answer(s, d, "ask-1", east());
                    crate::over::inbox::not_now(s, d);
                    on_its_card(s, &d.session_id, "ask-1");
                }
            });
            a_moment(&mut rt);
            assert_eq!(server.sent(), 1, "own {own}, lost {lost}");
            server.holds.store(false, Ordering::SeqCst);
            done(&mut rt);
            assert!(answers::busy(&rt.state, "a2", "ask-1"), "own {own}, lost {lost}: it isn't offered again under the new id");
        }
    }
}

#[test]
fn dismissing_and_answering_dont_cross() {
    if !isolated("answers::dismissing_and_answering_dont_cross") {
        return;
    }
    let dir = Dir::new("answers-dismiss");
    let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1", "ask-2"])]);
    server.holds.store(true, Ordering::SeqCst);
    rt.update(|s, _| {
        on_its_card(s, "a", "ask-1");
        let d = decision(s, "a").unwrap();
        assert!(!crate::over::inbox::dismissable(s, &d, None), "all of them can't be dismissed while one is being answered");
        crate::over::inbox::not_now(s, &d);
    });
    a_moment(&mut rt);
    assert_eq!(server.sent(), 1);
    server.holds.store(false, Ordering::SeqCst);
    done(&mut rt);
    server.holds.store(true, Ordering::SeqCst);
    rt.update(|s, _| {
        crate::over::inbox::dismiss_in_session(s, "a", Some("ask-2"));
        assert!(answers::busy(s, "a", "ask-2"));
        on_its_card(s, "a", "ask-2");
    });
    a_moment(&mut rt);
    assert_eq!(server.sent(), 2, "nor is one answered while it's being dismissed");
    server.holds.store(false, Ordering::SeqCst);
    done(&mut rt);
    rt.update(|s, _| on_its_card(s, "a", "ask-2"));
    a_moment(&mut rt);
    assert_eq!(server.sent(), 2, "or once it was");
}

#[test]
fn an_answer_that_fails_is_told_of_wherever_the_person_is() {
    if !isolated("answers::an_answer_that_fails_is_told_of_wherever_the_person_is") {
        return;
    }
    for (reply, words) in [(Reply::Refused, "pick another"), (Reply::Lost, "Sent, not confirmed")] {
        for own in [true, false] {
            for (at, told) in [(Route::apps(), true), (Route::session("a"), false), (Route::home(), own && reply == Reply::Refused)] {
                let dir = Dir::new("answers-told");
                let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
                *server.reply.lock().unwrap() = reply;
                server.holds.store(true, Ordering::SeqCst);
                rt.update(|s, _| {
                    if own { on_its_card(s, "a", "ask-1") } else { on_the_decision(s, "a", "ask-1") }
                    crate::over::nav::go(s, at.clone());
                });
                server.holds.store(false, Ordering::SeqCst);
                done(&mut rt);
                let notice = rt.state.ov.notice.clone().unwrap_or_default();
                assert_eq!(notice.contains(words), told, "own {own}, at {at:?}: {notice:?}");
                if at == Route::home() {
                    calm(&mut rt);
                    let card = rt.elements().iter().any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(words) && !t.starts_with("a: ")));
                    assert_eq!(card, !told, "own {own}: its card there goes on saying it, or a notice did");
                }
                assert!(rt.state.status_line.get("a").is_some_and(|l| l.contains(words)), "and the chat says so when it's opened");
            }
        }
    }
}

#[test]
fn the_card_beside_one_that_was_answered_waits_with_it() {
    if !isolated("answers::the_card_beside_one_that_was_answered_waits_with_it") {
        return;
    }
    const HOME: &str = "home-page";
    const PANEL: &str = "panel-decisions";
    let calm = |rt: &mut Runtime<App>| (0..60).for_each(|_| _ = rt.frame(DT));
    let button = |rt: &Runtime<App>, card: &str| rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("choice-0") && e.path.contains(card)).map(|e| e.rect);
    // Home's card goes at once when the panel's is pressed; the panel's stays, waiting, when Home's is.
    for (first, second, stays) in [(HOME, PANEL, true), (PANEL, HOME, false)] {
        let dir = Dir::new("answers-beside");
        let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
        rt.update(|s, _| {
            crate::rebuild(s);
            crate::ui::panel::select(s, crate::ui::panel_decisions::DECISIONS);
            crate::shell::splits::open_beside(s, agenthail_ui::nav::Nav::new(Route::home()), rune_kit::shell::DockEdge::Right);
            chat_pane::activate(s, chat_pane::FIRST);
        });
        calm(&mut rt);
        assert!(button(&rt, HOME).is_some() && button(&rt, PANEL).is_some(), "the question is on both");
        server.holds.store(true, Ordering::SeqCst);
        for (card, there) in [(first, true), (second, stays)] {
            let at = button(&rt, card);
            assert_eq!(at.is_some(), there, "{card}, after {first}");
            if let Some(r) = at {
                let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
                rt.pointer_move(x, y);
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
                calm(&mut rt);
            }
            // The panel only shows while its chat is in use.
            rt.update(|s, _| chat_pane::activate(s, chat_pane::FIRST));
            calm(&mut rt);
        }
        a_moment(&mut rt);
        assert_eq!(server.sent(), 1, "{first}, then {second}");
        server.holds.store(false, Ordering::SeqCst);
        done(&mut rt);
        calm(&mut rt);
        assert!(button(&rt, HOME).is_none() && button(&rt, PANEL).is_none(), "and it goes from both");
    }
}

#[test]
fn a_secret_answer_is_sent_once_and_kept_only_while_it_can_be_sent_again() {
    if !isolated("answers::a_secret_answer_is_sent_once_and_kept_only_while_it_can_be_sent_again") {
        return;
    }
    const FAKE: &str = "fake-value";
    let secret = json!({"id": "ask-1", "kind": "question", "tool": "request_user_input", "title": "Deploy", "questions": [{"question": "What is the token?", "options": [], "secret": true}]});
    for own in [true, false] {
        for reply in [Reply::Ok, Reply::Refused, Reply::Lost] {
            let dir = Dir::new("answers-secret");
            let mut open = listed("a", &[]);
            open["requests"] = json!([secret]);
            let (mut rt, server) = opened(&dir, &["a"], vec![open]);
            rt.update(|s, tx| {
                crate::rebuild(s);
                crate::ui::panel::select(s, crate::ui::panel_decisions::DECISIONS);
                assert!(crate::ui::secret::paste_into(s, "a", FAKE, tx));
            });
            settle(&mut rt);
            *server.reply.lock().unwrap() = reply;
            let response = |s: &App| Response::picks(Vec::new(), [("What is the token?".to_string(), s.secrets.held("a|ask-1|0").expect("it was typed"))].into());
            rt.update(|s, _| {
                let (d, words) = (decision(s, "a").unwrap(), response(s));
                let its_own = |s: &mut App| crate::answer_request(s, "a", "ask-1", words.clone());
                let decisions = |s: &mut App| crate::over::inbox::answer(s, &d, "ask-1", words.clone());
                if own {
                    its_own(s);
                    decisions(s);
                } else {
                    decisions(s);
                    its_own(s);
                }
            });
            done(&mut rt);
            a_moment(&mut rt);
            let sent = server.sent.lock().unwrap().clone();
            assert_eq!(sent.len(), 1, "own {own}");
            assert_eq!(sent[0]["decision"]["answers"]["What is the token?"], json!(FAKE), "own {own}: with what was typed");
            assert_eq!(rt.state.secrets.holds_words(), reply == Reply::Refused, "own {own}: only a refused one is kept");
            assert!(!rt.state.typed.values().any(|t| t.text.contains(FAKE)));
            let said = format!("{:?} {:?} {:?} {:?}", rt.state.status_line, rt.state.answer_status, rt.state.ov.notice, rt.state.ov.inbox.notes);
            assert!(!said.contains(FAKE) && !rt.elements().iter().any(|e| format!("{e:?}").contains(FAKE)), "own {own}: and it's never said");
        }
    }
}

#[test]
fn an_answer_not_confirmed_is_free_again_by_a_later_read_of_what_waits_without_opening_the_chat() {
    if !isolated("answers::an_answer_not_confirmed_is_free_again_by_a_later_read_of_what_waits_without_opening_the_chat") {
        return;
    }
    let decisions = Route::project_view("p1", agenthail_ui::nav::ProjectView::Decisions);
    for (at, by_itself) in [(Route::home(), true), (Route::home(), false), (decisions, false)] {
        let dir = Dir::new("answers-never-opened");
        let mut rt = runtime(app(vec![session("a", 0, json!({"attention": {"kind": "question", "reason": "Which region?"}}))], &dir), (1440.0, 900.0));
        let server = Server::new(vec![listed("a", &["ask-1"])]);
        rt.update(|s, _| {
            s.hosts.connected(server.client.clone());
            crate::over::nav::go(s, at.clone());
            crate::over::inbox::refresh(s.hosts.client().unwrap(), &s.ov.inbox);
        });
        until(&mut rt, |s| s.ov.inbox.inbox.is_some());
        let d = decision(&rt.state, "a").unwrap();
        *server.reply.lock().unwrap() = Reply::Lost;
        rt.update(|s, _| on_the_decision(s, "a", "ask-1"));
        done(&mut rt);
        assert!(answers::busy(&rt.state, "a", "ask-1"));
        if by_itself {
            // It reads again once it can tell.
            until(&mut rt, |s| !answers::busy(s, "a", "ask-1"));
        } else {
            let later = |secs| Instant::now() + Duration::from_secs(secs);
            rt.update(|s, _| crate::over::inbox::read_for_test(s, later(2), vec![d.clone()]));
            settle(&mut rt);
            assert!(answers::busy(&rt.state, "a", "ask-1"), "a read just after may not know of the answer yet");
            rt.update(|s, _| crate::over::inbox::failed_for_test(s, later(20)));
            settle(&mut rt);
            assert!(answers::busy(&rt.state, "a", "ask-1"), "one that failed says nothing");
            rt.update(|s, _| crate::over::inbox::read_for_test(s, later(30), vec![d.clone()]));
            settle(&mut rt);
            assert!(!answers::busy(&rt.state, "a", "ask-1"), "one that still lists it frees it");
        }
        // By itself it reads the chat too, as everyone's list doesn't have every question.
        assert!(by_itself || !rt.state.requests.contains_key("a"), "the chat was never opened");
        assert!(rt.state.ov.inbox.notes.is_empty() && rt.state.answer_status.is_empty(), "nothing says it was sent");
        *server.reply.lock().unwrap() = Reply::Ok;
        rt.update(|s, _| on_the_decision(s, "a", "ask-1"));
        done(&mut rt);
        assert_eq!(server.sent(), 2);
    }
}

#[test]
fn a_question_answered_forgets_its_picks_and_no_others() {
    if !isolated("answers::a_question_answered_forgets_its_picks_and_no_others") {
        return;
    }
    for own in [true, false] {
        for reply in [Reply::Ok, Reply::Refused] {
            let dir = Dir::new("answers-picks");
            let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1", "ask-2"])]);
            *server.reply.lock().unwrap() = reply;
            rt.update(|s, _| {
                for ask in ["ask-1", "ask-2"] {
                    crate::toggle_pick(s, &format!("a|{ask}"), &["east".into(), "west".into()], "east", false);
                }
                if own { on_its_card(s, "a", "ask-1") } else { on_the_decision(s, "a", "ask-1") }
            });
            done(&mut rt);
            let picked = |ask: &str| rt.state.picks.get(&format!("a|{ask}")).is_some_and(|p| !p.is_empty());
            assert_eq!((picked("ask-1"), picked("ask-2")), (reply == Reply::Refused, true), "own {own}");
        }
    }
}

#[test]
fn a_failure_is_told_of_where_a_page_leaves_the_card_out() {
    if !isolated("answers::a_failure_is_told_of_where_a_page_leaves_the_card_out") {
        return;
    }
    use crate::over::decisions_page::Shown;
    use agenthail_ui::nav::ProjectView;
    let page = |view| Route::project_view("p1", view);
    for (at, shown, told) in [(page(ProjectView::Decisions), Shown::default(), false), (page(ProjectView::Decisions), Shown::Lead, true), (page(ProjectView::Work), Shown::default(), true)] {
        let dir = Dir::new("answers-left-out");
        let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
        *server.reply.lock().unwrap() = Reply::Refused;
        server.holds.store(true, Ordering::SeqCst);
        rt.update(|s, _| {
            on_the_decision(s, "a", "ask-1");
            crate::over::nav::go(s, at.clone());
            s.ov.inbox.shown = shown;
        });
        server.holds.store(false, Ordering::SeqCst);
        done(&mut rt);
        settle(&mut rt);
        let card = rt.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some("ask-card-ask:a"));
        assert_eq!(card, !told, "{at:?}, {shown:?}");
        assert_eq!(rt.state.ov.notice.as_ref().is_some_and(|n| n.contains("pick another")), told, "{at:?}, {shown:?}: {:?}", rt.state.ov.notice);
    }
}

#[test]
fn a_phones_home_tells_of_a_failure_when_the_card_is_folded_or_covered() {
    if !isolated("answers::a_phones_home_tells_of_a_failure_when_the_card_is_folded_or_covered") {
        return;
    }
    agenthail_ui::form::follow_width();
    for (how, told) in [("open", false), ("folded", true), ("under the sidebar", true)] {
        let dir = Dir::new("answers-phone");
        let mut rt = runtime(app(vec![session("a", 0, json!({"attention": {"kind": "question", "reason": "Which region?"}}))], &dir), (390.0, 844.0));
        let server = Server::new(vec![listed("a", &["ask-1"])]);
        rt.update(|s, _| {
            s.hosts.connected(server.client.clone());
            crate::over::nav::go(s, Route::home());
            crate::over::inbox::refresh(s.hosts.client().unwrap(), &s.ov.inbox);
        });
        until(&mut rt, |s| s.ov.inbox.inbox.is_some());
        settle(&mut rt);
        *server.reply.lock().unwrap() = Reply::Refused;
        server.holds.store(true, Ordering::SeqCst);
        rt.update(|s, _| {
            on_the_decision(s, "a", "ask-1");
            s.ov.home = crate::over::home::Opened::Settled((how != "folded").then(|| "ask:a".into()), None);
            s.ov.drawer.open = how == "under the sidebar";
        });
        server.holds.store(false, Ordering::SeqCst);
        done(&mut rt);
        assert_eq!(rt.state.ov.notice.as_ref().is_some_and(|n| n.contains("pick another")), told, "{how}: {:?}", rt.state.ov.notice);
    }
}

#[test]
fn a_comment_not_confirmed_holds_the_question_it_was_on() {
    if !isolated("answers::a_comment_not_confirmed_holds_the_question_it_was_on") {
        return;
    }
    let dir = Dir::new("answers-comment");
    let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1", "ask-2"])]);
    let d = decision(&rt.state, "a").unwrap();
    *server.reply.lock().unwrap() = Reply::Lost;
    let comment = |rt: &mut Runtime<App>| {
        rt.update(|s, _| {
            s.typed.insert(crate::over::inbox::comment_key("a|ask-2"), rune::TextEdit::new("Why these two?"));
            crate::over::inbox::comment(s, "a", "ask-2");
        });
        done(rt);
    };
    comment(&mut rt);
    comment(&mut rt);
    assert_eq!(server.sent(), 1, "it isn't sent again");
    assert!(!answers::busy(&rt.state, "a", "ask-1") && answers::busy(&rt.state, "a", "ask-2"));
    let note = |rt: &Runtime<App>| crate::over::inbox::note_of(&rt.state.ov.inbox, &d).unwrap_or_default();
    assert!(note(&rt).starts_with("Comment sent, not confirmed"));
    rt.update(|s, _| crate::over::inbox::read_for_test(s, Instant::now() + Duration::from_secs(20), vec![d.clone()]));
    settle(&mut rt);
    assert!(!answers::busy(&rt.state, "a", "ask-2"), "the question can be answered");
    assert!(note(&rt).starts_with("Comment sent, not confirmed"), "but its still being open doesn't say the comment was lost");
}

/// The lines on screen that say why it was refused, notices too.
fn told(rt: &Runtime<App>) -> usize {
    rt.elements().into_iter().filter(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains("pick another"))).count()
}

fn calm(rt: &mut Runtime<App>) {
    (0..60).for_each(|_| _ = rt.frame(DT));
}

/// `lead` leads the project whose other chats each wait on a question.
fn led(dir: &Dir, chats: &[&str], size: (f32, f32)) -> (Runtime<App>, Server) {
    let mut all: Vec<Session> = chats.iter().enumerate().map(|(n, id)| session(id, n as u64, json!({"attention": {"kind": "question", "reason": "Which region?"}}))).collect();
    all.push(session("lead", 0, json!({})));
    let mut raw = recorded(1, all);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut a = app(Vec::new(), dir);
    a.ov = crate::over::Over::new(Overview::recorded(raw), false);
    a.sessions = a.ov.d.sessions.clone();
    let mut rt = runtime(a, size);
    let server = Server::new(chats.iter().map(|id| listed(id, &[&format!("ask-{id}")])).collect());
    rt.update(|s, _| {
        s.hosts.connected(server.client.clone());
        crate::over::nav::go(s, Route::home());
    });
    read_here(&mut rt);
    calm(&mut rt);
    (rt, server)
}

#[test]
fn a_failure_is_told_of_once_wherever_its_card_is() {
    if !isolated("answers::a_failure_is_told_of_once_wherever_its_card_is") {
        return;
    }
    let refuse = |rt: &mut Runtime<App>, server: &Server, chat: &str| {
        *server.reply.lock().unwrap() = Reply::Refused;
        rt.update(|s, _| on_the_decision(s, chat, &format!("ask-{chat}")));
        done(rt);
        calm(rt);
    };
    let dir = Dir::new("answers-home-more");
    let (mut rt, server) = led(&dir, &["a", "b", "c", "d"], (1440.0, 900.0));
    refuse(&mut rt, &server, "a");
    assert_eq!((told(&rt), &rt.state.ov.notice), (1, &None), "Home's first cards say it themselves");
    let hidden = ["a", "b", "c", "d"].into_iter().find(|id| rt.presented(&format!("ask-card-ask:{id}")).is_none()).expect("Home folds the rest away");
    let before = told(&rt);
    refuse(&mut rt, &server, hidden);
    assert!(rt.state.ov.notice.is_some() && told(&rt) == before + 1, "one it leaves out is told of by a notice");

    let dir = Dir::new("answers-lead-window");
    let (mut rt, server) = led(&dir, &["a"], (1440.0, 900.0));
    rt.update(|s, _| {
        crate::over::nav::go(s, Route::apps());
        let window = crate::ui::window::open(s, "lead");
        crate::ui::window::enter(s, window);
    });
    calm(&mut rt);
    refuse(&mut rt, &server, "a");
    assert_eq!((told(&rt), &rt.state.ov.notice), (1, &None), "the lead's own window says it");
}

#[test]
fn a_phones_panel_tells_of_a_failure_once() {
    if !isolated("answers::a_phones_panel_tells_of_a_failure_once") {
        return;
    }
    agenthail_ui::form::follow_width();
    for (tab, by_notice) in [(crate::ui::panel_decisions::DECISIONS, false), (crate::ui::panel::OVERVIEW, true)] {
        let dir = Dir::new("answers-phone-panel");
        let (mut rt, server) = led(&dir, &["a"], (390.0, 844.0));
        rt.update(|s, _| crate::over::nav::go(s, Route::session("lead")));
        calm(&mut rt);
        rt.update(|s, _| crate::ui::panel::select(s, tab));
        calm(&mut rt);
        *server.reply.lock().unwrap() = Reply::Refused;
        rt.update(|s, _| on_the_decision(s, "a", "ask-a"));
        done(&mut rt);
        calm(&mut rt);
        assert_eq!(rt.state.ov.notice.is_some(), by_notice, "{tab}: {:?}", rt.state.ov.notice);
    }
}

#[test]
fn an_older_read_never_offers_a_question_its_chat_has_closed() {
    if !isolated("answers::an_older_read_never_offers_a_question_its_chat_has_closed") {
        return;
    }
    let at = |secs| Instant::now() + Duration::from_secs(secs);
    for again in [true, false] {
        for answered in [true, false] {
            let dir = Dir::new("answers-order");
            let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
            let d = decision(&rt.state, "a").unwrap();
            if answered {
                *server.reply.lock().unwrap() = Reply::Lost;
                rt.update(|s, _| on_its_card(s, "a", "ask-1"));
                done(&mut rt);
            }
            let sent = server.sent();
            let (older, newer, newest) = (at(10), at(11), at(12));
            let chat = |rt: &mut Runtime<App>, open, when| {
                send(rt, Bg::Requests("a".into(), open, when));
                rt.frame(DT);
            };
            let everyone = |rt: &mut Runtime<App>, open: Vec<feed::decisions::Decision>, when| {
                rt.update(|s, _| crate::over::inbox::read_for_test(s, when, open));
                rt.frame(DT);
            };
            let offered = |rt: &Runtime<App>| decision(&rt.state, "a").is_some_and(|d| !answers::over(&rt.state, &d));
            // Told in order or not, and more than once.
            for when in if again { vec![at(9), newer] } else { vec![newer] } {
                chat(&mut rt, Vec::new(), when);
            }
            assert!(!offered(&rt), "it goes from the decisions already read");
            assert!(crate::over::home::moves(&rt.state).is_empty(), "and from Home");
            everyone(&mut rt, vec![d.clone()], older);
            assert!(!offered(&rt), "and an older read doesn't bring it back");
            rt.update(|s, _| {
                crate::over::inbox::answer(s, &d, "ask-1", east());
                on_its_card(s, "a", "ask-1");
            });
            a_moment(&mut rt);
            assert_eq!(server.sent(), sent, "again {again}, answered {answered}: it isn't sent again");
            everyone(&mut rt, vec![d.clone()], newest);
            assert!(!answers::closed(&rt.state, "a", "ask-1"), "a newer one that lists it does");
        }
    }
}

#[test]
fn what_was_picked_outlasts_reads_made_while_its_answer_is_passed_on() {
    if !isolated("answers::what_was_picked_outlasts_reads_made_while_its_answer_is_passed_on") {
        return;
    }
    for late in [false, true] {
        let dir = Dir::new("answers-claimed");
        let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
        rt.update(|s, _| {
            s.typed.insert("a|ask-1|0".into(), rune::TextEdit::new("somewhere else"));
            crate::toggle_pick(s, "a|ask-1", &["east".into(), "west".into()], "east", false);
        });
        rt.frame(DT);
        *server.reply.lock().unwrap() = Reply::Refused;
        server.holds.store(true, Ordering::SeqCst);
        rt.update(|s, _| on_its_card(s, "a", "ask-1"));
        a_moment(&mut rt);
        // The daemon leaves the question out while it passes the answer on.
        let during = Instant::now();
        if late {
            // Refused, with nothing read since: the server holds everything.
            let refused = feed::catalog::RespondError { message: "pick another".into(), code: "invalid_request".into(), maybe_delivered: false, answered: true, reply: serde_json::Value::Null, status: 400 };
            send(&rt, Bg::Answered("a".into(), "ask-1".into(), Err(refused)));
            rt.frame(DT);
        }
        send(&rt, Bg::Requests("a".into(), Vec::new(), during));
        rt.frame(DT);
        assert!(decision(&rt.state, "a").is_some_and(|d| !answers::over(&rt.state, &d)), "late {late}: its card stays");
        rt.update(|s, _| crate::over::inbox::read_for_test(s, during, Vec::new()));
        rt.frame(DT);
        send(&rt, Bg::Requests("a".into(), Vec::new(), during));
        rt.frame(DT);
        if !late {
            server.holds.store(false, Ordering::SeqCst);
            until(&mut rt, |s| s.answering.is_none());
        }
        assert_eq!(rt.state.typed.get("a|ask-1|0").map(|t| t.text.as_str()), Some("somewhere else"), "late {late}");
        assert_eq!(rt.state.picks.get("a|ask-1"), Some(&vec!["east".to_string()]), "late {late}");
        assert!(!answers::closed(&rt.state, "a", "ask-1"), "late {late}: it's open again");
        server.holds.store(false, Ordering::SeqCst);
    }
}

#[test]
fn a_plugins_home_tells_of_a_failure_by_the_cards_it_draws() {
    if !isolated("answers::a_plugins_home_tells_of_a_failure_by_the_cards_it_draws") {
        return;
    }
    let dir = Dir::new("answers-plugin-home");
    let (mut rt, server) = led(&dir, &["a", "b"], (1440.0, 900.0));
    let plugins = std::path::PathBuf::from(dir.path()).join("plugins");
    let folder = plugins.join("my-home");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("plugin.json"), json!({"title": "My home", "replaces": "home"}).to_string()).unwrap();
    std::fs::write(folder.join("ui.tsx"), r#"
        import * as ui from "@rune/ui";
        import { app } from "@agenthail/api";
        export function render() {
            return <col pad={24}><text>Mine</text>{app.needs.list.slice(0, 1).map((n) => <need key={n.id} id={n.id} />)}</col>;
        }
    "#).unwrap();
    rt.update(move |s, _| crate::plugins::start(s, plugins));
    let shows = |rt: &Runtime<App>, id: &str| rt.elements().iter().any(|e| !e.exiting && e.path.contains(&format!("ask:{id}")));
    let start = Instant::now();
    while rt.presented("home-page").is_some() || shows(&rt, "a") == shows(&rt, "b") {
        assert!(start.elapsed() < Duration::from_secs(8), "the plugin draws Home with one of the two cards");
        std::thread::sleep(Duration::from_millis(20));
        rt.frame(DT);
    }
    calm(&mut rt);
    let (placed, left_out) = if shows(&rt, "a") { ("a", "b") } else { ("b", "a") };
    *server.reply.lock().unwrap() = Reply::Refused;
    for (chat, by_notice) in [(placed, false), (left_out, true)] {
        rt.update(|s, _| on_the_decision(s, chat, &format!("ask-{chat}")));
        done(&mut rt);
        calm(&mut rt);
        assert_eq!(rt.state.ov.notice.is_some(), by_notice, "{chat}: {:?}", rt.state.ov.notice);
    }
}

#[test]
fn a_decision_with_one_question_closed_offers_only_the_other() {
    if !isolated("answers::a_decision_with_one_question_closed_offers_only_the_other") {
        return;
    }
    let dir = Dir::new("answers-one-closed");
    let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1", "ask-2"])]);
    let left: feed::catalog::OpenRequest = serde_json::from_value(ask("ask-2")).unwrap();
    send(&rt, Bg::Requests("a".into(), vec![left], Instant::now() + Duration::from_secs(5)));
    rt.frame(DT);
    let d = decision(&rt.state, "a").expect("it still waits on the other");
    assert_eq!(crate::over::decision_card::asked(&rt.state, &d), Some("ask-2"));
    assert!(crate::over::home::moves(&rt.state).iter().any(|m| matches!(m, crate::over::home::Move::Decision(d) if d.session_id == "a")), "Home keeps its card");
    assert!(crate::over::inbox::dismissable(&rt.state, &d, None) && !crate::over::inbox::dismissable(&rt.state, &d, Some("ask-1")), "only the other can be dismissed");
    rt.update(|s, _| on_the_decision(s, "a", "ask-1"));
    a_moment(&mut rt);
    assert_eq!(server.sent(), 0);
    let key = rune::KeyEvent { key: rune::Key::Text("1".into()), mods: Default::default() };
    rt.update(|s, _| _ = crate::ui::waiting::pager_key(s, &key, &crate::ui::waiting::Route::Decision(Box::new(d.clone()))));
    done(&mut rt);
    let sent = server.sent.lock().unwrap().clone();
    assert_eq!(sent.iter().map(|a| a["requestId"].as_str().unwrap()).collect::<Vec<_>>(), ["ask-2"], "a key answers the one that's open");
}

#[test]
fn a_question_left_out_of_everyones_list_can_still_be_answered_in_its_chat() {
    if !isolated("answers::a_question_left_out_of_everyones_list_can_still_be_answered_in_its_chat") {
        return;
    }
    let dir = Dir::new("answers-left-out-of-all");
    let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
    let later = |secs| Instant::now() + Duration::from_secs(secs);
    // An agent that doesn't answer in time leaves its questions out of both, and only the chat's own read says so.
    rt.update(|s, _| crate::over::inbox::read_for_test(s, later(2), Vec::new()));
    rt.frame(DT);
    assert!(!answers::closed(&rt.state, "a", "ask-1"));
    rt.update(|s, _| on_its_card(s, "a", "ask-1"));
    done(&mut rt);
    assert_eq!(server.sent(), 1);
}

#[test]
fn an_answer_not_confirmed_is_free_again_after_two_new_chat_ids() {
    if !isolated("answers::an_answer_not_confirmed_is_free_again_after_two_new_chat_ids") {
        return;
    }
    let dir = Dir::new("answers-two-ids");
    let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
    *server.reply.lock().unwrap() = Reply::Lost;
    rt.update(|s, _| on_its_card(s, "a", "ask-1"));
    done(&mut rt);
    let open: Vec<feed::catalog::OpenRequest> = vec![serde_json::from_value(ask("ask-1")).unwrap()];
    rt.update(|s, _| _ = crate::follow_rekeys(s, [("a".to_string(), "a2".to_string())]));
    send(&rt, Bg::Requests("a2".into(), open, Instant::now() + Duration::from_secs(8)));
    rt.frame(DT);
    assert!(!answers::busy(&rt.state, "a2", "ask-1"));
    rt.update(|s, _| _ = crate::follow_rekeys(s, [("a2".to_string(), "a3".to_string())]));
    assert!(!answers::busy(&rt.state, "a3", "ask-1"), "what was let go of doesn't come back with another id");
}

#[test]
fn failures_that_come_together_are_each_told_of() {
    if !isolated("answers::failures_that_come_together_are_each_told_of") {
        return;
    }
    let dir = Dir::new("answers-together");
    let (mut rt, server) = led(&dir, &["a", "b"], (1440.0, 900.0));
    *server.reply.lock().unwrap() = Reply::Refused;
    server.holds.store(true, Ordering::SeqCst);
    rt.update(|s, _| {
        on_the_decision(s, "a", "ask-a");
        on_the_decision(s, "b", "ask-b");
        crate::over::nav::go(s, Route::apps());
    });
    server.holds.store(false, Ordering::SeqCst);
    done(&mut rt);
    calm(&mut rt);
    let notice = rt.state.ov.notice.clone().unwrap_or_default();
    assert_eq!(notice.lines().filter(|l| l.contains("pick another")).count(), 2, "{notice}");
    rt.update(|s, _| s.ov.notice = None);
    calm(&mut rt);
    assert_eq!(rt.state.ov.notice, None, "and only once");
}

#[test]
fn a_card_from_before_a_new_chat_id_sends_to_the_new_one() {
    if !isolated("answers::a_card_from_before_a_new_chat_id_sends_to_the_new_one") {
        return;
    }
    type Act = fn(&mut App, &feed::decisions::Decision);
    let acts: [(&str, Act); 4] = [
        ("its own card", |s, _| on_its_card(s, "a", "ask-1")),
        ("an answer", |s, d| crate::over::inbox::answer(s, d, "ask-1", east())),
        ("a comment", |s, d| crate::over::inbox::comment(s, &d.session_id, "ask-1")),
        ("a dismissal", |s, d| crate::over::inbox::not_now(s, d)),
    ];
    for (what, act) in acts {
        let dir = Dir::new("answers-old-card");
        let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
        let d = decision(&rt.state, "a").unwrap();
        rt.update(|s, _| {
            s.typed.insert(crate::over::inbox::comment_key("a|ask-1"), rune::TextEdit::new("Why?"));
            _ = crate::follow_rekeys(s, [("a".to_string(), "a2".to_string())]);
            act(s, &d);
        });
        done(&mut rt);
        let to: Vec<String> = server.sent.lock().unwrap().iter().map(|a| a["sessionId"].as_str().unwrap().to_string()).collect();
        assert_eq!(to, ["a2"], "{what}");
    }
}

#[test]
fn dismissing_all_keeps_what_came_of_each() {
    if !isolated("answers::dismissing_all_keeps_what_came_of_each") {
        return;
    }
    let dir = Dir::new("answers-dismiss-each");
    let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1", "ask-2", "ask-3"])]);
    server.refuses.lock().unwrap().push("ask-2".into());
    rt.update(|s, _| {
        let d = decision(s, "a").unwrap();
        crate::over::inbox::not_now(s, &d);
        assert!(["ask-1", "ask-2", "ask-3"].iter().all(|id| answers::sending(s, "a", id)));
    });
    done(&mut rt);
    assert_eq!(server.sent(), 2, "it stops at the one that's refused");
    assert_eq!(["ask-1", "ask-2", "ask-3"].map(|id| answers::busy(&rt.state, "a", id)), [true, false, false]);
    let said = ["ask-1", "ask-2", "ask-3"].map(|id| answers::status(&rt.state, "a", id).unwrap_or_default().to_string());
    assert!(said[0] == "Dismissed" && said[1].contains("pick another") && said[2].is_empty(), "each says its own: {said:?}");
}

#[test]
fn a_comment_that_doesnt_start_loses_no_words_and_neither_does_the_one_before() {
    if !isolated("answers::a_comment_that_doesnt_start_loses_no_words_and_neither_does_the_one_before") {
        return;
    }
    let dir = Dir::new("answers-two-comments");
    let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1", "ask-2"])]);
    let key = |id: &str| crate::over::inbox::comment_key(&format!("a|{id}"));
    server.holds.store(true, Ordering::SeqCst);
    rt.update(|s, _| {
        for id in ["ask-1", "ask-2"] {
            s.typed.insert(key(id), rune::TextEdit::new(format!("about {id}").as_str()));
            crate::over::inbox::comment(s, "a", id);
        }
    });
    server.holds.store(false, Ordering::SeqCst);
    done(&mut rt);
    assert_eq!(server.sent(), 1, "one goes at a time");
    let left = |rt: &Runtime<App>| ["ask-1", "ask-2"].map(|id| rt.state.typed.get(&key(id)).map(|t| t.text.clone()));
    assert_eq!(left(&rt), [None, Some("about ask-2".to_string())]);
    // What's typed after it went isn't part of it.
    server.holds.store(true, Ordering::SeqCst);
    rt.update(|s, _| {
        crate::over::inbox::comment(s, "a", "ask-2");
        s.typed.insert(key("ask-2"), rune::TextEdit::new("another thing"));
    });
    server.holds.store(false, Ordering::SeqCst);
    done(&mut rt);
    assert_eq!((server.sent(), left(&rt)), (2, [None, Some("another thing".to_string())]));
}

#[test]
fn only_a_read_from_while_an_answer_was_passed_on_proves_nothing() {
    if !isolated("answers::only_a_read_from_while_an_answer_was_passed_on_proves_nothing") {
        return;
    }
    // When a whole read without the question began, seconds from when an answer that's not confirmed went out for ten.
    for (began, proves) in [(-1, true), (5, false), (11, true)] {
        let dir = Dir::new("answers-window");
        let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
        let base = Instant::now() + Duration::from_secs(100);
        let at = |secs: i64| base + Duration::from_secs((10 + secs) as u64) - Duration::from_secs(10);
        let clock = |secs: i64| answers::AHEAD.set(at(secs).saturating_duration_since(Instant::now()));
        server.holds.store(true, Ordering::SeqCst);
        clock(0);
        rt.update(|s, _| on_its_card(s, "a", "ask-1"));
        clock(10);
        let lost = feed::catalog::RespondError { message: "no reply yet".into(), code: "timeout".into(), maybe_delivered: true, answered: false, reply: serde_json::Value::Null, status: 504 };
        send(&rt, Bg::Answered("a".into(), "ask-1".into(), Err(lost)));
        rt.frame(DT);
        clock(12);
        send(&rt, Bg::Requests("a".into(), Vec::new(), at(began)));
        rt.frame(DT);
        assert_eq!(answers::closed(&rt.state, "a", "ask-1"), proves, "one that began at {began}");
        server.holds.store(false, Ordering::SeqCst);
    }
}

#[test]
fn whats_known_of_a_chat_goes_only_when_its_removed() {
    if !isolated("answers::whats_known_of_a_chat_goes_only_when_its_removed") {
        return;
    }
    for (unlisted, kept) in [(true, true), (false, false)] {
        let dir = Dir::new("answers-removed");
        let (mut rt, _) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
        rt.update(|s, _| crate::over::nav::go(s, Route::home()));
        settle(&mut rt);
        send(&rt, Bg::Removed(vec![feed::watch::Removal { id: "a".into(), unlisted, rekeyed_to: None }]));
        rt.frame(DT);
        let s = &rt.state;
        assert_eq!((s.ov.inbox.known.contains_key("a"), s.requests.contains_key("a"), s.requests_at.contains_key("a")), (kept, kept, kept), "unlisted {unlisted}");
    }
}

#[test]
fn a_box_keeps_what_was_typed_after_it_was_sent_with_its_quote_and_view() {
    if !isolated("answers::a_box_keeps_what_was_typed_after_it_was_sent_with_its_quote_and_view") {
        return;
    }
    let pin = || feed::basis::ViewPin { session_id: "a".into(), name: "plan".into(), version: 1 };
    let comment = crate::over::inbox::comment_key("a|ask-1");
    for (reply, went) in [(Reply::Ok, true), (Reply::Lost, true), (Reply::Refused, false)] {
        for (edited, own) in [(false, true), (true, true), (false, false), (true, false)] {
            let dir = Dir::new("answers-boxes");
            let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
            *server.reply.lock().unwrap() = reply;
            server.holds.store(true, Ordering::SeqCst);
            let mine = |words: &str| Response::picks(Vec::new(), [("Which region?".to_string(), words.to_string())].into());
            rt.update(|s, _| {
                s.typed.insert("a|ask-1|0".into(), rune::TextEdit::new("the north"));
                s.typed.insert(comment.clone(), rune::TextEdit::new("a separate thought"));
                s.asks.quotes.insert("a|ask-1".into(), "a part".into());
                s.asks.comment_views.insert("a|ask-1".into(), pin());
                let d = decision(s, "a").unwrap();
                if own { crate::answer_request(s, "a", "ask-1", mine("the north")) } else { crate::over::inbox::answer(s, &d, "ask-1", mine("the north")) }
                if edited {
                    s.typed.insert("a|ask-1|0".into(), rune::TextEdit::new("the south"));
                }
            });
            server.holds.store(false, Ordering::SeqCst);
            done(&mut rt);
            let said = |key: &str| rt.state.typed.get(key).map(|t| t.text.clone());
            let left = if edited { Some("the south".to_string()) } else { (!went).then(|| "the north".to_string()) };
            assert_eq!(said("a|ask-1|0"), left, "own {own}, edited {edited}");
            assert_eq!(said(&comment).as_deref(), Some("a separate thought"), "the comment wasn't sent");
            assert!(rt.state.asks.quotes.contains_key("a|ask-1") && rt.state.asks.comment_views.contains_key("a|ask-1"));
        }
        // The comment itself, which takes its quote and view along.
        let dir = Dir::new("answers-comment-box");
        let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
        *server.reply.lock().unwrap() = reply;
        rt.update(|s, _| {
            s.typed.insert(comment.clone(), rune::TextEdit::new("why this part?"));
            s.asks.quotes.insert("a|ask-1".into(), "a part".into());
            s.asks.comment_views.insert("a|ask-1".into(), pin());
            crate::over::inbox::comment(s, "a", "ask-1");
        });
        done(&mut rt);
        let s = &rt.state;
        // One that may have got there stays, to ask about.
        assert_eq!([s.typed.contains_key(&comment), s.asks.quotes.contains_key("a|ask-1"), s.asks.comment_views.contains_key("a|ask-1")], [reply != Reply::Ok; 3]);
    }
}

#[test]
fn words_outlast_their_questions_until_there_are_too_many_or_the_chat_is_removed() {
    if !isolated("answers::words_outlast_their_questions_until_there_are_too_many_or_the_chat_is_removed") {
        return;
    }
    let dir = Dir::new("answers-words-kept");
    let (mut rt, _) = opened(&dir, &["a", "b"], vec![listed("a", &["ask-1"]), listed("b", &["ask-2"])]);
    let later = Instant::now() + Duration::from_secs(20);
    rt.update(|s, _| {
        for id in ["a|ask-1", "b|ask-2"] {
            s.typed.insert(format!("{id}|0"), rune::TextEdit::new(id));
            s.asks.quotes.insert(id.into(), "a part".into());
        }
    });
    rt.frame(DT);
    for chat in ["a", "b"] {
        send(&rt, Bg::Requests(chat.into(), Vec::new(), later));
    }
    rt.update(|s, _| crate::over::inbox::read_for_test(s, later, Vec::new()));
    rt.frame(DT);
    rt.state.clock += 100_000.0;
    calm(&mut rt);
    let has = |rt: &Runtime<App>, id: &str| (rt.state.typed.contains_key(&format!("{id}|0")), rt.state.asks.quotes.contains_key(id));
    assert_eq!((has(&rt, "a|ask-1"), has(&rt, "b|ask-2")), ((true, true), (true, true)), "closed, and long ago");
    send(&rt, Bg::Removed(vec![feed::watch::Removal { id: "b".into(), unlisted: false, rekeyed_to: None }]));
    rt.frame(DT);
    assert_eq!((has(&rt, "a|ask-1"), has(&rt, "b|ask-2")), ((true, true), (false, false)), "they go with a removed chat");
    rt.update(|s, _| (0..199).for_each(|n| _ = s.typed.insert(format!("a|more-{n}|0"), rune::TextEdit::new("more"))));
    rt.frame(DT);
    assert_eq!(has(&rt, "a|ask-1"), (true, true), "two hundred are kept");
    rt.update(|s, _| _ = s.typed.insert("a|last|0".into(), rune::TextEdit::new("more")));
    rt.frame(DT);
    assert_eq!((has(&rt, "a|ask-1"), rt.state.typed.len()), ((false, false), 200), "and the oldest goes first");
}

#[test]
fn a_part_of_a_list_takes_nothing_away() {
    if !isolated("answers::a_part_of_a_list_takes_nothing_away") {
        return;
    }
    let dir = Dir::new("answers-part");
    let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1", "ask-2"])]);
    let later = |secs| Instant::now() + Duration::from_secs(secs);
    let offered = |rt: &Runtime<App>| {
        let ids = |all: Vec<&feed::catalog::OpenRequest>| all.iter().map(|r| r.id.clone()).collect::<std::collections::BTreeSet<_>>();
        (ids(answers::open_in(&rt.state, "a")), decision(&rt.state, "a").map(|d| ids(answers::open_of(&rt.state, &d))).unwrap_or_default())
    };
    let both: std::collections::BTreeSet<String> = ["ask-1".to_string(), "ask-2".to_string()].into();
    send(&rt, Bg::RequestsInPart("a".into(), vec![serde_json::from_value(ask("ask-2")).unwrap()], later(2)));
    rt.update(|s, _| crate::over::inbox::read_for_test(s, later(3), Vec::new()));
    rt.frame(DT);
    assert_eq!(offered(&rt), (both.clone(), both), "both cards keep both");
    // The chat's own whole list closes it in both at once.
    send(&rt, Bg::Requests("a".into(), vec![serde_json::from_value(ask("ask-2")).unwrap()], later(4)));
    rt.frame(DT);
    let one: std::collections::BTreeSet<String> = ["ask-2".to_string()].into();
    assert_eq!(offered(&rt), (one.clone(), one));
    assert_eq!(server.sent(), 0);
}

#[test]
fn a_question_closed_while_its_commented_on_goes_from_its_chat() {
    if !isolated("answers::a_question_closed_while_its_commented_on_goes_from_its_chat") {
        return;
    }
    let dir = Dir::new("answers-comment-closed");
    let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
    server.holds.store(true, Ordering::SeqCst);
    rt.update(|s, _| {
        s.typed.insert(crate::over::inbox::comment_key("a|ask-1"), rune::TextEdit::new("Why?"));
        crate::over::inbox::comment(s, "a", "ask-1");
    });
    send(&rt, Bg::Requests("a".into(), Vec::new(), Instant::now()));
    rt.frame(DT);
    assert!(answers::closed(&rt.state, "a", "ask-1") && answers::open_in(&rt.state, "a").is_empty());
    server.holds.store(false, Ordering::SeqCst);
}

#[test]
fn a_failure_with_no_question_is_told_of_too() {
    if !isolated("answers::a_failure_with_no_question_is_told_of_too") {
        return;
    }
    let parked = json!({"key": "parked:work-a", "kind": "parked", "group": "waiting", "sessionId": "a", "projectId": "p1", "workItem": "work-a", "workTitle": "Finish the report", "reason": "Waiting on you", "since": "2026-11-27T08:58:00Z", "requests": []});
    let stopped = json!({"key": "stopped:a", "kind": "turn", "group": "stopped", "sessionId": "a", "projectId": "p1", "reason": "It stopped", "since": "2026-11-27T08:58:00Z", "requests": []});
    let review = json!({"key": "review:p1:W1", "kind": "review", "group": "review", "sessionId": "a", "projectId": "p1", "ledgerKey": "p1", "workItem": "W1", "workTitle": "Finish the report", "reason": "Ready to check", "since": "2026-11-27T08:58:00Z", "submit": 1, "requests": []});
    type Act = fn(&mut App, &feed::decisions::Decision);
    let approve: Act = |s, d| crate::over::inbox::review(s, d, feed::review::Verdict::Approve, "");
    let reply: Act = |s, d| {
        s.ov.inbox.replies.insert(d.id(), rune::TextEdit::new("Carry on"));
        crate::over::inbox::reply(s, d);
    };
    for (what, row, act) in [("parked", &parked, crate::over::inbox::not_now as Act), ("stopped", &stopped, crate::over::inbox::not_now), ("a reply", &parked, reply), ("a verdict", &review, approve)] {
        for away in [true, false] {
            let dir = Dir::new("answers-no-question");
            let mut rt = runtime(app(vec![session("a", 0, json!({"capabilities": {"send": true}})), session("b", 1, json!({}))], &dir), (1440.0, 900.0));
            let server = Server::new(vec![row.clone()]);
            rt.update(|s, _| {
                s.hosts.connected(server.client.clone());
                crate::over::nav::go(s, Route::project_view("p1", agenthail_ui::nav::ProjectView::Decisions));
            });
            read_here(&mut rt);
            calm(&mut rt);
            *server.reply.lock().unwrap() = Reply::Refused;
            server.holds.store(true, Ordering::SeqCst);
            rt.update(|s, _| {
                let d = decision(s, "a").unwrap();
                act(s, &d);
                if away {
                    crate::over::nav::go(s, Route::apps());
                }
            });
            server.holds.store(false, Ordering::SeqCst);
            until(&mut rt, |s| s.ov.inbox.acting.is_empty() && s.ov.inbox.replying.is_empty() && s.ov.inbox.telling.is_empty());
            calm(&mut rt);
            let notice = rt.state.ov.notice.clone().unwrap_or_default();
            assert!(!rt.state.ov.inbox.notes.is_empty(), "{what}: it failed");
            assert_eq!(!notice.is_empty(), away, "{what}, away {away}: {notice:?}");
        }
    }
}

fn as_decisions(mut row: serde_json::Value) -> serde_json::Value {
    for (n, r) in row["requests"].as_array_mut().unwrap().iter_mut().enumerate() {
        r["kind"] = json!("ask");
        r["tool"] = json!("");
        r["ask"] = json!({"decision": {"ledgerKey": "project:p1", "questionId": format!("Q{n}"), "revision": 1, "current": true}});
    }
    row
}

#[test]
fn a_reason_stays_when_its_question_was_closed_before_the_dismissal_got_there() {
    if !isolated("answers::a_reason_stays_when_its_question_was_closed_before_the_dismissal_got_there") {
        return;
    }
    // Which is still open when the dismissal gets there.
    for open in [None, Some("ask-1"), Some("ask-2")] {
        let dir = Dir::new("answers-late-dismissal");
        let (mut rt, server) = opened(&dir, &["a"], vec![as_decisions(listed("a", &["ask-1", "ask-2"]))]);
        let d = decision(&rt.state, "a").unwrap();
        let comment = |id: &str| crate::over::inbox::comment_key(&format!("a|{id}"));
        rt.update(|s, _| {
            for id in ["ask-1", "ask-2"] {
                s.typed.insert(comment(id), rune::TextEdit::new(&format!("why not {id}")));
                s.asks.quotes.insert(format!("a|{id}"), "a part".into());
                s.picks.insert(format!("a|{id}"), vec!["east".into()]);
            }
        });
        server.open.lock().unwrap()[0]["requests"].as_array_mut().unwrap().retain(|r| open.is_some_and(|open| r["id"] == *open));
        rt.update(|s, _| crate::over::inbox::not_now(s, &d));
        done(&mut rt);
        assert_eq!(server.sent(), 2, "both are tried");
        for id in ["ask-1", "ask-2"] {
            assert!(answers::busy(&rt.state, "a", id), "{id} is over everywhere, open {open:?}");
            let kept = (rt.state.typed.contains_key(&comment(id)), rt.state.asks.quotes.contains_key(&format!("a|{id}")), rt.state.picks.contains_key(&format!("a|{id}")));
            let late = open != Some(id);
            assert_eq!(kept, (late, late, late), "{id}, open {open:?}");
        }
        let left = decision(&rt.state, "a").map(|d| answers::open_of(&rt.state, &d).iter().map(|r| r.id.clone()).collect::<Vec<_>>()).unwrap_or_default();
        assert!(left.is_empty(), "no card has {left:?}, open {open:?}");
    }
    // One is closed, and then the other is refused.
    let dir = Dir::new("answers-late-and-refused");
    let (mut rt, server) = opened(&dir, &["a"], vec![as_decisions(listed("a", &["ask-1", "ask-2"]))]);
    let d = decision(&rt.state, "a").unwrap();
    rt.update(|s, _| {
        for id in ["a|ask-1", "a|ask-2"] {
            s.typed.insert(crate::over::inbox::comment_key(id), rune::TextEdit::new("why not"));
            s.picks.insert(id.into(), vec!["east".into()]);
        }
    });
    server.refuses.lock().unwrap().push("ask-2".into());
    server.open.lock().unwrap()[0]["requests"].as_array_mut().unwrap().retain(|r| r["id"] == "ask-2");
    rt.update(|s, _| crate::over::inbox::not_now(s, &d));
    done(&mut rt);
    assert_eq!((rt.state.typed.len(), rt.state.picks.len()), (2, 2), "neither took anything");
    assert_eq!(["ask-1", "ask-2"].map(|id| answers::busy(&rt.state, "a", id)), [true, false]);
}

#[test]
fn a_comment_thats_about_something_else_by_now_keeps_all_of_it() {
    if !isolated("answers::a_comment_thats_about_something_else_by_now_keeps_all_of_it") {
        return;
    }
    for change in ["quote", "view", "text", "nothing"] {
        let dir = Dir::new("answers-comment-whole");
        let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1"])]);
        let comment = crate::over::inbox::comment_key("a|ask-1");
        let pin = |version| feed::basis::ViewPin { session_id: "a".into(), name: "plan".into(), version };
        rt.update(|s, _| {
            s.typed.insert(comment.clone(), rune::TextEdit::new("Why?"));
            s.asks.quotes.insert("a|ask-1".into(), "one part".into());
            s.asks.comment_views.insert("a|ask-1".into(), pin(1));
        });
        server.holds.store(true, Ordering::SeqCst);
        rt.update(|s, _| crate::over::inbox::comment(s, "a", "ask-1"));
        a_moment(&mut rt);
        rt.update(|s, _| match change {
            "quote" => _ = s.asks.quotes.insert("a|ask-1".into(), "another part".into()),
            "view" => _ = s.asks.comment_views.insert("a|ask-1".into(), pin(2)),
            "text" => _ = s.typed.insert(comment.clone(), rune::TextEdit::new("Why not?")),
            _ => {}
        });
        let before = answers::comment_box(&rt.state, "a|ask-1");
        server.holds.store(false, Ordering::SeqCst);
        done(&mut rt);
        let after = answers::comment_box(&rt.state, "a|ask-1");
        if change == "nothing" {
            assert_eq!(after, answers::Words::new(comment, ""));
        } else {
            assert_eq!(after, before, "the {change} was changed");
        }
    }
}

#[test]
fn one_question_id_in_two_chats_is_two_questions_with_words_of_their_own() {
    if !isolated("answers::one_question_id_in_two_chats_is_two_questions_with_words_of_their_own") {
        return;
    }
    let dir = Dir::new("answers-one-id");
    let (mut rt, server) = opened(&dir, &["a", "b"], vec![listed("a", &["ask-1"]), listed("b", &["ask-1"])]);
    calm(&mut rt);
    let types = |rt: &mut Runtime<App>, chat: &str, words: &str| {
        rt.update(|s, _| crate::over::nav::go(s, Route::session(chat)));
        calm(rt);
        if rt.find("other-ask-1|0").is_none() {
            let (x, y) = rt.find("question-line").unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            calm(rt);
        }
        rt.update(|_, tx| tx.focus("other-ask-1|0", true));
        calm(rt);
        rt.paste(words);
        calm(rt);
    };
    types(&mut rt, "a", "the north");
    types(&mut rt, "b", "the south");
    let said = |rt: &Runtime<App>, chat: &str| rt.state.typed.get(&format!("{chat}|ask-1|0")).map(|t| t.text.clone());
    assert_eq!((said(&rt, "a").as_deref(), said(&rt, "b").as_deref()), (Some("the north"), Some("the south")));
    rt.update(|s, _| crate::answer_request(s, "b", "ask-1", Response::picks(Vec::new(), [("Which region?".to_string(), "the south".to_string())].into())));
    done(&mut rt);
    assert_eq!(server.sent(), 1);
    assert_eq!((said(&rt, "a").as_deref(), said(&rt, "b")), (Some("the north"), None), "only what was sent goes");
}

#[test]
fn words_follow_their_chat_to_a_new_id_and_two_boxes_become_one() {
    if !isolated("answers::words_follow_their_chat_to_a_new_id_and_two_boxes_become_one") {
        return;
    }
    let dir = Dir::new("answers-words-rekeyed");
    let (mut rt, server) = opened(&dir, &["a"], vec![listed("a", &["ask-1", "ask-2", "ask-3"])]);
    let mine = Response::picks(Vec::new(), [("Which region?".to_string(), "the north".to_string())].into());
    server.holds.store(true, Ordering::SeqCst);
    rt.update(|s, _| {
        s.typed.insert("a|ask-1|0".into(), rune::TextEdit::new("the north"));
        s.typed.insert("a|ask-2|0".into(), rune::TextEdit::new("before"));
        s.typed.insert("a2|ask-2|0".into(), rune::TextEdit::new("after"));
        s.typed.insert("a|ask-3|decision".into(), rune::TextEdit::new("Why?"));
        s.asks.quotes.insert("a|ask-3".into(), "a part".into());
        s.picks.insert("a|ask-3".into(), vec!["east".into()]);
        crate::answer_request(s, "a", "ask-1", mine);
    });
    a_moment(&mut rt);
    rt.update(|s, _| {
        s.sessions = vec![session("a2", 0, json!({}))].into();
        crate::follow_rekeys(s, [("a".into(), "a2".into())]);
    });
    let said = |rt: &Runtime<App>, key: &str| rt.state.typed.get(key).map(|t| t.text.clone());
    assert_eq!(said(&rt, "a2|ask-1|0").as_deref(), Some("the north"));
    assert_eq!(said(&rt, "a2|ask-2|0").as_deref(), Some("before\nafter"), "neither is lost");
    assert_eq!((said(&rt, "a2|ask-3|decision").as_deref(), rt.state.asks.quotes.get("a2|ask-3").map(String::as_str), rt.state.picks.get("a2|ask-3").map(Vec::len)), (Some("Why?"), Some("a part"), Some(1)));
    server.holds.store(false, Ordering::SeqCst);
    done(&mut rt);
    assert_eq!(said(&rt, "a2|ask-1|0"), None, "what was sent under the old id goes from the new one");
    assert_eq!(rt.state.typed.len(), 2);
}

/// Lets what isn't confirmed be settled by a read that still lists it.
fn freed(rt: &mut Runtime<App>, rows: Vec<serde_json::Value>) {
    answers::AHEAD.set(answers::AHEAD.get() + Duration::from_secs(20));
    let rows = rows.into_iter().map(|row| serde_json::from_value(row).unwrap()).collect();
    rt.update(|s, _| crate::over::inbox::read_for_test(s, answers::now(), rows));
    rt.frame(DT);
}

fn comments(rt: &mut Runtime<App>, chat: &str) {
    rt.update(|s, _| crate::over::inbox::comment(s, chat, "ask-1"));
}

/// What the button says and what's beside it.
fn button(rt: &Runtime<App>) -> (bool, Option<String>) {
    let says = |t: &str| rt.elements().iter().any(|e| !e.exiting && e.text.as_deref() == Some(t));
    let line = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).find(|t| t.starts_with("This comment was sent"));
    (says("Send again"), line.map(|t| t.to_string()))
}

#[test]
fn an_unconfirmed_comment_sent_again_is_posted_once() {
    if !isolated("answers::an_unconfirmed_comment_sent_again_is_posted_once") {
        return;
    }
    let row = || as_decisions(listed("a", &["ask-1"]));
    let comment = crate::over::inbox::comment_key("a|ask-1");
    for change in ["nothing", "the text", "the quote"] {
        let dir = Dir::new("answers-comment-again");
        let (mut rt, server) = opened(&dir, &["a"], vec![row()]);
        let (x, y) = rt.find("question-line").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        calm(&mut rt);
        rt.update(|s, _| {
            s.typed.insert(comment.clone(), rune::TextEdit::new("Why?"));
            s.asks.quotes.insert("a|ask-1".into(), "a part".into());
        });
        *server.reply.lock().unwrap() = Reply::Lost;
        comments(&mut rt, "a");
        done(&mut rt);
        assert_eq!((server.posted.lock().unwrap().len(), answers::comment_box(&rt.state, "a|ask-1").text.as_str()), (1, "Why?"), "it got there, and nobody knows");
        *server.reply.lock().unwrap() = Reply::Ok;
        freed(&mut rt, vec![row()]);
        calm(&mut rt);
        assert_eq!(button(&rt), (true, Some("This comment was sent, not confirmed. Sending it again can't post it twice.".into())));
        rt.update(|s, _| match change {
            "the text" => _ = s.typed.insert(comment.clone(), rune::TextEdit::new("Why not?")),
            "the quote" => _ = s.asks.quotes.insert("a|ask-1".into(), "another".into()),
            _ => {}
        });
        calm(&mut rt);
        assert_eq!(button(&rt).0, change == "nothing", "{change} changed");
        comments(&mut rt, "a");
        done(&mut rt);
        assert_eq!(server.sent(), 2);
        assert_eq!(server.posted.lock().unwrap().len(), if change == "nothing" { 1 } else { 2 }, "{change} changed");
        assert_eq!(answers::comment_box(&rt.state, "a|ask-1"), answers::Words::new(comment.clone(), ""), "it's known to be there");
        // The same words later are another comment.
        rt.update(|s, _| {
            s.typed.insert(comment.clone(), rune::TextEdit::new("Why?"));
            s.asks.quotes.insert("a|ask-1".into(), if change == "the quote" { "another" } else { "a part" }.into());
        });
        if change == "nothing" {
            comments(&mut rt, "a");
            done(&mut rt);
            assert_eq!(server.posted.lock().unwrap().len(), 2);
        }
    }
}

#[test]
fn a_comment_that_could_be_posted_twice_goes_only_with_send_again() {
    if !isolated("answers::a_comment_that_could_be_posted_twice_goes_only_with_send_again") {
        return;
    }
    for why in ["another caller", "a new id", "a month later", "the service lost it", "the key was another's", "out of reach"] {
        let dir = Dir::new("answers-comment-twice");
        let row = |chat: &str| as_decisions(listed(chat, &["ask-1"]));
        let (mut rt, server) = opened(&dir, &["a"], vec![row("a")]);
        let (x, y) = rt.find("question-line").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        calm(&mut rt);
        rt.update(|s, _| _ = s.typed.insert(crate::over::inbox::comment_key("a|ask-1"), rune::TextEdit::new("Why?")));
        *server.reply.lock().unwrap() = Reply::Lost;
        comments(&mut rt, "a");
        done(&mut rt);
        freed(&mut rt, vec![row("a")]);
        *server.reply.lock().unwrap() = Reply::Ok;
        let mut chat = "a";
        match why {
            "another caller" => rt.update(|s, _| s.hosts.connected(feed::catalog::Client::new(&server.base, "another"))),
            "a new id" => {
                chat = "a2";
                server.open.lock().unwrap()[0]["sessionId"] = json!("a2");
                rt.update(|s, _| {
                    s.sessions = vec![session("a2", 0, json!({"attention": {"kind": "question", "reason": "Which region?"}}))].into();
                    crate::follow_rekeys(s, [("a".into(), "a2".into())]);
                });
            }
            "a month later" => answers::AHEAD.set(Duration::from_secs(31 * 24 * 3600)),
            "the service lost it" | "the key was another's" => {
                let lost = why == "the service lost it";
                server.keys.lock().unwrap().values_mut().for_each(|(was, known)| if lost { *known = false } else { *was = json!("something else") });
                comments(&mut rt, "a");
                done(&mut rt);
                assert_eq!((server.sent(), server.posted.lock().unwrap().len()), (2, 1));
            }
            _ => {
                // Not reaching it this time says nothing of the time before.
                *server.reply.lock().unwrap() = Reply::Away;
                comments(&mut rt, "a");
                done(&mut rt);
                assert_eq!(server.sent(), 2);
                assert_eq!(answers::unsettled(&rt.state, "a", "ask-1"), Some(true));
                continue;
            }
        }
        freed(&mut rt, vec![row(chat)]);
        let before = server.sent();
        calm(&mut rt);
        let (again, line) = button(&rt);
        assert!(again && line.is_some_and(|l| l.contains("may be there already")), "{why}: it says so");
        comments(&mut rt, chat);
        a_moment(&mut rt);
        assert!(!answers::sending(&rt.state, chat, "ask-1") && server.sent() == before, "{why}: Return doesn't send it");
        // Refused, that says nothing of the first one.
        *server.reply.lock().unwrap() = Reply::Refused;
        rt.update(|s, _| crate::over::inbox::comment_again(s, chat, "ask-1"));
        done(&mut rt);
        assert_eq!(answers::unsettled(&rt.state, chat, "ask-1"), Some(false), "{why}");
        *server.reply.lock().unwrap() = Reply::Ok;
        let before = server.sent();
        rt.update(|s, _| crate::over::inbox::comment_again(s, chat, "ask-1"));
        done(&mut rt);
        assert_eq!((server.sent(), server.posted.lock().unwrap().len()), (before + 1, 2), "{why}: a person who was told can");
        assert_eq!(answers::comment_box(&rt.state, &format!("{chat}|ask-1")).text, "", "{why}");
    }
    answers::AHEAD.set(Duration::ZERO);
}

#[test]
fn whats_on_its_way_isnt_confirmed_after_changing_computers() {
    if !isolated("answers::whats_on_its_way_isnt_confirmed_after_changing_computers") {
        return;
    }
    let computer = |id: &str| serde_json::from_value(json!({"hostID": id, "hostName": id, "endpoint": "http://127.0.0.1:1", "token": "made-up"})).unwrap();
    let parked = json!({"key": "parked:work-a", "kind": "parked", "group": "waiting", "sessionId": "a", "projectId": "p1", "workItem": "work-a", "workTitle": "Finish the report", "reason": "Waiting on you", "since": "2026-11-27T08:58:00Z", "requests": []});
    let review = json!({"key": "review:p1:W1", "kind": "review", "group": "review", "sessionId": "a", "projectId": "p1", "ledgerKey": "p1", "workItem": "W1", "workTitle": "Finish the report", "reason": "Ready to check", "since": "2026-11-27T08:58:00Z", "submit": 1, "requests": []});
    let asks = as_decisions(listed("a", &["ask-1"]));
    let mine = || Response::picks(Vec::new(), [("Which region?".to_string(), "the north".to_string())].into());
    for what in ["its own card", "the decision", "a comment", "a dismissal", "parked", "a verdict", "a reply"] {
        for back in [false, true] {
            feed::computers::open(vec![computer("desk"), computer("attic")], Some("desk"));
            let row = match what {
                "parked" | "a reply" => &parked,
                "a verdict" => &review,
                _ => &asks,
            };
            let dir = Dir::new("answers-on-its-way");
            let mut rt = runtime(app(vec![session("a", 0, json!({"capabilities": {"send": true}}))], &dir), (1440.0, 900.0));
            let server = Server::new(vec![row.clone()]);
            rt.update(|s, _| {
                s.pair.at = Some("desk".into());
                s.hosts.connected(server.client.clone());
                crate::over::inbox::refresh(s.hosts.client().unwrap(), &s.ov.inbox);
                crate::fetch_requests(s, "a");
            });
            until(&mut rt, |s| decision(s, "a").is_some() && s.requests.contains_key("a"));
            let d = decision(&rt.state, "a").unwrap();
            let (words, comment) = ("a|ask-1|0".to_string(), crate::over::inbox::comment_key("a|ask-1"));
            server.holds.store(true, Ordering::SeqCst);
            rt.update(|s, _| {
                s.typed.insert(words, rune::TextEdit::new("the north"));
                s.typed.insert(comment, rune::TextEdit::new("Why?"));
                match what {
                    "its own card" => crate::answer_request(s, "a", "ask-1", mine()),
                    "the decision" => crate::over::inbox::answer(s, &d, "ask-1", mine()),
                    "a comment" => crate::over::inbox::comment(s, "a", "ask-1"),
                    "a verdict" => crate::over::inbox::review(s, &d, feed::review::Verdict::Approve, ""),
                    "a reply" => {
                        s.ov.inbox.replies.insert(d.id(), rune::TextEdit::new("Carry on"));
                        crate::over::inbox::reply(s, &d);
                    }
                    _ => crate::over::inbox::not_now(s, &d),
                }
            });
            until(&mut rt, |_| server.sent() == 1);
            rt.update(|s, _| crate::pairing::switch::to(s, "attic"));
            let (mut chat, mut host) = ("desk::a", "desk");
            if back {
                // Before anything is read there.
                rt.update(|s, _| crate::pairing::switch::to(s, "desk"));
                (chat, host) = ("a", "");
            }
            let question = matches!(what, "its own card" | "the decision" | "a comment" | "a dismissal");
            assert!(rt.state.ov.inbox.acting.is_empty() && rt.state.answering.is_none(), "{what}");
            assert_eq!(answers::unsure(&rt.state, chat, "ask-1"), question, "{what}, back {back}");
            if question {
                assert_eq!((rt.state.typed[&format!("{chat}|ask-1|0")].text.as_str(), answers::comment_box(&rt.state, &format!("{chat}|ask-1")).text.as_str()), ("the north", "Why?"), "{what}: the words stay");
            }
            // Told once, wherever a person is.
            rt.update(|s, _| (0..9).for_each(|_| {
                s.clock += 1.0;
                answers::poll(s);
            }));
            let told = rt.state.ov.notice.clone().unwrap_or_default();
            assert_eq!(told.matches("changed computers before an answer came").count(), 1, "{what}, back {back}: {told}");

            // Listed there, it says so and can't be sent again.
            let mut there: feed::decisions::Decision = serde_json::from_value(row.clone()).unwrap();
            (there.session_id, there.project_id, there.host) = (chat.into(), if back { "p1".into() } else { "desk::p1".into() }, host.into());
            rt.update(|s, _| s.hosts.connected(server.client.clone()));
            let note = crate::over::inbox::note_of(&rt.state.ov.inbox, &there);
            assert!(note.as_ref().is_some_and(|n| n.contains("not confirmed: the phone changed computers")), "{what}, back {back}: {note:?}");
            rt.update(|s, _| match what {
                "a verdict" => assert!(!crate::over::inbox::reviewable(&s.ov.inbox, &there)),
                "a reply" => {
                    assert_eq!(crate::over::inbox::reply_may_be_there(s, &there), Some(back));
                    assert_eq!(s.ov.inbox.replies[&there.id()].text, "Carry on");
                    if !back {
                        crate::over::inbox::reply(s, &there);
                    }
                }
                "parked" => assert!(there.open_dismissals(&answers::undismissable(s, &there)).is_empty()),
                _ => {
                    crate::answer_request(s, chat, "ask-1", mine());
                    crate::over::inbox::answer(s, &there, "ask-1", mine());
                }
            });
            a_moment(&mut rt);
            assert_eq!(server.sent(), 1, "{what}, back {back}");
            server.holds.store(false, Ordering::SeqCst);
        }
    }
}

#[test]
fn a_comment_on_its_way_isnt_posted_twice_by_way_of_another_computer() {
    if !isolated("answers::a_comment_on_its_way_isnt_posted_twice_by_way_of_another_computer") {
        return;
    }
    let computer = |id: &str| serde_json::from_value(json!({"hostID": id, "hostName": id, "endpoint": "http://127.0.0.1:1", "token": "made-up"})).unwrap();
    let row = |chat: &str| as_decisions(listed(chat, &["ask-1"]));
    // There, or there and back.
    for back in [false, true] {
        feed::computers::open(vec![computer("desk"), computer("attic")], Some("desk"));
        let dir = Dir::new("answers-comment-by-another");
        let (mut rt, server) = opened(&dir, &["a"], vec![row("a")]);
        server.silent.store(true, Ordering::SeqCst);
        rt.update(|s, _| {
            s.pair.at = Some("desk".into());
            s.typed.insert(crate::over::inbox::comment_key("a|ask-1"), rune::TextEdit::new("Why?"));
            s.asks.comment_views.insert("a|ask-1".into(), feed::basis::ViewPin { session_id: "a".into(), name: "plan".into(), version: 1 });
            crate::over::inbox::comment(s, "a", "ask-1");
        });
        until(&mut rt, |_| server.posted.lock().unwrap().len() == 1);
        rt.update(|s, _| crate::pairing::switch::to(s, "attic"));
        server.silent.store(false, Ordering::SeqCst);
        let mut chat = "desk::a";
        if back {
            rt.update(|s, _| crate::pairing::switch::to(s, "desk"));
            chat = "a";
        }
        // The other computer asks for itself, so the service doesn't know the key from it.
        let client = if back { server.client.clone() } else { feed::catalog::Client::new(&server.base, "attic's") };
        rt.update(|s, _| s.hosts.connected(client));
        if back {
            freed(&mut rt, vec![row(chat)]);
        } else {
            answers::AHEAD.set(answers::AHEAD.get() + Duration::from_secs(20));
            let there = serde_json::from_value(row(chat)).unwrap();
            rt.update(|s, _| crate::over::inbox::host_read_for_test(s, answers::now(), "desk", vec![there]));
            rt.frame(DT);
        }
        assert!(!answers::busy(&rt.state, chat, "ask-1"), "back {back}: a later read frees it");
        assert_eq!(answers::unsettled(&rt.state, chat, "ask-1"), Some(back), "back {back}");
        comments(&mut rt, chat);
        done(&mut rt);
        assert_eq!((server.sent(), server.posted.lock().unwrap().len()), (if back { 2 } else { 1 }, 1), "back {back}: it's there once");
        assert_eq!(answers::comment_box(&rt.state, &format!("{chat}|ask-1")).text, if back { "" } else { "Why?" });
    }
}

#[test]
fn comments_joined_under_a_new_id_say_what_each_was_about() {
    if !isolated("answers::comments_joined_under_a_new_id_say_what_each_was_about") {
        return;
    }
    let dir = Dir::new("answers-comments-joined");
    let mut rt = runtime(app(vec![session("a", 0, json!({})), session("b", 1, json!({}))], &dir), (1440.0, 900.0));
    let pin = |version| feed::basis::ViewPin { session_id: "a".into(), name: "plan".into(), version };
    rt.update(|s, _| {
        for (chat, text, quote, version) in [("a", "What supports this?", "Revenue rose", 1), ("b", "Can we rerun it?", "The control failed", 2)] {
            let asked = format!("{chat}|ask-1");
            s.typed.insert(crate::over::inbox::comment_key(&asked), rune::TextEdit::new(text));
            s.asks.quotes.insert(asked.clone(), quote.into());
            s.asks.comment_views.insert(asked, pin(version));
        }
        crate::follow_rekeys(s, [("a".into(), "b".into())]);
    });
    let both = answers::comment_box(&rt.state, "b|ask-1");
    assert_eq!(both.text, "On “Revenue rose”, plan v1: What supports this?\nCan we rerun it?");
    assert_eq!((both.quote.as_deref(), both.view), (Some("The control failed"), Some(pin(2))));
}

fn joined_computers() {
    let computer = |id: &str| serde_json::from_value(json!({"hostID": id, "hostName": id, "endpoint": "http://127.0.0.1:1", "token": "made-up"})).unwrap();
    feed::computers::open(vec![computer("desk"), computer("attic")], Some("desk"));
}

fn row_of(kind: &str) -> serde_json::Value {
    match kind {
        "parked" => json!({"key": "parked:work-a", "kind": "parked", "group": "waiting", "sessionId": "a", "projectId": "p1", "workItem": "work-a", "workTitle": "Finish the report", "reason": "Waiting on you", "since": "2026-11-27T08:58:00Z", "requests": []}),
        "stopped" => json!({"key": "stopped:a", "kind": "turn", "group": "stopped", "sessionId": "a", "projectId": "p1", "reason": "It stopped", "since": "2026-11-27T08:58:00Z", "requests": []}),
        _ => json!({"key": "review:p1:W1", "kind": "review", "group": "review", "sessionId": "a", "projectId": "p1", "ledgerKey": "p1", "workItem": "W1", "workTitle": "Finish the report", "reason": "Ready to check", "since": "2026-11-27T08:58:00Z", "submit": 1, "requests": []}),
    }
}

/// The app with that one row, read from the computer it's on.
fn with_row(dir: &Dir, row: &serde_json::Value) -> (Runtime<App>, Server, feed::decisions::Decision) {
    let mut rt = runtime(app(vec![session("a", 0, json!({"capabilities": {"send": true}}))], dir), (1440.0, 900.0));
    let server = Server::new(vec![row.clone()]);
    rt.update(|s, _| {
        s.pair.at = Some("desk".into());
        s.hosts.connected(server.client.clone());
        crate::over::inbox::read_for_test(s, answers::now(), vec![serde_json::from_value(row.clone()).unwrap()]);
    });
    until(&mut rt, |s| decision(s, "a").is_some());
    let d = decision(&rt.state, "a").unwrap();
    (rt, server, d)
}

#[test]
fn a_verdict_or_dismissal_that_never_got_there_can_be_given_again() {
    if !isolated("answers::a_verdict_or_dismissal_that_never_got_there_can_be_given_again") {
        return;
    }
    use crate::over::inbox;
    for kind in ["parked", "stopped", "review"] {
        for switched in [false, true] {
            let what = format!("{kind}, switched {switched}");
            joined_computers();
            let dir = Dir::new("answers-never-got-there");
            let row = row_of(kind);
            let (mut rt, server, d) = with_row(&dir, &row);
            let free = |s: &App, d: &feed::decisions::Decision| if kind == "review" { inbox::reviewable(&s.ov.inbox, d) } else { inbox::dismissable(s, d, None) };
            let acts = |s: &mut App, d: &feed::decisions::Decision| if kind == "review" { inbox::review(s, d, feed::review::Verdict::Approve, "") } else { inbox::not_now(s, d) };
            assert!(free(&rt.state, &d), "{what}");
            *server.reply.lock().unwrap() = Reply::Lost;
            server.holds.store(switched, Ordering::SeqCst);
            rt.update(|s, _| acts(s, &d));
            until(&mut rt, |_| server.sent() == 1);
            let (chat, host) = if switched { ("desk::a", "desk") } else { ("a", "") };
            if switched {
                rt.update(|s, _| crate::pairing::switch::to(s, "attic"));
                server.holds.store(false, Ordering::SeqCst);
            } else {
                done(&mut rt);
            }
            let read = |rt: &mut Runtime<App>, later: u64| {
                answers::AHEAD.set(answers::AHEAD.get() + Duration::from_secs(later));
                let there = serde_json::from_value(row.clone()).unwrap();
                rt.update(|s, _| inbox::host_read_for_test(s, answers::now(), host, vec![there]));
                rt.frame(DT);
                decision(&rt.state, chat).unwrap()
            };
            let soon = read(&mut rt, 2);
            assert!(!free(&rt.state, &soon), "{what}: it may still be on its way");
            let later = read(&mut rt, 20);
            assert!(free(&rt.state, &later), "{what}: it's still there, so it can be done");
            assert!(inbox::note_of(&rt.state.ov.inbox, &later).is_some_and(|n| n.starts_with("Sent, not confirmed")), "{what}: and its card says why");
            *server.reply.lock().unwrap() = Reply::Ok;
            rt.update(|s, _| {
                s.hosts.connected(server.client.clone());
                acts(s, &later);
            });
            until(&mut rt, |_| server.sent() == 2);
        }
    }
    answers::AHEAD.set(Duration::ZERO);
}

#[test]
fn only_an_answer_about_the_first_one_settles_a_comment_sent_again() {
    if !isolated("answers::only_an_answer_about_the_first_one_settles_a_comment_sent_again") {
        return;
    }
    // What the service can say to a key it had before, and whether the comment may be there after that. With the same key
    // again where that can still tell, or else only for a person who was told.
    let says = [
        (401, "unauthorized", Some(true)),
        (403, "missing_scope", Some(true)),
        (500, "action_reservation_failed", Some(true)),
        (503, "host_unreachable", Some(true)),
        (504, "host_outcome_unknown", Some(true)),
        (409, "action_outcome_unknown", Some(false)),
        (409, "action_idempotency_mismatch", Some(false)),
        (500, "action_receipt_invalid", Some(false)),
        (502, "host_answer_too_large", Some(false)),
        (409, "host_incompatible", Some(false)),
        (409, "host_transit", Some(false)),
        (404, "host_not_found", Some(false)),
        (500, "registry_error", Some(false)),
        (409, "stale", None),
        (409, "conflict", None),
        (400, "invalid_request", None),
    ];
    for (status, code, then) in says {
        let dir = Dir::new("answers-asked-again");
        let row = || as_decisions(listed("a", &["ask-1"]));
        let (mut rt, server) = opened(&dir, &["a"], vec![row()]);
        rt.update(|s, _| _ = s.typed.insert(crate::over::inbox::comment_key("a|ask-1"), rune::TextEdit::new("Why?")));
        *server.reply.lock().unwrap() = Reply::Lost;
        comments(&mut rt, "a");
        done(&mut rt);
        freed(&mut rt, vec![row()]);
        *server.reply.lock().unwrap() = Reply::Says(status, code);
        comments(&mut rt, "a");
        done(&mut rt);
        assert_eq!((server.sent(), server.posted.lock().unwrap().len()), (2, 1), "{code}");
        assert_eq!((answers::unsettled(&rt.state, "a", "ask-1"), answers::comment_box(&rt.state, "a|ask-1").text.as_str()), (then, "Why?"), "{code}");
        if code == "host_unreachable" {
            // Once more it may only be busy. After that it won't ever say.
            *server.reply.lock().unwrap() = Reply::Taken;
            comments(&mut rt, "a");
            done(&mut rt);
            assert_eq!(answers::unsettled(&rt.state, "a", "ask-1"), Some(false), "taken, and no more is known");
        } else if then == Some(true) {
            *server.reply.lock().unwrap() = Reply::Ok;
            freed(&mut rt, vec![row()]);
            comments(&mut rt, "a");
            done(&mut rt);
            assert_eq!((server.sent(), server.posted.lock().unwrap().len()), (3, 1), "{code}: it's there once");
            assert_eq!(answers::comment_box(&rt.state, "a|ask-1").text, "", "{code}");
        }
    }
    answers::AHEAD.set(Duration::ZERO);
}

#[test]
fn a_reply_that_may_be_there_isnt_sent_twice() {
    if !isolated("answers::a_reply_that_may_be_there_isnt_sent_twice") {
        return;
    }
    use crate::over::inbox;
    for route in ["here", "by another", "there and back"] {
        joined_computers();
        let dir = Dir::new("answers-reply-again");
        let row = row_of("parked");
        let (mut rt, server, d) = with_row(&dir, &row);
        *server.reply.lock().unwrap() = Reply::Lost;
        rt.update(|s, _| {
            s.ov.inbox.replies.insert(d.id(), rune::TextEdit::new("Carry on"));
            inbox::reply(s, &d);
        });
        until(&mut rt, |s| s.ov.inbox.replying.is_empty());
        assert_eq!(server.posted.lock().unwrap().len(), 1);
        let (mut chat, mut host) = ("a", "");
        if route != "here" {
            rt.update(|s, _| crate::pairing::switch::to(s, "attic"));
            (chat, host) = ("desk::a", "desk");
        }
        if route == "there and back" {
            rt.update(|s, _| crate::pairing::switch::to(s, "desk"));
            (chat, host) = ("a", "");
        }
        let there = serde_json::from_value(row).unwrap();
        rt.update(|s, _| {
            s.sessions = vec![session(chat, 0, json!({"capabilities": {"send": true}}))].into();
            s.hosts.connected(if host.is_empty() { server.client.clone() } else { feed::catalog::Client::new(&server.base, "attic's") });
            inbox::host_read_for_test(s, answers::now(), host, vec![there]);
        });
        rt.frame(DT);
        let there = decision(&rt.state, chat).unwrap();
        let once = route != "by another";
        assert_eq!((rt.state.ov.inbox.replies[&there.id()].text.as_str(), inbox::reply_may_be_there(&rt.state, &there)), ("Carry on", Some(once)), "{route}");
        assert!(inbox::note_of(&rt.state.ov.inbox, &there).is_some_and(|n| n.contains("not confirmed")), "{route}: its card says so");
        *server.reply.lock().unwrap() = Reply::Ok;
        rt.update(|s, _| inbox::reply(s, &there));
        until(&mut rt, |s| s.ov.inbox.replying.is_empty());
        assert_eq!((server.sent(), server.posted.lock().unwrap().len()), (if once { 2 } else { 1 }, 1), "{route}");
        assert_eq!(rt.state.ov.inbox.replies.contains_key(&there.id()), !once, "{route}");
        if once {
            // The same words later are another reply.
            rt.update(|s, _| _ = s.ov.inbox.replies.insert(there.id(), rune::TextEdit::new("Carry on")));
            assert_eq!(inbox::reply_may_be_there(&rt.state, &there), None, "{route}");
        }
        if !once {
            rt.update(|s, _| inbox::reply_as_new(s, &there));
            until(&mut rt, |s| s.ov.inbox.replying.is_empty());
            assert_eq!(server.posted.lock().unwrap().len(), 2, "a person who was told can");
        }
    }
}

#[test]
fn a_reply_keeps_its_mark_when_work_joins_or_leaves_its_card() {
    if !isolated("answers::a_reply_keeps_its_mark_when_work_joins_or_leaves_its_card") {
        return;
    }
    use crate::over::inbox;
    let row = |work: &str| {
        let mut row = row_of("parked");
        (row["key"], row["workItem"], row["since"]) = (json!(format!("parked:{work}")), json!(work), json!(format!("2026-11-27T08:5{}:00Z", work.as_bytes()[5] - b'a')));
        row
    };
    let read = |rt: &mut Runtime<App>, works: &[&str]| {
        let rows = works.iter().map(|work| serde_json::from_value(row(work)).unwrap()).collect();
        rt.update(|s, _| inbox::read_for_test(s, answers::now(), rows));
        rt.frame(DT);
        rt.state.ov.inbox.inbox.iter().flat_map(|i| &i.decisions).find(|d| d.is_parked()).cloned().unwrap()
    };
    let (ab, b) = (["work-a", "work-b"], ["work-b"]);
    // What the card covers when it's sent, and later. In the last its first item left, and in the one before one came first.
    for (first, then) in [(&ab[..], &ab[..]), (&ab, &["work-a"]), (&["work-a"], &ab), (&b, &ab), (&ab, &b)] {
        for in_flight in [false, true] {
            let what = format!("{first:?}, then {then:?}, in flight {in_flight}");
            let dir = Dir::new("answers-reply-covers");
            let mut rt = runtime(app(vec![session("a", 0, json!({"capabilities": {"send": true}}))], &dir), (1440.0, 900.0));
            let server = Server::new(Vec::new());
            // Only what's read here counts.
            server.unread.store(true, Ordering::SeqCst);
            rt.update(|s, _| s.hosts.connected(server.client.clone()));
            let card = read(&mut rt, first);
            *server.reply.lock().unwrap() = Reply::Lost;
            server.holds.store(in_flight, Ordering::SeqCst);
            rt.update(|s, _| {
                s.ov.inbox.replies.insert(card.id(), rune::TextEdit::new("Keep it"));
                inbox::reply(s, &card);
            });
            until(&mut rt, |s| server.sent() == 1 && (in_flight || s.ov.inbox.replying.is_empty()));
            let card = read(&mut rt, then);
            assert_eq!(rt.state.ov.inbox.replies.get(&card.id()).map(|t| t.text.as_str()), Some("Keep it"), "{what}: the words are on the card");
            if in_flight {
                assert!(rt.state.ov.inbox.is_replying(&card.id()), "{what}: it's still on its way");
                server.holds.store(false, Ordering::SeqCst);
                until(&mut rt, |s| s.ov.inbox.replying.is_empty());
            }
            let same = first == then;
            assert_eq!(inbox::reply_may_be_there(&rt.state, &card), Some(same), "{what}");
            assert!(inbox::note_of(&rt.state.ov.inbox, &card).is_some_and(|n| n.contains("not confirmed")), "{what}: the card says so");
            *server.reply.lock().unwrap() = Reply::Ok;
            rt.update(|s, _| inbox::reply(s, &card));
            until(&mut rt, |s| s.ov.inbox.replying.is_empty());
            assert_eq!((server.sent(), server.posted.lock().unwrap().len()), (if same { 2 } else { 1 }, 1), "{what}: Return doesn't send another");
            if !same {
                rt.update(|s, _| inbox::reply_as_new(s, &card));
                until(&mut rt, |s| s.ov.inbox.replying.is_empty());
                assert_eq!(server.posted.lock().unwrap().len(), 2, "{what}: a person who was told can");
            }
            assert!(!rt.state.ov.inbox.replies.contains_key(&card.id()), "{what}: it's known to be there");
            // Work that only the first one covered may have it still.
            rt.update(|s, _| _ = s.ov.inbox.replies.insert(card.id(), rune::TextEdit::new("Keep it")));
            assert_eq!(inbox::reply_may_be_there(&rt.state, &card), None, "{what}");
            let left: Vec<&str> = first.iter().filter(|work| !then.contains(work)).copied().collect();
            if !left.is_empty() {
                let other = read(&mut rt, &left);
                rt.update(|s, _| _ = s.ov.inbox.replies.insert(other.id(), rune::TextEdit::new("Keep it")));
                assert_eq!(inbox::reply_may_be_there(&rt.state, &other), Some(false), "{what}: {left:?}");
            }
        }
    }
}

#[test]
fn a_held_question_only_its_chat_lists_is_freed_by_reading_the_chat() {
    if !isolated("answers::a_held_question_only_its_chat_lists_is_freed_by_reading_the_chat") {
        return;
    }
    let reads = |server: &Server| server.read.lock().unwrap().len();
    // Once with a read that fails first.
    for fails in [false, true] {
        joined_computers();
        let dir = Dir::new("answers-held-led");
        let mut rt = runtime(app(vec![session("a", 0, json!({})), session("b", 1, json!({}))], &dir), (1440.0, 900.0));
        let server = Server::new(vec![listed("a", &["ask-1"])]);
        server.led.store(true, Ordering::SeqCst);
        rt.update(|s, _| {
            s.pair.at = Some("desk".into());
            s.hosts.connected(server.client.clone());
            crate::over::nav::go(s, Route::session("b"));
            crate::fetch_requests(s, "a");
        });
        until(&mut rt, |s| s.requests.get("a").is_some_and(|r| !r.is_empty()));
        server.holds.store(true, Ordering::SeqCst);
        rt.update(|s, _| crate::answer_request(s, "a", "ask-1", east()));
        until(&mut rt, |_| server.sent() == 1);
        rt.update(|s, _| crate::pairing::switch::to(s, "attic"));
        *server.reply.lock().unwrap() = Reply::Refused;
        server.holds.store(false, Ordering::SeqCst);
        server.open.lock().unwrap()[0]["sessionId"] = json!("desk::a");
        server.unread.store(fails, Ordering::SeqCst);
        let before = reads(&server);
        rt.update(|s, _| {
            s.sessions = vec![session("desk::a", 0, json!({})), session("desk::b", 1, json!({}))].into();
            s.hosts.connected(server.client.clone());
        });
        let polls = |rt: &mut Runtime<App>, times: usize| (0..times).for_each(|_| {
            std::thread::sleep(Duration::from_millis(5));
            rt.frame(DT);
        });
        polls(&mut rt, 40);
        assert_eq!(reads(&server), before, "nobody opened it, and it's too soon");
        assert!(answers::unsure(&rt.state, "desk::a", "ask-1"));
        let past = |rt: &mut Runtime<App>, secs| rt.update(|s, _| s.ov.inbox.later_for_test(Duration::from_secs(secs)));
        past(&mut rt, 7);
        if fails {
            polls(&mut rt, 60);
            assert_eq!(reads(&server), before + 1, "read once, not at every poll");
            assert!(answers::unsure(&rt.state, "desk::a", "ask-1"));
            server.unread.store(false, Ordering::SeqCst);
            past(&mut rt, 16);
        }
        until(&mut rt, |s| !s.ov.inbox.unconfirmed.contains("desk::a|ask-1"));
        assert!(!answers::busy(&rt.state, "desk::a", "ask-1"), "fails {fails}: it's open, so it can be answered");
        let after = reads(&server);
        past(&mut rt, 16);
        polls(&mut rt, 40);
        assert_eq!(reads(&server), after, "with nothing held, nothing more is read");
    }
}

#[test]
fn a_review_being_written_comes_along_to_another_computer() {
    if !isolated("answers::a_review_being_written_comes_along_to_another_computer") {
        return;
    }
    use crate::over::inbox;
    joined_computers();
    let dir = Dir::new("answers-review-written");
    let row = row_of("review");
    let (mut rt, server, d) = with_row(&dir, &row);
    rt.update(|s, _| {
        inbox::ask_changes(s, &d);
        s.ov.inbox.note.as_mut().unwrap().text = rune::TextEdit::new("Please rerun the tests");
        crate::pairing::switch::to(s, "attic");
        // Sent before anything is read there, it stays.
        inbox::send_changes(s);
    });
    let n = rt.state.ov.inbox.note.as_ref().expect("it stays open");
    assert_eq!((n.text.text.as_str(), n.gone, n.why.is_some()), ("Please rerun the tests", false, true));
    let there = serde_json::from_value(row).unwrap();
    rt.update(|s, _| {
        s.hosts.connected(server.client.clone());
        inbox::host_read_for_test(s, answers::now(), "desk", vec![there]);
    });
    rt.frame(DT);
    rt.update(|s, _| inbox::send_changes(s));
    until(&mut rt, |_| server.sent() == 1);
    assert_eq!(server.sent.lock().unwrap()[0]["note"], "Please rerun the tests");
}

#[test]
fn a_pause_doesnt_count_as_time_for_a_line_to_be_drawn() {
    if !isolated("answers::a_pause_doesnt_count_as_time_for_a_line_to_be_drawn") {
        return;
    }
    let dir = Dir::new("answers-pause");
    let mut rt = runtime(app(vec![session("a", 0, json!({}))], &dir), (1440.0, 900.0));
    rt.update(|s, _| answers::tell(s, vec!["a".into()], "A chat".into(), "Not sent: no"));
    let mut after = |secs: f64| {
        let mut told = false;
        rt.update(|s, _| {
            s.clock += secs;
            told = answers::poll(s);
        });
        told
    };
    assert!(!after(5.0), "the app was busy, and nothing was drawn since");
    assert!((0..20).any(|_| after(0.02)), "and then it's told");
}

/// Reads, answers, comments, dismissals and what happens on the server, in random orders, checked against what's true there.
/// A read says what was so when it began, and arrives whenever.
mod orders {
    use std::collections::HashMap;

    use super::*;
    use crate::over::inbox;

    /// The same every run, and different for each order.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % sides
        }

        fn one<T: Clone>(&mut self, of: &[T]) -> Option<T> {
            if of.is_empty() { None } else { Some(of[self.roll(of.len() as u64) as usize].clone()) }
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Kind {
        /// All of a chat's own questions.
        Whole,
        /// Some of them, as an agent didn't answer in time.
        Part,
        /// Everyone's, which leaves some out without saying so.
        Decisions,
    }

    #[derive(Clone, Debug)]
    struct Read {
        kind: Kind,
        at: u64,
        /// Each chat's, by its place and its id then.
        lists: Vec<(usize, String, Vec<String>)>,
        parked: Vec<(bool, bool)>,
    }

    #[derive(Default)]
    struct Question {
        id: String,
        chat: usize,
        /// The app has offered it.
        seen: bool,
        closed: Option<u64>,
        /// The server is passing an answer on, and leaves it out of what it lists.
        claimed: bool,
        /// When it did, from and to.
        claims: Vec<(u64, u64)>,
        /// An answer, comment or dismissal of it was taken, or may have been.
        sent: Option<u64>,
        /// The app was told it's closed.
        stale: bool,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Act {
        /// From the chat's own card.
        Own,
        Answer,
        Comment,
        Dismiss,
        DismissAll,
        /// What a chat parked, which has no question.
        Parked,
        /// To what it parked, as a message.
        Reply,
    }

    /// What a box says, with what a comment quotes and is pinned to.
    type Said = (Option<String>, Option<String>, Option<feed::basis::ViewPin>);

    /// Something on its way to the server.
    #[derive(Clone, Debug)]
    struct Going {
        act: Act,
        chat: usize,
        /// The chat's id it went to.
        to: String,
        questions: Vec<usize>,
        card: Option<feed::decisions::Decision>,
        /// The boxes whose words went, and what they were.
        words: Vec<(String, Said)>,
        /// All that's in a comment's or a reply's request, which goes with its key.
        asked: String,
        /// The key a comment or a reply went with.
        key: Option<(bool, String)>,
    }

    struct World {
        base: Instant,
        base_url: String,
        /// Seconds since `base`, for the server and the app.
        now: u64,
        chats: Vec<String>,
        questions: Vec<Question>,
        reads: Vec<Read>,
        going: Vec<Going>,
        /// Cards drawn at some time, which can still be pressed.
        cards: Vec<(usize, feed::decisions::Decision)>,
        /// What's in each box, and what each question's comment quotes and is pinned to, by the chat's place and the question.
        boxes: std::collections::BTreeMap<String, String>,
        quotes: HashMap<String, String>,
        views: HashMap<String, feed::basis::ViewPin>,
        /// Whether each chat has something parked, and whether it has a second thing, which is on the same card and comes first.
        parked: Vec<(bool, bool)>,
        /// The phone is on the other computer, which has the chats by their own computer's name.
        away: bool,
        /// What the service was given for each key, by whom, and whether it can say what came of it.
        keys: HashMap<(bool, String), (String, bool)>,
        /// How often the service took each comment and reply, and how often a person who was told sent one again.
        took: HashMap<String, usize>,
        told: HashMap<String, usize>,
        /// For each chat, the newest whole read that arrived, and when the newest of its own of either kind began.
        whole: Vec<Option<Read>>,
        own: Vec<u64>,
        typed: u64,
        log: Vec<String>,
    }

    impl World {
        fn new(base_url: String) -> World {
            let mut w = World { base: Instant::now(), base_url, now: 10, chats: vec!["a".into(), "b".into()], questions: Vec::new(), reads: Vec::new(), going: Vec::new(), cards: Vec::new(), boxes: Default::default(), quotes: HashMap::new(), views: HashMap::new(), parked: vec![(true, false); 2], away: false, keys: HashMap::new(), took: HashMap::new(), told: HashMap::new(), whole: vec![None, None], own: vec![0, 0], typed: 0, log: Vec::new() };
            (0..4).for_each(|n| w.asks(n % 2));
            w
        }

        fn asks(&mut self, chat: usize) {
            self.questions.push(Question { id: format!("q{}", self.questions.len() + 1), chat, ..Default::default() });
        }

        /// Asks something with the same id as a question in the other chat.
        fn asks_the_same(&mut self, dice: &mut Dice) {
            let alone: Vec<(String, usize)> = self.questions.iter().filter(|q| !self.questions.iter().any(|o| o.id == q.id && o.chat != q.chat)).map(|q| (q.id.clone(), 1 - q.chat)).collect();
            if let Some((id, chat)) = dice.one(&alone) {
                self.questions.push(Question { id, chat, ..Default::default() });
            }
        }

        /// The app's key for one of these, by the chat's id as it is now.
        fn key(&self, key: &str) -> String {
            let (chat, rest) = key.split_once('|').unwrap();
            format!("{}|{rest}", self.chats[chat.parse::<usize>().unwrap()])
        }

        fn said(&self, key: &str) -> Said {
            let asked = answers::asked_of(key);
            let about = key == inbox::comment_key(asked);
            (self.boxes.get(key).cloned(), self.quotes.get(asked).filter(|_| about).cloned(), self.views.get(asked).filter(|_| about).cloned())
        }

        fn host(&self) -> &'static str {
            if self.away { "desk" } else { "" }
        }

        /// Who asks the service: the phone itself, or the other computer for it.
        fn client(&self) -> feed::catalog::Client {
            feed::catalog::Client::new(&self.base_url, if self.away { "attic" } else { "phone" })
        }

        /// The service gets a comment or a reply with a key. What it says, as action_idempotency.go does.
        fn takes(&mut self, key: (bool, String), what: &str, asked: &str, dice: &mut Dice) -> Result<(), feed::catalog::RespondError> {
            let says = |status: u16, code: &str| {
                let body = json!({"error": {"code": code, "message": "no"}}).to_string();
                Err(feed::catalog::RespondError::from_status("decision-comment", status, &body))
            };
            let roll = dice.roll(10);
            if let Some((_, _)) = [(0, 500), (1, 503)].into_iter().find(|(n, _)| *n == roll) {
                return if roll == 0 { says(500, "action_reservation_failed") } else { says(503, "unavailable") };
            }
            if let Some((was, known)) = self.keys.get_mut(&key) {
                assert_eq!(was, asked, "a key goes with one request");
                *known &= roll != 2;
                return match (*known, roll) {
                    (false, _) => says(409, "action_outcome_unknown"),
                    (_, 3) => says(504, "timeout"),
                    _ => Ok(()),
                };
            }
            if roll < 7 {
                // It got there or it didn't, and the answer is lost either way.
                if roll < 6 {
                    self.lands(key, what, asked);
                }
                return says(504, "timeout");
            }
            if roll == 7 {
                return says(409, "conflict");
            }
            self.lands(key, what, asked);
            Ok(())
        }

        fn lands(&mut self, key: (bool, String), what: &str, asked: &str) {
            self.keys.insert(key, (asked.to_string(), true));
            *self.took.entry(what.to_string()).or_default() += 1;
            let (took, told) = (self.took[what], self.told.get(what).copied().unwrap_or(0));
            assert!(took <= 1 + told, "{what} is there {took} times, and a person who was told sent it again {told} times");
        }

        fn when(&self, at: u64) -> Instant {
            self.base + Duration::from_secs(at)
        }

        fn say(&mut self, what: String) {
            self.log.push(format!("{:>4}  {what}", self.now));
        }

        fn listing(&self, chat: usize) -> (usize, String, Vec<String>) {
            (chat, self.chats[chat].clone(), self.questions.iter().filter(|q| q.chat == chat && q.closed.is_none() && !q.claimed).map(|q| q.id.clone()).collect())
        }

        fn of(&self, key: &str) -> Option<usize> {
            let (chat, request) = key.split_once('|')?;
            self.questions.iter().position(|q| q.id == request && self.chats[q.chat] == chat)
        }

        /// Whether something that arrived has shown it closed.
        fn known_closed(&self, q: &Question) -> bool {
            // One that began while our own answer was passed on proves nothing.
            let proves = |at: u64| !q.claims.iter().any(|(from, to)| (*from..=*to).contains(&at));
            q.stale || q.closed.is_some_and(|closed| self.whole[q.chat].as_ref().is_some_and(|read| read.at >= closed && proves(read.at) && !read.lists[0].2.contains(&q.id)))
        }

        fn sendable(&self, s: &App, q: &Question) -> bool {
            !answers::busy(s, &self.chats[q.chat], &q.id)
        }
    }

    fn refusal(code: &str, lost: bool) -> feed::catalog::RespondError {
        feed::catalog::RespondError { message: "no".into(), code: code.into(), maybe_delivered: lost, answered: true, reply: serde_json::Value::Null, status: 400 }
    }

    /// Every other one is a decision, which is dismissed with a reason.
    fn reasoned(id: &str) -> bool {
        id[1..].parse::<u64>().unwrap() % 2 == 0
    }

    fn chat_row(id: &str) -> Session {
        session(id, 0, json!({"capabilities": {"send": true}}))
    }

    fn question(id: &str) -> serde_json::Value {
        let mut q = ask(id);
        q["tool"] = json!("");
        if reasoned(id) {
            q["kind"] = json!("ask");
            q["ask"] = json!({"decision": {"ledgerKey": "project:p1", "questionId": id, "revision": 1, "current": true}});
        }
        q
    }

    fn deliver(s: &mut App, w: &World, read: &Read) {
        let at = w.when(read.at);
        if read.kind == Kind::Decisions {
            let mut rows = Vec::new();
            for (place, chat, ids) in &read.lists {
                if !ids.is_empty() {
                    let mut row = listed(chat, &[]);
                    row["requests"] = ids.iter().map(|id| question(id)).collect();
                    rows.push(row);
                }
                let (one, two) = read.parked[*place];
                for (n, since, _) in [(*place, "2026-11-27T08:58:00Z", one), (*place + 10, "2026-11-27T08:57:00Z", two)].into_iter().filter(|(.., there)| *there) {
                    rows.push(json!({"key": format!("parked:{n}"), "kind": "parked", "group": "waiting", "sessionId": chat, "projectId": "p1", "workItem": format!("work-{n}"), "workTitle": "Finish the report", "reason": "Waiting on you", "since": since, "requests": []}));
                }
            }
            return inbox::host_read_for_test(s, at, w.host(), rows.into_iter().map(|row| serde_json::from_value(row).unwrap()).collect());
        }
        let (_, chat, ids) = &read.lists[0];
        let requests = ids.iter().map(|id| serde_json::from_value(question(id)).unwrap()).collect();
        let _ = s.outbox.send(if read.kind == Kind::Whole { Bg::Requests(chat.clone(), requests, at) } else { Bg::RequestsInPart(chat.clone(), requests, at) });
    }

    /// Presses something on a card, if there's one to press.
    fn press(rt: &mut Runtime<App>, w: &mut World, dice: &mut Dice) {
        let act = [Act::Own, Act::Answer, Act::Comment, Act::Dismiss, Act::DismissAll, Act::Parked][dice.roll(6) as usize];
        press_on(rt, w, dice, act, None);
    }

    /// Comments on something, or replies: what's in the box, which may be there already, or something new if it's empty.
    fn says(rt: &mut Runtime<App>, w: &mut World, dice: &mut Dice) {
        if dice.roll(3) == 0 {
            return reply(rt, w, dice);
        }
        let key = |chat: usize, id: &str| inbox::comment_key(&format!("{chat}|{id}"));
        let open: Vec<_> = w.cards.iter().flat_map(|(chat, card)| {
            let free = answers::open_of(&rt.state, card).into_iter().filter(|r| !answers::busy(&rt.state, &w.chats[*chat], &r.id));
            free.map(|r| (*chat, card.clone(), r.id.clone())).collect::<Vec<_>>()
        }).collect();
        let sent: Vec<_> = open.iter().filter(|(chat, _, id)| w.boxes.get(&key(*chat, id)).is_some() && w.took.contains_key(&what(&w.said(&key(*chat, id))))).cloned().collect();
        let Some(on) = dice.one(&sent).or_else(|| dice.one(&open)) else { return };
        if !w.boxes.contains_key(&key(on.0, &on.2)) {
            w.typed += 1;
            let (box_, words) = (key(on.0, &on.2), format!("words {}", w.typed));
            let typed = w.key(&box_);
            w.say(format!("{box_} says {words}"));
            w.boxes.insert(box_, words.clone());
            rt.update(|s, _| _ = s.typed.insert(typed, rune::TextEdit::new(&words)));
        }
        press_on(rt, w, dice, Act::Comment, Some(on));
    }

    fn press_on(rt: &mut Runtime<App>, w: &mut World, dice: &mut Dice, act: Act, on: Option<(usize, feed::decisions::Decision, String)>) {
        if act == Act::Parked {
            return dismiss_parked(rt, w, dice);
        }
        let (chat, card, request) = if let Some((chat, card, request)) = on {
            (chat, Some(card), request)
        } else if act == Act::Own {
            let chat = dice.roll(2) as usize;
            let open: Vec<String> = answers::open_in(&rt.state, &w.chats[chat]).iter().map(|r| r.id.clone()).collect();
            let Some(request) = dice.one(&open) else { return };
            (chat, None, request)
        } else {
            let Some((chat, card)) = dice.one(&w.cards) else { return };
            let open: Vec<String> = answers::open_of(&rt.state, &card).iter().map(|r| r.id.clone()).collect();
            let Some(request) = dice.one(&open) else { return };
            (chat, Some(card), request)
        };
        let id = w.chats[chat].clone();
        // A person who's told that a comment may be there already can send it again.
        let told = act == Act::Comment && answers::unsettled(&rt.state, &id, &request) == Some(false);
        let again = told && dice.roll(3) == 0;
        // An answer has what's in its box, or only a choice.
        let own_words = format!("{chat}|{request}|0");
        let said = w.boxes.get(&own_words).filter(|_| dice.roll(2) == 0).cloned();
        let response = || said.clone().map_or_else(east, |words| Response::picks(Vec::new(), [("Which region?".to_string(), words)].into()));
        let before: Vec<String> = sending(&rt.state);
        rt.update(|s, _| match act {
            Act::Own => crate::answer_request(s, &id, &request, response()),
            Act::Answer => inbox::answer(s, card.as_ref().unwrap(), &request, response()),
            Act::Comment if again => inbox::comment_again(s, &card.as_ref().unwrap().session_id, &request),
            Act::Comment => inbox::comment(s, &card.as_ref().unwrap().session_id, &request),
            Act::Dismiss => inbox::dismiss_in_session(s, &card.as_ref().unwrap().session_id, Some(&request)),
            Act::DismissAll => inbox::not_now(s, card.as_ref().unwrap()),
            Act::Parked | Act::Reply => unreachable!(),
        });
        let started: Vec<usize> = sending(&rt.state).iter().filter(|key| !before.contains(key)).map(|key| w.of(key).unwrap()).collect();
        w.say(format!("{act:?} on {request} in {id}: sends {:?}", started.iter().map(|i| &w.questions[*i].id).collect::<Vec<_>>()));
        if started.is_empty() {
            return;
        }
        let key = (act == Act::Comment).then(|| {
            let box_ = answers::comment_box(&rt.state, &answers::key(&rt.state, &id, &request));
            if again {
                *w.told.entry(what(&(Some(box_.text.clone()), box_.quote.clone(), box_.view.clone()))).or_default() += 1;
            }
            assert!(!told || again, "a comment that may be there went unasked");
            (w.away, answers::key_of(&rt.state, &answers::Said::comment(box_)).expect("it has a key"))
        });
        for i in &started {
            assert!(!w.known_closed(&w.questions[*i]), "{} is closed, and something is sent for it", w.questions[*i].id);
            if matches!(act, Act::Own | Act::Answer) {
                w.questions[*i].claimed = true;
                w.questions[*i].claims.push((w.now, u64::MAX));
            }
        }
        // What each comes to is made up here, for the decision it was sent for: the one listed now, or an old card's own.
        let went = rt.state.ov.inbox.going.iter().find(|(_, a)| a.keys.iter().any(|key| w.of(key) == Some(started[0]))).map(|(id, _)| id.clone());
        let card = went.map(|went| {
            let all = rt.state.ov.inbox.inbox.iter().flat_map(|i| &i.decisions).chain(&card);
            feed::decisions::Decision { session_id: id.clone(), ..all.into_iter().find(|d| d.id() == went).unwrap().clone() }
        });
        let boxes: Vec<String> = match act {
            Act::Own | Act::Answer => said.iter().map(|_| own_words.clone()).collect(),
            Act::Comment => vec![inbox::comment_key(&format!("{chat}|{request}"))],
            _ => started.iter().map(|i| &w.questions[*i].id).filter(|id| reasoned(id)).map(|id| inbox::comment_key(&format!("{chat}|{id}"))).collect(),
        };
        let words: Vec<(String, Said)> = boxes.into_iter().map(|key| (key.clone(), w.said(&key))).collect();
        w.going.push(Going { act, chat, to: id.clone(), questions: started, card, asked: format!("{id} {request} {:?}", words.first()), words, key });
    }

    /// The chat a card with something parked is from.
    fn parked_in(id: &str) -> usize {
        id.trim_start_matches("parked:").parse::<usize>().unwrap() % 10
    }

    /// What's typed for what a chat parked is kept here by the chat: its card's id can change.
    fn parked_box(id: &str) -> String {
        format!("parked:{}", parked_in(id))
    }

    /// Dismisses what a chat parked, which either goes or fails at once here.
    fn dismiss_parked(rt: &mut Runtime<App>, w: &mut World, dice: &mut Dice) {
        let parked: Vec<feed::decisions::Decision> = rt.state.ov.inbox.inbox.iter().flat_map(|i| &i.decisions).filter(|d| d.is_parked()).cloned().collect();
        let Some(d) = dice.one(&parked) else { return };
        rt.update(|s, _| inbox::not_now(s, &d));
        if !rt.state.ov.inbox.acting.contains(&d.id()) {
            return;
        }
        let place = parked_in(&d.key);
        let roll = dice.roll(3);
        w.say(format!("{} is dismissed: {}", d.key, ["done", "unknown", "refused"][roll as usize]));
        if roll == 0 {
            w.parked[place] = (false, false);
        }
        let e = refusal(if roll == 1 { "timeout" } else { "invalid_request" }, roll == 1);
        rt.update(|s, _| inbox::parked_for_test(s, &d, if roll == 0 { Ok(()) } else { Err(e) }));
        told(rt, usize::from(roll > 0), &d.key);
    }

    /// Replies to what a chat parked, or sends that again.
    fn reply(rt: &mut Runtime<App>, w: &mut World, dice: &mut Dice) {
        let parked: Vec<feed::decisions::Decision> = rt.state.ov.inbox.inbox.iter().flat_map(|i| &i.decisions).filter(|d| d.is_parked()).cloned().collect();
        let Some(d) = dice.one(&parked) else { return };
        let chat = parked_in(&d.key);
        let box_ = parked_box(&d.key);
        if rt.state.ov.inbox.is_replying(&d.id()) {
            return;
        }
        if !w.boxes.contains_key(&box_) || dice.roll(4) == 0 {
            w.typed += 1;
            let words = format!("reply {}", w.typed);
            w.say(format!("{} is to be told {words}", d.key));
            w.boxes.insert(box_, words.clone());
            rt.update(|s, _| _ = s.ov.inbox.replies.insert(d.id(), rune::TextEdit::new(&words)));
            return;
        }
        let words = w.boxes[&box_].clone();
        let told = inbox::reply_may_be_there(&rt.state, &d) == Some(false);
        let again = told && dice.roll(3) == 0;
        rt.update(|s, _| if again { inbox::reply_as_new(s, &d) } else { inbox::reply(s, &d) });
        if !rt.state.ov.inbox.is_replying(&d.id()) {
            assert!(told, "a reply nobody was told anything of doesn't go");
            return;
        }
        assert!(!told || again, "a reply that may be there went unasked");
        if again {
            *w.told.entry(what(&(Some(words.clone()), None, None))).or_default() += 1;
        }
        let key = answers::key_of(&rt.state, &inbox::reply_said(&d, &words)).expect("it has a key");
        w.say(format!("{words} goes to {}, again {again}, with {key}", d.session_id));
        w.going.push(Going { act: Act::Reply, chat, to: d.session_id.clone(), questions: Vec::new(), asked: format!("{} {}", d.session_id, d.parked_reply(&words)), words: vec![(box_, (Some(words), None, None))], card: Some(d), key: Some((w.away, key)) });
    }

    /// The service on a reply.
    fn reply_comes_back(rt: &mut Runtime<App>, w: &mut World, dice: &mut Dice, going: Going) {
        let (card, (id, (words, ..))) = (going.card.unwrap(), going.words.into_iter().next().unwrap());
        let words = words.unwrap();
        let sent_with = going.key.as_ref().unwrap().1.clone();
        let result = w.takes(going.key.unwrap(), &what(&(Some(words.clone()), None, None)), &going.asked, dice);
        w.say(format!("{words} for {} comes back: {:?}", going.to, result.as_ref().map_err(|e| &e.code)));
        let failed = result.is_err();
        if !failed && w.boxes.get(&id) == Some(&words) {
            w.boxes.remove(&id);
        }
        rt.update(|s, _| inbox::replied_for_test(s, &card, &words, &sent_with, result));
        told(rt, usize::from(failed), "a reply");
    }

    /// The phone goes to the other computer, or back. What's on its way gets there or doesn't, and no answer comes.
    fn switches(rt: &mut Runtime<App>, w: &mut World, dice: &mut Dice) {
        for going in std::mem::take(&mut w.going) {
            for &i in &going.questions {
                let q = &mut w.questions[i];
                if std::mem::take(&mut q.claimed) {
                    q.claims.last_mut().unwrap().1 = w.now;
                }
                q.sent = Some(w.now);
                if going.act != Act::Comment && w.chats[going.chat] == going.to && dice.roll(2) == 0 {
                    q.closed.get_or_insert(w.now);
                }
            }
            if let Some(key) = going.key {
                let _ = w.takes(key, &what(&going.words[0].1), &going.asked, dice);
            }
        }
        w.away = !w.away;
        let (from, to) = if w.away { ("desk", "attic") } else { ("attic", "desk") };
        rt.update(|s, _| crate::pairing::switch::to(s, to));
        for chat in w.chats.iter_mut().chain(w.views.values_mut().map(|pin| &mut pin.session_id)) {
            *chat = feed::moved::Move { from, to }.id(chat);
        }
        w.say(format!("the phone is on {to} now: {:?}", w.chats));
        // Nothing was read there yet.
        (w.reads.clear(), w.cards.clear());
        (w.whole, w.own) = (vec![None, None], vec![0, 0]);
        w.questions.iter_mut().for_each(|q| (q.seen, q.stale) = (false, false));
        let chats = w.chats.clone();
        rt.update(|s, _| s.sessions = chats.iter().map(|id| chat_row(id)).collect::<Vec<_>>().into());
        poll(rt);
        (0..4).for_each(|_| {
            rt.state.clock += 1.0;
            poll(rt);
        });
        rt.state.ov.notice = None;
    }

    /// What a person would call the same: the words, and what they're about.
    fn what((text, quote, view): &Said) -> String {
        format!("{} {quote:?} {}", text.as_ref().unwrap(), view.as_ref().map_or(0, |v| v.version))
    }

    /// Lets what failed be told of, with no line on screen to say it: each once.
    fn told(rt: &mut Runtime<App>, failures: usize, what: &str) {
        poll(rt);
        for _ in 0..3 {
            rt.state.clock += 1.0;
            poll(rt);
        }
        let notice = rt.state.ov.notice.take().unwrap_or_default();
        assert_eq!(notice.lines().filter(|l| l.contains(": no") || l.contains("a new id now")).count(), failures, "{what}: {notice:?}");
    }

    fn sending(s: &App) -> Vec<String> {
        s.answering.iter().chain(s.ov.inbox.going.values()).flat_map(|a| a.keys.iter().cloned()).collect()
    }

    /// The server's word on something sent.
    fn comes_back(rt: &mut Runtime<App>, w: &mut World, dice: &mut Dice) {
        if w.going.is_empty() {
            return;
        }
        let going = w.going.remove(dice.roll(w.going.len() as u64) as usize);
        if going.act == Act::Reply {
            return reply_comes_back(rt, w, dice, going);
        }
        let retired = w.chats[going.chat] != going.to;
        let (mut done, mut gone, mut tried) = (Vec::new(), Vec::new(), 0);
        let mut result = Ok(());
        for &i in &going.questions {
            tried += 1;
            let q = &mut w.questions[i];
            if std::mem::take(&mut q.claimed) {
                q.claims.last_mut().unwrap().1 = w.now;
            }
            if !retired && matches!(going.act, Act::Dismiss | Act::DismissAll) && dice.roll(4) == 0 {
                // Answered elsewhere just before it got there.
                q.closed.get_or_insert(w.now);
            }
            if retired || q.closed.is_some() {
                // It knows nothing of an id the chat had before.
                q.stale |= !retired;
                if matches!(going.act, Act::Dismiss | Act::DismissAll) {
                    gone.push(q.id.clone());
                    continue;
                }
                result = Err((refusal("stale", false), q.id.clone()));
                break;
            }
            if let Some(key) = going.key.clone() {
                let id = q.id.clone();
                let came = w.takes(key, &what(&going.words[0].1), &going.asked, dice);
                let q = &mut w.questions[i];
                match came {
                    Ok(()) => {
                        q.sent = Some(w.now);
                        done.push(id);
                    }
                    Err(e) => {
                        if e.maybe_delivered {
                            q.sent = Some(w.now);
                        }
                        result = Err((e, id));
                    }
                }
                break;
            }
            let roll = dice.roll(6);
            let lands = roll < 4;
            if lands && going.act != Act::Comment {
                q.closed = Some(w.now);
            }
            if roll < 3 {
                q.sent = Some(w.now);
                done.push(q.id.clone());
                continue;
            }
            let lost = roll < 5;
            if lost {
                q.sent = Some(w.now);
            }
            result = Err((refusal(if lost { "timeout" } else { "invalid_request" }, lost), q.id.clone()));
            break;
        }
        w.say(format!("{:?} for {} comes back: done {done:?}, closed already {gone:?}, then {:?}", going.act, going.to, result.as_ref().map_err(|(e, id)| (&e.code, id))));
        let untried: Vec<usize> = going.questions[tried..].to_vec();
        let (taken, lost) = (result.is_ok(), result.as_ref().is_err_and(|(e, _)| e.maybe_delivered));
        let failed = result.is_err() || retired && !gone.is_empty();
        let ended = result.as_ref().err().map(|(_, id)| id.clone());
        let first = w.questions[going.questions[0]].id.clone();
        rt.update(|s, _| match going.act {
            Act::Own => _ = s.outbox.send(Bg::Answered(going.to.clone(), first, result.map_err(|(e, _)| e))),
            act => {
                let outcome = match act { Act::Answer => "Answered", Act::Comment => "Commented", Act::Dismiss => "Dismissed", _ => "Not now" };
                let result = result.as_ref().map(|()| ()).map_err(|(e, id)| (e.clone(), id.as_str()));
                inbox::acted_for_test(s, going.card.as_ref().unwrap(), outcome, (&done, &gone), result);
            }
        });
        told(rt, usize::from(failed), "what came back");
        for i in untried {
            let q = &w.questions[i];
            assert!(w.sendable(&rt.state, q) || w.known_closed(q) || q.sent.is_some(), "{} wasn't tried, and can't be answered", q.id);
        }
        for q in going.questions.iter().map(|i| &w.questions[*i]).filter(|q| going.act != Act::Comment && done.contains(&q.id)) {
            assert!(!w.sendable(&rt.state, q), "{} went through, and can be sent again", q.id);
        }
        // Words go when they were taken, or may have been, and the box still has just them. A dismissal that came too late
        // took none.
        for (key, words) in going.words {
            let asked = answers::asked_of(&key);
            let request = asked.split_once('|').unwrap().1;
            let late = gone.iter().any(|id| id == request);
            let went = !late && (taken && !(retired && !gone.is_empty()) || done.iter().any(|id| id == request) || lost && going.act != Act::Comment && ended.as_deref() == Some(request));
            if went && w.said(&key) == words {
                w.boxes.remove(&key);
                if key == inbox::comment_key(asked) {
                    w.quotes.remove(asked);
                    w.views.remove(asked);
                }
            }
        }
    }

    fn poll(rt: &mut Runtime<App>) {
        // Its own reads aren't part of this.
        rt.state.hosts = feed::host::Hosts::local();
        let clock = rt.state.clock + DT;
        rt.update_if(|s, tx| crate::poll(s, clock, tx));
    }

    fn step(rt: &mut Runtime<App>, w: &mut World, dice: &mut Dice) {
        w.now += 1 + dice.roll(4);
        // Now and then, and mostly back soon.
        if dice.roll(if w.away { 25 } else { 90 }) == 0 {
            answers::AHEAD.set(w.when(w.now).saturating_duration_since(Instant::now()));
            return switches(rt, w, dice);
        }
        answers::AHEAD.set(w.when(w.now).saturating_duration_since(Instant::now()));
        match dice.roll(33) {
            0 | 1 => {
                match dice.roll(3) {
                    0 => w.asks_the_same(dice),
                    _ => w.asks(dice.roll(2) as usize),
                }
                w.say(format!("{} is asked in {}", w.questions.last().unwrap().id, w.chats[w.questions.last().unwrap().chat]));
            }
            2 => {
                let open: Vec<usize> = (0..w.questions.len()).filter(|i| w.questions[*i].closed.is_none() && !w.questions[*i].claimed).collect();
                if let Some(i) = dice.one(&open) {
                    w.questions[i].closed = Some(w.now);
                    w.say(format!("{} is answered elsewhere", w.questions[i].id));
                }
            }
            3..=7 => {
                let kind = [Kind::Whole, Kind::Part, Kind::Decisions][dice.roll(3) as usize];
                let mut lists = if kind == Kind::Decisions { vec![w.listing(0), w.listing(1)] } else { vec![w.listing(dice.roll(2) as usize)] };
                if kind != Kind::Whole {
                    lists.iter_mut().for_each(|(.., ids)| ids.retain(|_| dice.roll(4) > 0));
                }
                let read = Read { kind, at: w.now, lists, parked: w.parked.clone() };
                w.say(format!("a read begins: {read:?}"));
                w.reads.push(read);
            }
            8..=13 if !w.reads.is_empty() => {
                let read = w.reads.remove(dice.roll(w.reads.len() as u64) as usize);
                w.say(format!("it arrives: {read:?}"));
                rt.update(|s, _| deliver(s, w, &read));
                if read.kind != Kind::Decisions {
                    let chat = read.lists[0].0;
                    w.own[chat] = w.own[chat].max(read.at);
                    if read.kind == Kind::Whole && w.whole[chat].as_ref().is_none_or(|was| was.at <= read.at) {
                        w.whole[chat] = Some(read);
                    }
                }
            }
            14 | 15 => {
                // Whatever is on its way, a person can go on typing.
                let shown: Vec<usize> = (0..w.questions.len()).filter(|i| offered(&rt.state, w, &w.questions[*i])).collect();
                let Some(i) = dice.one(&shown) else { return };
                let id = format!("{}|{}", w.questions[i].chat, w.questions[i].id);
                let asked = w.key(&id);
                w.typed += 1;
                let n = w.typed;
                match dice.roll(6) {
                    0 => {
                        w.say(format!("{id} quotes part {n}"));
                        w.quotes.insert(id.clone(), format!("part {n}"));
                        rt.update(|s, _| _ = s.asks.quotes.insert(asked, format!("part {n}")));
                    }
                    1 => {
                        let pin = feed::basis::ViewPin { session_id: "a".into(), name: "plan".into(), version: n };
                        w.say(format!("{id} is pinned to version {n}"));
                        w.views.insert(id.clone(), pin.clone());
                        rt.update(|s, _| _ = s.asks.comment_views.insert(asked, pin));
                    }
                    box_ => {
                        let key = if box_ < 4 { inbox::comment_key(&id) } else { format!("{id}|0") };
                        let words = format!("words {n}");
                        w.say(format!("{key} says {words}"));
                        let typed = w.key(&key);
                        w.boxes.insert(key, words.clone());
                        rt.update(|s, _| _ = s.typed.insert(typed, rune::TextEdit::new(&words)));
                    }
                }
            }
            16 => reply(rt, w, dice),
            17..=19 => press(rt, w, dice),
            20..=22 => comes_back(rt, w, dice),
            24..=31 => says(rt, w, dice),
            32 => {
                // A second thing joins what a chat parked, or leaves it.
                let chat = dice.roll(2) as usize;
                if w.parked[chat].0 {
                    w.parked[chat].1 ^= true;
                    w.say(format!("chat {chat} has parked {:?}", w.parked[chat]));
                }
            }
            _ if dice.roll(3) == 0 => {
                let chat = dice.roll(2) as usize;
                let new = format!("{}'", w.chats[chat]);
                w.say(format!("{} is {new} now", w.chats[chat]));
                let old = std::mem::replace(&mut w.chats[chat], new.clone());
                rt.update(|s, _| {
                    s.sessions = s.sessions.iter().filter(|x| x.id != old).cloned().chain([chat_row(&new)]).collect::<Vec<_>>().into();
                    crate::follow_rekeys(s, [(old, new)]);
                });
            }
            _ => {}
        }
    }

    /// Whether any card has it.
    fn offered(s: &App, w: &World, q: &Question) -> bool {
        let decided = s.ov.inbox.inbox.iter().flat_map(|i| &i.decisions).filter(|d| d.session_id == w.chats[q.chat]).flat_map(|d| answers::open_of(s, d)).any(|r| r.id == q.id);
        decided || answers::open_in(s, &w.chats[q.chat]).iter().any(|r| r.id == q.id)
    }

    fn check(s: &App, w: &mut World) {
        for (i, q) in w.questions.iter().enumerate() {
            let can = w.sendable(s, q);
            assert!(!(can && w.known_closed(q)), "{} is closed, and can be answered", q.id);
            let shown = answers::open_in(s, &w.chats[q.chat]).iter().any(|r| r.id == q.id);
            assert!(!(shown && q.stale), "{} is closed, and its chat still shows it", q.id);
            let Some(read) = w.whole[q.chat].as_ref().filter(|read| read.at == w.own[q.chat] && read.lists[0].2.contains(&q.id)) else { continue };
            let waits = w.going.iter().any(|g| g.questions.contains(&i)) || q.stale || q.sent.is_some_and(|at| read.at < at + 7);
            assert!(waits || can && shown, "{} is listed by the newest read, and can't be answered", q.id);
        }
        let boxes: std::collections::BTreeMap<String, String> = s.typed.iter().map(|(key, edit)| (key.clone(), edit.text.clone())).collect();
        let (replies, own): (Vec<_>, Vec<_>) = w.boxes.iter().partition(|(key, _)| key.starts_with("parked:"));
        assert_eq!(s.ov.inbox.replies.iter().map(|(id, edit)| (parked_box(id), edit.text.clone())).collect::<HashMap<_, _>>(), replies.into_iter().map(|(id, said)| (id.clone(), said.clone())).collect());
        assert_eq!(boxes, own.into_iter().map(|(key, said)| (w.key(key), said.clone())).collect(), "what's typed is the person's, whatever became of its question");
        assert_eq!(s.asks.quotes, w.quotes.iter().map(|(key, said)| (w.key(key), said.clone())).collect());
        assert_eq!(s.asks.comment_views, w.views.iter().map(|(key, pin)| (w.key(key), pin.clone())).collect());
        // What was offered and is still open stays somewhere, though lists leave it out.
        for i in 0..w.questions.len() {
            let there = offered(s, w, &w.questions[i]);
            let q = &w.questions[i];
            let busy = q.sent.is_some() || q.stale || w.going.iter().any(|g| g.questions.contains(&i));
            assert!(!q.seen || q.closed.is_some() || busy || there, "{} is open, and it isn't offered any more", q.id);
            w.questions[i].seen |= there;
        }
        for chat in 0..w.chats.len() {
            if let Some(d) = s.ov.inbox.inbox.iter().flat_map(|i| &i.decisions).find(|d| d.session_id == w.chats[chat] && !d.requests.is_empty())
                && !w.cards.iter().any(|(_, card)| card == d)
            {
                w.cards.push((chat, d.clone()));
            }
        }
    }

    #[test]
    fn in_any_order_no_closed_question_is_answered_every_open_one_can_be_and_no_words_are_lost() {
        if !isolated("answers::orders::in_any_order_no_closed_question_is_answered_every_open_one_can_be_and_no_words_are_lost") {
            return;
        }
        // Takes connections and says nothing.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", silent.local_addr().unwrap());
        std::thread::spawn(move || silent.incoming().flatten().collect::<Vec<_>>());
        for order in (1..=ORDERS).chain(FOUND) {
            let dir = Dir::new("answers-orders");
            joined_computers();
            let mut rt = runtime(app(vec![chat_row("a"), chat_row("b")], &dir), (1440.0, 900.0));
            rt.state.pair.at = Some("desk".into());
            let mut dice = Dice(order.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let mut w = World::new(url.clone());
            for _ in 0..STEPS {
                let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    rt.state.hosts.connected(w.client());
                    step(&mut rt, &mut w, &mut dice);
                    poll(&mut rt);
                    check(&rt.state, &mut w);
                }));
                if let Err(why) = ran {
                    println!("order {order}:\n{}", w.log.join("\n"));
                    std::panic::resume_unwind(why);
                }
            }
        }
    }

    const ORDERS: u64 = 80;
    /// Later ones that found something.
    const FOUND: [u64; 7] = [120, 403, 528, 1361, 9722, 107, 6579];
    const STEPS: usize = 120;
}

#[test]
fn two_parked_cards_that_become_one_keep_both_replies_and_each_send_its_own_mark() {
    if !isolated("answers::two_parked_cards_that_become_one_keep_both_replies_and_each_send_its_own_mark") {
        return;
    }
    use crate::over::inbox;
    let row = |work: &str, why: &str| -> serde_json::Value {
        let mut row = row_of("parked");
        (row["key"], row["workItem"], row["since"]) = (json!(format!("parked:{work}")), json!(work), json!(format!("2026-11-27T08:5{}:00Z", work.as_bytes()[5] - b'a')));
        for field in ["reason", "question", "why", "need"] {
            if row.get(field).is_some() {
                row[field] = json!(why);
            }
        }
        row
    };
    let read = |rt: &mut Runtime<App>, rows: Vec<serde_json::Value>| {
        let rows = rows.into_iter().map(|row| serde_json::from_value(row).unwrap()).collect();
        rt.update(|s, _| inbox::read_for_test(s, answers::now(), rows));
        rt.frame(DT);
        rt.state.ov.inbox.inbox.iter().flat_map(|i| &i.decisions).filter(|d| d.is_parked()).cloned().collect::<Vec<_>>()
    };
    let dir = Dir::new("answers-reply-merge");
    let mut rt = runtime(app(vec![session("a", 0, json!({"capabilities": {"send": true}}))], &dir), (1440.0, 900.0));
    let server = Server::new(Vec::new());
    server.unread.store(true, Ordering::SeqCst);
    rt.update(|s, _| s.hosts.connected(server.client.clone()));
    let apart = || vec![row("work-a", "Which index?"), row("work-b", "Whose name?")];
    let cards = read(&mut rt, apart());
    assert_eq!(cards.len(), 2, "they wait for different things");
    let type_in = |rt: &mut Runtime<App>, card: &feed::decisions::Decision, words: &str| {
        let (id, words) = (card.id(), rune::TextEdit::new(words));
        rt.update(move |s, _| _ = s.ov.inbox.replies.insert(id, words));
    };
    type_in(&mut rt, &cards[0], "Use the existing index");
    type_in(&mut rt, &cards[1], "Use the author's full name");
    let one = read(&mut rt, vec![row("work-a", "Which index?"), row("work-b", "Which index?")]);
    assert_eq!(one.len(), 1);
    let said = |rt: &Runtime<App>, card: &feed::decisions::Decision| rt.state.ov.inbox.replies.get(&card.id()).map(|t| t.text.clone()).unwrap_or_default();
    for words in ["Use the existing index", "Use the author's full name"] {
        assert!(said(&rt, &one[0]).contains(words), "{:?}", said(&rt, &one[0]));
    }
    let cards = read(&mut rt, apart());
    assert!(cards.iter().map(|card| said(&rt, card)).collect::<String>().contains("Use the author's full name"), "nor when they part again");

    // One reply for both is on its way as they part, and the second card's is sent as new. What comes of the first says
    // nothing of that one.
    rt.update(|s, _| s.ov.inbox.replies.clear());
    let both = read(&mut rt, vec![row("work-a", "Which index?"), row("work-b", "Which index?")]).remove(0);
    type_in(&mut rt, &both, "Keep it");
    let lost = || feed::catalog::RespondError { message: "no answer came".into(), code: "timeout".into(), maybe_delivered: true, answered: false, reply: serde_json::Value::Null, status: 0 };
    server.holds.store(true, Ordering::SeqCst);
    rt.update(|s, _| inbox::reply(s, &both));
    let first = answers::key_of(&rt.state, &inbox::reply_said(&both, "Keep it")).unwrap();
    let b = read(&mut rt, apart()).into_iter().find(|d| d.work_item == "work-b").unwrap();
    type_in(&mut rt, &b, "Keep it");
    assert_eq!(inbox::reply_may_be_there(&rt.state, &b), Some(false));
    rt.update(|s, _| inbox::reply_as_new(s, &b));
    let second = answers::key_of(&rt.state, &inbox::reply_said(&b, "Keep it")).unwrap();
    assert_ne!(first, second);
    rt.update(|s, _| inbox::replied_for_test(s, &both, "Keep it", &first, Ok(())));
    rt.frame(DT);
    rt.update(|s, _| inbox::replied_for_test(s, &b, "Keep it", &second, Err(lost())));
    rt.frame(DT);
    type_in(&mut rt, &b, "Keep it");
    assert_eq!(inbox::reply_may_be_there(&rt.state, &b), Some(false), "the second may be there, whatever came of the first");
    server.holds.store(false, Ordering::SeqCst);
    // One card's words sent as the other joins with the same ones: they're still there for the other.
    rt.update(|s, _| {
        s.ov.inbox.replies.clear();
        s.ov.inbox.replying.clear();
        s.asks.unsettled.clear();
    });
    let cards = read(&mut rt, apart());
    cards.iter().for_each(|card| type_in(&mut rt, card, "Use the existing one"));
    server.holds.store(true, Ordering::SeqCst);
    rt.update(|s, _| inbox::reply(s, &cards[0]));
    let key = answers::key_of(&rt.state, &inbox::reply_said(&cards[0], "Use the existing one")).unwrap();
    let one = read(&mut rt, vec![row("work-a", "Which index?"), row("work-b", "Which index?")]).remove(0);
    rt.update(|s, _| inbox::replied_for_test(s, &cards[0], "Use the existing one", &key, Ok(())));
    rt.frame(DT);
    assert_eq!(said(&rt, &one), "Use the existing one");
    // Sent once they're one, it's for both, and nothing is left to send again.
    rt.update(|s, _| {
        s.ov.inbox.replies.clear();
        s.ov.inbox.replying.clear();
        s.asks.unsettled.clear();
    });
    let cards = read(&mut rt, apart());
    cards.iter().for_each(|card| type_in(&mut rt, card, "The same for both"));
    let one = read(&mut rt, vec![row("work-a", "Which index?"), row("work-b", "Which index?")]).remove(0);
    rt.update(|s, _| inbox::reply(s, &one));
    let key = answers::key_of(&rt.state, &inbox::reply_said(&one, "The same for both")).unwrap();
    rt.update(|s, _| inbox::replied_for_test(s, &one, "The same for both", &key, Ok(())));
    rt.frame(DT);
    assert_eq!(said(&rt, &one), "");

    // A reply for both goes on with the second as the first leaves, and the first comes back with a question of its own.
    // What comes of each ends its own.
    rt.update(|s, _| s.ov.inbox.replies.clear());
    type_in(&mut rt, &one, "For both");
    rt.update(|s, _| inbox::reply(s, &one));
    let old = answers::key_of(&rt.state, &inbox::reply_said(&one, "For both")).unwrap();
    let b = read(&mut rt, vec![row("work-b", "Which index?")]).remove(0);
    let a = read(&mut rt, vec![row("work-a", "Another matter"), row("work-b", "Which index?")]).into_iter().find(|d| d.work_item == "work-a").unwrap();
    assert!(rt.state.ov.inbox.is_replying(&b.id()) && !rt.state.ov.inbox.is_replying(&a.id()));
    type_in(&mut rt, &a, "Only this");
    rt.update(|s, _| inbox::reply(s, &a));
    let new = answers::key_of(&rt.state, &inbox::reply_said(&a, "Only this")).unwrap();
    rt.update(|s, _| inbox::replied_for_test(s, &one, "For both", &old, Ok(())));
    rt.frame(DT);
    assert!(!rt.state.ov.inbox.is_replying(&b.id()) && rt.state.ov.inbox.is_replying(&a.id()), "the first ends only its own");
    rt.update(|s, _| inbox::replied_for_test(s, &a, "Only this", &new, Ok(())));
    rt.frame(DT);
    assert!(rt.state.ov.inbox.replying.is_empty());
    server.holds.store(false, Ordering::SeqCst);
}
