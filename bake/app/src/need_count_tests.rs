use feed::catalog::Client;
use feed::decisions::{Part, Read, Unread};

use super::*;

const SIZE: (f32, f32) = (1440.0, 1400.0);

fn asking(id: &str, minutes: u64) -> Session {
    session(id, minutes, json!({"name": id, "status": "idle", "attention": {"kind": "ask", "reason": format!("What about {id}?")}}))
}

fn decision(id: &str) -> serde_json::Value {
    json!({"group": "waiting", "sessionId": id, "kind": "turn", "reason": format!("Decide {id}"), "since": "2026-11-27T09:20:00Z"})
}

fn sent(host: &str, ids: &[&str]) -> Read {
    let page = serde_json::from_value(json!({"decisions": ids.iter().map(|id| decision(id)).collect::<Vec<_>>()})).unwrap();
    Read::Part(Part::of(host, host, "", Ok(page)))
}

fn missed(host: &str, why: Unread) -> Read {
    Read::Part(Part::of(host, host, "", Err(why)))
}

fn paired() -> Read {
    Read::Paired(Some(vec!["h2".into()]))
}

struct Seen {
    rt: Runtime<App>,
    asks: std::sync::mpsc::Receiver<feed::watch::Ask>,
}

impl Seen {
    fn new(dir: &Dir) -> Seen {
        let mut s = app(vec![asking("here", 1), asking("h2::there", 2), session("quiet", 3, json!({"name": "quiet"}))], dir);
        s.hosts.connected(Client::new("http://127.0.0.1:9", "t"));
        let asks = crate::over::inbox::asking(&mut s);
        Seen { rt: runtime(s, SIZE), asks }
    }

    fn hear(&mut self, reads: Vec<Read>) {
        self.rt.update(move |s, _| reads.into_iter().for_each(|r| crate::over::inbox::hear(s, r)));
        for _ in 0..6 {
            self.rt.frame(DT);
        }
    }

    fn go(&mut self, route: agenthail_ui::nav::Route) {
        self.rt.update(move |s, _| crate::over::nav::go(s, route));
        self.rt.settle_all();
        self.rt.frame(DT);
    }

    fn says(&self, words: &str) -> bool {
        self.rt.elements().into_iter().any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(words)))
    }

    fn agrees(&mut self, count: Option<usize>, what: &str) {
        self.go(agenthail_ui::nav::Route::home());
        assert_eq!(crate::over::needs_count(&self.rt.state), count, "{what}: the badge and the menu bar");
        assert!(self.says("Your move") || count == Some(0), "{what}: the heading");
        let heading = self.rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("home-move-count")).and_then(|e| e.text);
        assert_eq!(heading, count.filter(|n| *n > 0).map(|n| n.to_string()), "{what}: the heading's number");
        let said = count.filter(|n| *n > 0).map(feed::derive::text::needs_you);
        let counts = |seen: &Seen| (1..5).map(feed::derive::text::needs_you).filter(|n| seen.says(n)).collect::<Vec<_>>();
        assert_eq!(counts(self), said.clone().into_iter().collect::<Vec<_>>(), "{what}: the sentence");
        self.go(agenthail_ui::nav::Route::session("quiet"));
        assert_eq!(counts(self), said.into_iter().collect::<Vec<_>>(), "{what}: the toolbar");
        self.go(agenthail_ui::nav::Route::home());
    }
}

#[test]
fn this_computer_s_own_read_decides_whether_there_is_a_number() {
    if !isolated("need_count::this_computer_s_own_read_decides_whether_there_is_a_number") {
        return;
    }
    let dir = Dir::new("need-count-own");
    let mut seen = Seen::new(&dir);
    seen.agrees(None, "nothing read yet");
    assert!(seen.says("Looking for what needs you"));

    seen.hear(vec![missed("", Unread::Failed)]);
    seen.agrees(None, "the first read failed");
    assert!(!seen.says("Looking for what needs you") && seen.says("Couldn't read what needs you"), "it stops looking and says why");
    assert!(seen.asks.try_iter().count() > 0, "and asks again");

    seen.hear(vec![paired(), sent("h2", &[]), sent("", &["here", "quiet"])]);
    seen.agrees(Some(2), "it answered");
    assert!(!seen.says("Couldn't read what needs you"));
    seen.asks.try_iter().for_each(drop);

    seen.hear(vec![missed("", Unread::Failed)]);
    seen.agrees(Some(2), "a failed read after a good one");

    seen.hear(vec![sent("", &[])]);
    seen.agrees(Some(0), "it answered with none");
    assert!(seen.says("Nothing needs you."));
}

