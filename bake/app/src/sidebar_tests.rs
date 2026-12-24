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
    built(dir, |list| {
        for (id, at) in pins {
            list.iter_mut().find(|x| x.id == *id).unwrap().pinned_at = Some(at.to_string());
        }
        for id in snoozed {
            list.iter_mut().find(|x| x.id == *id).unwrap().snooze = serde_json::from_value(json!({"wake": "time", "until": "2099-01-01T00:00:00Z"})).unwrap();
        }
    })
}

fn built(dir: &Dir, edit: impl FnOnce(&mut Vec<feed::catalog::Session>)) -> Runtime<App> {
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
    edit(&mut list);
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
    assert!(rt.state.route() == Some(&Route::home()) && !shown(&rt, "asks") && !shown(&rt, "busy-1"), "a project starts closed even with chats working and waiting on you");
    press(&mut rt, "chevron");
    assert_eq!(rt.state.route(), Some(&Route::home()), "the chevron never navigates");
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
    assert!(rt.state.route().is_some_and(|r| r.is(agenthail_ui::nav::NEW)), "+ opens a new chat");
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
    let tabs = rt.state.chat().nav.ids().len();
    middle_press(&mut rt, &crate::shell::rows::chat_key("lead"));
    assert_eq!(rt.state.chat().nav.ids().len(), tabs + 1, "a middle click opens a new tab");
    assert_eq!(rt.state.route(), Some(&Route::session("lead")), "and shows the chat in it");
    rt.update(|s, _| {
        crate::over::nav::back(s);
    });
    settle(&mut rt);
    assert_eq!(rt.state.route(), Some(&Route::session("lead")), "the new tab starts its own history");
}

fn unread(list: &mut [feed::catalog::Session], ids: &[&str]) {
    for id in ids {
        list.iter_mut().find(|x| x.id == *id).unwrap().read_state = Some(feed::action::ReadState { first_unread: "m1".into(), revision: "r1".into() });
    }
}

fn calm(list: &mut Vec<feed::catalog::Session>) {
    list.retain(|x| !matches!(x.id.as_str(), "asks" | "busy-1" | "busy-2" | "queued"));
}

fn inside(outer: [f32; 4], inner: [f32; 4]) -> bool {
    inner[0] >= outer[0] - 0.5 && inner[1] >= outer[1] - 0.5 && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5 && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
}

fn dot_in(rt: &Runtime<App>, row: &str) -> Option<rune::Color> {
    let all = rt.elements();
    let outer = all.iter().find(|e| !e.exiting && e.key.as_deref() == Some(row)).unwrap_or_else(|| panic!("{row} is shown")).rect;
    all.iter().find(|e| !e.exiting && e.label.as_deref() == Some("Unread") && inside(outer, e.rect)).map(|e| e.fill)
}

#[test]
fn an_unread_chat_past_the_cap_stays_folded_and_the_more_row_carries_the_accent_dot() {
    if !isolated("sidebar::an_unread_chat_past_the_cap_stays_folded_and_the_more_row_carries_the_accent_dot") {
        return;
    }
    let dir = Dir::new("sidebar-more-unread");
    let mut rt = built(&dir, |list| unread(list, &["old-0"]));
    press(&mut rt, "chevron");
    assert!(!shown(&rt, "old-0"), "the unread chat stays under More");
    assert_eq!(dot_in(&rt, "more-p-p1"), Some(agenthail_ui::theme::accent()), "the More row shows the accent unread dot");
    let dir = Dir::new("sidebar-more-read");
    let mut rt = crowded(&dir);
    press(&mut rt, "chevron");
    assert_eq!(dot_in(&rt, "more-p-p1"), None, "no dot when nothing under More is unread");
}

#[test]
fn a_closed_project_with_unread_chats_shows_the_dot_unless_something_needs_you() {
    if !isolated("sidebar::a_closed_project_with_unread_chats_shows_the_dot_unless_something_needs_you") {
        return;
    }
    let dir = Dir::new("sidebar-closed-unread");
    let mut rt = built(&dir, |list| {
        calm(list);
        unread(list, &["idle-0"]);
    });
    assert!(!shown(&rt, "idle-0"), "the project starts closed");
    assert_eq!(dot_in(&rt, "p-p1"), Some(agenthail_ui::theme::accent()), "its row shows the accent unread dot");
    press(&mut rt, "chevron");
    assert_eq!(dot_in(&rt, "p-p1"), None, "open, the chat row carries the dot itself");
    assert_eq!(dot_in(&rt, &crate::shell::rows::chat_key("idle-0")), Some(agenthail_ui::theme::accent()));
    let dir = Dir::new("sidebar-closed-needs");
    let rt = built(&dir, |list| unread(list, &["idle-0"]));
    assert_eq!(dot_in(&rt, "p-p1"), None, "the amber count wins over the dot");
    assert!(rt.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some("needs")), "the needs count shows");
}

