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
fn asking_for_the_message_box_after_clicking_right_keeps_the_cursor_right() {
    if !isolated("two_chats::asking_for_the_message_box_after_clicking_right_keeps_the_cursor_right") {
        return;
    }
    let dir = Dir::new("two-chats-focus");
    let mut rt = two_chats(&dir);
    click(&mut rt, 900.0);
    rt.update(|s, tx| {
        s.chat_mut().composer.focused = false;
        tx.blur();
    });
    settle(&mut rt);
    rt.paste_content(rune::ClipboardContent::new("pasted"));
    settle(&mut rt);
    letters(&mut rt, "!");
    assert_eq!(said(&rt), (String::new(), "pasted!".into()));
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

#[test]
fn sending_for_a_chat_takes_its_own_words_whichever_pane_is_active() {
    if !isolated("two_chats::sending_for_a_chat_takes_its_own_words_whichever_pane_is_active") {
        return;
    }
    let dir = Dir::new("two-chats-other");
    let mut rt = two_chats(&dir);
    let (client, log) = super::steer_now::steering_daemon();
    rt.update(|s, _| {
        s.hosts.connected(client);
        s.fixtures = None;
    });
    click(&mut rt, 900.0);
    letters(&mut rt, "for the right");
    click(&mut rt, 300.0);
    letters(&mut rt, "still writing");
    rt.update(|s, tx| crate::send_to(s, RIGHT, tx));
    let sent = super::steer_now::heard(&mut rt, &log, "send");
    assert_eq!((sent["sessionId"].as_str(), sent["message"].as_str()), (Some(RIGHT), Some("for the right")));
    assert_eq!(crate::shown_text(&rt.state, LEFT), "still writing", "the active pane keeps its words");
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
fn a_letter_typed_just_before_clicking_the_other_copy_is_kept_once() {
    if !isolated("two_chats::a_letter_typed_just_before_clicking_the_other_copy_is_kept_once") {
        return;
    }
    let dir = Dir::new("two-chats-handoff");
    let mut rt = two_chats(&dir);
    both_on_the_left_chat(&mut rt);
    click(&mut rt, 300.0);
    letters(&mut rt, "one");
    settle(&mut rt);
    key(&mut rt, Key::Text("!".into()));
    press_at(&mut rt, 900.0);
    settle(&mut rt);
    assert_eq!(boxes(&rt), ["one!", "one!"]);
    assert_eq!(rt.state.drafts.get(LEFT), "one!");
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
fn edit_puts_a_message_back_in_the_pane_it_was_pressed_in() {
    if !isolated("two_chats::edit_puts_a_message_back_in_the_pane_it_was_pressed_in") {
        return;
    }
    let dir = Dir::new("two-chats-edit");
    let mut rt = two_chats(&dir);
    click(&mut rt, 900.0);
    letters(&mut rt, "right");
    rt.update(|s, tx| crate::history::edit(chat_pane::FIRST, "from the left".into())(s, tx));
    settle(&mut rt);
    assert_eq!(said(&rt), ("from the left".into(), "right".into()));
}

#[test]
fn a_queued_message_handed_back_leaves_the_cursor_in_the_other_panes_search() {
    if !isolated("two_chats::a_queued_message_handed_back_leaves_the_cursor_in_the_other_panes_search") {
        return;
    }
    let dir = Dir::new("two-chats-search");
    let mut rt = two_chats(&dir);
    rt.update(|s, _| {
        chat_pane::within(s, chat_pane::FIRST, |s| crate::ui::complete::open_search(s, LEFT));
    });
    settle(&mut rt);
    click(&mut rt, 900.0);
    let (x, y) = rt.find("prompt-search").expect("the search is drawn");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
    send(&rt, Bg::QueueDone(RIGHT.into(), ("local".into(), 7), feed::queue::Done::TakenBack("taken back".into())));
    settle(&mut rt);
    letters(&mut rt, "find");
    assert_eq!(said(&rt), (String::new(), "taken back".into()));
    let left = rt.state.chats.get(chat_pane::FIRST).unwrap();
    assert_eq!(left.popup.search.as_ref().map(|q| q.query.text.as_str()), Some("find"));
}

#[test]
fn letters_typed_in_both_copies_before_a_redraw_are_all_kept() {
    if !isolated("two_chats::letters_typed_in_both_copies_before_a_redraw_are_all_kept") {
        return;
    }
    let dir = Dir::new("two-chats-both");
    let mut rt = two_chats(&dir);
    both_on_the_left_chat(&mut rt);
    click(&mut rt, 300.0);
    key(&mut rt, Key::Text("x".into()));
    press_at(&mut rt, 900.0);
    key(&mut rt, Key::Text("y".into()));
    settle(&mut rt);
    let shown = boxes(&rt);
    assert_eq!(shown[0], shown[1]);
    assert!(shown[0].len() == 2 && shown[0].contains('x') && shown[0].contains('y'), "{shown:?}");
}

#[test]
fn the_same_letter_typed_again_right_after_sending_it_stays() {
    if !isolated("two_chats::the_same_letter_typed_again_right_after_sending_it_stays") {
        return;
    }
    let dir = Dir::new("two-chats-again");
    let ready = session(LEFT, 0, json!({"capabilities": {"send": true, "attach": true}}));
    let mut rt = runtime(app(vec![ready], &dir), (1440.0, 900.0));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session(LEFT)));
    settle(&mut rt);
    let (client, log) = super::steer_now::steering_daemon();
    rt.update(|s, _| {
        s.hosts.connected(client);
        s.fixtures = None;
    });
    letters(&mut rt, "x");
    settle(&mut rt);
    key(&mut rt, Key::Enter);
    key(&mut rt, Key::Text("x".into()));
    let sent = super::steer_now::heard(&mut rt, &log, "send");
    assert_eq!(sent["message"].as_str(), Some("x"));
    settle(&mut rt);
    assert_eq!((boxes(&rt), rt.state.drafts.get(LEFT)), (vec!["x".to_string()], "x"));
}

#[test]
fn a_message_handed_back_during_recall_keeps_the_unsent_words_too() {
    if !isolated("two_chats::a_message_handed_back_during_recall_keeps_the_unsent_words_too") {
        return;
    }
    for elsewhere in [false, true] {
        let dir = Dir::new("two-chats-recall-back");
        let mut rt = two_chats(&dir);
        rt.update(|s, _| crate::ui::complete::delivered(s, LEFT, "an old prompt"));
        click(&mut rt, 300.0);
        letters(&mut rt, "unsent");
        key(&mut rt, Key::Up);
        settle(&mut rt);
        assert_eq!(said(&rt).0, "an old prompt");
        if elsewhere {
            rt.update(|s, _| {
                crate::ui::window::open(s, LEFT);
                chat_pane::within(s, chat_pane::FIRST, |s| crate::over::nav::go(s, agenthail_ui::nav::Route::session(RIGHT)));
            });
            settle(&mut rt);
        }
        send(&rt, Bg::QueueDone(LEFT.into(), ("local".into(), 7), feed::queue::Done::TakenBack("taken back".into())));
        settle(&mut rt);
        let saved = crate::over::layout::encode(&rt.state);
        for words in ["unsent", "taken back"] {
            assert!(crate::unsent_text(&rt.state, LEFT).contains(words), "elsewhere {elsewhere}: {words}");
            assert!(saved.contains(words), "elsewhere {elsewhere}: {words} is saved");
        }
    }
}

#[test]
fn a_pasted_text_removed_in_one_copy_does_not_open_in_the_other() {
    if !isolated("two_chats::a_pasted_text_removed_in_one_copy_does_not_open_in_the_other") {
        return;
    }
    let dir = Dir::new("two-chats-pill");
    let mut rt = two_chats(&dir);
    both_on_the_left_chat(&mut rt);
    click(&mut rt, 300.0);
    rt.paste_content(rune::ClipboardContent::new("line\n".repeat(20)));
    settle(&mut rt);
    assert_eq!(rt.state.chats.iter().map(|p| p.composer.pills().count()).collect::<Vec<_>>(), [1, 1]);
    let marker = rt.state.chat().composer.pills().next().unwrap().1.to_string();
    let press_the_pill = |rt: &mut Runtime<App>| {
        let [x, y, _, _] = rt.presented("composer@1").expect("the right box is drawn").0;
        rt.pointer_move(x + 20.0, y + 10.0);
        rt.pointer_down(x + 20.0, y + 10.0);
        rt.pointer_up(x + 20.0, y + 10.0);
    };
    press_the_pill(&mut rt);
    settle(&mut rt);
    let open = |rt: &Runtime<App>| rt.state.chats.iter().map(|p| p.paste.is_some()).collect::<Vec<_>>();
    assert_eq!(open(&rt), [false, true], "the pill opens in the pane it was pressed in");
    key(&mut rt, Key::Escape);
    settle(&mut rt);
    assert_eq!(open(&rt), [false, false]);
    click(&mut rt, 500.0);
    key(&mut rt, Key::Backspace);
    press_the_pill(&mut rt);
    settle(&mut rt);
    rt.update(|s, tx| assert!(!crate::ui::paste::open(s, &marker, tx), "a pill that's gone opens nothing"));
    assert!(rt.state.chats.iter().all(|p| p.composer.pills().count() == 0 && p.paste.is_none()));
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

/// One chat with unsent words, showing an older prompt in their place.
fn recalling(dir: &Dir, prompt: &str, unsent: &str) -> Runtime<App> {
    let mut rt = two_chats(dir);
    let prompt = prompt.to_string();
    rt.update(move |s, _| crate::ui::complete::delivered(s, LEFT, &prompt));
    click(&mut rt, 300.0);
    letters(&mut rt, unsent);
    key(&mut rt, Key::Up);
    settle(&mut rt);
    rt
}

#[test]
fn an_older_prompt_on_show_is_never_the_saved_draft() {
    if !isolated("two_chats::an_older_prompt_on_show_is_never_the_saved_draft") {
        return;
    }
    let dir = Dir::new("recall-saved");
    let mut rt = recalling(&dir, "an old prompt", "unsent");
    assert_eq!((boxes(&rt)[0].as_str(), rt.state.drafts.get(LEFT)), ("an old prompt", "unsent"));
    letters(&mut rt, "!");
    settle(&mut rt);
    assert_eq!(rt.state.drafts.get(LEFT), boxes(&rt)[0], "changing it makes it the draft");
    assert!(boxes(&rt)[0].contains('!') && boxes(&rt)[0].contains("old prompt"));
}

#[test]
fn a_goal_set_late_leaves_the_unsent_words_under_a_recalled_command() {
    if !isolated("two_chats::a_goal_set_late_leaves_the_unsent_words_under_a_recalled_command") {
        return;
    }
    let dir = Dir::new("recall-goal");
    let mut rt = recalling(&dir, "/goal plan", "unsent");
    assert_eq!(boxes(&rt)[0], "/goal plan");
    let window = rt.state.windows.current();
    let done = crate::ui::complete::Done::Goal(LEFT.into(), "/goal plan".into(), "plan".into(), "k".into(), window, None, Ok(feed::composer::Delivered::Sent));
    send(&rt, Bg::Complete(done));
    settle(&mut rt);
    assert_eq!((boxes(&rt)[0].as_str(), rt.state.drafts.get(LEFT)), ("unsent", "unsent"));
}

#[test]
fn recall_in_one_copy_leaves_the_other_showing_the_unsent_words() {
    if !isolated("two_chats::recall_in_one_copy_leaves_the_other_showing_the_unsent_words") {
        return;
    }
    let dir = Dir::new("recall-copies");
    let mut rt = two_chats(&dir);
    rt.update(|s, _| crate::ui::complete::delivered(s, LEFT, "an old prompt"));
    both_on_the_left_chat(&mut rt);
    click(&mut rt, 300.0);
    letters(&mut rt, "unsent");
    key(&mut rt, Key::Up);
    settle(&mut rt);
    assert_eq!(boxes(&rt), ["an old prompt", "unsent"]);
    click(&mut rt, 900.0);
    letters(&mut rt, "!");
    settle(&mut rt);
    let words = rt.state.drafts.get(LEFT).to_string();
    assert!(words.contains("unsent") && words.contains('!'));
    assert_eq!(boxes(&rt), [words.clone(), words], "typing in one ends the look back in the other");
}

#[test]
fn words_for_a_new_lead_join_the_unsent_words_not_the_recalled_prompt() {
    if !isolated("two_chats::words_for_a_new_lead_join_the_unsent_words_not_the_recalled_prompt") {
        return;
    }
    let dir = Dir::new("recall-lead");
    let mut rt = recalling(&dir, "an old prompt", "unsent");
    rt.update(|s, _| {
        s.ov.projects.lead_drafts.insert("p1".into(), rune::TextEdit::new("for the lead"));
    });
    let ready = |id: &str| session(id, 0, json!({"capabilities": {"send": true, "attach": true}}));
    let mut raw = recorded(2, vec![ready(LEFT), ready(RIGHT)]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "a", "sessionId": LEFT, "surface": "claude"}])).unwrap();
    send(&rt, Bg::Overview(Box::new(fetched(raw))));
    settle(&mut rt);
    assert!(rt.state.ov.projects.lead_drafts.is_empty(), "the words moved to the lead");
    let saved = rt.state.drafts.get(LEFT).to_string();
    assert!(saved.contains("unsent") && saved.contains("for the lead") && !saved.contains("old prompt"), "{saved:?}");
    assert_eq!(boxes(&rt)[0], saved);
}

