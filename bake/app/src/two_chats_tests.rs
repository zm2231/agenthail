use super::rows_memo_lines::settle;
use super::*;

use rune_kit::KitCx;

use crate::ui::chat_pane::{self, ChatPane};
use rune::{Cx, El, Key, KeyEvent, Mods, col, row};

const LEFT: &str = "a";
const RIGHT: &str = "b";

fn side_by_side(s: &App, cx: &mut Cx<App>) -> El {
    let k = cx.kit();
    let half = |pane: &ChatPane| {
        crate::ui::chat_pane::draw(s, pane.id, || {
            let x = s.selected().and_then(|id| crate::session(s, id));
            col().key(format!("half-{}", pane.id)).w(600.0).children(x.map(|x| crate::ui::session::composer(s, x, &k)))
        })
    };
    row().w_full().h_full().items_end().children(s.chats.iter().map(half)).on_paste_content(crate::ui::paste::unfocused)
}

fn two_chats(dir: &Dir) -> Runtime<App> {
    drawn(dir, vec![ready(LEFT), ready(RIGHT)], side_by_side)
}

fn ready(id: &str) -> Session {
    session(id, 0, json!({"capabilities": {"send": true, "attach": true}}))
}

fn drawn(dir: &Dir, sessions: Vec<Session>, view: fn(&App, &mut Cx<App>) -> El) -> Runtime<App> {
    let mut s = app(sessions, dir);
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session(LEFT));
    chat_pane::open(&mut s, RIGHT);
    crate::shell::keep::forget();
    let size = (1200.0, 700.0);
    let spec = AppSpec::<App> {
        poll: Some(crate::poll),
        on_key: Some(crate::on_key),
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        ..AppSpec::new("Agenthail", size, crate::init, view)
    };
    let mut rt = rune::App::new(spec).init(move || s).headless_runtime(size, Env { system_dark: true, scale: 1.0 });
    settle(&mut rt);
    rt
}

fn click(rt: &mut Runtime<App>, x: f32) {
    let y = rt.presented("composer").expect("a message box is drawn").0;
    let y = y[1] + y[3] / 2.0;
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
}

fn letters(rt: &mut Runtime<App>, words: &str) {
    for c in words.chars() {
        rt.key(KeyEvent { key: Key::Text(c.to_string()), mods: Mods::default() });
        rt.frame(DT);
    }
}

fn said(rt: &Runtime<App>) -> (String, String) {
    (crate::shown_text(&rt.state, LEFT), crate::shown_text(&rt.state, RIGHT))
}

#[test]
fn words_typed_in_one_of_two_chats_stay_in_that_chat() {
    if !isolated("two_chats::words_typed_in_one_of_two_chats_stay_in_that_chat") {
        return;
    }
    let dir = Dir::new("two-chats");
    let mut rt = two_chats(&dir);
    click(&mut rt, 900.0);
    letters(&mut rt, "right");
    assert_eq!(said(&rt), (String::new(), "right".into()));
    click(&mut rt, 300.0);
    letters(&mut rt, "left");
    assert_eq!(said(&rt), ("left".into(), "right".into()));
}

#[test]
fn text_that_comes_back_late_goes_to_its_own_chat_and_leaves_the_cursor_alone() {
    if !isolated("two_chats::text_that_comes_back_late_goes_to_its_own_chat_and_leaves_the_cursor_alone") {
        return;
    }
    let dir = Dir::new("two-chats-late");
    let mut rt = two_chats(&dir);
    click(&mut rt, 300.0);
    letters(&mut rt, "mine");
    rt.update(|s, _| crate::put_in_composer(s, RIGHT, "came back"));
    settle(&mut rt);
    letters(&mut rt, "!");
    assert_eq!(said(&rt), ("mine!".into(), "came back".into()));
}

