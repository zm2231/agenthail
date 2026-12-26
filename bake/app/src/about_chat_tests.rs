//! What a chat is and does, and what it waits on, on pages of their own.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agenthail_ui::nav::Route;

use super::*;
use crate::shell::splits;
use crate::ui::chat_pane::{self, FIRST};

/// A server that answers with nothing much and keeps what it was asked.
#[derive(Clone, Default)]
struct Asked(Arc<Mutex<Vec<String>>>, Arc<Mutex<Option<&'static str>>>, Arc<Mutex<Vec<serde_json::Value>>>);

/// What the server does with the questions of `b` instead of failing: says nothing yet, or only what it has without its agent.
const HELD: &str = "held";
const IN_PART: &str = "in part";

impl Asked {
    fn serve(&self) -> feed::catalog::Client {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = feed::catalog::Client::new(&format!("http://{}", listener.local_addr().unwrap()), "t");
        let (asked, fails, open) = (self.0.clone(), self.1.clone(), self.2.clone());
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let (asked, fails, open) = (asked.clone(), fails.clone(), open.clone());
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    let _ = reader.read_line(&mut line);
                    let (mut header, mut length) = (String::new(), 0usize);
                    while reader.read_line(&mut header).unwrap_or(0) > 2 {
                        if let Some((_, n)) = header.split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("content-length")) {
                            length = n.trim().parse().unwrap_or(0);
                        }
                        header.clear();
                    }
                    // Closed with some of it unread, the connection would break before the reply is read.
                    let _ = std::io::Read::read_exact(&mut reader, &mut vec![0; length]);
                    let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
                    asked.lock().unwrap().push(path.clone());
                    let of_b = path.starts_with("/api/v1/requests") && path.contains("=b");
                    while of_b && *fails.lock().unwrap() == Some(HELD) {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    let in_part = of_b && *fails.lock().unwrap() == Some(IN_PART);
                    let failing = fails.lock().unwrap().is_some_and(|what| path.contains(what));
                    let status = if !failing { 200 } else if path.contains("actions") { 400 } else if path.contains("%3A%3A") { 503 } else { 500 };
                    let reply = if status == 503 {
                        json!({"error": {"code": "host_unreachable", "message": "It's asleep"}})
                    } else if path.starts_with("/api/v1/session-view?") && !failing {
                        json!({"version": 2, "title": "The plan", "html": "<h1>Evidence</h1>"})
                    } else if status == 400 {
                        json!({"error": {"code": "invalid_request", "message": "pick another"}})
                    } else if of_b {
                        json!({"requests": *open.lock().unwrap(), "providerError": if in_part { "it's busy" } else { "" }})
                    } else if path.starts_with("/api/v1/requests") {
                        json!({"requests": []})
                    } else { json!({"items": [], "entries": [], "queue": [], "rows": [], "models": [{"id": "opus"}, {"id": "haiku"}], "surface": "claude", "runtimeKind": "claude_host", "model": {"value": "opus"}}) }.to_string();
                    let _ = write!(stream, "HTTP/1.1 {status} X\r\nX-Agenthail-View-Version: 2\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
                });
            }
        });
        client
    }

    /// What was asked of a chat since the last time, without the conversation itself.
    fn of(&self, chat: &str) -> Vec<String> {
        let mut all: Vec<String> = self.0.lock().unwrap().iter().filter(|p| p.split(['/', '=', '?', '&']).any(|part| part == chat) && !p.contains("/live")).cloned().collect();
        all.sort();
        all
    }

    /// Fails what's asked with this in it, from now on.
    fn fail(&self, what: Option<&'static str>) {
        *self.1.lock().unwrap() = what;
    }

    fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

fn calm(rt: &mut Runtime<App>) {
    for _ in 0..50 {
        rt.frame(DT);
        std::thread::sleep(Duration::from_millis(8));
    }
}

fn chat(id: &str) -> Session {
    let held = |item: &str| json!({"itemId": item, "projectKey": "p1", "state": "in_progress", "text": format!("{item} of {id}")});
    session(id, 0, json!({"surface": "claude", "name": id, "capabilities": {"send": true, "setModel": true, "model": true, "changeModel": true}, "heldWork": [held(&format!("{id}-W1")), held(&format!("{id}-W2"))]}))
}

fn opened(dir: &Dir) -> (Runtime<App>, Asked) {
    let asked = Asked::default();
    let mut a = app(["a", "b"].into_iter().map(chat).collect(), dir);
    a.fixtures = None;
    let mut rt = runtime(a, (1440.0, 900.0));
    let client = asked.serve();
    rt.update(|s, _| {
        s.hosts.connected(client);
        s.snapshots = 1;
        crate::over::nav::go(s, Route::session("a"));
    });
    calm(&mut rt);
    (rt, asked)
}


/// Opens a page beside the chat in use, which keeps being it.
fn beside(rt: &mut Runtime<App>, at: Route) -> chat_pane::Id {
    rt.update(|s, _| {
        let here = s.chat().id;
        splits::open_beside(s, agenthail_ui::nav::Nav::new(at), rune_kit::shell::DockEdge::Right);
        chat_pane::activate(s, here);
    });
    calm(rt);
    rt.state.chats.iter().map(|p| p.id).max().unwrap()
}

/// The kinds of thing asked for, once each.
fn kinds(asked: &[String]) -> Vec<String> {
    let mut all: Vec<String> = asked.iter().map(|p| p.trim_start_matches("/api/v1/").split('?').next().unwrap().to_string()).collect();
    all.sort();
    all.dedup();
    all
}

fn drawn(rt: &Runtime<App>, page: &str, key: &str) -> Option<[f32; 4]> {
    rt.elements().into_iter().find(|e| !e.exiting && e.path.contains(&format!("{page}-page-")) && e.key.as_deref().is_some_and(|k| k.starts_with(key))).map(|e| e.rect)
}

fn press_at(rt: &mut Runtime<App>, r: [f32; 4]) {
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    calm(rt);
}

fn says(rt: &Runtime<App>, words: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(words)))
}

/// The chat did something.
fn news(rt: &mut Runtime<App>, chat: &str) {
    rt.update(|s, _| {
        let mut all = s.sessions.to_vec();
        all.iter_mut().filter(|x| x.id == chat).for_each(|x| x.last_active.push('0'));
        s.sessions = all.into();
        crate::ui::subagents::age_claude_ask(s, chat, feed::subagents::CLAUDE_EVERY);
        crate::changed_elsewhere(s, feed::watch::Wants { session: Some(chat.into()), ..Default::default() });
    });
    calm(rt);
}

const FACTS: [&str; 6] = ["history", "models", "queue", "session", "session-metadata", "session-settings"];

#[test]
fn a_page_reads_what_it_shows_once_and_keeps_it_up_to_date() {
    if !isolated("about_chat::a_page_reads_what_it_shows_once_and_keeps_it_up_to_date") {
        return;
    }
    for (at, first, then) in [(Route::overview("b"), &FACTS[..], &["queue", "session", "session-metadata"][..]), (Route::decisions("b"), &["requests"][..], &["requests"][..])] {
        let dir = Dir::new("about-reads");
        let (mut rt, asked) = opened(&dir);
        asked.clear();
        beside(&mut rt, at.clone());
        assert_eq!(kinds(&asked.of("b")), first, "{at:?}: opening it");
        assert!(asked.of("a").is_empty(), "{at:?}: the chat beside it is read no more for it: {:?}", asked.of("a"));
        asked.clear();
        calm(&mut rt);
        assert!(asked.of("b").is_empty(), "{at:?}: and only once: {:?}", asked.of("b"));
        news(&mut rt, "b");
        let again = kinds(&asked.of("b"));
        assert!(then.iter().all(|k| again.iter().any(|a| a == k)), "{at:?}: a change is read: {again:?}");
        assert!(!again.iter().any(|k| !first.contains(&k.as_str())), "{at:?}: and nothing it doesn't show: {again:?}");
        asked.clear();
        rt.update(|s, _| crate::reopened(s));
        calm(&mut rt);
        assert_eq!(kinds(&asked.of("b")), first, "{at:?}: all of it once the connection is back");
        assert!(!crate::ui::window::shown_sessions(&rt.state).contains(&"b".to_string()), "the chat doesn't count as looked at");
    }
}