#[test]
fn a_recalled_prompt_changed_and_changed_back_is_the_draft() {
    if !isolated("two_chats::a_recalled_prompt_changed_and_changed_back_is_the_draft") {
        return;
    }
    let dir = Dir::new("recall-edit-back");
    let mut rt = recalling(&dir, "an old prompt", "unsent");
    letters(&mut rt, "!");
    settle(&mut rt);
    key(&mut rt, Key::Backspace);
    settle(&mut rt);
    assert_eq!((boxes(&rt)[0].as_str(), rt.state.drafts.get(LEFT)), ("an old prompt", "an old prompt"));
}

#[test]
fn opening_the_pasted_text_of_a_recalled_prompt_does_not_make_it_the_draft() {
    if !isolated("two_chats::opening_the_pasted_text_of_a_recalled_prompt_does_not_make_it_the_draft") {
        return;
    }
    let dir = Dir::new("recall-pill");
    let marker = feed::paste::shared().add(&"line\n".repeat(20)).unwrap();
    let mut rt = recalling(&dir, &marker, "unsent");
    rt.update(|s, tx| assert!(crate::ui::paste::open(s, &marker, tx)));
    settle(&mut rt);
    assert!(rt.state.chat().paste.is_some());
    assert_eq!(rt.state.drafts.get(LEFT), "unsent");
    send(&rt, Bg::QueueDone(LEFT.into(), ("local".into(), 7), feed::queue::Done::TakenBack("taken back".into())));
    settle(&mut rt);
    assert_eq!((boxes(&rt)[0].as_str(), rt.state.drafts.get(LEFT)), ("taken back\n\nunsent", "taken back\n\nunsent"));
}