#[test]
fn one_chat_in_two_panes_shows_the_same_words_in_both() {
    if !isolated("two_chats::one_chat_in_two_panes_shows_the_same_words_in_both") {
        return;
    }
    let dir = Dir::new("two-chats-same");
    let mut rt = two_chats(&dir);
    rt.update(|s, _| {
        for pane in s.chats.iter_mut().filter(|p| p.id != chat_pane::FIRST) {
            pane.nav = agenthail_ui::nav::Nav::new(agenthail_ui::nav::Route::session(LEFT));
        }
    });
    settle(&mut rt);
    for (x, words) in [(900.0, "one"), (300.0, " two")] {
        click(&mut rt, x);
        letters(&mut rt, words);
        settle(&mut rt);
        let shown: Vec<&str> = rt.state.chats.iter().map(|p| p.composer.text.as_str()).collect();
        assert_eq!(shown[0], shown[1], "both boxes agree after typing {words:?}");
        assert!(shown[0].contains(words.trim()), "{shown:?}");
    }
}

#[test]
fn enter_sends_each_message_to_the_chat_it_was_typed_in() {
    if !isolated("two_chats::enter_sends_each_message_to_the_chat_it_was_typed_in") {
        return;
    }
    let dir = Dir::new("two-chats-send");
    let mut rt = two_chats(&dir);
    let (client, log) = super::steer_now::steering_daemon();
    rt.update(|s, _| {
        s.hosts.connected(client);
        s.fixtures = None;
    });
    for (x, words, to) in [(900.0, "for the right", RIGHT), (300.0, "for the left", LEFT)] {
        click(&mut rt, x);
        letters(&mut rt, words);
        rt.key(KeyEvent { key: Key::Enter, mods: Mods::default() });
        rt.frame(DT);
        let sent = super::steer_now::heard(&mut rt, &log, "send");
        assert_eq!((sent["sessionId"].as_str(), sent["message"].as_str()), (Some(to), Some(words)));
    }
}

/// A press and a key that reach the app before it draws again.
fn press_at(rt: &mut Runtime<App>, x: f32) {
    let y = rt.presented("composer").expect("a message box is drawn").0;
    let y = y[1] + y[3] / 2.0;
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
}

fn key(rt: &mut Runtime<App>, key: Key) {
    rt.key(KeyEvent { key, mods: Mods::default() });
}

fn boxes(rt: &Runtime<App>) -> Vec<String> {
    rt.state.chats.iter().map(|p| p.composer.text.clone()).collect()
}

fn both_on_the_left_chat(rt: &mut Runtime<App>) {
    rt.update(|s, _| {
        for pane in s.chats.iter_mut().filter(|p| p.id != chat_pane::FIRST) {
            pane.nav = agenthail_ui::nav::Nav::new(agenthail_ui::nav::Route::session(LEFT));
        }
    });
    settle(rt);
}

#[test]
fn leaving_one_copy_while_an_old_prompt_is_recalled_keeps_the_unsent_words() {
    if !isolated("two_chats::leaving_one_copy_while_an_old_prompt_is_recalled_keeps_the_unsent_words") {
        return;
    }
    let dir = Dir::new("two-chats-recall");
    let mut rt = two_chats(&dir);
    rt.update(|s, _| crate::ui::complete::delivered(s, LEFT, "an old prompt"));
    both_on_the_left_chat(&mut rt);
    click(&mut rt, 900.0);
    letters(&mut rt, "unsent");
    key(&mut rt, Key::Up);
    settle(&mut rt);
    assert_eq!(boxes(&rt), ["unsent", "an old prompt"]);
    rt.update(|s, _| {
        chat_pane::within(s, chat_pane::FIRST, |s| crate::over::nav::go(s, agenthail_ui::nav::Route::session(RIGHT)));
    });
    settle(&mut rt);
    assert_eq!(boxes(&rt), ["", "an old prompt"], "the other copy goes on browsing");
    click(&mut rt, 900.0);
    key(&mut rt, Key::Down);
    settle(&mut rt);
    assert_eq!(boxes(&rt), ["", "unsent"]);
    assert_eq!(rt.state.drafts.get(LEFT), "unsent");
}

