use rune::{Key, KeyEvent, Mods, PointerButton};

use super::*;
use crate::over::nav::{self, Place};

fn settle(rt: &mut Runtime<App>) {
    for _ in 0..3 {
        rt.frame(DT);
    }
}

fn press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn mouse(rt: &mut Runtime<App>, button: PointerButton) {
    let (x, y) = rt.find("main-pane").expect("the main pane is on screen");
    rt.button_down(x, y, button);
    settle(rt);
}

fn cmd(c: char) -> KeyEvent {
    KeyEvent { key: Key::Command(c), mods: Mods { cmd: true, ..Mods::default() } }
}

fn here(rt: &Runtime<App>) -> Option<Place> {
    nav::here(&rt.state)
}

fn arrows(rt: &Runtime<App>) -> (bool, bool) {
    (nav::can_back(&rt.state), nav::can_forward(&rt.state))
}

#[test]
fn back_and_forward_walk_every_place_and_a_fresh_move_clears_forward() {
    if !isolated("nav::back_and_forward_walk_every_place_and_a_fresh_move_clears_forward") {
        return;
    }
    let dir = Dir::new("nav-walk");
    let mut rt = runtime(app(sessions(&["a", "b"]), &dir), (1440.0, 900.0));
    rt.update(|s, _| crate::over::go(s, Screen::Now));
    settle(&mut rt);
    assert_eq!(arrows(&rt), (false, false), "nothing to go back or forward to yet");
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Place::Now), "a disabled Back does nothing");

    rt.update(|s, _| crate::over::open_session(s, "a"));
    settle(&mut rt);
    rt.update(|s, _| crate::over::go(s, Screen::Project("p1".into())));
    settle(&mut rt);
    rt.update(|s, _| crate::over::nav::set_board(s, "p1", true));
    settle(&mut rt);
    rt.update(|s, _| crate::over::go(s, Screen::Sessions));
    settle(&mut rt);
    assert_eq!(rt.state.ov.history.places(), [Place::Now, Place::Session("a".into()), Place::Project("p1".into(), None), Place::Project("p1".into(), Some(true)), Place::Sessions]);
    assert_eq!(arrows(&rt), (true, false));

    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Place::Project("p1".into(), Some(true))), "Back shows the board again");
    rt.key(cmd('['));
    settle(&mut rt);
    assert_eq!(here(&rt), Some(Place::Project("p1".into(), None)), "⌘[ goes back to the lead chat");
    mouse(&mut rt, PointerButton::Back);
    assert_eq!(here(&rt), Some(Place::Session("a".into())), "the mouse's back button goes back");
    assert_eq!(arrows(&rt), (true, true));

    rt.key(cmd(']'));
    settle(&mut rt);
    assert_eq!(here(&rt), Some(Place::Project("p1".into(), None)), "⌘] goes forward, even from the composer");
    mouse(&mut rt, PointerButton::Forward);
    assert_eq!(here(&rt), Some(Place::Project("p1".into(), Some(true))));
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Place::Project("p1".into(), None)));

    rt.update(|s, _| crate::over::open_session(s, "b"));
    settle(&mut rt);
    assert_eq!(arrows(&rt), (true, false), "a fresh move clears forward");
    press(&mut rt, "nav-forward");
    assert_eq!(here(&rt), Some(Place::Session("b".into())), "a disabled Forward does nothing");
    assert_eq!(rt.state.ov.history.places(), [Place::Now, Place::Session("a".into()), Place::Project("p1".into(), None), Place::Session("b".into())]);
    rt.key(cmd('['));
    settle(&mut rt);
    assert_eq!(here(&rt), Some(Place::Project("p1".into(), None)));
}

#[test]
fn back_from_a_new_session_returns_to_where_you_were() {
    if !isolated("nav::back_from_a_new_session_returns_to_where_you_were") {
        return;
    }
    let dir = Dir::new("nav-new-session");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    rt.update(|s, _| crate::over::go(s, Screen::Now));
    rt.update(|s, _| crate::over::open_session(s, "a"));
    rt.update(|s, _| crate::over::go(s, Screen::NewSession));
    settle(&mut rt);
    assert_eq!(arrows(&rt), (true, false));
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Place::Session("a".into())), "the new-session page isn't kept, so Back leaves it for the session");
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Place::Now));
}
