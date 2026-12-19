use std::collections::HashMap;

use agenthail_ui::nav::{Event, ProjectView, Route, SlotId};
use feed::catalog::Session;
use feed::derive::live::Overview;
use serde_json::{Value, json};

use super::*;
use crate::over::nav::{go, send};
use crate::{App, Fixtures};

fn app() -> App {
    let mut s = crate::empty(Overview::default(), false);
    s.fixtures = Some(Fixtures { dir: std::env::temp_dir().display().to_string(), streams: HashMap::new(), speed: 1.0 });
    s
}

fn row(id: &str) -> Session {
    serde_json::from_value(json!({"id": id, "surface": "claude", "name": format!("Work on {id}"), "alias": id, "status": "idle", "open": true})).unwrap()
}

fn routes(s: &App) -> Vec<Route> {
    s.nav.tabs().iter().map(saved_route).collect()
}

fn tabs_of(s: &mut App, list: &[&str]) {
    go(s, Route::session(list[0]));
    for id in &list[1..] {
        send(s, Event::NewTab(Route::session(*id)));
    }
}

fn sessions(list: &[&str]) -> Vec<Route> {
    list.iter().map(|id| Route::session(*id)).collect()
}

#[test]
fn a_click_moves_the_active_tab_and_adds_none() {
    let mut s = app();
    go(&mut s, Route::session("a"));
    go(&mut s, Route::session("b"));
    go(&mut s, Route::project("p1"));
    assert_eq!(routes(&s), [Route::project("p1")]);
    assert_eq!(s.nav.state().back(), [Route::Home, Route::session("a"), Route::session("b")]);
}

#[test]
fn a_click_on_what_another_tab_shows_switches_to_that_tab() {
    let mut s = app();
    tabs_of(&mut s, &["a", "b"]);
    go(&mut s, Route::session("a"));
    assert_eq!((routes(&s), s.nav.active()), (sessions(&["a", "b"]), 0));
    assert_eq!(s.nav.state().back(), [Route::Home], "switching tabs adds nothing to the tab's history");
}

#[test]
fn closing_the_shown_tab_shows_its_neighbour_and_the_last_one_leaves_now() {
    let mut s = app();
    tabs_of(&mut s, &["a", "b", "c"]);
    let tab = s.nav.ids()[1];
    activate(&mut s, tab);
    close_active(&mut s);
    assert_eq!((routes(&s), s.selected()), (sessions(&["a", "c"]), Some("c")));
    let tab = s.nav.ids()[0];
    close(&mut s, tab);
    assert_eq!(s.selected(), Some("c"), "closing a tab that isn't shown leaves the session shown");
    close_active(&mut s);
    assert_eq!(routes(&s), [Route::Home]);
    assert!(!closes_tab(&s), "the last Now tab is the window, so ⌘W closes the window");
}

#[test]
fn stepping_wraps_and_close_others_keeps_the_chosen_one() {
    let mut s = app();
    tabs_of(&mut s, &["a", "b", "c"]);
    step(&mut s, 1);
    assert_eq!(s.selected(), Some("a"));
    step(&mut s, -1);
    assert_eq!(s.selected(), Some("c"));
    let tab = s.nav.ids()[1];
    close_others(&mut s, tab);
    assert_eq!((routes(&s), s.selected()), (sessions(&["b"]), Some("b")));
}

