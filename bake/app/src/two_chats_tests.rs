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
            let id = s.selected().unwrap();
            col().key(format!("half-{}", pane.id)).w(600.0).child(crate::ui::session::composer(s, crate::session(s, id).unwrap(), &k))
        })
    };
    row().w_full().h_full().children(s.chats.iter().map(half)).on_paste_content(crate::ui::paste::unfocused)
}

fn two_chats(dir: &Dir) -> Runtime<App> {
    let ready = |id: &str| session(id, 0, json!({"capabilities": {"send": true, "attach": true}}));
    let mut s = app(vec![ready(LEFT), ready(RIGHT)], dir);
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session(LEFT));
    chat_pane::open(&mut s, RIGHT);
    crate::shell::keep::forget();
    let size = (1200.0, 700.0);
    let spec = AppSpec::<App> {
        poll: Some(crate::poll),
        on_key: Some(crate::on_key),
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        ..AppSpec::new("Agenthail", size, crate::init, side_by_side)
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
            pane.chat = Some(LEFT.into());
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