#[test]
fn a_page_whose_chat_is_on_show_reads_nothing_more() {
    if !isolated("about_chat::a_page_whose_chat_is_on_show_reads_nothing_more") {
        return;
    }
    let dir = Dir::new("about-twice");
    let (mut rt, asked) = opened(&dir);
    let used = |rt: &mut Runtime<App>| {
        asked.clear();
        news(rt, "a");
        rt.update(|s, _| crate::reopened(s));
        calm(rt);
        asked.of("a")
    };
    used(&mut rt);
    // Claude's subagents are read on a clock of their own.
    let without: Vec<String> = used(&mut rt).into_iter().filter(|p| !p.contains("subagents=all")).collect();
    asked.clear();
    beside(&mut rt, Route::overview("a"));
    beside(&mut rt, Route::decisions("a"));
    assert!(asked.of("a").is_empty(), "opening them: {:?}", asked.of("a"));
    let with: Vec<String> = used(&mut rt).into_iter().filter(|p| !p.contains("subagents=all")).collect();
    assert_eq!(with, without, "and after");
}

#[test]
fn a_covered_page_reads_nothing_and_catches_up_when_its_back() {
    if !isolated("about_chat::a_covered_page_reads_nothing_and_catches_up_when_its_back") {
        return;
    }
    for how in ["zoomed over", "another tab"] {
        let dir = Dir::new("about-covered");
        let (mut rt, asked) = opened(&dir);
        let page = beside(&mut rt, Route::overview("b"));
        rt.update(|s, _| match how {
            "zoomed over" => drop(s.chats.layout.maximize(FIRST)),
            _ => drop(chat_pane::within(s, page, |s| crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::apps())))),
        });
        calm(&mut rt);
        asked.clear();
        news(&mut rt, "b");
        rt.update(|s, _| crate::reopened(s));
        calm(&mut rt);
        assert!(asked.of("b").is_empty(), "{how}: {:?}", asked.of("b"));
        rt.update(|s, _| match how {
            "zoomed over" => drop(s.chats.layout.restore()),
            _ => drop(chat_pane::within(s, page, |s| crate::over::nav::send(s, agenthail_ui::nav::Event::ActivateTab(0)))),
        });
        calm(&mut rt);
        assert_eq!(kinds(&asked.of("b")), FACTS, "{how}: it catches up");
    }
}

#[test]
fn the_panel_opens_them_beside_the_chat_and_they_stay_its_own() {
    if !isolated("about_chat::the_panel_opens_them_beside_the_chat_and_they_stay_its_own") {
        return;
    }
    for (tab, words, page, moved) in [("overview", "Open Overview beside the chat", Route::overview("a"), Route::overview("a2")), ("decisions", "Open Decisions beside the chat", Route::decisions("a"), Route::decisions("a2"))] {
        for by_menu in [true, false] {
            let dir = Dir::new("about-beside");
            let (mut rt, _) = opened(&dir);
            rt.update(|s, _| crate::ui::panel::select(s, tab));
            calm(&mut rt);
            if by_menu {
                let add = rt.presented("panel-add-trigger").unwrap().0;
                press_at(&mut rt, add);
                let item = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref() == Some(words)).expect("the menu offers it").rect;
                press_at(&mut rt, item);
            } else {
                rt.update(crate::ui::panel::open_beside);
                calm(&mut rt);
            }
            assert!(!crate::over::panel::is_open(&rt.state) && rt.state.selected() == Some("a"), "{tab}: the panel closes and the chat stays in use");
            assert!(rt.state.chat().composer.focused, "{tab}: with the keyboard");
            let id = rt.state.chats.iter().map(|p| p.id).max().unwrap();
            let at = |rt: &Runtime<App>| rt.state.chats.get(id).unwrap().nav.route().cloned();
            assert_eq!(at(&rt), Some(page.clone()));
            rt.update(|s, _| crate::over::nav::go(s, Route::session("b")));
            calm(&mut rt);
            assert_eq!(at(&rt), Some(page.clone()), "{tab}: it stays when the chat beside it turns to another");
            rt.update(|s, _| _ = crate::follow_rekeys(s, [("a".to_string(), "a2".to_string())]));
            assert_eq!(at(&rt), Some(moved.clone()), "{tab}: and follows its own to a new id");
            let saved = crate::ui::tabs::saved(&rt.state);
            let mut again = app(["a2", "b"].into_iter().map(chat).collect(), &dir);
            crate::ui::tabs::load(&mut again, &saved, &json!(null));
            assert_eq!(again.chats.iter().filter_map(|p| p.nav.route()).filter(|r| **r == moved).count(), 1, "{tab}: it comes back after a restart");
        }
        let dir = Dir::new("about-link");
        let (mut rt, _) = opened(&dir);
        let url = page.url(crate::link::SCHEME);
        rt.update(|s, tx| crate::link::on_open_url(s, &url, tx));
        calm(&mut rt);
        assert_eq!((rt.state.route(), rt.state.selected()), (Some(&page), None), "{tab}: a link opens it, with no message box");
    }
}

#[test]
fn presses_on_an_overview_act_on_its_own_chat() {
    if !isolated("about_chat::presses_on_an_overview_act_on_its_own_chat") {
        return;
    }
    let dir = Dir::new("about-presses");
    let (mut rt, _) = opened(&dir);
    rt.update(|s, _| {
        s.ov.inspector.set_open(true);
        crate::ui::panel::select(s, crate::ui::panel::OVERVIEW);
    });
    let page = beside(&mut rt, Route::overview("b"));
    calm(&mut rt);
    let held = drawn(&rt, "overview", "held-p1-b-W").expect("it lists what else the chat holds");
    press_at(&mut rt, held);
    assert!(rt.state.work_pick.contains_key("b") && !rt.state.work_pick.contains_key("a"));

    let chip = drawn(&rt, "overview", "chip-model").expect("its model is there");
    press_at(&mut rt, chip);
    assert_eq!(rt.state.menus.chip, Some(("b".to_string(), "model")));
    let menu = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("chip-model") && k.ends_with("-menu"))).expect("the menu is drawn").rect;
    assert!((menu[0] - chip[0]).abs() < 40.0 && menu[1] >= chip[1], "it opens where it was pressed: {menu:?} by {chip:?}");
    rt.update(|s, _| _ = chat_pane::within(s, page, |s| crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::apps()))));
    calm(&mut rt);
    assert_eq!(rt.state.menus.chip, None, "and closes with the page");

    // As does one that's drawn by its owner, such as the role's.
    rt.update(|s, _| _ = chat_pane::within(s, page, |s| crate::over::nav::send(s, agenthail_ui::nav::Event::ActivateTab(0))));
    calm(&mut rt);
    let role = |rt: &mut Runtime<App>| rt.update(|s, _| {
        let at = chat_pane::within(s, page, |s| crate::ui::spot::Spot::here(s)).unwrap();
        crate::ui::role::open_menu_at(s, at, "b");
        assert!(crate::ui::role::menu_open(s));
    });
    role(&mut rt);
    calm(&mut rt);
    assert!(crate::ui::role::menu_open(&rt.state), "it stays while the page does");
    rt.update(|s, _| _ = chat_pane::within(s, page, |s| crate::over::nav::send(s, agenthail_ui::nav::Event::ActivateTab(1))));
    calm(&mut rt);
    assert!(!crate::ui::role::menu_open(&rt.state) && rt.state.menus.at == crate::ui::spot::Spot::Panel);
}

#[test]
fn a_changed_file_on_an_overview_opens_its_chats_changes_there_or_the_tab_that_has_them() {
    if !isolated("about_chat::a_changed_file_on_an_overview_opens_its_chats_changes_there_or_the_tab_that_has_them") {
        return;
    }
    for already in [false, true] {
        let dir = Dir::new("about-files");
        let (mut rt, _) = opened(&dir);
        let page = beside(&mut rt, Route::overview("b"));
        if already {
            rt.update(|s, _| _ = chat_pane::within(s, page, |s| {
                crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::changes("b")));
                crate::over::nav::send(s, agenthail_ui::nav::Event::ActivateTab(0));
            }));
        }
        rt.update(|s, _| {
            let made: feed::Item = serde_json::from_value(json!({"id": "e1", "kind": "toolCall", "title": "Edit", "text": json!({"file_path": "/w/one.rs", "old_string": "", "new_string": "new\n"}).to_string()})).unwrap();
            let pane = s.panes.get_mut("b").unwrap();
            let revision = std::mem::take(&mut pane.transcript).revision;
            pane.transcript.revision = revision + 1;
            pane.transcript.prepend(vec![made]);
            pane.rebuild(&mut 0);
        });
        calm(&mut rt);
        let file = drawn(&rt, "overview", "file-w/one.rs").expect("the file is listed");
        press_at(&mut rt, file);
        let nav = &rt.state.chats.get(page).unwrap().nav;
        assert_eq!((nav.route(), nav.tabs().len()), (Some(&Route::changes("b")), if already { 2 } else { 1 }), "already {already}");
        rt.update(|s, _| _ = chat_pane::within(s, page, |s| crate::over::nav::send(s, if already { agenthail_ui::nav::Event::ActivateTab(0) } else { agenthail_ui::nav::Event::Back })));
        assert_eq!(rt.state.chats.get(page).unwrap().nav.route(), Some(&Route::overview("b")));
    }
}