#[test]
fn a_send_that_fails_late_comes_back_to_its_own_chat() {
    if !isolated("two_chats::a_send_that_fails_late_comes_back_to_its_own_chat") {
        return;
    }
    let dir = Dir::new("two-chats-fails");
    let mut rt = two_chats(&dir);
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new("http://127.0.0.1:1", "t"));
        s.fixtures = None;
    });
    click(&mut rt, 900.0);
    letters(&mut rt, "for the right");
    key(&mut rt, Key::Enter);
    press_at(&mut rt, 300.0);
    letters(&mut rt, "left");
    let started = std::time::Instant::now();
    while rt.state.unsent.list(RIGHT).is_empty() {
        assert!(started.elapsed() < WAIT, "the send never failed");
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
    }
    settle(&mut rt);
    letters(&mut rt, "!");
    assert_eq!(said(&rt).0, "left!");
    assert!(rt.state.unsent.list(LEFT).is_empty() && rt.state.unsent.list(RIGHT)[0].text == "for the right");
}

#[test]
fn a_chat_that_gets_a_new_id_keeps_what_was_just_typed() {
    if !isolated("two_chats::a_chat_that_gets_a_new_id_keeps_what_was_just_typed") {
        return;
    }
    let dir = Dir::new("recall-rekey");
    let mut rt = two_chats(&dir);
    rt.update(|s, _| crate::ui::complete::delivered(s, LEFT, "an old prompt"));
    both_on_the_left_chat(&mut rt);
    for x in [900.0, 300.0] {
        click(&mut rt, x);
        key(&mut rt, Key::Up);
        settle(&mut rt);
    }
    assert_eq!(boxes(&rt), ["an old prompt", "an old prompt"]);
    rt.update(|s, _| {
        s.chats.composer(chat_pane::FIRST).insert("!");
        assert!(crate::follow_rekeys(s, [(LEFT.to_string(), "a2".to_string())]));
    });
    let saved = rt.state.drafts.get("a2").to_string();
    assert_eq!(saved.matches('!').count(), 1, "{saved:?}");
    assert_eq!(boxes(&rt), [saved.clone(), saved]);
}

fn conversations(s: &App, cx: &mut Cx<App>) -> El {
    let k = cx.kit();
    let half = |pane: &ChatPane| chat_pane::draw(s, pane.id, || col().key(format!("half-{}", pane.id)).w(600.0).h_full().child(crate::ui::session::session_screen(s, &k)));
    row().w_full().h_full().children(s.chats.iter().map(half))
}

/// Two whole chats side by side, each with `count` messages.
fn two_conversations(dir: &Dir, count: usize) -> Runtime<App> {
    let mut rt = drawn(dir, vec![ready(LEFT), ready(RIGHT)], conversations);
    for id in [LEFT, RIGHT] {
        let said: Vec<_> = (0..count).map(|n| json!({"id": format!("{id}{n}"), "kind": "message", "role": if n % 2 == 0 { "user" } else { "assistant" }, "text": format!("{id} says {n}")})).collect();
        rt.update(|s, _| {
            let pane = s.panes.get_mut(id).expect("both chats are loaded");
            pane.transcript.prepend(serde_json::from_value(json!(said)).unwrap());
            pane.rebuild(&mut 0);
        });
    }
    settle(&mut rt);
    rt
}

fn press_middle(rt: &mut Runtime<App>, r: [f32; 4]) {
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_move(x, y);
    settle(rt);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

#[test]
fn pressing_edit_uses_the_chat_the_message_is_in() {
    if !isolated("two_chats::pressing_edit_uses_the_chat_the_message_is_in") {
        return;
    }
    let dir = Dir::new("two-chats-press-edit");
    let mut rt = two_conversations(&dir, 2);
    for (x, id) in [(900.0, LEFT), (300.0, RIGHT)] {
        let [_, y, _, h] = rt.presented("composer").unwrap().0;
        rt.pointer_move(x, y + h / 2.0);
        rt.pointer_down(x, y + h / 2.0);
        rt.pointer_up(x, y + h / 2.0);
        settle(&mut rt);
        let edit = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(&format!("edit-{id}0"))).expect("Edit is drawn").rect;
        press_middle(&mut rt, edit);
        assert_eq!(crate::unsent_text(&rt.state, id), format!("{id} says 0"));
    }
}

