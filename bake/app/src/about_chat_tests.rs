//! What a chat is and does, and what it waits on, on pages of their own.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agenthail_ui::nav::Route;

use super::*;
use crate::shell::splits;
use crate::ui::chat_pane;

/// A server that answers with nothing much and keeps what it was asked.
#[derive(Clone, Default)]
struct Asked(Arc<Mutex<Vec<String>>>, Arc<Mutex<Option<&'static str>>>, Arc<Mutex<Vec<serde_json::Value>>>);

impl Asked {
    fn serve(&self) -> feed::catalog::Client {
        let Asked(asked, fails, open) = self.clone();
        let base = pretend(move |Ask { path, .. }| {
            asked.lock().unwrap().push(path.clone());
            let failing = fails.lock().unwrap().is_some_and(|what| path.contains(what));
            if failing && path.contains("actions") {
                (400, json!({"error": {"code": "invalid_request", "message": "pick another"}}))
            } else if failing {
                (500, json!({}))
            } else if path.starts_with("/api/v1/session-view?") {
                (200, json!({"version": 2, "title": "The plan", "html": "<h1>Evidence</h1>"}))
            } else if path.starts_with("/api/v1/requests") {
                (200, json!({"requests": if path.contains("=b") { open.lock().unwrap().clone() } else { Vec::new() }}))
            } else {
                (200, json!({"items": [], "entries": [], "queue": [], "rows": [], "models": [{"id": "opus"}, {"id": "haiku"}], "surface": "claude", "runtimeKind": "claude_host", "model": {"value": "opus"}}))
            }
        });
        feed::catalog::Client::new(&base, "t")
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