#[test]
fn a_page_says_so_when_its_chat_is_archived_or_removed() {
    if !isolated("about_chat::a_page_says_so_when_its_chat_is_archived_or_removed") {
        return;
    }
    let found = || {
        let mut row = chat("b");
        row.archived = true;
        crate::ui::gone::Look::Found(Box::new(feed::gone::Gone { row, why: feed::gone::Why::Unlisted, fix: None, exchanges: Vec::new(), read_error: None, history: Default::default(), incomplete: false }))
    };
    for (at, archived) in [(Route::overview("b"), "This chat is archived"), (Route::decisions("b"), "This chat is archived, so nothing here is waiting.")] {
        for (look, words) in [(found(), archived), (crate::ui::gone::Look::Deleted("gone".into()), "This chat has been removed"), (crate::ui::gone::Look::Failed("the computer is asleep".into()), "the computer is asleep")] {
            let dir = Dir::new("about-gone");
            let (mut rt, _) = opened(&dir);
            beside(&mut rt, at.clone());
            rt.update(|s, _| {
                s.sessions = s.sessions.iter().filter(|x| x.id != "b").cloned().collect::<Vec<_>>().into();
                s.missing.insert("b".into(), crate::ui::gone::looked_for_test("b", look));
            });
            rt.frame(DT);
            rt.frame(DT);
            assert!(says(&rt, words), "{at:?}: {words}");
            assert!(rt.state.chats.iter().any(|p| p.nav.route() == Some(&at)), "its tab stays");
        }
    }
    let dir = Dir::new("about-quiet");
    let (mut rt, _) = opened(&dir);
    beside(&mut rt, Route::decisions("b"));
    assert!(says(&rt, "Nothing waiting on you"));
}

#[test]
fn the_same_view_in_the_panel_two_panes_and_two_tabs_keeps_apart() {
    if !isolated("about_chat::the_same_view_in_the_panel_two_panes_and_two_tabs_keeps_apart") {
        return;
    }
    let dir = Dir::new("about-many");
    let (mut rt, _) = opened(&dir);
    rt.update(|s, _| {
        s.ov.inspector.set_open(true);
        crate::ui::panel::select(s, crate::ui::panel::OVERVIEW);
    });
    let one = beside(&mut rt, Route::overview("a"));
    beside(&mut rt, Route::overview("a"));
    let names = |rt: &Runtime<App>| -> Vec<String> {
        let mut all: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.key).filter(|k| k == "rail" || k.starts_with("rail-page-") || k.starts_with("chip-model") && k.ends_with("-trigger")).collect();
        all.sort();
        all
    };
    let all = names(&rt);
    let mut unique = all.clone();
    unique.dedup();
    assert_eq!((all.len(), &unique), (6, &all), "each has names of its own");
    rt.update(|s, _| _ = chat_pane::within(s, one, |s| crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::overview("a")))));
    calm(&mut rt);
    assert!(names(&rt).iter().any(|k| !all.contains(k)), "another tab too");
}

/// `b` waits on one question, as its page and its own message box know it.
fn asking(dir: &Dir, question: serde_json::Value) -> (Runtime<App>, Asked, chat_pane::Id) {
    let (mut rt, asked) = opened(dir);
    let page = beside(&mut rt, Route::decisions("b"));
    asked.2.lock().unwrap().push(question);
    rt.update(|s, _| crate::fetch_requests(s, "b"));
    calm(&mut rt);
    (rt, asked, page)
}

fn region() -> serde_json::Value {
    json!({"id": "ask-1", "kind": "question", "tool": "request_user_input", "title": "Which region?", "questions": [{"question": "Which region?", "options": [{"id": "east", "label": "East"}, {"id": "west", "label": "West"}]}]})
}

#[test]
fn a_decisions_page_answers_for_its_own_chat_and_says_when_that_fails() {
    if !isolated("about_chat::a_decisions_page_answers_for_its_own_chat_and_says_when_that_fails") {
        return;
    }
    let dir = Dir::new("about-answers");
    let (mut rt, asked, _) = asking(&dir, region());
    assert!(says(&rt, "Which region?") && !says(&rt, "Next waiting"), "there's no way on to the next chat from here");
    asked.fail(Some("actions"));
    let east = drawn(&rt, "decisions", "choice-0").expect("it can be answered");
    press_at(&mut rt, east);
    until(&mut rt, |s| s.answering.is_none() && !s.answer_status.is_empty());
    assert!(rt.state.answer_status.contains_key("b|ask-1"), "{:?}", rt.state.answer_status);
    calm(&mut rt);
    assert!(says(&rt, "Not answered: pick another"));
    assert_eq!(rt.state.ov.notice, None, "it's said once");
}

#[test]
fn replying_from_a_decisions_page_opens_the_chat() {
    if !isolated("about_chat::replying_from_a_decisions_page_opens_the_chat") {
        return;
    }
    let dir = Dir::new("about-reply");
    let (mut rt, _) = opened(&dir);
    rt.update(|s, _| {
        let mut all = s.sessions.to_vec();
        all.iter_mut().filter(|x| x.id == "b").for_each(|x| *x = session("b", 0, json!({"capabilities": {"send": true}, "attention": {"kind": "question", "reason": "Which region?"}, "display": {"kind": "needs_you", "label": "Needs you"}})));
        s.sessions = all.into();
    });
    let page = beside(&mut rt, Route::decisions("b"));
    let reply = drawn(&rt, "decisions", "waiting-reply").expect("a wait with no question can be replied to");
    press_at(&mut rt, reply);
    assert_eq!(rt.state.chats.get(page).unwrap().nav.route(), Some(&Route::session("b")));
    assert!(rt.state.selected() == Some("b") && rt.state.chat().composer.focused, "with the keyboard in its message box");
}

#[test]
fn a_secret_answer_shows_only_where_show_was_pressed() {
    if !isolated("about_chat::a_secret_answer_shows_only_where_show_was_pressed") {
        return;
    }
    let dir = Dir::new("about-secret");
    let secret = json!({"id": "ask-1", "kind": "question", "tool": "request_user_input", "title": "Deploy", "questions": [{"question": "What is the token?", "options": [], "secret": true}]});
    let (mut rt, _, _) = asking(&dir, secret);
    beside(&mut rt, Route::decisions("b"));
    rt.update(|s, tx| assert!(crate::ui::secret::paste_into(s, "b", "fake-value", tx)));
    calm(&mut rt);
    let shows = |rt: &Runtime<App>| rt.elements().into_iter().filter(|e| !e.exiting && e.label.as_deref() == Some("Hide answer")).count();
    let eyes: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && e.label.as_deref() == Some("Show answer")).map(|e| e.rect).collect();
    assert_eq!((eyes.len(), shows(&rt)), (2, 0), "it's on both pages, hidden");
    press_at(&mut rt, eyes[0]);
    assert_eq!(shows(&rt), 1, "only the one that was pressed shows it");
    let place = |rt: &Runtime<App>, label: &str| rt.elements().into_iter().find(|e| !e.exiting && e.label.as_deref() == Some(label)).map(|e| (e.path, e.rect));
    let (was, other) = (place(&rt, "Hide answer").unwrap().0, place(&rt, "Show answer").expect("the other is still hidden").1);
    press_at(&mut rt, other);
    assert_eq!(shows(&rt), 1);
    assert_ne!(place(&rt, "Hide answer").unwrap().0, was, "or the other instead");
}

#[test]
fn a_message_taken_back_on_an_overview_joins_its_own_chats_draft() {
    if !isolated("about_chat::a_message_taken_back_on_an_overview_joins_its_own_chats_draft") {
        return;
    }
    let dir = Dir::new("about-back");
    let (mut rt, _) = opened(&dir);
    beside(&mut rt, Route::overview("b"));
    rt.update(|s, _| {
        s.drafts.set("b", "already here");
        crate::ui::queue::done(s, "b".into(), (String::new(), 1), feed::queue::Done::TakenBack("the queued one".into()));
    });
    let draft = rt.state.drafts.get("b").to_string();
    assert!(draft.contains("already here") && draft.contains("the queued one"), "{draft}");
    assert_eq!(crate::ui::paste::draft(&rt.state), "", "the chat in use keeps its own");
}

