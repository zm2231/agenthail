use rune::Runtime;
use serde_json::json;

use super::{App, DT, Dir, isolated, recorded, runtime, session};
use agenthail_ui::nav::Route;
use rune::PointerButton;

const OLD: &str = "2026-11-20T08:00:00Z";

fn crowded(dir: &Dir) -> Runtime<App> {
    with_pins(dir, &[], &[])
}

fn with_pins(dir: &Dir, pins: &[(&str, &str)], snoozed: &[&str]) -> Runtime<App> {
    let root = json!({"project": {"id": "p1", "name": "Alpha", "rootPath": "/w/alpha"}});
    let with = |extra: serde_json::Value| {
        let mut v = root.clone();
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };
    let mut list = vec![
        session("lead", 0, with(json!({}))),
        session("crew", 1, with(json!({"startedBy": "lead"}))),
        session("busy-1", 2, with(json!({"status": "busy", "display": {"kind": "working", "label": "Working"}}))),
        session("busy-2", 3, with(json!({"status": "busy", "display": {"kind": "working", "label": "Working"}}))),
        session("asks", 4, with(json!({"attention": {"kind": "question"}, "display": {"kind": "waiting", "label": "Which branch?"}}))),
        session("queued", 5, with(json!({"display": {"kind": "queued", "label": "Queued"}}))),
    ];
    list.extend((0..6).map(|i| session(&format!("idle-{i}"), 10 + i, with(json!({})))));
    list.extend((0..2).map(|i| session(&format!("old-{i}"), 30, with(json!({"lastActive": OLD})))));
    for (id, at) in pins {
        list.iter_mut().find(|x| x.id == *id).unwrap().pinned_at = Some(at.to_string());
    }
    for id in snoozed {
        list.iter_mut().find(|x| x.id == *id).unwrap().snooze = serde_json::from_value(json!({"wake": "time", "until": "2099-01-01T00:00:00Z"})).unwrap();
    }
    let mut raw = recorded(1, list);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = crate::empty(feed::derive::live::Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    app.now = app.ov.d.now;
    app.fixtures = Some(crate::Fixtures { dir: dir.path(), streams: std::collections::HashMap::new(), speed: 1.0 });
    app.status = "fixtures".into();
    let mut rt = runtime(app, (1440.0, 900.0));
    settle(&mut rt);
    rt
}

fn settle(rt: &mut Runtime<App>) {
    rt.frame(DT);
    rt.settle_all();
    rt.frame(DT);
}

fn shown(rt: &Runtime<App>, id: &str) -> bool {
    let key = crate::shell::rows::chat_key(id);
    rt.elements().into_iter().any(|e| !e.exiting && e.key.as_deref() == Some(key.as_str()))
}

fn press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is in the sidebar"));
    rt.pointer_move(x, y);
    rt.frame(DT);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

#[test]
fn chats_that_are_working_waiting_or_queued_are_never_hidden_by_the_cap() {
    if !isolated("sidebar::chats_that_are_working_waiting_or_queued_are_never_hidden_by_the_cap") {
        return;
    }
    let dir = Dir::new("sidebar-cap");
    let mut rt = crowded(&dir);
    press(&mut rt, "p-p1");
    for id in ["lead", "busy-1", "busy-2", "asks", "queued"] {
        assert!(shown(&rt, id), "{id} shows in its project's group");
    }
    let idle: Vec<String> = (0..6).map(|i| format!("idle-{i}")).chain(["crew".to_string()]).filter(|id| shown(&rt, id)).collect();
    assert_eq!(idle.len(), crate::shell::rows::IDLE_SHOWN, "only three idle chats from the last day follow: {idle:?}");
    assert!(!shown(&rt, "old-0") && !shown(&rt, "old-1"), "idle chats older than a day wait under More");
    let more = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("more-p-p1")).expect("the rest are counted");
    assert_eq!(more.label.as_deref(), Some("6 more"), "four idle chats and two old ones are behind More");
}

#[test]
fn a_pin_marks_a_chat_without_changing_where_it_sits() {
    if !isolated("sidebar::a_pin_marks_a_chat_without_changing_where_it_sits") {
        return;
    }
    let dir = Dir::new("sidebar-pins");
    let mut rt = with_pins(&dir, &[("old-0", "2026-11-02T08:00:00Z"), ("busy-2", "2026-11-01T08:00:00Z")], &["busy-1"]);
    assert!(!shown(&rt, "busy-2") && !shown(&rt, "old-0"), "a closed project shows no chats, pinned or not");
    press(&mut rt, "p-p1");
    let top = |id: &str| rt.find(&crate::shell::rows::chat_key(id)).unwrap_or_else(|| panic!("{id} shows")).1;
    assert!(top("busy-1") < top("busy-2"), "a pin moves nothing");
    assert!(!shown(&rt, "old-0"), "an old pinned chat waits under More like any other");
    assert_eq!(rt.elements().into_iter().filter(|e| !e.exiting && e.label.as_deref() == Some("Pinned")).count(), 1, "the pinned chat carries the pin");
    let snoozed = rt.elements().into_iter().filter(|e| !e.exiting && e.label.as_deref() == Some("Snoozed")).count();
    assert_eq!(snoozed, 1, "the snoozed chat carries the clock");
}