#[test]
fn another_computer_adds_nothing_until_it_answers() {
    if !isolated("need_count::another_computer_adds_nothing_until_it_answers") {
        return;
    }
    let dir = Dir::new("need-count-other");
    let mut seen = Seen::new(&dir);
    seen.hear(vec![paired(), sent("", &["here"])]);
    seen.agrees(Some(1), "the other computer is still being read");
    for why in [Unread::Failed, Unread::Away] {
        seen.hear(vec![missed("h2", why)]);
        seen.agrees(Some(1), "the other computer didn't answer");
        assert!(seen.says("aren't shown"), "and the page says so");
    }
    seen.hear(vec![sent("h2", &["there"])]);
    seen.agrees(Some(2), "the other computer answered");
}

#[test]
fn a_computer_whose_version_has_no_decisions_counts_what_its_chats_say() {
    if !isolated("need_count::a_computer_whose_version_has_no_decisions_counts_what_its_chats_say") {
        return;
    }
    let dir = Dir::new("need-count-older");
    let mut seen = Seen::new(&dir);
    seen.hear(vec![paired(), sent("", &["here"]), missed("h2", Unread::Older)]);
    seen.agrees(Some(2), "the other computer is older");
}

#[test]
fn a_decision_without_a_chat_is_counted_and_reached() {
    if !isolated("need_count::a_decision_without_a_chat_is_counted_and_reached") {
        return;
    }
    let dir = Dir::new("need-count-parked");
    let mut seen = Seen::new(&dir);
    let page = serde_json::from_value(json!({"decisions": [{"group": "holding", "kind": "parked", "workItem": "p-W1", "reason": "Pick a colour", "since": "2026-11-27T09:20:00Z"}]})).unwrap();
    seen.hear(vec![Read::Paired(Some(Vec::new())), Read::Part(Part::of("", "", "", Ok(page)))]);
    seen.agrees(Some(1), "parked work no chat holds");
    seen.go(agenthail_ui::nav::Route::session("quiet"));
    seen.rt.update(|s, tx| crate::over::next_need(s, tx));
    assert_eq!(seen.rt.state.route(), Some(&agenthail_ui::nav::Route::home()));
}

#[test]
fn a_computer_that_was_never_reached_gives_no_number_and_no_all_clear() {
    if !isolated("need_count::a_computer_that_was_never_reached_gives_no_number_and_no_all_clear") {
        return;
    }
    let dir = Dir::new("need-count-unreached");
    let mut s = app(vec![session("quiet", 3, json!({"name": "quiet"}))], &dir);
    crate::ui::connect::start(&mut s);
    assert!(s.link.problem.is_some());
    let (_, asks) = std::sync::mpsc::channel();
    let mut seen = Seen { rt: runtime(s, SIZE), asks };
    seen.agrees(None, "no connection");
    assert!(!seen.says("Nothing needs you") && seen.says("Couldn't read what needs you") && seen.says("Trying again."));
    assert_eq!(seen.rt.state.ov.needs_in("p1"), None);

    seen.rt.update(|s, _| {
        s.hosts.connected(Client::new("http://127.0.0.1:9", "t"));
        crate::over::inbox::asking(s);
    });
    seen.hear(vec![Read::Paired(Some(Vec::new())), sent("", &[])]);
    seen.agrees(Some(0), "connected, with nothing waiting");
    assert!(seen.says("Nothing needs you."));
}

#[test]
fn a_connection_that_could_not_open_at_launch_opens_by_itself_once_its_key_is_there() {
    if !isolated("need_count::a_connection_that_could_not_open_at_launch_opens_by_itself_once_its_key_is_there") {
        return;
    }
    unsafe { std::env::set_var("AGENTHAIL_API_URL", "http://127.0.0.1:9") };
    let dir = Dir::new("need-count-opens");
    let mut s = app(Vec::new(), &dir);
    crate::ui::connect::start(&mut s);
    assert!(s.hosts.client().is_none() && s.link.opening());
    crate::ui::connect::open_again(&mut s);
    assert!(s.hosts.client().is_none() && s.link.opening(), "it keeps looking while there is no key");

    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join(".agenthail");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("dashboard.token"), "sample").unwrap();
    crate::ui::connect::open_again(&mut s);
    assert!(s.hosts.client().is_some() && s.ov.inbox.reading() && !s.link.opening());
    assert_eq!(crate::over::needs_count(&s), None, "no number until the read answers");
}