#[test]
fn everything_an_overview_shows_is_kept_and_read_while_only_the_page_shows_the_chat() {
    if !isolated("about_chat::everything_an_overview_shows_is_kept_and_read_while_only_the_page_shows_the_chat") {
        return;
    }
    let dir = Dir::new("about-readers");
    let (mut rt, asked) = opened(&dir);
    beside(&mut rt, Route::overview("b"));
    let work = crate::over::WorkKey::new("p1", "b-W1");
    rt.update(|s, _| {
        s.items.insert(work.clone(), Default::default());
        crate::items_changed(s, Some("another"));
        crate::items_changed(s, None);
        assert!(s.items.contains_key(&work), "its work item");
        crate::ui::inspect::keep_shown(s);
        assert!(crate::ui::inspect::has_meta(s, "b"), "its goal and runs");
        crate::ui::role::load(s, "a");
        assert!(crate::ui::role::asked(s, "b"), "its role");
        assert!(s.menus.settings.contains_key("b") && crate::ui::subagents::holds(s, "b"), "its settings and subagents");
        crate::ui::inspect::metadata_moved(s, "b");
    });
    asked.clear();
    rt.update(|s, _| {
        crate::ui::inspect::metadata_moved(s, "b");
        crate::ui::session_menu::changed(s, "b");
        crate::ui::role::failed_a_while_ago(s, "b");
    });
    calm(&mut rt);
    assert_eq!(kinds(&asked.of("b")), ["session", "session-metadata", "session-settings"], "each is read again when it changes or failed");

    // One Codex holds messages for.
    rt.update(|s, _| {
        let mut all = s.sessions.to_vec();
        all.iter_mut().filter(|x| x.id == "b").for_each(|x| *x = session("b", 0, json!({"surface": "codex", "capabilities": {"send": true, "nativeQueue": {"list": true, "add": true}}})));
        s.sessions = all.into();
    });
    calm(&mut rt);
    assert!(crate::ui::native_queue::queue(&rt.state, "b").is_some(), "its Codex queue");

    // One that isn't listed any more.
    asked.clear();
    rt.update(|s, _| s.sessions = s.sessions.iter().filter(|x| x.id != "b").cloned().collect::<Vec<_>>().into());
    calm(&mut rt);
    assert!(rt.state.missing.contains_key("b"), "it's looked for");
}

