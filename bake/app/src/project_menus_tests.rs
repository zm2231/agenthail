use feed::derive::Recorded;
use feed::derive::live::Overview;
use rune::Runtime;
use serde_json::json;

use super::{App, DT, Dir, at, isolated, runtime, session};

fn many_projects(dir: &Dir) -> Runtime<App> {
    let names: Vec<String> = (1..=12).map(|i| format!("p{i}")).collect();
    let mut projects: Vec<serde_json::Value> = names.iter().map(|id| json!({"id": id, "displayName": format!("Project {id}"), "lastActive": at(1)})).collect();
    projects.push(json!({"id": "old", "displayName": "Old", "archived": true, "lastActive": at(1)}));
    let mut raw: Recorded = serde_json::from_value(json!({"updatedAt": at(1), "hostEpoch": super::EPOCH, "catalogSeq": 1, "projects": projects})).unwrap();
    raw.sessions = names.iter().enumerate().map(|(i, id)| session(&format!("s-{id}"), i as u64, json!({"project": {"id": id, "name": format!("Project {id}")}}))).collect();
    let mut app = crate::empty(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    app.now = app.ov.d.now;
    app.fixtures = Some(crate::Fixtures { dir: dir.path(), streams: std::collections::HashMap::new(), speed: 1.0 });
    app.status = "fixtures".into();
    runtime(app, (1440.0, 900.0))
}

fn press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is in the sidebar"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
    rt.settle_all();
    rt.frame(DT);
}

fn opens_beside(rt: &mut Runtime<App>, trigger: &str, menu: &str) {
    press(rt, trigger);
    let (r, opacity) = rt.presented(menu).unwrap_or_else(|| panic!("{menu} opens"));
    assert!(r[2] > 0.0 && r[3] > 0.0 && opacity > 0.01, "{menu} shows with a size: {r:?} at opacity {opacity}");
    let t = rt.presented(trigger).unwrap().0;
    assert!((r[1] - (t[1] + t[3])).abs() < 40.0 || (r[1] + r[3] - t[1]).abs() < 40.0, "{menu} {r:?} opens at its row {t:?}");
}

#[test]
fn more_and_archived_projects_open_their_menus_at_their_rows() {
    if !isolated("project_menus::more_and_archived_projects_open_their_menus_at_their_rows") {
        return;
    }
    let dir = Dir::new("project-menus");
    let mut rt = many_projects(&dir);
    opens_beside(&mut rt, "more-projects-trigger", "more-projects-content");
    rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: rune::Mods::default() });
    rt.frame(DT);
    rt.settle_all();
    opens_beside(&mut rt, "archived-projects-trigger", "archived-projects-menu");
}

#[test]
fn leaving_a_project_that_was_just_archived_keeps_the_note_that_says_so() {
    if !isolated("project_menus::leaving_a_project_that_was_just_archived_keeps_the_note_that_says_so") {
        return;
    }
    let dir = Dir::new("project-archived-note");
    let mut rt = many_projects(&dir);
    let said = feed::projects::archive_done("Project p1", true);
    rt.update(|s, _| {
        crate::over::nav::go(s, agenthail_ui::nav::Route::project("p1"));
        s.ov.notice = Some(said.clone());
        s.ov.d.projects.retain(|p| p.key != "p1");
        crate::over::nav::catalog(s);
        crate::over::projects::drain(s);
    });
    rt.frame(DT);
    rt.settle_all();
    assert!(matches!(rt.state.chat().nav.state(), agenthail_ui::nav::State::Gone { route: agenthail_ui::nav::Route::Project { key, .. }, .. } if key == "p1"), "the tab shows the project is gone once it isn't listed: {:?}", rt.state.chat().nav.state());
    assert_eq!(rt.state.ov.notice.as_deref(), Some(said.as_str()), "and still says it was archived");
}

fn shown(rt: &Runtime<App>) -> Vec<String> {
    rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text.or(e.label)).collect()
}

fn key(rt: &mut Runtime<App>, key: rune::Key, mods: rune::Mods) {
    rt.key(rune::KeyEvent { key, mods });
    rt.frame(DT);
    rt.settle_all();
    rt.frame(DT);
}

fn more(rt: &Runtime<App>) -> Vec<String> {
    crate::over::projects::shelf(&rt.state, None, |_| false).more
}

fn name(rt: &Runtime<App>, key: &str) -> String {
    rt.state.ov.d.project_name(key)
}

fn right_click(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is in the sidebar"));
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(DT);
    rt.settle_all();
    rt.frame(DT);
}

fn sidebar_projects(rt: &Runtime<App>) -> Vec<String> {
    let s = &rt.state;
    let current = match s.route() {
        Some(agenthail_ui::nav::Route::Project { key, .. }) => Some(key.as_str()),
        _ => None,
    };
    let shelf = crate::over::projects::shelf(s, current, |_| false);
    shelf.pinned.into_iter().chain(shelf.recent).collect()
}

const CTRL: rune::Mods = rune::Mods { shift: false, cmd: false, alt: false, ctrl: true, logo: false };
const CMD: rune::Mods = rune::Mods { shift: false, cmd: true, alt: false, ctrl: false, logo: false };

