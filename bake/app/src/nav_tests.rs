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

fn board(rt: &Runtime<App>) -> bool {
    crate::over::layout::board_for(&rt.state, "p1")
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
    assert!(board(&rt), "a project with no lead opens on its board");
    rt.update(|s, _| crate::over::nav::set_board(s, "p1", true));
    assert_eq!(rt.state.ov.history.places().len(), 3, "picking the view already shown adds nothing");
    rt.update(|s, _| crate::over::nav::set_board(s, "p1", false));
    settle(&mut rt);
    rt.update(|s, _| crate::over::go(s, Screen::Sessions));
    settle(&mut rt);
    assert_eq!(rt.state.ov.history.places(), [Place::Now, Place::Session("a".into()), Place::Project("p1".into(), true), Place::Project("p1".into(), false), Place::Sessions]);
    assert_eq!(arrows(&rt), (true, false));

    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Place::Project("p1".into(), false)), "Back shows the lead chat again");
    assert!(!board(&rt));
    rt.key(cmd('['));
    settle(&mut rt);
    assert_eq!(here(&rt), Some(Place::Project("p1".into(), true)), "⌘[ goes back to the board");
    assert!(board(&rt));
    mouse(&mut rt, PointerButton::Back);
    assert_eq!(here(&rt), Some(Place::Session("a".into())), "the mouse's back button goes back");
    assert_eq!(arrows(&rt), (true, true));

    rt.key(cmd(']'));
    settle(&mut rt);
    assert_eq!(here(&rt), Some(Place::Project("p1".into(), true)), "⌘] goes forward, even from the composer");
    mouse(&mut rt, PointerButton::Forward);
    assert_eq!(here(&rt), Some(Place::Project("p1".into(), false)));
    assert!(!board(&rt));
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Place::Project("p1".into(), true)));

    rt.update(|s, _| crate::over::open_session(s, "b"));
    settle(&mut rt);
    assert_eq!(arrows(&rt), (true, false), "a fresh move clears forward");
    press(&mut rt, "nav-forward");
    assert_eq!(here(&rt), Some(Place::Session("b".into())), "a disabled Forward does nothing");
    assert_eq!(rt.state.ov.history.places(), [Place::Now, Place::Session("a".into()), Place::Project("p1".into(), true), Place::Session("b".into())]);
    rt.key(cmd('['));
    settle(&mut rt);
    assert_eq!(here(&rt), Some(Place::Project("p1".into(), true)));
}

#[test]
fn back_from_a_first_new_session_returns_to_now() {
    if !isolated("nav::back_from_a_first_new_session_returns_to_now") {
        return;
    }
    let dir = Dir::new("nav-first-new-session");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    assert!(rt.state.ov.history.places().is_empty() && rt.state.screen == Screen::Now);
    rt.update(|s, _| crate::over::go(s, Screen::NewSession));
    settle(&mut rt);
    assert_eq!(arrows(&rt), (true, false), "the new-session page goes back to where it was opened");
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Place::Now));
    rt.update(|s, _| crate::over::go(s, Screen::NewSession));
    settle(&mut rt);
    rt.update(|s, _| crate::select(s, "a"));
    settle(&mut rt);
    assert_eq!(rt.state.ov.history.places(), [Place::Now, Place::Session("a".into())], "the session started from it follows Now");
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Place::Now));
}

#[test]
fn a_new_session_page_clears_forward() {
    if !isolated("nav::a_new_session_page_clears_forward") {
        return;
    }
    let dir = Dir::new("nav-new-clears");
    let mut rt = runtime(app(sessions(&["a", "b"]), &dir), (1440.0, 900.0));
    rt.update(|s, _| crate::over::open_session(s, "a"));
    rt.update(|s, _| crate::over::open_session(s, "b"));
    settle(&mut rt);
    press(&mut rt, "nav-back");
    assert_eq!(arrows(&rt), (true, true));
    rt.update(|s, _| crate::over::go(s, Screen::NewSession));
    settle(&mut rt);
    assert_eq!(arrows(&rt), (true, false), "opening New Session is a fresh move");
    press(&mut rt, "nav-back");
    assert_eq!((here(&rt), arrows(&rt).1), (Some(Place::Session("a".into())), false));
}