#[test]
fn each_copy_of_a_chat_keeps_its_own_place_in_the_history() {
    if !isolated("two_chats::each_copy_of_a_chat_keeps_its_own_place_in_the_history") {
        return;
    }
    let dir = Dir::new("recall-places");
    let mut rt = two_chats(&dir);
    for prompt in ["first", "second", "third"] {
        rt.update(|s, _| crate::ui::complete::delivered(s, LEFT, prompt));
    }
    both_on_the_left_chat(&mut rt);
    let press = |rt: &mut Runtime<App>, k: Key| {
        key(rt, k);
        settle(rt);
    };
    click(&mut rt, 300.0);
    letters(&mut rt, "unsent");
    press(&mut rt, Key::Up);
    press(&mut rt, Key::Up);
    assert_eq!(boxes(&rt), ["second", "unsent"]);
    click(&mut rt, 900.0);
    press(&mut rt, Key::Up);
    assert_eq!(boxes(&rt), ["second", "third"]);
    rt.update(|s, _| crate::ui::complete::delivered(s, LEFT, "sent meanwhile"));
    click(&mut rt, 300.0);
    press(&mut rt, Key::Down);
    assert_eq!(boxes(&rt), ["third", "third"], "the next newer from where this copy was");
    press(&mut rt, Key::Down);
    assert_eq!(boxes(&rt), ["unsent", "third"]);
}