fn working_mark(rt: &mut Runtime<App>) -> Option<rune::Color> {
    let all = rt.elements();
    let row = all.iter().find(|e| !e.exiting && e.key.as_deref() == Some("chats")).expect("the Chats row shows").rect;
    let mark = all.iter().find(|e| !e.exiting && e.key.as_deref() == Some("mark-Working") && inside(row, e.rect))?.rect;
    rt.frame_snapshot(DT).snapshot.commands.iter().find_map(|c| match c {
        rune::PaintCommand::Fill { role: "dot_cycle", shape, color, .. } if inside(mark, shape.rect) => Some(rune::Color { a: 1.0, ..*color }),
        _ => None,
    })
}

#[test]
fn the_chats_row_shows_a_working_mark_in_the_accent_only_while_something_works() {
    if !isolated("sidebar::the_chats_row_shows_a_working_mark_in_the_accent_only_while_something_works") {
        return;
    }
    let dir = Dir::new("sidebar-working-mark");
    let mut rt = crowded(&dir);
    assert_eq!(working_mark(&mut rt), Some(agenthail_ui::theme::accent()), "two chats work, so the Chats row carries the working mark");
    let before = agenthail_ui::theme::accent();
    let view: feed::look::View = serde_json::from_value(json!({"colors": {"accent": {"dark": "#a371f7", "light": "#a371f7"}}, "chosen": {"theme.accent": "#a371f7"}})).unwrap();
    crate::look::take_view(crate::look::ticket(), view);
    settle(&mut rt);
    let after = working_mark(&mut rt).expect("the mark stays");
    assert!(after != before && after == agenthail_ui::theme::accent(), "it takes the picked accent: {after:?}");
    let dir = Dir::new("sidebar-no-working");
    let mut rt = built(&dir, calm);
    assert_eq!(working_mark(&mut rt), None, "nothing works, so no mark");
}

#[test]
fn one_need_reads_as_one_needs_you() {
    if !isolated("sidebar::one_need_reads_as_one_needs_you") {
        return;
    }
    let dir = Dir::new("sidebar-one-need");
    let mut rt = crowded(&dir);
    rt.update(|s, _| crate::over::nav::go(s, Route::session("lead")));
    settle(&mut rt);
    let said: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).filter(|t| t.contains("need")).collect();
    assert!(said.iter().any(|t| t == "1 needs you"), "the toolbar says 1 needs you: {said:?}");
    assert!(!said.iter().any(|t| t.contains("1 need you")), "never 1 need you: {said:?}");
}

fn frames_in(rt: &mut Runtime<App>, secs: f64) -> usize {
    let (mut drawn, mut idle, mut left) = (0, 0.0, secs);
    while left > 0.0 {
        idle += DT;
        left -= DT;
        let due = rt.wake_deadline().is_some_and(|at| at <= rt.state.clock + idle);
        if rt.animating() || due || agenthail_ui::wake::MAIN.rung() {
            rt.frame(std::mem::take(&mut idle));
            drawn += 1;
        }
    }
    drawn
}

#[test]
fn a_working_dot_costs_a_few_frames_a_second_and_none_when_hidden_or_still() {
    if !isolated("sidebar::a_working_dot_costs_a_few_frames_a_second_and_none_when_hidden_or_still") {
        return;
    }
    let dir = Dir::new("sidebar-dot-frames");
    let rested = |rt: &mut Runtime<App>| {
        frames_in(rt, 3.0);
        frames_in(rt, 10.0)
    };
    let mut rt = crowded(&dir);
    press(&mut rt, "p-p1");
    assert!(shown(&rt, "busy-1") && shown(&rt, "busy-2"));
    let pulsing = rested(&mut rt);
    let most = (10.0 * agenthail_ui::theme::PULSE_HZ) as usize + 3;
    assert!((30..=most).contains(&pulsing), "two dots step together at their own rate: {pulsing} frames in 10 s");
    for (i, wait) in [0.07, 0.19, 0.11, 0.23, 0.05, 0.17].into_iter().enumerate() {
        rt.update(move |s, _| {
            let mut list = s.sessions.to_vec();
            let x = list.iter_mut().find(|x| x.id == format!("idle-{i}")).unwrap();
            (x.status, x.display) = ("busy".into(), feed::catalog::Display { kind: "working".into(), label: "Working".into(), detail: String::new() });
            s.sessions = list.into();
        });
        frames_in(&mut rt, wait);
    }
    let marks = rt.elements().iter().filter(|e| !e.exiting && e.key.as_deref() == Some("mark-Working")).count();
    assert!(marks >= 5, "chats that started at different moments all pulse: {marks}");
    let crowd = rested(&mut rt);
    assert!(crowd <= most, "{marks} dots cost the frames of one: {crowd} in 10 s");
    rt.set_system_reduced_motion(true);
    let still = rested(&mut rt);
    assert!(still <= 3, "a still dot asks for nothing: {still} frames in 10 s");
    rt.set_system_reduced_motion(false);
    rt.update(|s, _| {
        s.ov.sidebar.set_open(false);
        crate::over::nav::go(s, Route::session("old-0"));
    });
    settle(&mut rt);
    let hidden = rested(&mut rt);
    assert!(hidden <= 3, "a dot in a closed sidebar asks for nothing: {hidden} frames in 10 s");
}