#[test]
fn opening_a_work_list_from_the_lead_chat_keeps_the_chat_behind_it() {
    if !isolated("nav::opening_a_work_list_from_the_lead_chat_keeps_the_chat_behind_it") {
        return;
    }
    let dir = Dir::new("nav-ready");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    rt.update(|s, _| {
        s.ov.boards.insert("p1".into(), false);
        s.screen = Screen::Project("p1".into());
    });
    settle(&mut rt);
    assert!(rt.state.ov.history.places().is_empty());
    rt.update(|s, _| {
        crate::over::nav::set_board(s, "p1", true);
        crate::over::go(s, Screen::Project("p1".into()));
    });
    settle(&mut rt);
    assert_eq!(rt.state.ov.history.places(), [Place::Project("p1".into(), false), Place::Project("p1".into(), true)]);
    press(&mut rt, "nav-back");
    assert!(!board(&rt), "Back restores the lead chat");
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

#[test]
fn back_returns_to_the_project_view_shown_when_you_left_even_if_it_changed_in_place() {
    if !isolated("nav::back_returns_to_the_project_view_shown_when_you_left_even_if_it_changed_in_place") {
        return;
    }
    let dir = Dir::new("nav-view-changed");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    for leave_to in [Screen::Sessions, Screen::NewSession] {
        rt.update(|s, _| crate::over::go(s, Screen::Now));
        rt.update(|s, _| {
            s.ov.boards.remove("p1");
            crate::over::go(s, Screen::Project("p1".into()));
        });
        settle(&mut rt);
        assert!(board(&rt));
        rt.update(|s, _| {
            s.ov.boards.insert("p1".into(), false);
        });
        settle(&mut rt);
        rt.update(|s, _| crate::over::go(s, leave_to.clone()));
        settle(&mut rt);
        press(&mut rt, "nav-back");
        assert_eq!(here(&rt), Some(Place::Project("p1".into(), false)), "back from {:?} shows the lead chat that was on screen", leave_to == Screen::Sessions);
        assert!(!board(&rt));
    }
}

#[test]
fn back_steps_over_a_project_that_is_gone_and_keeps_forward() {
    if !isolated("nav::back_steps_over_a_project_that_is_gone_and_keeps_forward") {
        return;
    }
    let dir = Dir::new("nav-project-gone");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    rt.update(|s, _| crate::over::go(s, Screen::Now));
    rt.update(|s, _| crate::over::open_session(s, "a"));
    rt.update(|s, _| crate::over::go(s, Screen::Project("gone".into())));
    settle(&mut rt);
    assert_eq!(here(&rt), Some(Place::Now), "a project that isn't there sends you to Now");
    assert_eq!(rt.state.ov.history.places(), [Place::Now, Place::Session("a".into()), Place::Now], "the redirect takes the missing project's place");
    rt.update(|s, _| crate::over::go(s, Screen::Sessions));
    rt.update(|s, _| crate::over::go(s, Screen::Project("p1".into())));
    settle(&mut rt);
    rt.update(|s, _| {
        crate::over::go(s, Screen::Sessions);
        s.ov.history.map(|p| match p {
            Place::Project(key, board) if key == "p1" => Some(Place::Project("archived".into(), *board)),
            _ => None,
        });
    });
    settle(&mut rt);
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Place::Sessions), "Back skips the archived project");
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Place::Now));
    assert!(nav::can_forward(&rt.state));
    press(&mut rt, "nav-forward");
    press(&mut rt, "nav-forward");
    assert_eq!(here(&rt), Some(Place::Sessions), "Forward skips it too, and the later page is still there");
}

#[test]
fn a_work_page_still_loading_keeps_the_arrows() {
    if !isolated("nav::a_work_page_still_loading_keeps_the_arrows") {
        return;
    }
    let dir = Dir::new("nav-work-loading");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    rt.update(|s, _| crate::over::go(s, Screen::Now));
    rt.update(|s, _| crate::over::go(s, Screen::Work(crate::over::WorkKey::new("project:p1", "p1-W404"))));
    settle(&mut rt);
    assert!(rt.find("nav-back").is_some() && rt.find("sidebar-toggle").is_some(), "the page not read yet keeps the toolbar");
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Place::Now));
}
