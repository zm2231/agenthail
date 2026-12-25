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
}

/// A server that has questions, answers as it's told to, and can be made to hold what it's asked.
#[derive(Clone)]
struct Server {
    client: feed::catalog::Client,
    open: Arc<Mutex<Vec<serde_json::Value>>>,
    sent: Arc<Mutex<Vec<serde_json::Value>>>,
    reply: Arc<Mutex<Reply>>,
    holds: Arc<AtomicBool>,
}

impl Server {
    fn new(open: Vec<serde_json::Value>) -> Server {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = feed::catalog::Client::new(&format!("http://{}", listener.local_addr().unwrap()), "t");
        let server = Server { client, open: Arc::new(Mutex::new(open)), sent: Arc::default(), reply: Arc::new(Mutex::new(Reply::Ok)), holds: Arc::default() };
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
                    loop {
                        let mut header = String::new();
                        if reader.read_line(&mut header).unwrap_or(0) < 3 {
                            break;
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
                    let (status, reply) = server.answer(&path, &body, acts);
                    let reply = reply.to_string();
                    let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
                });
            }
        });
        server
    }

    fn answer(&self, path: &str, body: &[u8], acts: bool) -> (u16, serde_json::Value) {
        let mut open = self.open.lock().unwrap();
        if acts {
            let action: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
            return match *self.reply.lock().unwrap() {
                Reply::Ok => {
                    open.iter_mut().for_each(|d| d["requests"].as_array_mut().unwrap().retain(|r| r["id"] != action["requestId"]));
                    open.retain(|d| !d["requests"].as_array().unwrap().is_empty());
                    (200, json!({"ok": true}))
                }
                Reply::Refused => (400, json!({"error": {"code": "invalid_request", "message": "pick another"}})),
                Reply::Lost => (504, json!({"error": {"code": "timeout", "message": "no reply yet"}})),
            };
        }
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
            s.typed.insert("ask-1|0".into(), rune::TextEdit::new("somewhere else"));
            if own { on_its_card(s, "a", "ask-1") } else { on_the_decision(s, "a", "ask-1") }
        });
        done(&mut rt);
        assert!(!answers::busy(&rt.state, "a", "ask-1") && decision(&rt.state, "a").is_some(), "own {own}");
        assert_eq!(rt.state.typed.get("ask-1|0").map(|t| t.text.as_str()), Some("somewhere else"));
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
            for (at, told) in [(Route::apps(), true), (Route::session("a"), false), (Route::home(), own)] {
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
            let response = |s: &App| Response::picks(Vec::new(), [("What is the token?".to_string(), s.secrets.held("ask-1|0").expect("it was typed"))].into());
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
        assert!(!rt.state.requests.contains_key("a"), "the chat was never opened");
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
                    crate::toggle_pick(s, ask, &["east".into(), "west".into()], "east", false);
                }
                if own { on_its_card(s, "a", "ask-1") } else { on_the_decision(s, "a", "ask-1") }
            });
            done(&mut rt);
            let picked = |ask: &str| rt.state.picks.get(ask).is_some_and(|p| !p.is_empty());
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
            s.typed.insert(crate::over::inbox::comment_key("ask-2"), rune::TextEdit::new("Why these two?"));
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
            s.typed.insert("ask-1|0".into(), rune::TextEdit::new("somewhere else"));
            crate::toggle_pick(s, "ask-1", &["east".into(), "west".into()], "east", false);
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
        assert_eq!(rt.state.typed.get("ask-1|0").map(|t| t.text.as_str()), Some("somewhere else"), "late {late}");
        assert_eq!(rt.state.picks.get("ask-1"), Some(&vec!["east".to_string()]), "late {late}");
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

/// Reads, answers and what happens on the server, in random orders, checked against what's true there. The reads say what was
/// so when they began and arrive whenever.
mod orders {
    use super::*;

    /// The same every run, and different for each order.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % sides
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Kind {
        /// All of the chat's own questions.
        Whole,
        /// Some of them, as an agent didn't answer in time.
        Part,
        /// Everyone's, which leaves some out without saying so.
        Decisions,
    }

    #[derive(Clone, Debug)]
    struct Read {
        kind: Kind,
        chat: String,
        at: u64,
        lists: Vec<String>,
    }

    #[derive(Default)]
    struct Question {
        id: String,
        closed: Option<u64>,
        /// Our answer on its way, during which the server leaves it out: by which card, and whether it's taken.
        going: Option<bool>,
        answered: Option<u64>,
        /// An answer was refused because it's closed.
        stale: Option<u64>,
    }

    struct World {
        base: Instant,
        /// Seconds since `base`, for the server and the app.
        now: u64,
        chat: String,
        questions: Vec<Question>,
        flying: Vec<Read>,
        /// The decision whose card was last answered.
        card: Option<feed::decisions::Decision>,
        /// The newest whole read that arrived, and the newest of the chat's own of either kind.
        whole: Option<Read>,
        own: u64,
        log: Vec<String>,
    }