#[test]
fn a_chat_opens_in_the_pane_in_use_and_goes_back_there() {
    if !isolated("two_chats::a_chat_opens_in_the_pane_in_use_and_goes_back_there") {
        return;
    }
    let dir = Dir::new("two-chats-open");
    let mut rt = drawn(&dir, vec![ready(LEFT), ready(RIGHT), ready("c")], side_by_side);
    let chats = |rt: &Runtime<App>| rt.state.chats.iter().map(|p| p.composer_for.clone().unwrap_or_default()).collect::<Vec<_>>();
    click(&mut rt, 900.0);
    letters(&mut rt, "right");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("c")));
    settle(&mut rt);
    assert_eq!(chats(&rt), [LEFT, "c"]);
    letters(&mut rt, "new");
    assert_eq!((crate::unsent_text(&rt.state, "c"), said(&rt)), ("new".into(), (String::new(), "right".into())));
    rt.update(|s, _| assert!(crate::over::nav::back(s)));
    settle(&mut rt);
    assert_eq!(chats(&rt), [LEFT, RIGHT], "Back is the pane's own");
    click(&mut rt, 300.0);
    rt.update(|s, _| assert!(!crate::over::nav::can_forward(s), "the left pane has nowhere to go"));
}

#[test]
fn opening_a_chat_that_is_already_on_screen_goes_to_it() {
    if !isolated("two_chats::opening_a_chat_that_is_already_on_screen_goes_to_it") {
        return;
    }
    let dir = Dir::new("two-chats-there");
    let mut rt = two_chats(&dir);
    click(&mut rt, 300.0);
    letters(&mut rt, "left");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session(RIGHT)));
    settle(&mut rt);
    letters(&mut rt, "right");
    assert_eq!(boxes(&rt), ["left", "right"]);
    assert_eq!(rt.state.chats.iter().map(|p| p.nav.tabs().len()).collect::<Vec<_>>(), [1, 1]);
}

fn waiting(id: &str) -> Session {
    session(id, 0, json!({"capabilities": {"send": true, "attach": true, "respond": true}, "attention": {"kind": "request", "reason": "Run the migration"}, "waitingOn": {"kind": "approval", "id": "ask-1"}}))
}

#[test]
fn the_waiting_line_opens_the_question_beside_its_own_chat() {
    if !isolated("two_chats::the_waiting_line_opens_the_question_beside_its_own_chat") {
        return;
    }
    let dir = Dir::new("two-chats-line");
    let mut rt = drawn(&dir, vec![ready(LEFT), waiting(RIGHT)], conversations);
    let question: feed::catalog::OpenRequest = serde_json::from_value(json!({"id": "ask-1", "kind": "ask", "title": "Which one?", "questions": [{"question": "Which one?", "options": [{"id": "o0", "label": "This"}]}], "actions": [{"id": "o0", "title": "This"}]})).unwrap();
    rt.update(|s, _| {
        s.requests.insert(RIGHT.into(), vec![question]);
    });
    settle(&mut rt);
    let (x, y) = rt.find("composer").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    letters(&mut rt, "left");
    settle(&mut rt);
    let line = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("question-line")).expect("the waiting line is drawn").rect;
    assert!(line[0] > 600.0);
    press_middle(&mut rt, line);
    let chats: Vec<_> = rt.state.chats.iter().map(|p| p.composer_for.clone().unwrap()).collect();
    assert_eq!((chats, rt.state.selected()), (vec![LEFT.to_string(), RIGHT.to_string()], Some(RIGHT)));
    assert_eq!((said(&rt).0.as_str(), rt.state.tab.as_str()), ("left", crate::ui::panel_decisions::DECISIONS));
}