#[test]
fn a_leads_overview_reads_its_projects_ledger_ready_work_and_worktrees() {
    if !isolated("about_chat::a_leads_overview_reads_its_projects_ledger_ready_work_and_worktrees") {
        return;
    }
    let dir = Dir::new("about-lead");
    let asked = Asked::default();
    let mut raw = recorded(1, vec![session("a", 0, json!({})), session("lead", 1, json!({"project": {"id": "elsewhere", "name": "elsewhere"}}))]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut a = app(Vec::new(), &dir);
    a.ov = crate::over::Over::new(Overview::recorded(raw), false);
    a.sessions = a.ov.d.sessions.clone();
    let mut rt = runtime(a, (1440.0, 900.0));
    let client = asked.serve();
    rt.update(|s, _| {
        s.hosts.connected(client);
        crate::over::nav::go(s, Route::session("a"));
    });
    calm(&mut rt);
    let project = |asked: &Asked| asked.0.lock().unwrap().iter().filter(|p| p.contains("p1")).cloned().collect::<Vec<_>>();
    assert!(!project(&asked).iter().any(|p| p.contains("ready") || p.contains("archived")), "{:?}", project(&asked));
    asked.clear();
    beside(&mut rt, Route::overview("lead"));
    let read = project(&asked);
    assert_eq!((read.iter().filter(|p| p.contains("ready")).count(), read.iter().filter(|p| p.contains("rchived")).count()), (1, 1), "{read:?}");
    let at = Route::overview("lead");
    assert_eq!(crate::kinds::of(&at).ledger(&rt.state, &at).as_deref(), Some("p1"), "the ledger of the project it leads, not the one it's in");

    // Its crew's questions come from everyone's list, so that one has to be read too.
    rt.update(|s, _| {
        s.fixtures = None;
        std::mem::forget(crate::over::inbox::asking(s));
        crate::over::nav::go(s, Route::decisions("lead"));
    });
    calm(&mut rt);
    let none = "Nothing waiting on you";
    let later = |secs| std::time::Instant::now() + Duration::from_secs(secs);
    rt.update(|s, _| s.ov.inbox.inbox = None);
    rt.frame(DT);
    assert!(says(&rt, "Checking what this chat waits on…") && !says(&rt, none));
    rt.update(|s, _| crate::over::inbox::failed_for_test(s, later(1)));
    rt.frame(DT);
    assert!(says(&rt, "What everyone waits on couldn't be read.") && !says(&rt, none));
    rt.update(|s, _| crate::over::inbox::read_for_test(s, later(2), Vec::new()));
    rt.frame(DT);
    assert!(says(&rt, none));
}

#[test]
fn a_page_on_its_own_goes_on_reading_and_tries_again_what_failed() {
    if !isolated("about_chat::a_page_on_its_own_goes_on_reading_and_tries_again_what_failed") {
        return;
    }
    let dir = Dir::new("about-alone");
    let (mut rt, asked) = opened(&dir);
    rt.update(|s, _| crate::over::nav::go(s, Route::overview("b")));
    calm(&mut rt);
    assert_eq!(rt.state.selected(), None);
    asked.clear();
    news(&mut rt, "b");
    assert!(kinds(&asked.of("b")).contains(&"session-metadata".to_string()), "its subagents, with no chat in use");
    asked.clear();
    rt.update(|s, _| crate::ui::inspect::metadata_moved(s, "b"));
    calm(&mut rt);
    assert_eq!(kinds(&asked.of("b")), ["session-metadata"], "its goal and runs");

    asked.clear();
    send(&rt, Bg::Touched(vec!["b".into()]));
    calm(&mut rt);
    assert!(kinds(&asked.of("b")).contains(&"session".to_string()), "its role, when its row changes");

    asked.fail(Some("session-metadata"));
    news(&mut rt, "b");
    asked.fail(None);
    asked.clear();
    rt.update(|s, _| crate::ui::subagents::age_claude_ask(s, "b", feed::subagents::CLAUDE_EVERY));
    calm(&mut rt);
    assert!(asked.of("b").iter().any(|p| p.contains("subagents=all")), "Claude's subagents are tried again: {:?}", asked.of("b"));

    asked.fail(Some("session-settings"));
    asked.clear();
    rt.update(|s, _| crate::ui::session_menu::changed(s, "b"));
    calm(&mut rt);
    calm(&mut rt);
    let settings = || asked.of("b").iter().filter(|p| p.contains("session-settings")).count();
    assert_eq!(settings(), 1, "settings that fail aren't asked for over and over");
    asked.clear();
    rt.update(|s, _| crate::ui::session_menu::refreshed_a_while_ago(s, "b"));
    calm(&mut rt);
    assert_eq!(settings(), 1, "but are tried again after a while");
}

#[test]
fn a_decisions_page_loads_the_views_its_question_shows() {
    if !isolated("about_chat::a_decisions_page_loads_the_views_its_question_shows") {
        return;
    }
    let dir = Dir::new("about-views");
    let mut question = region();
    question["kind"] = json!("ask");
    question["ask"] = json!({"decision": {"ledgerKey": "p1", "questionId": "Q1", "revision": 1, "current": true, "views": [{"sessionId": "b", "name": "plan", "version": 2, "title": "The plan"}]}});
    let (rt, _, _) = asking(&dir, question);
    assert!(crate::views::wanted(&rt.state).iter().any(|(key, version)| key.name == "plan" && *version == 2), "{:?}", crate::views::wanted(&rt.state).len());
}

/// A second tab with the same page, in the same pane.
fn twice(rt: &mut Runtime<App>, page: chat_pane::Id, at: Route) {
    let other = beside(rt, at);
    rt.update(|s, _| {
        let tab = s.chats.get(other).unwrap().nav.ids()[0];
        splits::move_tab(s, other, tab, page, rune_kit::shell::DockEdge::Center);
    });
    calm(rt);
    assert_eq!(rt.state.chat().nav.tabs().len(), 2);
}

fn turn_to(rt: &mut Runtime<App>, tab: usize) {
    rt.update(|s, _| crate::over::nav::send(s, agenthail_ui::nav::Event::ActivateTab(tab)));
    calm(rt);
}

fn labelled(rt: &Runtime<App>, label: &str) -> Vec<[f32; 4]> {
    rt.elements().into_iter().filter(|e| !e.exiting && e.label.as_deref() == Some(label)).map(|e| e.rect).collect()
}

fn secret(parts: &[&str]) -> serde_json::Value {
    json!({"id": "ask-1", "kind": "question", "tool": "request_user_input", "title": "Deploy", "questions": parts.iter().map(|q| json!({"question": q, "options": [], "secret": true})).collect::<Vec<_>>()})
}

/// Looks through a window of its own, and then gives the app back.
fn in_window(rt: &mut Runtime<App>, id: crate::ui::window::Id, look: impl FnOnce(&mut Runtime<App>)) {
    let spec = AppSpec::<App> { poll: Some(crate::ui::window::poll), ..AppSpec::new("Session", (900.0, 820.0), crate::placeholder, crate::ui::session_window) };
    let mut win = rune::App::new(spec).headless_runtime((900.0, 820.0), Env { system_dark: true, scale: 1.0 });
    std::mem::swap(&mut rt.state, &mut win.state);
    crate::ui::window::on_enter(&mut win.state, Some(&format!("session-{id}")));
    calm(&mut win);
    look(&mut win);
    crate::ui::window::on_leave(&mut win.state, None);
    std::mem::swap(&mut rt.state, &mut win.state);
}

#[test]
fn a_secret_answer_shown_on_a_page_stays_hidden_in_another_tab_and_window() {
    if !isolated("about_chat::a_secret_answer_shown_on_a_page_stays_hidden_in_another_tab_and_window") {
        return;
    }
    // Also where both are the panel, beside the chat itself.
    for (in_tab, at) in [(true, Route::decisions("b")), (false, Route::decisions("b")), (false, Route::session("b"))] {
        let dir = Dir::new("about-secret-elsewhere");
        let (mut rt, asked) = opened(&dir);
        asked.2.lock().unwrap().push(secret(&["What is the token?"]));
        let mut window = 0;
        rt.update(|s, _| {
            window = crate::ui::window::open(s, "b");
            crate::ui::window::within(s, window, crate::over::nav::show_decisions);
            // In the first pane, which every window has.
            crate::over::nav::go(s, at.clone());
            if at == Route::session("b") {
                crate::over::nav::show_decisions(s);
            }
        });
        calm(&mut rt);
        if in_tab {
            twice(&mut rt, FIRST, Route::decisions("b"));
        }
        rt.update(|s, tx| assert!(crate::ui::secret::paste_into(s, "b", "fake-value", tx)));
        calm(&mut rt);
        let eye = labelled(&rt, "Show answer")[0];
        press_at(&mut rt, eye);
        assert_eq!(labelled(&rt, "Hide answer").len(), 1);
        if in_tab {
            let tab = 1 - rt.state.chat().nav.active();
            turn_to(&mut rt, tab);
            assert_eq!((labelled(&rt, "Show answer").len(), labelled(&rt, "Hide answer").len()), (1, 0));
        } else {
            in_window(&mut rt, window, |win| {
                assert_eq!((labelled(win, "Show answer").len(), labelled(win, "Hide answer").len()), (1, 0), "it was shown in the main window only");
                // Shown here instead, it stays so while the main window looks after itself.
                let eye = labelled(win, "Show answer")[0];
                press_at(win, eye);
                crate::ui::window::enter(&mut win.state, crate::ui::window::MAIN);
                crate::ui::secret::follow(&mut win.state);
                crate::ui::window::enter(&mut win.state, window);
                win.update(|_, _| ());
                calm(win);
                assert_eq!(labelled(win, "Hide answer").len(), 1);
            });
            calm(&mut rt);
            assert_eq!((labelled(&rt, "Show answer").len(), labelled(&rt, "Hide answer").len()), (1, 0));
        }
    }
    // One part at a time, and hiding the second leaves none shown.
    let dir = Dir::new("about-secret-parts");
    let (mut rt, _, _) = asking(&dir, secret(&["First token?", "Second token?"]));
    for _ in 0..2 {
        let eye = *labelled(&rt, "Show answer").last().unwrap();
        press_at(&mut rt, eye);
        assert_eq!(labelled(&rt, "Hide answer").len(), 1);
        let eye = labelled(&rt, "Show answer")[0];
        press_at(&mut rt, eye);
        assert_eq!(labelled(&rt, "Hide answer").len(), 1);
        let eye = labelled(&rt, "Hide answer")[0];
        press_at(&mut rt, eye);
        assert!(!rt.state.secrets.showing());
    }
}

/// A question that rests on this many views.
fn with_views(views: usize) -> serde_json::Value {
    let mut question = region();
    question["kind"] = json!("ask");
    question["ask"] = json!({"decision": {"ledgerKey": "p1", "questionId": "Q1", "revision": 1, "current": true, "views": (0..views).map(|n| json!({"sessionId": "b", "name": format!("plan-{n}"), "version": 2, "title": format!("Plan {n}")})).collect::<Vec<_>>()}});
    question
}

#[test]
fn each_card_with_the_same_view_has_a_page_of_its_own_and_one_read_does_for_all() {
    if !isolated("about_chat::each_card_with_the_same_view_has_a_page_of_its_own_and_one_read_does_for_all") {
        return;
    }
    let slots = |rt: &Runtime<App>| rt.native_views().iter().map(|d| d.view_id).collect::<Vec<_>>();
    let dir = Dir::new("about-view-twice");
    let (mut rt, asked, page) = asking(&dir, with_views(1));
    beside(&mut rt, Route::decisions("b"));
    let two = slots(&rt);
    assert!(two.len() == 2 && two[0] != two[1], "{two:?}");
    assert_eq!(asked.0.lock().unwrap().iter().filter(|p| p.contains("session-view?")).count(), 1, "the version is read once");
    // They're the same ones as long as they're there.
    calm(&mut rt);
    assert_eq!(slots(&rt), two);
    // Enlarged, that card gives its own to the dialog, and the other keeps its.
    let enlarge = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref() == Some("Enlarge")).unwrap().rect;
    press_at(&mut rt, enlarge);
    assert!(rt.state.asks.enlarged.is_some());
    assert_eq!(rt.elements().iter().filter(|e| !e.exiting && e.text.as_deref() == Some("Shown enlarged")).count(), 1);
    rt.update(|s, _| s.asks.enlarged = None);
    calm(&mut rt);
    // Closing one page leaves the other's.
    let before = rt.state.views.pages();
    rt.update(|s, _| chat_pane::remove(s, page));
    calm(&mut rt);
    assert_eq!(slots(&rt).len(), 1);
    assert_eq!(rt.state.views.pages(), before - 1, "and lets go of its own");

    // The same chat's panel in a window of its own, which has a first pane too.
    let mut window = 0;
        rt.update(|s, _| {
        window = crate::ui::window::open(s, "b");
        crate::ui::window::within(s, window, crate::over::nav::show_decisions);
    });
    rt.update(|s, _| {
        crate::over::nav::go(s, Route::session("b"));
        crate::over::nav::show_decisions(s);
    });
    calm(&mut rt);
    let main = slots(&rt);
    assert!(!main.is_empty());
    in_window(&mut rt, window, |win| {
        // The main window sees to the views of all.
        for _ in 0..3 {
            crate::ui::window::enter(&mut win.state, crate::ui::window::MAIN);
            crate::views::pump(&mut win.state);
            crate::ui::window::enter(&mut win.state, window);
            win.update(|_, _| ());
            calm(win);
        }
        let here = slots(win);
        assert!(here.len() == 1 && !main.contains(&here[0]), "{here:?} and {main:?}");
    });
}