    impl World {
        fn when(&self, at: u64) -> Instant {
            self.base + Duration::from_secs(at)
        }

        fn say(&mut self, what: String) {
            self.log.push(format!("{:>4}  {what}", self.now));
        }

        fn listing(&self) -> Vec<String> {
            self.questions.iter().filter(|q| q.closed.is_none() && q.going.is_none()).map(|q| q.id.clone()).collect()
        }
    }

    fn deliver(s: &mut App, w: &World, read: &Read) {
        let requests: Vec<feed::catalog::OpenRequest> = read.lists.iter().map(|id| serde_json::from_value(ask(id)).unwrap()).collect();
        let at = w.when(read.at);
        match read.kind {
            Kind::Whole => drop(s.outbox.send(Bg::Requests(read.chat.clone(), requests, at))),
            Kind::Part => drop(s.outbox.send(Bg::RequestsInPart(read.chat.clone(), requests, at))),
            Kind::Decisions => {
                let lists: Vec<&str> = read.lists.iter().map(String::as_str).collect();
                let all = if lists.is_empty() { Vec::new() } else { vec![serde_json::from_value(listed(&read.chat, &lists)).unwrap()] };
                crate::over::inbox::read_for_test(s, at, all);
            }
        }
    }

    /// Whether either card would send an answer to it now.
    fn sendable(s: &App, w: &World, id: &str) -> bool {
        !answers::busy(s, &w.chat, id)
    }

    fn step(rt: &mut Runtime<App>, w: &mut World, dice: &mut Dice, asked: &mut u64) {
        w.now += 1 + dice.roll(4);
        answers::AHEAD.set(w.when(w.now).saturating_duration_since(Instant::now()));
        let some = |dice: &mut Dice, w: &World, pick: &dyn Fn(&Question) -> bool| {
            let fits: Vec<usize> = (0..w.questions.len()).filter(|i| pick(&w.questions[*i])).collect();
            (!fits.is_empty()).then(|| fits[dice.roll(fits.len() as u64) as usize])
        };
        match dice.roll(20) {
            0 | 1 => {
                *asked += 1;
                w.questions.push(Question { id: format!("q{asked}"), ..Default::default() });
                w.say(format!("q{asked} is asked"));
            }
            2 => {
                if let Some(i) = some(dice, w, &|q| q.closed.is_none() && q.going.is_none()) {
                    w.questions[i].closed = Some(w.now);
                    w.say(format!("{} is answered elsewhere", w.questions[i].id));
                }
            }
            3..=8 => {
                let kind = [Kind::Whole, Kind::Part, Kind::Decisions][dice.roll(3) as usize];
                let mut lists = w.listing();
                if kind != Kind::Whole {
                    lists.retain(|_| dice.roll(4) > 0);
                }
                let read = Read { kind, chat: w.chat.clone(), at: w.now, lists };
                w.say(format!("a read begins: {read:?}"));
                w.flying.push(read);
            }
            9..=14 if !w.flying.is_empty() => {
                let read = w.flying.remove(dice.roll(w.flying.len() as u64) as usize);
                w.say(format!("it arrives: {read:?}"));
                rt.update(|s, _| deliver(s, w, &read));
                if read.kind != Kind::Decisions {
                    w.own = w.own.max(read.at);
                }
                if read.kind == Kind::Whole && w.whole.as_ref().is_none_or(|was| was.at <= read.at) {
                    w.whole = Some(read);
                }
            }
            15 | 16 => {
                let open: Vec<usize> = (0..w.questions.len()).filter(|i| w.questions[*i].going.is_none() && sendable(&rt.state, w, &w.questions[*i].id)).collect();
                // Only one the app lists can be pressed.
                let own = dice.roll(2) == 0;
                let shows = |s: &App, id: &str| if own { s.answering.is_none() && answers::open_in(s, &w.chat).iter().any(|r| r.id == id) } else { s.ov.inbox.acting.is_empty() && decision_of(s, &w.chat).is_some_and(|d| answers::open_of(s, &d).iter().any(|r| r.id == id)) };
                let fits: Vec<usize> = open.into_iter().filter(|i| shows(&rt.state, &w.questions[*i].id)).collect();
                if fits.is_empty() {
                    return;
                }
                let i = fits[dice.roll(fits.len() as u64) as usize];
                let (id, chat) = (w.questions[i].id.clone(), w.chat.clone());
                w.say(format!("{id} is answered here, own card {own}"));
                assert!(!known_closed(w, &w.questions[i]), "a closed question is sent an answer");
                let card = decision_of(&rt.state, &chat);
                rt.update(|s, _| {
                    if own { crate::answer_request(s, &chat, &id, east()) } else { crate::over::inbox::answer(s, &decision_of(s, &chat).unwrap(), &id, east()) }
                    assert!(answers::sending(s, &chat, &id), "it goes out");
                });
                w.questions[i].going = Some(own);
                if !own {
                    w.card = card;
                }
            }
            17 | 18 => {
                if let Some(i) = some(dice, w, &|q| q.going.is_some()) {
                    let reply = [Reply::Ok, Reply::Refused, Reply::Lost][dice.roll(3) as usize];
                    let lands = reply == Reply::Ok || reply == Reply::Lost && dice.roll(2) == 0;
                    let (id, chat, own) = (w.questions[i].id.clone(), w.chat.clone(), w.questions[i].going.take().unwrap());
                    // One already answered elsewhere can't be taken.
                    let reply = if w.questions[i].closed.is_some() { Reply::Refused } else { reply };
                    if w.questions[i].closed.is_some() {
                        w.questions[i].stale = Some(w.now);
                    }
                    if lands && w.questions[i].closed.is_none() {
                        w.questions[i].closed = Some(w.now);
                    }
                    if reply != Reply::Refused {
                        w.questions[i].answered = Some(w.now);
                    }
                    w.say(format!("{id}: the answer comes back {}, {}", match reply { Reply::Ok => "taken", Reply::Refused => "refused", Reply::Lost => "unknown" }, if lands { "it got there" } else { "it didn't" }));
                    let result = match reply {
                        Reply::Ok => Ok(()),
                        other => Err(feed::catalog::RespondError { message: "no".into(), code: if w.questions[i].stale.is_some() { "stale" } else { "invalid_request" }.into(), maybe_delivered: other == Reply::Lost, answered: true, reply: serde_json::Value::Null, status: 400 }),
                    };
                    rt.update(|s, _| if own { drop(s.outbox.send(Bg::Answered(chat, id, result))) } else { crate::over::inbox::acted_for_test(s, w.card.as_ref().unwrap(), &id, result) });
                }
            }
            19 if dice.roll(3) == 0 => {
                let new = format!("{}'", w.chat);
                w.say(format!("the chat is {new} now"));
                let old = std::mem::replace(&mut w.chat, new.clone());
                rt.update(|s, _| {
                    let row = session(&new, 0, json!({}));
                    s.sessions = s.sessions.iter().filter(|x| x.id != old).cloned().chain([row]).collect::<Vec<_>>().into();
                    crate::follow_rekeys(s, [(old, new)]);
                });
            }
            _ => {}
        }
    }