#[test]
fn the_selected_chat_shows_even_when_it_is_idle_and_old() {
    if !isolated("sidebar::the_selected_chat_shows_even_when_it_is_idle_and_old") {
        return;
    }
    let dir = Dir::new("sidebar-selected");
    let mut rt = crowded(&dir);
    rt.update(|s, _| crate::over::nav::go(s, Route::session("old-1")));
    settle(&mut rt);
    assert!(shown(&rt, "old-1"), "the open chat is always in its group");
}

#[test]
fn projects_start_closed_and_the_chevron_opens_one_without_leaving_the_page() {
    if !isolated("sidebar::projects_start_closed_and_the_chevron_opens_one_without_leaving_the_page") {
        return;
    }
    let dir = Dir::new("sidebar-chevron");
    let mut rt = crowded(&dir);
    assert!(rt.state.route() == Some(&Route::Home) && !shown(&rt, "asks") && !shown(&rt, "busy-1"), "a project starts closed even with chats working and waiting on you");
    press(&mut rt, "chevron");
    assert_eq!(rt.state.route(), Some(&Route::Home), "the chevron never navigates");
    assert!(shown(&rt, "asks") && shown(&rt, "busy-1"), "it opens the group");
    assert!(crate::over::layout::encode(&rt.state).contains(r#""sidebarGroups":{"p1":true}"#), "and a group you opened stays open next time");
    press(&mut rt, "chevron");
    assert!(!shown(&rt, "asks"), "the group folds away its rows");
    assert!(crate::over::layout::encode(&rt.state).contains(r#""sidebarGroups":{"p1":false}"#), "the fold is saved with the layout");
    press(&mut rt, "chevron");
    assert!(shown(&rt, "asks"), "and opens again");
    press(&mut rt, "p-p1");
    assert_eq!(rt.state.route(), Some(&Route::project("p1")), "the header itself opens the project's Overview");
}

#[test]
fn the_plus_on_a_project_starts_a_chat_in_that_project() {
    if !isolated("sidebar::the_plus_on_a_project_starts_a_chat_in_that_project") {
        return;
    }
    let dir = Dir::new("sidebar-new-chat");
    let mut rt = crowded(&dir);
    press(&mut rt, "new-chat");
    assert!(matches!(rt.state.route(), Some(Route::NewSession { .. })), "+ opens a new chat");
    assert_eq!(crate::ui::new_session::folder_for_test(&rt.state), Some("/w/alpha"), "in the project's folder");
}

fn middle_press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is in the sidebar"));
    rt.pointer_move(x, y);
    rt.frame(DT);
    rt.button_down(x, y, PointerButton::Middle);
    rt.button_up(x, y, PointerButton::Middle);
    settle(rt);
}

#[test]
fn each_sidebar_row_opens_its_page_and_a_middle_click_opens_it_in_a_new_tab() {
    if !isolated("sidebar::each_sidebar_row_opens_its_page_and_a_middle_click_opens_it_in_a_new_tab") {
        return;
    }
    let dir = Dir::new("sidebar-routes");
    let mut rt = crowded(&dir);
    press(&mut rt, "p-p1");
    assert_eq!(rt.state.route(), Some(&Route::project("p1")), "the project's name opens its Overview");
    assert!(shown(&rt, "asks"), "and opens the group you are now in");
    press(&mut rt, &crate::shell::rows::chat_key("asks"));
    assert_eq!(rt.state.route(), Some(&Route::session("asks")), "a chat row opens the chat");
    let tabs = rt.state.nav.ids().len();
    middle_press(&mut rt, &crate::shell::rows::chat_key("lead"));
    assert_eq!(rt.state.nav.ids().len(), tabs + 1, "a middle click opens a new tab");
    assert_eq!(rt.state.route(), Some(&Route::session("lead")), "and shows the chat in it");
    rt.update(|s, _| {
        crate::over::nav::back(s);
    });
    settle(&mut rt);
    assert_eq!(rt.state.route(), Some(&Route::session("lead")), "the new tab starts its own history");
}