#[test]
fn a_closed_panel_takes_no_room_from_the_cards_on_screen() {
    if !isolated("about_chat::a_closed_panel_takes_no_room_from_the_cards_on_screen") {
        return;
    }
    let dir = Dir::new("about-panel-closed");
    let (mut rt, asked) = opened(&dir);
    asked.2.lock().unwrap().push(with_views(8));
    rt.update(|s, _| {
        crate::over::nav::go(s, Route::session("b"));
        crate::over::nav::show_decisions(s);
        let items: Vec<feed::Item> = (0..6).map(|i| serde_json::from_value(json!({"id": format!("r{i}"), "kind": "toolResult", "callId": format!("k{i}"), "text": "{}", "view": {"name": format!("v{i}"), "title": format!("View {i}"), "version": 1}})).unwrap()).collect();
        let pane = s.panes.get_mut("b").unwrap();
        pane.transcript.prepend(items);
        pane.rebuild(&mut 0);
    });
    calm(&mut rt);
    let pinned = |rt: &Runtime<App>| crate::views::wanted(&rt.state).into_iter().filter(|(k, _)| matches!(k.place, crate::views::Place::Pinned(_)) && k.is_on_card()).map(|(k, _)| k).collect::<Vec<_>>();
    assert_eq!(pinned(&rt).len(), 8, "open, it shows them");
    let frames = |rt: &Runtime<App>| rt.elements().iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("view-frame-plan-"))).count();
    let before = frames(&rt);
    assert!(before > 0);
    rt.update(|s, _| s.ov.inspector.set_open(false));
    for _ in 0..3 {
        rt.frame(DT);
        assert!(frames(&rt) == before && !says(&rt, "Loading the view…"), "they stay as it slides away");
    }
    calm(&mut rt);
    assert_eq!(pinned(&rt), []);
    // Opened again, they're there without another read.
    asked.clear();
    rt.update(|s, _| s.ov.inspector.set_open(true));
    calm(&mut rt);
    assert_eq!((pinned(&rt).len(), asked.0.lock().unwrap().iter().filter(|p| p.contains("session-view?")).count()), (8, 0));
    // Beside a pane in use, the panel is that one's: the other pane's chat takes nothing for it.
    rt.update(|s, _| {
        let here = s.chat().id;
        splits::open_beside(s, agenthail_ui::nav::Nav::new(Route::session("a")), rune_kit::shell::DockEdge::Right);
        assert_ne!(s.chat().id, here);
    });
    calm(&mut rt);
    assert_eq!(pinned(&rt), []);
    // And a page beside its chat, opened from the panel, has them all.
    let dir = Dir::new("about-panel-beside");
    let (mut rt, asked) = opened(&dir);
    asked.2.lock().unwrap().push(with_views(16));
    rt.update(|s, _| {
        crate::over::nav::go(s, Route::session("b"));
        crate::over::nav::show_decisions(s);
    });
    calm(&mut rt);
    asked.clear();
    rt.update(crate::ui::panel::open_beside);
    calm(&mut rt);
    assert_eq!(pinned(&rt).len(), 16);
    assert!(!asked.0.lock().unwrap().iter().any(|p| p.contains("session-view?")), "what was read is given over before any goes to make room");
}

#[test]
fn a_view_asked_for_goes_with_its_card() {
    if !isolated("about_chat::a_view_asked_for_goes_with_its_card") {
        return;
    }
    let dir = Dir::new("about-view-asked");
    let (mut rt, asked, page) = asking(&dir, with_views(17));
    let last = |rt: &Runtime<App>| crate::views::wanted(&rt.state).iter().any(|(k, _)| k.name == "plan-16" && k.is_in(page));
    assert!(!last(&rt));
    rt.update(|_, tx| tx.scroll_to_y(format!("panel-decisions-page-{page}-0"), 100_000.0));
    calm(&mut rt);
    let show = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref() == Some("Show the view")).unwrap().rect;
    press_at(&mut rt, show);
    assert!(last(&rt), "it's shown as asked");
    asked.2.lock().unwrap().clear();
    rt.update(|s, _| crate::fetch_requests(s, "b"));
    calm(&mut rt);
    assert!(says(&rt, "Nothing waiting on you"));
    assert!(!last(&rt), "and goes with its question");
}

#[test]
fn a_chat_whose_computer_went_away_says_so_though_its_still_listed() {
    if !isolated("about_chat::a_chat_whose_computer_went_away_says_so_though_its_still_listed") {
        return;
    }
    let remote = |state: &str| {
        let mut x = chat("b");
        x.host = serde_json::from_value(json!({"id": "studio", "name": "Studio", "state": state})).unwrap();
        x.unavailable_reason = (state != "connected").then(|| "It's asleep.".to_string());
        x
    };
    let line = "This chat is offline because Studio isn't reachable.";
    for asks in [false, true] {
        for at in [Route::overview("b"), Route::decisions("b"), Route::session("b")] {
            let dir = Dir::new("about-went-away");
            let (mut rt, asked) = opened(&dir);
            if asks {
                asked.2.lock().unwrap().push(region());
            }
            rt.update(|s, _| {
                s.sessions = vec![chat("a"), remote("connected")].into();
                crate::over::nav::go(s, at.clone());
                if at == Route::session("b") {
                    crate::over::nav::show_decisions(s);
                }
            });
            calm(&mut rt);
            assert!(!says(&rt, line), "{at:?}");
            let nothing = !asks && at != Route::overview("b");
            assert_eq!(says(&rt, "Nothing waiting on you"), nothing, "{at:?}");
            rt.update(|s, _| s.sessions = vec![chat("a"), remote("unreachable")].into());
            calm(&mut rt);
            // The panel of a chat that asks something says that, and the chat beside it says the rest.
            assert_eq!(says(&rt, line), !(asks && at == Route::session("b")), "{at:?}, asks {asks}");
            assert!(!says(&rt, "Nothing waiting on you"), "{at:?}");
            assert_eq!(says(&rt, "Which region?"), asks && at != Route::overview("b"), "{at:?}: what it asked is still there");
            rt.update(|s, _| s.sessions = vec![chat("a"), remote("connected")].into());
            calm(&mut rt);
            assert_eq!((says(&rt, line), says(&rt, "Nothing waiting on you")), (false, nothing), "{at:?}: it's back");
        }
    }
}

#[test]
fn nothing_waiting_is_said_only_after_a_read_that_worked() {
    if !isolated("about_chat::nothing_waiting_is_said_only_after_a_read_that_worked") {
        return;
    }
    let none = "Nothing waiting on you";
    let couldnt = "Couldn't check what this chat waits on";
    for panel in [false, true] {
        let dir = Dir::new("about-checked");
        let (mut rt, asked) = opened(&dir);
        asked.fail(Some(HELD));
        rt.update(|s, _| {
            if panel {
                crate::over::nav::go(s, Route::session("b"));
                crate::over::nav::show_decisions(s);
            } else {
                crate::over::nav::go(s, Route::decisions("b"));
            }
        });
        calm(&mut rt);
        assert!(says(&rt, "Checking what this chat waits on…") && !says(&rt, none), "panel {panel}: it's being read");
        for (fails, why) in [("requests?", ""), (IN_PART, "Its agent didn't say in time.")] {
            asked.fail(Some(fails));
            rt.update(|s, _| crate::fetch_requests(s, "b"));
            calm(&mut rt);
            assert!(says(&rt, couldnt) && says(&rt, why) && !says(&rt, none), "panel {panel}, {fails}");
            // Tried again, it says it's looking, and then what it found.
            asked.fail(Some(HELD));
            let again = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref() == Some("Try again")).unwrap().rect;
            press_at(&mut rt, again);
            assert!(says(&rt, "Checking what this chat waits on…"), "panel {panel}, {fails}");
            asked.fail(None);
            calm(&mut rt);
            assert!(says(&rt, none) && !says(&rt, couldnt), "panel {panel}, {fails}");
        }
        // One that fails later means it isn't known any more.
        asked.fail(Some("requests?"));
        rt.update(|s, _| crate::fetch_requests(s, "b"));
        calm(&mut rt);
        assert!(says(&rt, couldnt), "panel {panel}");
        asked.fail(None);
        rt.update(|s, _| crate::fetch_requests(s, "b"));
        calm(&mut rt);
        // As when the app itself is out of reach.
        rt.update(|s, _| s.link.problem = Some(feed::connect::Problem::NotRunning("http://127.0.0.1:1".into())));
        rt.frame(DT);
        assert!(!says(&rt, none), "panel {panel}");
    }
}

