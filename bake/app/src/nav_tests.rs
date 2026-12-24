use agenthail_ui::nav::{Event, ProjectView, Route, State};
use rune::{Key, KeyEvent, Mods, PointerButton};

use super::*;
use crate::over::nav;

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

fn here(rt: &Runtime<App>) -> Option<Route> {
    rt.state.route().cloned()
}

fn arrows(rt: &Runtime<App>) -> (bool, bool) {
    (nav::can_back(&rt.state), nav::can_forward(&rt.state))
}

fn go(rt: &mut Runtime<App>, route: Route) {
    rt.update(move |s, _| nav::go(s, route));
    settle(rt);
}

fn decisions(key: &str) -> Route {
    Route::Project { key: key.into(), view: ProjectView::Decisions }
}

#[test]
fn back_and_forward_walk_every_page_and_a_fresh_move_clears_forward() {
    if !isolated("nav::back_and_forward_walk_every_page_and_a_fresh_move_clears_forward") {
        return;
    }
    let dir = Dir::new("nav-walk");
    let mut rt = runtime(app(sessions(&["a", "b"]), &dir), (1440.0, 900.0));
    assert_eq!(arrows(&rt), (false, false), "nothing to go back or forward to yet");
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Route::Home), "a disabled Back does nothing");

    go(&mut rt, Route::session("a"));
    go(&mut rt, Route::project("p1"));
    go(&mut rt, Route::project("p1"));
    assert_eq!(rt.state.chat().nav.state().back(), [Route::Home, Route::session("a")], "going to the page already shown adds nothing");
    go(&mut rt, crate::over::sessions::route());
    assert_eq!(arrows(&rt), (true, false));

    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Route::project("p1")));
    rt.key(cmd('['));
    settle(&mut rt);
    assert_eq!(here(&rt), Some(Route::session("a")), "⌘[ goes back");
    mouse(&mut rt, PointerButton::Back);
    assert_eq!(here(&rt), Some(Route::Home), "the mouse's back button goes back");
    assert_eq!(arrows(&rt), (false, true));

    rt.key(cmd(']'));
    settle(&mut rt);
    assert_eq!(here(&rt), Some(Route::session("a")), "⌘] goes forward, even from the composer");
    mouse(&mut rt, PointerButton::Forward);
    assert_eq!(here(&rt), Some(Route::project("p1")));

    go(&mut rt, Route::session("b"));
    assert_eq!(arrows(&rt), (true, false), "a fresh move clears forward");
    press(&mut rt, "nav-forward");
    assert_eq!(here(&rt), Some(Route::session("b")), "a disabled Forward does nothing");
    assert_eq!(rt.state.chat().nav.state().back(), [Route::Home, Route::session("a"), Route::project("p1")]);
}

#[test]
fn a_project_click_always_lands_on_the_overview() {
    if !isolated("nav::a_project_click_always_lands_on_the_overview") {
        return;
    }
    let dir = Dir::new("nav-project-click");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    go(&mut rt, decisions("p1"));
    go(&mut rt, Route::session("a"));
    press(&mut rt, "p-p1");
    assert_eq!(here(&rt), Some(Route::project("p1")), "the row opens the Overview, not the Decisions page last shown");
    go(&mut rt, decisions("p1"));
    press(&mut rt, "p-p1");
    assert_eq!(here(&rt), Some(Route::project("p1")), "even from the project's own Decisions page");
    assert!(rt.find("board").is_some(), "the Overview draws the board");
}

#[test]
fn back_after_a_new_session_starts_skips_the_form() {
    if !isolated("nav::back_after_a_new_session_starts_skips_the_form") {
        return;
    }
    let dir = Dir::new("nav-new-session");
    let mut rt = runtime(app(sessions(&["a", "b"]), &dir), (1440.0, 900.0));
    go(&mut rt, Route::session("a"));
    go(&mut rt, Route::NewSession { project: None });
    assert_eq!(arrows(&rt), (true, false));
    assert!(rt.state.new_session.is_some(), "arriving at New Chat opens the form");
    rt.update(|s, _| nav::send(s, Event::Replace(Route::session("b"))));
    settle(&mut rt);
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Route::session("a")), "the started session took the form's place");
}

#[test]
fn back_steps_over_a_project_that_is_gone_and_keeps_forward() {
    if !isolated("nav::back_steps_over_a_project_that_is_gone_and_keeps_forward") {
        return;
    }
    let dir = Dir::new("nav-project-gone");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    go(&mut rt, Route::session("a"));
    go(&mut rt, Route::project("gone"));
    assert!(matches!(rt.state.chat().nav.state(), State::Gone { .. }), "a project that isn't listed shows as gone");
    assert!(rt.find("nav-gone").is_some());
    go(&mut rt, crate::over::sessions::route());
    go(&mut rt, Route::Home);
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(crate::over::sessions::route()));
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Route::session("a")), "Back skips the missing project");
    assert!(nav::can_forward(&rt.state));
    press(&mut rt, "nav-forward");
    assert_eq!(here(&rt), Some(crate::over::sessions::route()), "Forward skips it too");
}

