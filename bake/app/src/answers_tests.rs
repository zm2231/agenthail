//! One question on two cards: its chat's own, in the panel, and its decision's, on Home.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agenthail_ui::nav::Route;
use feed::request::Response;

use super::*;
use crate::ui::answers;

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
    open: Arc<Mutex<Vec<serde_json::Value>>>,
    sent: Arc<Mutex<Vec<serde_json::Value>>>,
    reply: Arc<Mutex<Reply>>,
    holds: Arc<AtomicBool>,
}

impl Server {
    fn new(open: Vec<serde_json::Value>) -> (feed::catalog::Client, Server) {
        let server = Server { open: Arc::new(Mutex::new(open)), sent: Arc::default(), reply: Arc::new(Mutex::new(Reply::Ok)), holds: Arc::default() };
        let theirs = server.clone();
        (feed::catalog::Client::new(&pretend(move |ask| theirs.answer(ask)), "t"), server)
    }

    fn answer(&self, Ask { path, body }: Ask) -> (u16, serde_json::Value) {
        let acts = path.starts_with("/api/v1/actions");
        if acts {
            self.sent.lock().unwrap().push(body.clone());
        }
        while self.holds.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(2));
        }
        let mut open = self.open.lock().unwrap();
        if acts {
            return match *self.reply.lock().unwrap() {
                Reply::Ok => {
                    open.iter_mut().for_each(|d| d["requests"].as_array_mut().unwrap().retain(|r| r["id"] != body["requestId"]));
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
    let (client, server) = Server::new(open);
    let first = chats[0].to_string();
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

fn calm(rt: &mut Runtime<App>) {
    (0..60).for_each(|_| _ = rt.frame(DT));
}

fn joined_computers() {
    let computer = |id: &str| serde_json::from_value(json!({"hostID": id, "hostName": id, "endpoint": "http://127.0.0.1:1", "token": "made-up"})).unwrap();
    feed::computers::open(vec![computer("desk"), computer("attic")], Some("desk"));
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