#[test]
fn a_full_strip_closes_the_least_recently_used_unheld_tab_and_offers_it_back() {
    let mut s = app();
    s.sessions = ["a", "b", "c", "d"].map(row).to_vec().into();
    s.tabs.capacity = Some(3);
    tabs_of(&mut s, &["a", "b", "c"]);
    let tab = s.nav.ids()[0];
    activate(&mut s, tab);
    s.drafts.set("b", "half a thought");
    send(&mut s, Event::NewTab(Route::session("d")));
    assert_eq!(routes(&s), sessions(&["a", "b", "d"]), "c was used longest ago, b holds a draft, a was just used");
    let (route, names, until) = s.tabs.closed.clone().expect("the closed tab is offered back");
    assert_eq!((route, names.as_str()), (Route::session("c"), "@c"));
    assert_eq!(until, s.clock + REOPEN_SECS);
    reopen(&mut s);
    assert_eq!(s.route(), Some(&Route::session("c")), "Reopen brings it back as a tab");
    assert!(s.tabs.closed.is_none() || s.tabs.closed.as_ref().is_some_and(|(r, _, _)| *r != Route::session("c")));
    s.clock += REOPEN_SECS + 1.0;
    expire(&mut s);
    assert!(s.tabs.closed.is_none(), "the offer lasts six seconds");
}

#[test]
fn a_narrower_strip_closes_tabs_to_fit() {
    let mut s = app();
    tabs_of(&mut s, &["a", "b", "c", "d"]);
    assert_eq!(s.nav.tabs().len(), 4, "no tab closes before the strip is measured");
    measured(&mut s, 400.0);
    assert_eq!(routes(&s), sessions(&["c", "d"]), "two fit in 400 points");
}

#[test]
fn an_older_layout_opens_its_chats_as_tabs_in_order_with_the_same_one_active() {
    let mut s = app();
    s.sessions = vec![row("a")].into();
    let older: Value = serde_json::from_str(r#"{"tabs":{"tabs":[{"id":"a","kept":true,"alias":"helper","name":"Fix the login page"},{"id":"b","kept":false,"alias":"tester"},{"id":"agenthail.new-session","kept":true},{"id":"c","kept":true}],"active":"b","used":["a","c","b"],"on":true}}"#).unwrap();
    load(&mut s, &older["navTabs"], &older["tabs"]);
    assert_eq!((routes(&s), s.nav.active()), (sessions(&["a", "b", "c"]), 1));
    assert_eq!(route_title(&s, &Route::session("b")), "@tester", "a chat not listed yet keeps the name it was saved with");
    let saved: Value = serde_json::from_str(&crate::over::layout::encode(&s)).unwrap();
    assert!(saved.get("tabs").is_none(), "the older list is dropped in the same save");
    let mut t = app();
    load(&mut t, &saved["navTabs"], &saved["tabs"]);
    assert_eq!((routes(&t), t.nav.active()), (sessions(&["a", "b", "c"]), 1), "and what replaced it reads back the same");
}

#[test]
fn every_kind_of_tab_saves_and_loads_without_its_history() {
    let mut s = app();
    let slot = SlotId { host: "local".into(), ext: "atlas".into(), name: "mount/map".into() };
    let all = vec![
        Route::Home,
        Route::Project { key: "repo:github.com/acme/site".into(), view: ProjectView::Decisions },
        Route::Work { key: crate::over::WorkKey::new("project:p1", "p1-W4") },
        crate::over::sessions::route(),
        Route::Page { slot },
        Route::NewSession { project: None },
        Route::session("hb::s1"),
    ];
    go(&mut s, all[0].clone());
    for r in &all[1..] {
        send(&mut s, Event::NewTab(r.clone()));
    }
    go(&mut s, Route::session("x"));
    let mut t = app();
    load(&mut t, &saved(&s), &Value::Null);
    let mut expected = all.clone();
    expected[6] = Route::session("x");
    assert_eq!((routes(&t), t.nav.active()), (expected, 6));
    assert!(t.nav.tabs().iter().all(|tab| tab.back().is_empty()));
    load(&mut t, &json!("junk"), &Value::Null);
    assert_eq!(t.nav.tabs().len(), 7, "a broken save changes nothing");
}

#[test]
fn a_session_tab_opens_in_its_own_window() {
    let mut s = app();
    tabs_of(&mut s, &["a", "b"]);
    let tab = s.nav.ids()[0];
    to_window(&mut s, tab);
    assert_eq!(routes(&s), sessions(&["b"]));
    assert!(s.windows.holds("a"));
}