#[test]
fn each_tab_keeps_its_own_history() {
    if !isolated("nav::each_tab_keeps_its_own_history") {
        return;
    }
    let dir = Dir::new("nav-tabs");
    let mut rt = runtime(app(sessions(&["a", "b"]), &dir), (1440.0, 900.0));
    go(&mut rt, Route::session("a"));
    rt.key(cmd('t'));
    settle(&mut rt);
    assert_eq!((rt.state.chat().nav.tabs().len(), here(&rt)), (2, Some(Route::Home)), "⌘T opens a tab on Now");
    assert_eq!(arrows(&rt), (false, false), "a new tab starts with no history");
    go(&mut rt, Route::project("p1"));
    go(&mut rt, Route::session("b"));
    rt.update(|s, _| nav::send(s, Event::ActivateTab(0)));
    settle(&mut rt);
    assert_eq!(here(&rt), Some(Route::session("a")));
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Route::Home), "the first tab walks back through its own pages");
    rt.update(|s, _| nav::send(s, Event::ActivateTab(1)));
    settle(&mut rt);
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Route::project("p1")), "the second tab still has its own");
}

#[test]
fn a_rekeyed_session_stays_open_in_its_tab() {
    if !isolated("nav::a_rekeyed_session_stays_open_in_its_tab") {
        return;
    }
    let dir = Dir::new("nav-rekey");
    let mut rt = runtime(app(sessions(&["a", "b"]), &dir), (1440.0, 900.0));
    go(&mut rt, Route::session("a"));
    go(&mut rt, Route::project("p1"));
    rt.update(|s, _| nav::send(s, Event::NewTab(Route::session("a"))));
    settle(&mut rt);
    rt.update(|s, _| {
        crate::follow_rekeys(s, [("a".to_string(), "a2".to_string())]);
    });
    settle(&mut rt);
    assert_eq!((rt.state.chat().nav.active(), here(&rt)), (1, Some(Route::session("a2"))), "the open chat follows its new id in place");
    assert_eq!(rt.state.selected(), Some("a2"));
    rt.update(|s, _| nav::send(s, Event::ActivateTab(0)));
    settle(&mut rt);
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Route::session("a2")), "the other tab's history follows it too");
}

#[test]
fn a_decisions_link_lands_on_the_projects_decisions() {
    if !isolated("nav::a_decisions_link_lands_on_the_projects_decisions") {
        return;
    }
    let dir = Dir::new("nav-link-decisions");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    go(&mut rt, Route::session("a"));
    rt.update(|s, tx| crate::link::on_open_url(s, &format!("{}://project/p1/decisions", crate::link::SCHEME), tx));
    settle(&mut rt);
    assert_eq!(here(&rt), Some(decisions("p1")));
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Route::session("a")), "the link is an ordinary move Back undoes");
}

#[test]
fn a_link_to_a_session_nobody_lists_gives_up_and_says_so() {
    if !isolated("nav::a_link_to_a_session_nobody_lists_gives_up_and_says_so") {
        return;
    }
    let dir = Dir::new("nav-link-missing");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    rt.update(|s, tx| crate::link::on_open_url(s, &format!("{}://session/@nobody", crate::link::SCHEME), tx));
    settle(&mut rt);
    assert!(matches!(rt.state.chat().nav.state(), State::Resolving { .. }), "the link waits for the catalog");
    rt.update(|s, _| {
        s.clock += agenthail_ui::nav::LINK_WAIT + 1.0;
        nav::due(s);
    });
    settle(&mut rt);
    assert!(matches!(rt.state.chat().nav.state(), State::Gone { .. }), "after the wait it says the chat wasn't found");
    assert!(rt.find("nav-gone").is_some());
}

#[test]
fn a_work_page_still_loading_keeps_the_arrows() {
    if !isolated("nav::a_work_page_still_loading_keeps_the_arrows") {
        return;
    }
    let dir = Dir::new("nav-work-loading");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    go(&mut rt, Route::Work { key: crate::over::WorkKey::new("project:p1", "p1-W404") });
    assert!(rt.find("nav-back").is_some() && rt.find("sidebar-toggle").is_some(), "the page not read yet keeps the toolbar");
    press(&mut rt, "nav-back");
    assert_eq!(here(&rt), Some(Route::Home));
}