#[test]
fn menus_go_when_their_tab_goes_to_another_page_of_the_chat() {
    if !isolated("about_chat::menus_go_when_their_tab_goes_to_another_page_of_the_chat") {
        return;
    }
    let dir = Dir::new("about-menus-page");
    let (mut rt, _) = opened(&dir);
    rt.update(|s, _| {
        s.sessions = vec![chat("a"), { let mut x = chat("b"); x.holders = serde_json::from_value(json!([{"pid": 41, "tty": "ttys003", "status": "busy"}, {"pid": 42, "status": "idle"}])).unwrap(); x }].into();
        crate::over::nav::go(s, Route::changes("b"));
        crate::over::nav::go(s, Route::overview("b"));
    });
    calm(&mut rt);
    // The role's, which is drawn by its owner.
    rt.update(|s, _| {
        let at = crate::ui::spot::Spot::here(s);
        crate::ui::role::open_menu_at(s, at, "b");
        assert!(crate::ui::role::menu_open(s) && crate::over::nav::back(s) && !crate::ui::role::menu_open(s), "it went with its page");
        crate::over::nav::go(s, Route::overview("b"));
    });
    calm(&mut rt);
    for trigger in ["holder-picker", "chip-model"] {
        let at = drawn(&rt, "overview", trigger).unwrap_or_else(|| panic!("{trigger}: {:?}", rt.elements().into_iter().filter_map(|e| e.key).filter(|k| k.contains("chip") || k.contains("picker")).collect::<Vec<_>>()));
        press_at(&mut rt, at);
        let open = |rt: &Runtime<App>| rt.state.chat().holder_menu.is_some() || rt.state.menus.chip.is_some();
        assert!(open(&rt), "{trigger}");
        rt.update(|s, _| assert!(crate::over::nav::back(s)));
        assert!(!open(&rt), "{trigger}: it went with its page");
        rt.update(|s, _| crate::over::nav::go(s, Route::overview("b")));
        calm(&mut rt);
        assert!(!open(&rt), "{trigger}: and doesn't come back with it");
    }
}

#[test]
fn a_view_in_a_conversation_has_a_page_of_its_own_in_each_window() {
    if !isolated("about_chat::a_view_in_a_conversation_has_a_page_of_its_own_in_each_window") {
        return;
    }
    let slots = |rt: &Runtime<App>| rt.native_views().iter().map(|d| d.view_id).collect::<Vec<_>>();
    let dir = Dir::new("about-view-windows");
    let (mut rt, _) = opened(&dir);
    let mut window = 0;
    rt.update(|s, _| {
        window = crate::ui::window::open(s, "a");
        let item = json!({"id": "r1", "kind": "toolResult", "callId": "k1", "text": "{}", "view": {"name": "sales", "title": "Sales", "version": 1}});
        let pane = s.panes.get_mut("a").unwrap();
        pane.transcript.prepend(vec![serde_json::from_value(item).unwrap()]);
        pane.rebuild(&mut 0);
    });
    calm(&mut rt);
    let main = slots(&rt);
    assert_eq!(main.len(), 1);
    in_window(&mut rt, window, |win| {
        let here = slots(win);
        assert!(here.len() == 1 && here != main, "{here:?} and {main:?}");
    });
    // Closed, it lets go of its own, and the main window's stays.
    let before = rt.state.views.pages();
    rt.update(|s, _| crate::ui::window::close(s, window));
    calm(&mut rt);
    assert_eq!((slots(&rt), rt.state.views.pages()), (main, before - 1));
}

#[test]
fn a_view_that_fails_or_is_tried_again_does_so_in_all_its_places() {
    if !isolated("about_chat::a_view_that_fails_or_is_tried_again_does_so_in_all_its_places") {
        return;
    }
    let dir = Dir::new("about-view-fails");
    let (mut rt, asked) = opened(&dir);
    asked.fail(Some("session-view?"));
    asked.2.lock().unwrap().push(with_views(1));
    beside(&mut rt, Route::decisions("b"));
    beside(&mut rt, Route::decisions("b"));
    let reads = || asked.0.lock().unwrap().iter().filter(|p| p.contains("session-view?")).count();
    let again = |rt: &Runtime<App>| rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("view-failed") && e.text.as_deref() == Some("Try again")).map(|e| e.rect).collect::<Vec<_>>();
    assert_eq!(again(&rt).len(), 2);
    let before = reads();
    asked.fail(None);
    let press = again(&rt)[0];
    press_at(&mut rt, press);
    assert_eq!((again(&rt).len(), rt.native_views().len(), reads()), (0, 2, before + 1), "one press, and one read, does for both");
}

#[test]
fn a_view_drawn_twice_doesnt_take_the_room_of_one_thats_drawn_once() {
    if !isolated("about_chat::a_view_drawn_twice_doesnt_take_the_room_of_one_thats_drawn_once") {
        return;
    }
    // Ten views in two panes are more than are kept.
    let dir = Dir::new("about-views-many");
    let (mut rt, _, page) = asking(&dir, with_views(10));
    let other = beside(&mut rt, Route::decisions("b"));
    let live = |rt: &Runtime<App>, pane| (0..10).filter(|n| crate::views::wanted(&rt.state).iter().any(|(k, _)| k.name == format!("plan-{n}") && k.is_in(pane))).count();
    for (used, not) in [(page, other), (other, page)] {
        rt.update(|s, _| chat_pane::activate(s, used));
        calm(&mut rt);
        assert_eq!((live(&rt, used), live(&rt, not)), (10, 6), "all in the pane in use, and as many of the other as fit");
        assert!(rt.state.views.pages() <= 16);
    }
    assert_eq!(rt.elements().iter().filter(|e| !e.exiting && e.text.as_deref() == Some("Show the view")).count(), 4, "the rest are there to ask for");

    // Nor of those in the conversation beside them.
    let dir = Dir::new("about-views-beside");
    let (mut rt, _, _) = asking(&dir, with_views(8));
    beside(&mut rt, Route::decisions("b"));
    rt.update(|s, _| {
        let items: Vec<feed::Item> = (0..6).map(|i| serde_json::from_value(json!({"id": format!("r{i}"), "kind": "toolResult", "callId": format!("k{i}"), "text": "{}", "view": {"name": format!("v{i}"), "title": format!("View {i}"), "version": 1}})).unwrap()).collect();
        let pane = s.panes.get_mut("a").unwrap();
        pane.transcript.prepend(items);
        pane.rebuild(&mut 0);
    });
    calm(&mut rt);
    let wanted = crate::views::wanted(&rt.state);
    let (inline, on_cards): (Vec<_>, Vec<_>) = wanted.iter().partition(|(k, _)| k.place == crate::views::Place::Inline);
    assert_eq!((inline.len(), on_cards.len()), (6, 10), "each once first, then the conversation's, then the second ones");
}

#[test]
fn a_page_is_where_it_was_left_when_its_tab_is_turned_to_again() {
    if !isolated("about_chat::a_page_is_where_it_was_left_when_its_tab_is_turned_to_again") {
        return;
    }
    let long = || {
        let prs: Vec<_> = (1..=45).map(|n| json!({"number": n, "title": format!("PR {n}"), "url": format!("https://example.test/pr/{n}")})).collect();
        session("b", 0, json!({"surface": "claude", "name": "b", "prs": prs, "attention": {"kind": "question", "reason": "Which region?"}}))
    };
    for (at, list) in [(Route::overview("b"), "rail"), (Route::decisions("b"), "panel-decisions")] {
        let dir = Dir::new("about-place");
        let (mut rt, asked) = opened(&dir);
        asked.2.lock().unwrap().push(with_views(5));
        rt.update(|s, _| {
            s.sessions = vec![chat("a"), long()].into();
            crate::over::nav::go(s, at.clone());
        });
        calm(&mut rt);
        twice(&mut rt, FIRST, at.clone());
        rt.update(|s, _| crate::over::nav::send(s, agenthail_ui::nav::Event::OpenBehind(Route::apps())));
        turn_to(&mut rt, 0);
        let ids = rt.state.chat().nav.ids().to_vec();
        let same = (1..3).find(|i| rt.state.chat().nav.tabs()[*i].route() == Some(&at)).unwrap();
        let name = |tab: usize| format!("{list}-page-{FIRST}-{}", ids[tab]);
        let at = |rt: &Runtime<App>, tab| rt.scroll_max_f64(&name(tab)).map(|_| rt.scroll_offset_f64(&name(tab)).map_or(0.0, |o| o.1));
        assert!(rt.scroll_max_f64(&name(0)).unwrap().1 > 200.0, "{list}");
        rt.update(|_, tx| tx.scroll_to_y(name(0), 200.0));
        calm(&mut rt);
        turn_to(&mut rt, same);
        assert_eq!(at(&rt, same), Some(0.0), "{list}: each tab has its own place");
        turn_to(&mut rt, 3 - same);
        turn_to(&mut rt, 0);
        assert_eq!(at(&rt, 0), Some(200.0), "{list}");
        // Another chat in the same tab starts at the top.
        rt.update(|s, _| {
            s.sessions = vec![{ let mut x = long(); x.id = "a".into(); x }, long()].into();
            crate::over::nav::go(s, Route::overview("a"));
        });
        calm(&mut rt);
        let now = format!("rail-page-{FIRST}-{}", ids[0]);
        assert!(rt.scroll_max_f64(&now).unwrap().1 > 200.0 && rt.scroll_offset_f64(&now).is_none_or(|o| o.1 == 0.0), "{list}");
    }
}