fn files(rt: &Runtime<App>) -> Vec<String> {
    rt.state.attach.tray.chips(LEFT).iter().map(|c| c.name.clone()).collect()
}

fn attached(rt: &mut Runtime<App>, name: &str) {
    let upload = feed::attach::Upload { id: format!("up-{name}"), name: name.into(), ..Default::default() };
    rt.update(|s, _| s.attach.tray.restore(LEFT, &[upload]));
    settle(rt);
}

#[test]
fn putting_a_draft_aside_while_an_older_prompt_shows_keeps_its_files() {
    if !isolated("two_chats::putting_a_draft_aside_while_an_older_prompt_shows_keeps_its_files") {
        return;
    }
    let dir = Dir::new("recall-stash");
    let mut rt = recalling(&dir, "an old prompt", "unsent");
    attached(&mut rt, "mine.txt");
    let toggle = |rt: &mut Runtime<App>| {
        rt.key(KeyEvent { key: Key::Text("s".into()), mods: Mods { ctrl: true, ..Mods::default() } });
        settle(rt);
        (boxes(rt)[0].clone(), files(rt))
    };
    let mine = ("unsent".to_string(), vec!["mine.txt".to_string()]);
    assert_eq!(toggle(&mut rt), (String::new(), vec![]));
    assert_eq!(toggle(&mut rt), mine);
    toggle(&mut rt);
    letters(&mut rt, "second");
    attached(&mut rt, "other.txt");
    let second = ("second".to_string(), vec!["other.txt".to_string()]);
    key(&mut rt, Key::Up);
    settle(&mut rt);
    assert_eq!(boxes(&rt)[0], "an old prompt");
    assert_eq!([toggle(&mut rt), toggle(&mut rt)], [mine, second], "each draft keeps its own files");
}