    fn decision_of(s: &App, chat: &str) -> Option<feed::decisions::Decision> {
        s.ov.inbox.inbox.as_ref()?.decisions.iter().find(|d| feed::composer::current(&s.rekeyed, &d.session_id) == chat).cloned()
    }

    /// Whether a whole read that arrived has shown it closed.
    fn known_closed(w: &World, q: &Question) -> bool {
        q.closed.is_some_and(|closed| w.whole.as_ref().is_some_and(|read| read.at >= closed && !read.lists.contains(&q.id)))
    }

    fn check(s: &App, w: &World) {
        for q in &w.questions {
            let can = sendable(s, w, &q.id);
            assert!(!(can && known_closed(w, q)), "{} is closed, and can be answered", q.id);
            let Some(read) = w.whole.as_ref().filter(|read| read.at == w.own && read.lists.contains(&q.id)) else { continue };
            let waits = q.going.is_some() || q.stale.is_some_and(|at| read.at < at) || q.answered.is_some_and(|at| read.at < at + 7);
            assert!(waits || can && answers::open_in(s, &w.chat).iter().any(|r| r.id == q.id), "{} is listed by the newest read, and can't be answered", q.id);
        }
    }

    #[test]
    fn in_any_order_no_closed_question_is_answered_and_every_open_one_can_be() {
        if !isolated("answers::orders::in_any_order_no_closed_question_is_answered_and_every_open_one_can_be") {
            return;
        }
        // Takes connections and says nothing, as each answer's reply is made up here.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = feed::catalog::Client::new(&format!("http://{}", silent.local_addr().unwrap()), "t");
        std::thread::spawn(move || silent.incoming().flatten().collect::<Vec<_>>());
        for order in 1..=ORDERS {
            let dir = Dir::new("answers-orders");
            let mut rt = runtime(app(vec![session("a", 0, json!({}))], &dir), (1440.0, 900.0));
            let mut dice = Dice(order.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let mut w = World { base: Instant::now(), now: 10, chat: "a".into(), questions: Vec::new(), flying: Vec::new(), card: None, whole: None, own: 0, log: Vec::new() };
            let mut asked = 0;
            for _ in 0..STEPS {
                let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    rt.state.hosts.connected(client.clone());
                    step(&mut rt, &mut w, &mut dice, &mut asked);
                    // Its own reads aren't part of this.
                    rt.state.hosts = feed::host::Hosts::local();
                    let clock = rt.state.clock + DT;
                    rt.update_if(|s, tx| crate::poll(s, clock, tx));
                    check(&rt.state, &w);
                }));
                if let Err(why) = ran {
                    println!("order {order}:\n{}", w.log.join("\n"));
                    std::panic::resume_unwind(why);
                }
            }
        }
    }

    const ORDERS: u64 = 80;
    const STEPS: usize = 60;
}