#[test]
fn a_page_in_view_isnt_read_again_when_the_dashboard_is() {
    if !isolated("about_chat::a_page_in_view_isnt_read_again_when_the_dashboard_is") {
        return;
    }
    for at in [Route::overview("b"), Route::decisions("b")] {
        let dir = Dir::new("about-dashboard");
        let (mut rt, asked) = opened(&dir);
        beside(&mut rt, at.clone());
        assert!(!asked.of("b").is_empty());
        asked.clear();
        for n in 2..4 {
            send(&rt, Bg::Overview(Box::new(fetched(recorded(n, vec![chat("a"), chat("b")])))));
            calm(&mut rt);
        }
        assert_eq!(asked.of("b"), Vec::<String>::new(), "{at:?}");
        // It is when the app was away.
        rt.update(|s, _| crate::reopened(s));
        calm(&mut rt);
        assert!(!asked.of("b").is_empty(), "{at:?}");
    }
}

#[test]
fn a_page_of_a_chat_out_of_reach_says_so() {
    if !isolated("about_chat::a_page_of_a_chat_out_of_reach_says_so") {
        return;
    }
    for at in [Route::overview("remote::b"), Route::decisions("remote::b")] {
        let dir = Dir::new("about-out-of-reach");
        let (mut rt, asked) = opened(&dir);
        asked.fail(Some("remote%3A%3Ab"));
        rt.update(|s, _| crate::over::nav::go(s, at.clone()));
        calm(&mut rt);
        assert!(says(&rt, "This chat is offline because its computer isn't reachable."), "{at:?}");
        assert!(!says(&rt, "archived") && !says(&rt, "You're reading"), "{at:?}");
    }
}

#[test]
fn the_terminals_offered_go_with_the_page_they_were_opened_on() {
    if !isolated("about_chat::the_terminals_offered_go_with_the_page_they_were_opened_on") {
        return;
    }
    let dir = Dir::new("about-terminals");
    let (mut rt, _) = opened(&dir);
    rt.update(|s, _| {
        s.sessions = vec![chat("a"), session("b", 0, json!({"surface": "claude", "name": "b", "holders": [{"pid": 41, "tty": "ttys003", "status": "busy"}, {"pid": 42, "status": "idle"}]}))].into();
    });
    let page = beside(&mut rt, Route::overview("b"));
    twice(&mut rt, page, Route::overview("b"));
    let trigger = drawn(&rt, "overview", "holder-picker").unwrap();
    press_at(&mut rt, trigger);
    assert!(says(&rt, "pid 42, idle"));
    let here = rt.state.chat().nav.active();
    for tab in [1 - here, here] {
        turn_to(&mut rt, tab);
        assert!(!says(&rt, "pid 42, idle"), "it neither moves to the other tab nor comes back");
    }
    let trigger = drawn(&rt, "overview", "holder-picker").unwrap();
    press_at(&mut rt, trigger);
    assert!(says(&rt, "pid 42, idle"), "one press opens it again");
}

#[test]
fn a_phone_is_offered_nothing_new() {
    if !isolated("about_chat::a_phone_is_offered_nothing_new") {
        return;
    }
    agenthail_ui::form::follow_width();
    let dir = Dir::new("about-phone");
    let mut rt = runtime(app(vec![chat("a")], &dir), (390.0, 844.0));
    for tab in [crate::ui::panel::OVERVIEW, crate::ui::panel_decisions::DECISIONS] {
        rt.update(|s, _| {
            crate::over::nav::go(s, Route::session("a"));
            crate::ui::panel::select(s, tab);
        });
        calm(&mut rt);
        assert!(crate::over::panel::is_open(&rt.state), "{tab}");
        assert_eq!(crate::ui::panel::page(&rt.state), None, "{tab} can't be opened beside its chat");
    }
}

/// A picture to look at, when asked for: `decisions-beside`, `overview-beside`, `overview` or `decisions`.
#[test]
fn shot() {
    let (Some(out), Ok(which)) = (std::env::var_os("AGENTHAIL_SHOT_DIR").map(std::path::PathBuf::from), std::env::var("AGENTHAIL_SHOT_PAGE")) else { return };
    if !isolated("about_chat::shot") {
        return;
    }
    let dir = Dir::new("about-shot");
    let (mut rt, _, page) = asking(&dir, region());
    let at = if which.starts_with("overview") { Route::overview("b") } else { Route::decisions("b") };
    rt.update(|s, _| {
        let pane = if which.ends_with("-beside") { page } else { chat_pane::remove(s, page); FIRST };
        _ = chat_pane::within(s, pane, |s| crate::over::nav::go(s, at));
    });
    calm(&mut rt);
    super::text_scale::render(&mut rt, (1440.0, 900.0), &out.join(format!("{which}.png")));
}

#[test]
fn a_lead_isnt_said_to_wait_for_nothing_when_its_crews_list_couldnt_be_read() {
    if !isolated("about_chat::a_lead_isnt_said_to_wait_for_nothing_when_its_crews_list_couldnt_be_read") { return; }
    let dir = Dir::new("review-r3-unread-crew");
    let (mut rt, _) = opened(&dir);
    let mut raw = recorded(2, vec![chat("a"), chat("b")]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name":"lead","sessionId":"b","surface":"claude"}])).unwrap();
    send(&rt, Bg::Overview(Box::new(fetched(raw))));
    calm(&mut rt);
    let mut inbox_wake = None;
    rt.update(|s, _| {
        inbox_wake = Some(crate::over::inbox::asking(s));
        crate::over::inbox::read_for_test(s, std::time::Instant::now(), vec![]);
        crate::over::nav::go(s, Route::decisions("b"));
    });
    calm(&mut rt);
    assert!(crate::over::lead::project_led_by(&rt.state, "b").is_some());
    assert!(says(&rt, "Nothing waiting on you"));
    rt.update(|s, _| crate::over::inbox::failed_for_test(s, std::time::Instant::now()));
    calm(&mut rt);
    assert!(!rt.state.ov.inbox.inbox.as_ref().unwrap().read.contains(&String::new()));
    assert!(!says(&rt, "Nothing waiting on you"), "the latest crew read failed; a successful read of the lead's own empty list should not vouch for the crew");
    drop(inbox_wake);
}

#[test]
fn a_crew_card_in_a_leads_conversation_has_its_evidence_with_the_panel_closed() {
    if !isolated("about_chat::a_crew_card_in_a_leads_conversation_has_its_evidence_with_the_panel_closed") { return; }
    let dir = Dir::new("review-r3-crew-card-view");
    let (mut rt, asked) = opened(&dir);
    let worker = session("b", 2, json!({"attention":{"kind":"ask","reason":"Which region?"},"ask":{"id":"ask-1","routedTo":"person","askedAt":"2026-11-27T08:58:00Z"}}));
    let lead = session("a", 0, json!({"display":{"kind":"waiting","label":"Waiting on b"}}));
    let mut raw = recorded(2, vec![lead, worker]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name":"lead","sessionId":"a","surface":"claude"}])).unwrap();
    send(&rt, Bg::Overview(Box::new(fetched(raw))));
    calm(&mut rt);
    let d: feed::decisions::Decision = serde_json::from_value(json!({"group":"waiting","key":"ask:ask-1","sessionId":"b","projectId":"p1","kind":"ask","reason":"Which region?","since":"2026-11-27T08:58:00Z","answerable":true,"requests":[with_views(1)]})).unwrap();
    rt.update(|s, _| {
        crate::over::inbox::read_for_test(s, std::time::Instant::now(), vec![d]);
        s.ov.inspector.set_open(false);
    });
    calm(&mut rt);
    assert!(rt.elements().iter().any(|e| !e.exiting && e.path.contains("crew-asks") && e.text.as_deref() == Some("Plan 0 · version 2")), "the user really sees the question with evidence");
    assert!(asked.of("b").iter().any(|p| p.contains("session-view?")), "the cached HTML was fetched");
    assert!(crate::views::wanted(&rt.state).iter().any(|(k, _)| k.is_on_card() && k.name == "plan-0"), "the visible crew evidence is still Loading: {}", says(&rt, "Loading the view…"));
}