#[test]
fn more_projects_filters_as_you_type() {
    if !isolated("project_menus::more_projects_filters_as_you_type") {
        return;
    }
    let dir = Dir::new("project-more-filter");
    let mut rt = many_projects(&dir);
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Apps));
    rt.settle_all();
    rt.frame(DT);
    let rest = more(&rt);
    assert_eq!(rest.len(), 4, "12 projects leave 4 under More: {rest:?}");
    let (a, b) = (rest[0].clone(), rest[1].clone());
    press(&mut rt, "more-projects-trigger");
    let all = shown(&rt);
    assert!(all.contains(&name(&rt, &a)) && all.contains(&name(&rt, &b)), "More lists the rest: {all:?}");
    key(&mut rt, rune::Key::Text(a.clone()), rune::Mods::default());
    let left = shown(&rt);
    assert!(left.contains(&name(&rt, &a)), "{left:?}");
    assert!(!left.contains(&name(&rt, &b)), "typing filters the list: {left:?}");
    key(&mut rt, rune::Key::Enter, rune::Mods::default());
    assert!((rt.state.route() == Some(&agenthail_ui::nav::Route::project(a.clone()))), "Return opens the match");
}

#[test]
fn a_shortcut_is_set_from_the_project_menu_and_control_digit_opens_it() {
    if !isolated("project_menus::a_shortcut_is_set_from_the_project_menu_and_control_digit_opens_it") {
        return;
    }
    let dir = Dir::new("project-shortcut");
    let mut rt = many_projects(&dir);
    let shown = sidebar_projects(&rt);
    let (a, b) = (shown[0].clone(), shown[1].clone());
    key(&mut rt, rune::Key::Command('3'), CTRL);
    assert!((rt.state.route() == Some(&agenthail_ui::nav::Route::Home)), "no project has a shortcut until one is set");
    right_click(&mut rt, &format!("p-{a}"));
    press(&mut rt, "project-set-shortcut");
    press(&mut rt, "project-shortcut-3");
    assert_eq!(rt.state.ov.projects.keys.of(&a), Some(3));
    key(&mut rt, rune::Key::Command('3'), CMD);
    assert!((rt.state.route() == Some(&agenthail_ui::nav::Route::Home)), "⌘3 stays Hands-on, which has no third session here");
    key(&mut rt, rune::Key::Command('3'), CTRL);
    assert!((rt.state.route() == Some(&agenthail_ui::nav::Route::project(a.clone()))), "⌃3 opens the project");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Home));
    rt.frame(DT);
    rt.settle_all();
    right_click(&mut rt, &format!("p-{b}"));
    press(&mut rt, "project-set-shortcut");
    assert!(rt.find("project-shortcut-3").is_none() && rt.find("project-shortcut-4").is_some(), "a taken key isn't offered");
    key(&mut rt, rune::Key::Escape, rune::Mods::default());
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Home));
    rt.frame(DT);
    rt.settle_all();
    right_click(&mut rt, &format!("p-{a}"));
    press(&mut rt, "project-remove-shortcut");
    assert_eq!(rt.state.ov.projects.keys.of(&a), None);
}

#[test]
fn shift_command_p_pins_the_current_project_ahead_of_the_rest() {
    if !isolated("project_menus::shift_command_p_pins_the_current_project_ahead_of_the_rest") {
        return;
    }
    let dir = Dir::new("project-pin-key");
    let mut rt = many_projects(&dir);
    let p = more(&rt)[0].clone();
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::project(p.clone())));
    rt.frame(DT);
    key(&mut rt, rune::Key::Command('p'), rune::Mods { shift: true, ..CMD });
    assert!(rt.state.ov.projects.tiles.arrangement.pinned.contains(&p));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Home));
    rt.frame(DT);
    rt.settle_all();
    assert_eq!(sidebar_projects(&rt).first(), Some(&p), "pinned comes first");
    assert!(rt.find(&format!("p-{p}")).is_some(), "and is drawn in the sidebar");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::project(p.clone())));
    key(&mut rt, rune::Key::Command('p'), rune::Mods { shift: true, ..CMD });
    assert!(!rt.state.ov.projects.tiles.arrangement.pinned.contains(&p), "the same key unpins");
}

#[test]
fn a_project_with_a_lead_can_change_it_from_the_overviews_menu() {
    if !isolated("project_menus::a_project_with_a_lead_can_change_it_from_the_overviews_menu") {
        return;
    }
    let dir = Dir::new("project-change-lead");
    let mut raw: Recorded = serde_json::from_value(json!({"updatedAt": at(1), "hostEpoch": super::EPOCH, "catalogSeq": 1, "projects": [{"id": "p1", "displayName": "Alpha", "lastActive": at(1), "coordinators": [{"name": "lead", "surface": "claude"}]}]})).unwrap();
    raw.sessions = vec![session("lead", 0, json!({"name": "lead", "project": {"id": "p1", "name": "Alpha"}}))];
    let mut app = crate::empty(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    app.now = app.ov.d.now;
    app.fixtures = Some(crate::Fixtures { dir: dir.path(), streams: std::collections::HashMap::new(), speed: 1.0 });
    app.status = "fixtures".into();
    let mut rt = runtime(app, (1440.0, 900.0));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::project("p1")));
    rt.settle_all();
    rt.frame(DT);
    press(&mut rt, "project-menu-trigger");
    assert!(shown(&rt).iter().any(|t| t == "Change Lead…"), "the project's menu offers Change Lead…: {:?}", shown(&rt));
}