#[test]
fn a_steer_that_is_refused_leaves_the_unsent_words_under_the_older_prompt() {
    if !isolated("two_chats::a_steer_that_is_refused_leaves_the_unsent_words_under_the_older_prompt") {
        return;
    }
    let dir = Dir::new("recall-steer");
    let mut rt = recalling(&dir, "an old prompt", "unsent");
    let (client, log) = super::steer_now::steering_daemon();
    rt.update(|s, _| {
        s.hosts.connected(client);
        s.fixtures = None;
        s.sessions = std::sync::Arc::new(vec![super::steer_now::working(LEFT, true), super::steer_now::working(RIGHT, true)]);
        s.attach.tray.add_failed(LEFT, "bad.txt", "too big".into());
    });
    settle(&mut rt);
    rt.key(KeyEvent { key: Key::Enter, mods: Mods { ctrl: true, ..Mods::default() } });
    settle(&mut rt);
    assert!(rt.state.status_line.get(LEFT).is_some_and(|l| l.contains("bad.txt")), "{:?}", rt.state.status_line.get(LEFT));
    assert_eq!((boxes(&rt)[0].as_str(), rt.state.drafts.get(LEFT)), ("an old prompt", "unsent"));
    key(&mut rt, Key::Down);
    settle(&mut rt);
    assert_eq!(boxes(&rt)[0], "unsent");
    assert!(!log.try_iter().any(|sent| sent["action"] == "send"));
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

#[test]
fn send_as_new_acts_on_the_pane_it_was_pressed_in() {
    if !isolated("two_chats::send_as_new_acts_on_the_pane_it_was_pressed_in") {
        return;
    }
    let dir = Dir::new("two-chats-resend");
    let mut rt = recalling(&dir, "an old prompt", "older");
    both_on_the_left_chat(&mut rt);
    let (client, _log) = super::steer_now::steering_daemon();
    rt.update(|s, _| {
        s.hosts.connected(client);
        s.fixtures = None;
        let made = |text: &str, unknown: bool, order: i64| feed::composer::Unsent::from_json(LEFT, &json!({"text": text, "key": text, "maybeDelivered": unknown, "outcomeUnknown": unknown, "error": "no", "order": order})).unwrap();
        s.unsent.add(LEFT, made("older", true, 1));
        s.unsent.add(LEFT, made("newer", false, 2));
    });
    settle(&mut rt);
    assert_eq!(boxes(&rt), ["an old prompt", "older"]);
    let places: Vec<(f32, f32)> = rt.elements().into_iter().filter(|e| e.key.as_deref() == Some("send-new")).map(|e| (e.rect[0] + e.rect[2] / 2.0, e.rect[1] + e.rect[3] / 2.0)).collect();
    assert_eq!(places.len(), 1, "only the pane showing the older message offers it");
    let (x, y) = places[0];
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(crate::confirm_question(&rt.state, LEFT).as_deref(), Some("The message in the box may already have arrived. Send it again?"));
}

#[test]
fn a_retry_with_another_file_attached_leaves_the_older_prompt_and_the_file() {
    if !isolated("two_chats::a_retry_with_another_file_attached_leaves_the_older_prompt_and_the_file") {
        return;
    }
    let dir = Dir::new("recall-retry");
    let mut rt = recalling(&dir, "an old prompt", "unsent");
    attached(&mut rt, "new.txt");
    let (client, log) = super::steer_now::steering_daemon();
    rt.update(|s, tx| {
        s.hosts.connected(client);
        s.fixtures = None;
        s.unsent.add(LEFT, feed::composer::Unsent::from_json(LEFT, &json!({"text": "an old prompt", "key": "k", "maybeDelivered": false, "error": "no", "order": 1})).unwrap());
        crate::retry(s, LEFT, tx);
    });
    let sent = super::steer_now::heard(&mut rt, &log, "send");
    assert_eq!(sent["message"].as_str(), Some("an old prompt"));
    settle(&mut rt);
    assert_eq!((boxes(&rt)[0].as_str(), rt.state.drafts.get(LEFT), files(&rt)), ("an old prompt", "unsent", vec!["new.txt".to_string()]));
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

fn place(rt: &Runtime<App>, words: &str, right: bool) -> Option<[f32; 4]> {
    rt.elements().into_iter().filter(|e| !e.exiting && e.text.as_deref() == Some(words)).map(|e| e.rect).find(|r| (r[0] > 600.0) == right)
}

/// Lets time pass. Unlike `settle`, this leaves a list that was scrolled up where it is.
fn frames(rt: &mut Runtime<App>) {
    for _ in 0..60 {
        rt.frame(DT);
    }
}

fn jumps(rt: &Runtime<App>) -> Vec<[f32; 4]> {
    rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref() == Some("jump-to-latest")).map(|e| e.rect).collect()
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
fn each_conversation_scrolls_and_jumps_to_latest_on_its_own() {
    if !isolated("two_chats::each_conversation_scrolls_and_jumps_to_latest_on_its_own") {
        return;
    }
    for same in [false, true] {
        let dir = Dir::new("two-chats-scroll");
        let mut rt = two_conversations(&dir, 80);
        if same {
            both_on_the_left_chat(&mut rt);
        }
        let right = if same { LEFT } else { RIGHT };
        let (left_last, right_last) = (format!("{LEFT} says 79"), format!("{right} says 79"));
        assert!(place(&rt, &left_last, false).is_some() && place(&rt, &right_last, true).is_some(), "same {same}: both start at the latest message");
        assert!(jumps(&rt).is_empty());
        rt.pointer_move(900.0, 200.0);
        for _ in 0..10 {
            rt.wheel(900.0, 200.0, 120.0);
            rt.frame(DT);
        }
        frames(&mut rt);
        assert!(place(&rt, &right_last, true).is_none_or(|r| r[1] > 700.0) && place(&rt, &left_last, false).is_some(), "same {same}: only the right one scrolls");
        let offered = jumps(&rt);
        assert!(offered.len() == 1 && offered[0][0] > 600.0, "same {same}: {offered:?}");
        let [x, y, w, h] = offered[0];
        rt.pointer_move(x + w / 2.0, y + h / 2.0);
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        frames(&mut rt);
        assert!(place(&rt, &right_last, true).is_some() && jumps(&rt).is_empty(), "same {same}");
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
fn answering_in_ones_own_words_keeps_the_cursor_when_the_other_chat_hears_back() {
    if !isolated("two_chats::answering_in_ones_own_words_keeps_the_cursor_when_the_other_chat_hears_back") {
        return;
    }
    let dir = Dir::new("two-chats-answer");
    let mut rt = drawn(&dir, vec![ready(LEFT), waiting(RIGHT)], conversations);
    let approval: feed::catalog::OpenRequest = serde_json::from_value(json!({"id": "ask-1", "kind": "approval", "tool": "Bash", "title": "Run the migration", "actions": [{"id": "allow", "title": "Allow"}, {"id": "reply", "title": "Reply…"}]})).unwrap();
    rt.update(|s, _| {
        s.requests.insert(RIGHT.into(), vec![approval]);
    });
    settle(&mut rt);
    let (x, y) = rt.find("composer").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    let reply = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("waiting-reply")).expect("Something else is offered").rect;
    press_middle(&mut rt, reply);
    send(&rt, Bg::QueueDone(LEFT.into(), ("local".into(), 7), feed::queue::Done::TakenBack("taken back".into())));
    settle(&mut rt);
    letters(&mut rt, "wait");
    assert_eq!(said(&rt), ("taken back".into(), String::new()));
    assert_eq!(rt.state.typed.get(&format!("{RIGHT}|ask-1|reply")).map(|t| t.text.as_str()), Some("wait"));
}

#[test]
fn a_dialog_moves_to_a_window_that_shows_its_chat_in_any_pane() {
    if !isolated("two_chats::a_dialog_moves_to_a_window_that_shows_its_chat_in_any_pane") {
        return;
    }
    use crate::ui::window::{self, Kind, MAIN};
    let dir = Dir::new("two-chats-dialog");
    let mut rt = two_chats(&dir);
    rt.update(|s, _| {
        let w = window::open(s, RIGHT);
        window::within(s, w, |s| s.limits.picking = Some((RIGHT.into(), "t".into())));
        window::give(s, Kind::LimitPick, w);
        chat_pane::activate(s, chat_pane::FIRST);
        window::close(s, w);
        assert_eq!(window::owner(s, Kind::LimitPick), Some(MAIN));
        assert!(s.limits.picking.is_some(), "it stays open");
    });
}

#[test]
fn escape_once_in_each_copy_clears_neither() {
    if !isolated("two_chats::escape_once_in_each_copy_clears_neither") {
        return;
    }
    let dir = Dir::new("two-chats-escape");
    let mut rt = two_chats(&dir);
    both_on_the_left_chat(&mut rt);
    click(&mut rt, 300.0);
    letters(&mut rt, "words");
    key(&mut rt, Key::Escape);
    rt.frame(DT);
    click(&mut rt, 900.0);
    key(&mut rt, Key::Escape);
    rt.frame(DT);
    assert_eq!(boxes(&rt), ["words", "words"]);
    key(&mut rt, Key::Escape);
    settle(&mut rt);
    assert_eq!(boxes(&rt), ["", ""], "twice in one still clears it");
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

#[test]
fn a_chat_that_opens_by_itself_leaves_the_cursor_where_it_is() {
    if !isolated("two_chats::a_chat_that_opens_by_itself_leaves_the_cursor_where_it_is") {
        return;
    }
    let dir = Dir::new("two-chats-late-open");
    let mut rt = drawn(&dir, vec![ready(LEFT), ready(RIGHT)], side_by_side);
    rt.update(|s, _| {
        let link = agenthail_ui::nav::Link::parse(&format!("{}://session/c", crate::link::SCHEME), crate::link::SCHEME).expect("a chat link");
        let now = s.clock;
        crate::over::nav::send(s, agenthail_ui::nav::Event::Link { link, now });
    });
    click(&mut rt, 900.0);
    letters(&mut rt, "ri");
    send(&rt, snapshot(2, vec![ready(LEFT), ready(RIGHT), ready("c")], None));
    settle(&mut rt);
    letters(&mut rt, "ght");
    let shown: Vec<_> = rt.state.chats.iter().map(|p| p.composer_for.clone().unwrap()).collect();
    assert_eq!(shown, ["c", RIGHT], "the chat opens on the left");
    assert_eq!((crate::unsent_text(&rt.state, "c"), said(&rt).1), (String::new(), "right".into()));
}

#[test]
fn next_waiting_reaches_the_card_in_the_copy_in_use() {
    if !isolated("two_chats::next_waiting_reaches_the_card_in_the_copy_in_use") {
        return;
    }
    let dir = Dir::new("two-chats-card");
    let mut rt = drawn(&dir, vec![waiting(LEFT), ready(RIGHT)], conversations);
    let approval: feed::catalog::OpenRequest = serde_json::from_value(json!({"id": "ask-1", "kind": "approval", "tool": "Bash", "title": "Run it", "actions": [{"id": "allow", "title": "Allow"}]})).unwrap();
    rt.update(|s, _| {
        s.requests.insert(LEFT.into(), vec![approval]);
    });
    both_on_the_left_chat(&mut rt);
    rt.update(|s, tx| {
        chat_pane::activate(s, 1);
        crate::ui::waiting::focus_answer(s, "ask-1", "waiting-card", tx);
    });
    settle(&mut rt);
    let focused: Vec<_> = rt.elements().into_iter().filter(|e| e.focused).map(|e| (e.key.unwrap_or_default(), e.rect[0] > 600.0)).collect();
    assert_eq!(focused, [("waiting-card@1".to_string(), true)]);
}

#[test]
fn a_role_menu_closes_with_the_window_it_hangs_in() {
    if !isolated("two_chats::a_role_menu_closes_with_the_window_it_hangs_in") {
        return;
    }
    use crate::ui::window::{self, Kind};
    let dir = Dir::new("two-chats-role");
    let mut rt = two_chats(&dir);
    let (client, _log) = super::steer_now::steering_daemon();
    rt.update(|s, _| {
        s.hosts.connected(client);
        s.fixtures = None;
        let w = window::open(s, RIGHT);
        window::within(s, w, |s| crate::ui::role::open_menu(s, RIGHT));
        window::give(s, Kind::RoleMenu, w);
        assert!(crate::ui::role::menu_open(s));
        window::close(s, w);
        assert!(!crate::ui::role::menu_open(s) && window::owner(s, Kind::RoleMenu).is_none());
    });
}

#[test]
fn a_chat_asked_for_in_settings_takes_the_cursor() {
    if !isolated("two_chats::a_chat_asked_for_in_settings_takes_the_cursor") {
        return;
    }
    let dir = Dir::new("two-chats-settings");
    let mut rt = two_chats(&dir);
    click(&mut rt, 900.0);
    letters(&mut rt, "right");
    crate::ui::delivery::ask(crate::ui::delivery::Asked::ShowChat(LEFT.into()));
    rt.update(|_, _| {});
    settle(&mut rt);
    letters(&mut rt, "left");
    assert_eq!(said(&rt), ("left".into(), "right".into()));
}

#[test]
fn a_notification_reply_that_fails_late_leaves_the_cursor_where_it_is() {
    if !isolated("two_chats::a_notification_reply_that_fails_late_leaves_the_cursor_where_it_is") {
        return;
    }
    let dir = Dir::new("two-chats-reply");
    let mut rt = two_chats(&dir);
    rt.update(|s, tx| {
        s.hosts.connected(feed::catalog::Client::new("http://127.0.0.1:1", "t"));
        s.fixtures = None;
        crate::notify::act(s, feed::notify::Route::Reply { session: LEFT.into(), text: "from the banner".into() }, std::time::Instant::now(), tx);
    });
    click(&mut rt, 900.0);
    letters(&mut rt, "ri");
    let started = std::time::Instant::now();
    while rt.state.unsent.list(LEFT).is_empty() {
        assert!(started.elapsed() < WAIT, "the reply never failed");
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
    }
    settle(&mut rt);
    letters(&mut rt, "ght");
    assert_eq!(said(&rt).1, "right");
    assert_eq!(rt.state.unsent.list(LEFT)[0].text, "from the banner");
}
