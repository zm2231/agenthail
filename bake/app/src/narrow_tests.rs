use agenthail_ui::form::{self, Form};
use agenthail_ui::nav::Route;
use rune::{DisplayFeature, DisplayFeatureOrientation, DisplayFeatureState, Key, KeyEvent};

use super::*;
use crate::over::nav;

const PHONE: (f32, f32) = (402.0, 874.0);
const UPRIGHT: (f32, f32) = (669.0, 951.0);
const SIDEWAYS: (f32, f32) = (951.0, 669.0);

fn settle(rt: &mut Runtime<App>) {
    for _ in 0..90 {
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

fn go(rt: &mut Runtime<App>, route: Route) {
    rt.update(move |s, _| nav::go(s, route));
    settle(rt);
}

fn opened(dir: &Dir, size: (f32, f32)) -> Runtime<App> {
    form::follow_width();
    let mut rt = runtime(app(sessions(&["a", "b"]), dir), size);
    rt.update(|s, _| crate::shell::narrow::launched(s));
    settle(&mut rt);
    rt
}

fn rect(rt: &Runtime<App>, key: &str) -> [f32; 4] {
    rt.presented(key).unwrap_or_else(|| panic!("{key} is on screen")).0
}

fn shown(rt: &Runtime<App>, key: &str) -> bool {
    rt.presented(key).is_some()
}

#[test]
fn a_phone_opens_home_and_back_leads_to_the_sidebar_and_a_picked_page_returns_there() {
    if !isolated("narrow::a_phone_opens_home_and_back_leads_to_the_sidebar_and_a_picked_page_returns_there") {
        return;
    }
    let dir = Dir::new("narrow-back");
    let mut rt = opened(&dir, PHONE);
    assert_eq!(form::now(), Form::Compact);
    assert_eq!(rt.state.route(), Some(&Route::Home));
    assert!(!shown(&rt, "sidebar-screen") && !shown(&rt, "status-bar"));
    assert_eq!(rect(&rt, "page")[2], PHONE.0, "the page has no gutter around it");

    press(&mut rt, "show-sidebar");
    assert_eq!(rect(&rt, "sidebar-screen")[2], PHONE.0, "the sidebar is a whole screen");
    press(&mut rt, "p-p1");
    assert_eq!(rt.state.route(), Some(&Route::project("p1")));
    assert!(!shown(&rt, "sidebar-screen"));
    go(&mut rt, Route::session("a"));
    press(&mut rt, "page-back");
    assert_eq!(rt.state.route(), Some(&Route::project("p1")));
    press(&mut rt, "show-sidebar");
    assert!(shown(&rt, "sidebar-screen"), "a page picked in the sidebar goes back to it");
}

#[test]
fn opening_a_chat_on_a_phone_leaves_the_keyboard_down_and_its_panel_is_a_sheet() {
    if !isolated("narrow::opening_a_chat_on_a_phone_leaves_the_keyboard_down_and_its_panel_is_a_sheet") {
        return;
    }
    let dir = Dir::new("narrow-chat");
    let mut rt = opened(&dir, PHONE);
    go(&mut rt, Route::session("a"));
    assert!(!rt.state.chat().composer.focused);
    assert!(!shown(&rt, "panel-sheet"));
    press(&mut rt, "show-panel");
    assert_eq!(rect(&rt, "panel-sheet")[2], PHONE.0);
    press(&mut rt, "close-panel");
    assert!(!shown(&rt, "panel-sheet"));
    assert_eq!(rt.state.route(), Some(&Route::session("a")));
}

#[test]
fn unfolding_keeps_the_chat_its_draft_and_its_open_panel() {
    if !isolated("narrow::unfolding_keeps_the_chat_its_draft_and_its_open_panel") {
        return;
    }
    let dir = Dir::new("narrow-unfold");
    let mut rt = opened(&dir, PHONE);
    go(&mut rt, Route::session("a"));
    rt.update(|s, _| {
        crate::ui::paste::set_composer(s, "half a thought");
        s.ov.inspector.set_open(true);
    });
    settle(&mut rt);
    for (size, form) in [(UPRIGHT, Form::Medium), (SIDEWAYS, Form::Wide), (PHONE, Form::Compact)] {
        rt.set_viewport(size, 1.0);
        settle(&mut rt);
        assert_eq!(form::now(), form);
        assert_eq!(rt.state.route(), Some(&Route::session("a")));
        assert_eq!(rt.state.chat().composer.text, "half a thought");
        assert!(rt.state.ov.inspector.is_open());
        assert_eq!(shown(&rt, "panel-sheet"), form != Form::Wide);
    }
}

#[test]
fn a_half_folded_phone_keeps_both_columns_off_the_crease() {
    if !isolated("narrow::a_half_folded_phone_keeps_both_columns_off_the_crease") {
        return;
    }
    let dir = Dir::new("narrow-fold");
    let mut rt = opened(&dir, SIDEWAYS);
    let crease = [465.0, 0.0, 20.0, SIDEWAYS.1];
    rt.set_display_features([DisplayFeature::fold(crease, DisplayFeatureOrientation::Vertical, DisplayFeatureState::HalfOpened)]);
    settle(&mut rt);
    let page = rect(&rt, "page");
    assert_eq!((page[0], page[0] + page[2]), (485.0, SIDEWAYS.0));

    go(&mut rt, Route::session("a"));
    rt.update(|s, _| s.ov.inspector.set_open(true));
    settle(&mut rt);
    let (page, panel) = (rect(&rt, "page"), rect(&rt, "panel"));
    assert!(page[0] + page[2] <= 465.0 && panel[0] >= 485.0, "{page:?} {panel:?}");

    rt.set_display_features([]);
    settle(&mut rt);
    assert!(!shown(&rt, "panel-sheet") && shown(&rt, "main-pane"), "opened flat it is the wide layout again");
}

fn on_the_crease(rt: &Runtime<App>, across: bool, from: f32, to: f32) -> Vec<String> {
    let end = if across { rt.viewport().0 } else { rt.viewport().1 };
    let mut found = Vec::new();
    for at in (0..).map(|i| i as f32 * 4.0).take_while(|at| *at < end) {
        for line in [from + 0.5, to - 0.5] {
            let (x, y) = if across { (at, line) } else { (line, at) };
            found.extend(rt.elements_at(x, y).into_iter().map(|e| e.path().to_string()).filter(|p| p.contains("/half-open/") && !p.ends_with("/crease") || p.contains("rename-area/") || p.contains("computers-area/")));
        }
    }
    found.dedup();
    found
}

#[test]
fn a_phone_bent_either_way_at_any_width_keeps_text_and_buttons_off_the_crease() {
    if !isolated("narrow::a_phone_bent_either_way_at_any_width_keeps_text_and_buttons_off_the_crease") {
        return;
    }
    let dir = Dir::new("narrow-crease");
    let mut rt = opened(&dir, UPRIGHT);
    for (size, across) in [(UPRIGHT, true), (UPRIGHT, false), (SIDEWAYS, true), (SIDEWAYS, false)] {
        rt.set_viewport(size, 1.0);
        let middle = if across { size.1 } else { size.0 } / 2.0;
        let (from, to) = (middle - 10.0, middle + 10.0);
        let (bounds, way) = if across { ([0.0, from, size.0, 20.0], DisplayFeatureOrientation::Horizontal) } else { ([from, 0.0, 20.0, size.1], DisplayFeatureOrientation::Vertical) };
        rt.set_display_features([DisplayFeature::fold(bounds, way, DisplayFeatureState::HalfOpened)]);
        for (route, panel) in [(Route::Home, false), (Route::project("p1"), false), (Route::session("a"), false), (Route::session("a"), true)] {
            rt.update(move |s, _| s.ov.inspector.set_open(panel));
            go(&mut rt, route.clone());
            assert!(shown(&rt, "half-open") && shown(&rt, if panel { "panel" } else { "half-sidebar" }), "{size:?} {across} {route:?}");
            assert_eq!(on_the_crease(&rt, across, from, to), Vec::<String>::new(), "{size:?} {across} {route:?}");
        }
        press(&mut rt, "show-sidebar");
        assert!(shown(&rt, "half-sidebar") && !shown(&rt, "panel"), "the sidebar takes the panel's half");
        press(&mut rt, "show-panel");
        assert!(shown(&rt, "panel") && !shown(&rt, "half-sidebar"));
    }
}

fn bend(rt: &mut Runtime<App>, size: (f32, f32), across: bool) -> (f32, f32) {
    rt.set_viewport(size, 1.0);
    let middle = if across { size.1 } else { size.0 } / 2.0;
    let (from, to) = (middle - 10.0, middle + 10.0);
    let (bounds, way) = if across { ([0.0, from, size.0, 20.0], DisplayFeatureOrientation::Horizontal) } else { ([from, 0.0, 20.0, size.1], DisplayFeatureOrientation::Vertical) };
    rt.set_display_features([DisplayFeature::fold(bounds, way, DisplayFeatureState::HalfOpened)]);
    settle(rt);
    (from, to)
}

#[test]
fn a_sheet_fills_the_width_and_stays_in_one_half_of_a_bent_phone() {
    if !isolated("narrow::a_sheet_fills_the_width_and_stays_in_one_half_of_a_bent_phone") {
        return;
    }
    let dir = Dir::new("narrow-sheet");
    let mut rt = opened(&dir, PHONE);
    go(&mut rt, Route::session("a"));
    rt.update(|s, _| s.menus.renaming = Some("a".into()));
    settle(&mut rt);
    let sheet = rect(&rt, "rename");
    assert_eq!((sheet[0], sheet[0] + sheet[2]), (8.0, PHONE.0 - 8.0));
    for (size, across) in [(PHONE, true), (PHONE, false), (UPRIGHT, true), (UPRIGHT, false), (SIDEWAYS, true), (SIDEWAYS, false)] {
        let (_, to) = bend(&mut rt, size, across);
        let sheet = rect(&rt, "rename");
        assert!(sheet[if across { 1 } else { 0 }] >= to && sheet[2] > 100.0, "{size:?} {across} {sheet:?}");
        assert!(sheet[0] + sheet[2] <= size.0 && sheet[1] + sheet[3] <= size.1, "{size:?} {across} {sheet:?}");
    }
}

#[test]
fn a_bent_phone_too_narrow_for_two_pages_shows_one_in_one_half() {
    if !isolated("narrow::a_bent_phone_too_narrow_for_two_pages_shows_one_in_one_half") {
        return;
    }
    let dir = Dir::new("narrow-one-half");
    let mut rt = opened(&dir, PHONE);
    for across in [true, false] {
        rt.set_keyboard_inset(0.0);
        go(&mut rt, Route::session("a"));
        rt.update(|s, _| s.ov.inspector.set_open(false));
        let (from, to) = bend(&mut rt, PHONE, across);
        assert!(shown(&rt, "page") && !shown(&rt, "half-sidebar") && !shown(&rt, "panel") && !shown(&rt, "sidebar-screen"));
        assert_eq!(on_the_crease(&rt, across, from, to), Vec::<String>::new());
        press(&mut rt, "show-panel");
        assert!(shown(&rt, "panel-sheet"));
        assert_eq!(on_the_crease(&rt, across, from, to), Vec::<String>::new());
        press(&mut rt, "close-panel");
        assert!(!shown(&rt, "panel-sheet"));
        press(&mut rt, "page-back");
        rt.update(|s, _| s.ov.drawer.open = true);
        settle(&mut rt);
        assert!(shown(&rt, "sidebar-screen"));
        assert_eq!(on_the_crease(&rt, across, from, to), Vec::<String>::new());
        rt.update(|s, _| s.ov.drawer.open = false);
    }
}

#[test]
fn the_keyboard_never_covers_the_lower_half_of_a_bent_phone() {
    if !isolated("narrow::the_keyboard_never_covers_the_lower_half_of_a_bent_phone") {
        return;
    }
    let dir = Dir::new("narrow-keyboard");
    form::follow_width();
    let ids: Vec<String> = std::iter::once("a".to_string()).chain((0..24).map(|i| format!("c{i}"))).collect();
    let mut rt = runtime(app(sessions(&ids.iter().map(String::as_str).collect::<Vec<_>>()), &dir), UPRIGHT);
    settle(&mut rt);
    go(&mut rt, Route::session("a"));
    for (panel, keyboard) in [(false, 200.0), (true, 340.0)] {
        rt.update(move |s, _| s.ov.inspector.set_open(panel));
        let (_, to) = bend(&mut rt, UPRIGHT, true);
        let side = if panel { "panel" } else { "half-sidebar" };
        rt.set_keyboard_inset(keyboard);
        settle(&mut rt);
        let keys = UPRIGHT.1 - keyboard;
        assert!(shown(&rt, side));
        let low: Vec<_> = rt.elements_at(UPRIGHT.0 / 2.0, keys + 20.0).into_iter().map(|e| e.path().to_string()).filter(|p| p.contains(&format!("/{side}/"))).collect();
        assert_eq!(low, Vec::<String>::new());
        rt.set_keyboard_inset(0.0);
        settle(&mut rt);
        let list = if panel { "rail" } else { "sidebar-scroll" };
        rt.wheel(UPRIGHT.0 / 2.0, to + 200.0, -60.0);
        settle(&mut rt);
        let scrolled = rt.scroll_offset_f64(list).unwrap().1;
        assert!(panel || scrolled > 0.0, "the sidebar scrolls");
        rt.set_keyboard_inset(UPRIGHT.1 - to - 10.0);
        settle(&mut rt);
        let page = rect(&rt, "page");
        assert!(shown(&rt, side) && page[1] + page[3] <= to, "the message box stays above the keyboard");
        assert!(!rt.accessibility_json().to_string().contains(if panel { "\"Panel" } else { "\"Navigation\"" }), "what the keyboard covers isn't read");
        rt.set_keyboard_inset(0.0);
        settle(&mut rt);
        assert_eq!(rt.scroll_offset_f64(list).unwrap().1, scrolled, "{list} keeps its place under the keyboard");
    }
}

#[test]
fn a_page_under_the_sidebar_is_hidden_from_a_screen_reader() {
    if !isolated("narrow::a_page_under_the_sidebar_is_hidden_from_a_screen_reader") {
        return;
    }
    let dir = Dir::new("narrow-covered");
    let mut rt = opened(&dir, SIDEWAYS);
    go(&mut rt, Route::session("a"));
    rt.update(|s, _| s.ov.inspector.set_open(true));
    settle(&mut rt);
    let names = |rt: &mut Runtime<App>| rt.accessibility_json().to_string();
    assert!(names(&mut rt).contains("\"Send\""), "the message box is read while nothing covers it");
    press(&mut rt, "show-sidebar");
    assert!(shown(&rt, "sidebar-screen"));
    assert!(!names(&mut rt).contains("\"Send\""), "the covered page isn't read");
}

#[test]
fn a_picture_in_a_chat_shrinks_with_the_screen() {
    if !isolated("narrow::a_picture_in_a_chat_shrinks_with_the_screen") {
        return;
    }
    let dir = Dir::new("narrow-picture");
    let mut rt = opened(&dir, UPRIGHT);
    go(&mut rt, Route::session("a"));
    let picture = json!([{"id": "i1", "kind": "attachment", "role": "user", "attachment": {"id": "pic", "mediaType": "image/png", "width": 1600, "height": 900}}]);
    rt.update(move |s, _| {
        let pane = s.panes.get_mut("a").unwrap();
        pane.transcript.prepend(serde_json::from_value(picture).unwrap());
        pane.rebuild(&mut 0);
    });
    settle(&mut rt);
    let before = rect(&rt, "image-pic")[2];
    rt.set_viewport(PHONE, 1.0);
    settle(&mut rt);
    let after = rect(&rt, "image-pic")[2];
    assert!(before > PHONE.0 && after < PHONE.0, "{before} then {after}");
}

#[test]
fn menus_and_pickers_open_as_sheets_in_one_half_of_a_bent_phone() {
    if !isolated("narrow::menus_and_pickers_open_as_sheets_in_one_half_of_a_bent_phone") {
        return;
    }
    let dir = Dir::new("narrow-menus");
    let mut rt = opened(&dir, PHONE);
    type Set = fn(&mut App, bool);
    let session: Set = |s, on| s.menus.open = on.then(|| crate::ui::session_menu::Open { session: "a".into(), at: None, sub: true });
    let add: Set = |s, on| {
        s.ov.inspector.set_open(on);
        s.panel.adding = on;
    };
    let status: Set = |s, on| s.ov.list.status_open = on;
    let project: Set = |s, _| crate::over::projects::open_menu(s, "p1", None);
    for (route, set, sheet) in [
        (Route::session("a"), session, "session-menu-sheet"),
        (Route::session("a"), add, "panel-add-sheet"),
        (crate::over::sessions::route(), status, "status-filter-sheet"),
        (Route::project("p1"), project, "project-menu-sheet"),
    ] {
        go(&mut rt, route);
        rt.update(move |s, _| set(s, true));
        for (size, across) in [(PHONE, true), (PHONE, false), (UPRIGHT, true), (UPRIGHT, false), (SIDEWAYS, true), (SIDEWAYS, false)] {
            let (_, to) = bend(&mut rt, size, across);
            let at = rect(&rt, sheet);
            assert!(at[if across { 1 } else { 0 }] >= to && at[0] + at[2] <= size.0 && at[1] + at[3] <= size.1, "{sheet} {size:?} {across} {at:?}");
            let rows: Vec<_> = rt.elements().into_iter().filter(|e| e.path.contains(&format!("/{sheet}-body/")) && e.role == "button").collect();
            assert!(!rows.is_empty() && rows.iter().all(|r| r.rect[3] >= form::TARGET), "{sheet} {:?}", rows.iter().map(|r| (&r.path, r.rect)).collect::<Vec<_>>());
        }
        rt.update(move |s, _| set(s, false));
        settle(&mut rt);
        assert!(!shown(&rt, sheet));
    }
}

#[test]
fn a_menu_on_a_phone_does_what_was_tapped_and_closes_from_its_shade() {
    if !isolated("narrow::a_menu_on_a_phone_does_what_was_tapped_and_closes_from_its_shade") {
        return;
    }
    let dir = Dir::new("narrow-menu-tap");
    let mut rt = opened(&dir, PHONE);
    go(&mut rt, crate::over::sessions::route());
    press(&mut rt, "status-filter-trigger");
    assert!(shown(&rt, "status-filter-sheet"));
    press(&mut rt, "status-filter-1");
    assert!(rt.state.ov.list.status.is_some() && !rt.state.ov.list.status_open);
    press(&mut rt, "status-filter-trigger");
    rt.pointer_move(200.0, 30.0);
    rt.pointer_down(200.0, 30.0);
    rt.pointer_up(200.0, 30.0);
    settle(&mut rt);
    assert!(!rt.state.ov.list.status_open);
}

#[test]
fn a_sheet_on_a_phone_is_all_a_screen_reader_can_reach() {
    if !isolated("narrow::a_sheet_on_a_phone_is_all_a_screen_reader_can_reach") {
        return;
    }
    let dir = Dir::new("narrow-modal");
    let mut rt = opened(&dir, PHONE);
    let read = |rt: &mut Runtime<App>| rt.accessibility_json().to_string();
    go(&mut rt, crate::over::sessions::route());
    assert!(read(&mut rt).contains("Search chats"));
    press(&mut rt, "status-filter-trigger");
    let sheet = read(&mut rt);
    assert!(sheet.contains("Waiting on you") && !sheet.contains("Search chats"), "only the sheet is read: {sheet}");
    press(&mut rt, "status-filter-sheet-close");
    assert!(!rt.state.ov.list.status_open && read(&mut rt).contains("Search chats"));

    go(&mut rt, Route::session("a"));
    rt.update(|s, _| s.menus.open = Some(crate::ui::session_menu::Open { session: "a".into(), at: None, sub: true }));
    settle(&mut rt);
    let menu = read(&mut rt);
    assert!(menu.contains("Rename") && !menu.contains("\"Send\""), "only the menu is read");
    let rename = rt.elements().into_iter().find(|e| !e.exiting && e.role == "button" && e.label.as_deref().is_some_and(|l| l.starts_with("Rename"))).and_then(|e| e.key).unwrap();
    press(&mut rt, &rename);
    let dialog = read(&mut rt);
    assert!(shown(&rt, "rename") && !dialog.contains("\"Send\""), "{dialog}");
    rt.update(|s, _| s.ov.jump = None);
    settle(&mut rt);
}

#[test]
fn a_picker_over_a_sheet_is_the_only_thing_read_and_closing_it_returns_to_the_sheet() {
    if !isolated("narrow::a_picker_over_a_sheet_is_the_only_thing_read_and_closing_it_returns_to_the_sheet") {
        return;
    }
    let dir = Dir::new("narrow-nested");
    let mut rt = opened(&dir, PHONE);
    let read = |rt: &mut Runtime<App>| rt.accessibility_json().to_string();
    go(&mut rt, Route::Home);
    rt.update(crate::over::search::activity::open);
    settle(&mut rt);
    let sheet = read(&mut rt);
    assert!(sheet.contains("Search activity") && !sheet.contains("\"Back\""), "{sheet}");
    press(&mut rt, "activity-kind-trigger");
    let picker = read(&mut rt);
    assert!(shown(&rt, "activity-kind-sheet") && !picker.contains("Search activity"), "{picker}");
    let [_, y, _, _] = rect(&rt, "activity-kind-sheet-close");
    assert!(rt.elements_at(200.0, y + 10.0).iter().all(|e| !e.path().contains("/activity-input")), "the picker is on top");
    press(&mut rt, "activity-kind-sheet-close");
    assert!(!shown(&rt, "activity-kind-sheet") && read(&mut rt).contains("Search activity"));
}

fn same_title(id: &str, host: &str) -> Session {
    on_host(id, host, host)
}

fn on_host(id: &str, host: &str, name: &str) -> Session {
    session(id, 0, json!({"name": "Check the release notes", "host": {"id": host, "name": name}}))
}

#[test]
fn chats_that_share_a_title_on_computers_that_share_a_name_are_told_apart() {
    if !isolated("narrow::chats_that_share_a_title_on_computers_that_share_a_name_are_told_apart") {
        return;
    }
    let dir = Dir::new("narrow-twins");
    let rows = vec![on_host("a", "h1", "mac"), on_host("b", "h2", "mac")];
    let rt = runtime(app(rows.clone(), &dir), (1440.0, 900.0));
    let names = crate::shell::rows::alike(&rt.state, &rows);
    assert!(names.len() == 2 && names["a"] != names["b"], "{names:?}");
}

#[test]
fn return_in_jump_to_on_a_phone_opens_only_a_row_that_looks_chosen() {
    if !isolated("narrow::return_in_jump_to_on_a_phone_opens_only_a_row_that_looks_chosen") {
        return;
    }
    let dir = Dir::new("narrow-jump");
    let mut rt = opened(&dir, PHONE);
    rt.update(crate::over::open_jump);
    settle(&mut rt);
    let press_key = |rt: &mut Runtime<App>, key: Key| {
        rt.update(move |s, tx| {
            crate::over::jump::key(s, &KeyEvent { key: key.clone(), mods: Default::default() }, tx);
        });
        settle(rt);
    };
    press_key(&mut rt, Key::Enter);
    assert!(rt.state.ov.jump.is_some() && rt.state.route() == Some(&Route::Home), "nothing is marked, so nothing opens");
    let count = crate::over::jump::hit_keys(&rt.state).len();
    for key in [Key::Down, Key::Down, Key::Up] {
        press_key(&mut rt, key);
    }
    assert_eq!(rt.state.ov.jump_ix.1, 0);
    let first = crate::over::jump::hit_keys(&rt.state).remove(0);
    assert!(crate::over::jump::marked(&rt.state).is_some_and(|p| crate::over::jump::hit_key(&p) == first), "the first row stays marked after coming back to it");
    for _ in 1..count {
        press_key(&mut rt, Key::Down);
    }
    let last = crate::over::jump::hit_keys(&rt.state).pop().unwrap();
    let [_, y, _, h] = rect(&rt, &last);
    assert!(y + h <= PHONE.1, "the marked row is scrolled into view");
    press_key(&mut rt, Key::Enter);
    assert!(rt.state.ov.jump.is_none() || rt.state.route() != Some(&Route::Home), "Return opens the marked row");
}

#[test]
fn chats_that_share_a_title_say_which_computer_they_are_on() {
    if !isolated("narrow::chats_that_share_a_title_say_which_computer_they_are_on") {
        return;
    }
    let dir = Dir::new("narrow-alike");
    for size in [(1440.0, 900.0), PHONE] {
        if size == PHONE {
            form::follow_width();
        }
        let mut rt = runtime(app(vec![same_title("a", "Studio"), same_title("b", "Laptop"), session("c", 0, json!({"name": "Alone", "host": {"id": "Studio", "name": "Studio"}}))], &dir), size);
        rt.update(|s, _| s.ov.groups.extend(s.ov.d.projects.iter().map(|p| (p.key.clone(), true)).chain([(String::new(), true)]).collect::<Vec<_>>()));
        settle(&mut rt);
        let names = |rt: &Runtime<App>| {
            let mut names: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref() == Some("computer")).filter_map(|e| e.text).map(|t| t.trim_end_matches(" · ").to_string()).collect();
            names.sort();
            names
        };
        if size == PHONE {
            press(&mut rt, "show-sidebar");
        }
        assert_eq!(names(&rt), ["Laptop", "Studio"], "{size:?}: only the two that share a title");
        assert!(rt.accessibility_json().to_string().contains("On Laptop"), "{size:?}");
        rt.update(|s, tx| {
            s.ov.drawer = Default::default();
            crate::over::open_jump(s, tx);
        });
        settle(&mut rt);
        assert!(names(&rt).iter().filter(|n| *n == "Laptop").count() >= 1, "{size:?}: Jump to says so too");
    }
}

#[test]
fn a_message_on_a_phone_shows_its_actions_when_tapped() {
    if !isolated("narrow::a_message_on_a_phone_shows_its_actions_when_tapped") {
        return;
    }
    let dir = Dir::new("narrow-tools");
    let mut rt = opened(&dir, PHONE);
    go(&mut rt, Route::session("a"));
    rt.update(|s, _| {
        let pane = s.panes.get_mut("a").unwrap();
        pane.transcript.prepend(serde_json::from_value(json!([{"id": "m1", "kind": "message", "role": "user", "text": "Fix the build"}, {"id": "m2", "kind": "message", "role": "assistant", "text": "Fixed it"}])).unwrap());
        pane.rebuild(&mut 0);
    });
    settle(&mut rt);
    let tap = |rt: &mut Runtime<App>, words: &str| {
        let r = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref() == Some(words)).unwrap_or_else(|| panic!("{words}")).rect;
        let (x, y) = (r[0] + 10.0, r[1] + r[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(rt);
    };
    assert!(!shown(&rt, "copy-m1") && !shown(&rt, "copy-m2"));
    tap(&mut rt, "Fix the build");
    assert!(rect(&rt, "copy-m1")[3] >= form::TARGET && shown(&rt, "edit-m1") && !shown(&rt, "copy-m2"));
    tap(&mut rt, "Fixed it");
    assert!(shown(&rt, "copy-m2") && !shown(&rt, "copy-m1"), "one message at a time");
    let ([_, y, _, h], [_, top, _, _]) = (rect(&rt, "copy-m2"), rect(&rt, "composer-row"));
    assert!(y + h <= top, "the actions of the newest message show above the message box");
    tap(&mut rt, "Fixed it");
    assert!(!shown(&rt, "copy-m2"));
}

#[test]
fn a_phone_says_sends_as_a_note_once_in_one_line_and_explains_it_when_tapped() {
    if !isolated("narrow::a_phone_says_sends_as_a_note_once_in_one_line_and_explains_it_when_tapped") {
        return;
    }
    let dir = Dir::new("narrow-note");
    form::follow_width();
    let mut rt = runtime(app(vec![session("a", 0, json!({"capabilities": {"send": true, "personMessage": "note"}}))], &dir), PHONE);
    go(&mut rt, Route::session("a"));
    let said = |rt: &Runtime<App>, words: &str| rt.elements().into_iter().filter(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(words))).count();
    assert_eq!((said(&rt, feed::notice::SENDS_AS_NOTE), said(&rt, "What you write reaches")), (1, 0));
    assert_eq!(rect(&rt, "turn-notice-more")[3], form::TARGET);
    press(&mut rt, "turn-notice-more");
    assert_eq!((said(&rt, feed::notice::SENDS_AS_NOTE), said(&rt, "What you write reaches")), (1, 1));
    press(&mut rt, "turn-notice-close");
    assert!(!shown(&rt, "turn-notice") && shown(&rt, "sends-as-note"), "once hidden, the short line under the box still says it");
}

#[test]
fn a_phone_offers_calls_from_home_and_from_a_chat_as_a_window_does() {
    if !isolated("narrow::a_phone_offers_calls_from_home_and_from_a_chat_as_a_window_does") {
        return;
    }
    let dir = Dir::new("narrow-calls");
    let calls = |rt: &mut Runtime<App>| {
        rt.update(|s, _| s.sessions = vec![session("a", 0, json!({"surface": "codex"}))].into());
        go(rt, Route::Home);
        let talk = shown(rt, "talk");
        go(rt, Route::session("a"));
        rt.update(|s, _| s.menus.open = Some(crate::ui::session_menu::Open { session: "a".into(), at: None, sub: true }));
        settle(rt);
        let menu = rt.accessibility_json().to_string();
        assert!(menu.contains("Rename"), "{menu}");
        (talk, menu.contains("Call this chat"))
    };
    let mut desk = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    assert_eq!(calls(&mut desk), (true, true));
    let mut phone = opened(&dir, PHONE);
    assert_eq!(calls(&mut phone), (true, true));
}

#[test]
fn every_button_on_a_phone_is_big_enough_for_a_finger() {
    if !isolated("narrow::every_button_on_a_phone_is_big_enough_for_a_finger") {
        return;
    }
    let dir = Dir::new("narrow-targets");
    let mut rt = opened(&dir, PHONE);
    rt.update(|s, _| {
        s.sessions = vec![session("a", 0, json!({"capabilities": {"send": true, "model": true, "compact": true}})), session("b", 1, json!({}))].into();
        s.hosts.connected(session_rows::settings_daemon());
        (s.fixtures, s.snapshots) = (None, 1);
    });
    let mut small = std::collections::BTreeSet::new();
    let mut look = |rt: &Runtime<App>, page: &str| {
        for e in rt.elements().into_iter().filter(|e| !e.exiting && ["button", "link", "combobox", "menuitem", "tab"].contains(&&*e.role) && e.rect[3] > 0.0 && e.rect[3] < form::TARGET - 0.5) {
            small.insert(format!("{page}: {:?} {:?} {}x{}", e.key, e.label.or(e.text), e.rect[2].round(), e.rect[3].round()));
        }
    };
    look(&rt, "home");
    press(&mut rt, "show-sidebar");
    look(&rt, "sidebar");
    for (page, route) in [("chats", crate::over::sessions::route()), ("project", Route::project("p1")), ("chat", Route::session("a")), ("apps", Route::Apps), ("new chat", Route::NewSession { project: None })].into_iter().chain(project_pages()) {
        go(&mut rt, route);
        look(&rt, page);
    }
    go(&mut rt, Route::session("a"));
    press(&mut rt, "show-panel");
    let started = std::time::Instant::now();
    while !shown(&rt, "chip-model-trigger") {
        assert!(started.elapsed() < WAIT, "the panel never showed the model row");
        std::thread::sleep(std::time::Duration::from_millis(5));
        settle(&mut rt);
    }
    assert!(shown(&rt, "compact"));
    look(&rt, "panel");
    press(&mut rt, "close-panel");
    rt.update(|s, tx| crate::over::open_jump(s, tx));
    settle(&mut rt);
    look(&rt, "jump to");
    assert!(small.is_empty(), "{}", small.into_iter().collect::<Vec<_>>().join("\n"));
}

fn project_pages() -> [(&'static str, Route); 2] {
    use agenthail_ui::nav::ProjectView;
    [("decisions", ProjectView::Decisions), ("work", ProjectView::Work)].map(|(page, view)| (page, Route::Project { key: "p1".into(), view }))
}

fn whole_labels(rt: &Runtime<App>, key: &str) {
    let label = rune_kit::Kit::neutral(true).with_text_scale(form::text_scale()).ty.ui;
    for e in rt.elements().iter().filter(|e| !e.exiting && e.path.contains(key)) {
        let Some(text) = e.text.as_deref() else { continue };
        assert!(e.rect[2] >= rune::text::advance(text, label) - 1.0, "{text:?} is cut in {key}: {:?}", e.rect);
    }
}

#[test]
fn a_page_title_on_a_phone_never_runs_under_its_buttons() {
    if !isolated("narrow::a_page_title_on_a_phone_never_runs_under_its_buttons") {
        return;
    }
    let dir = Dir::new("narrow-titles");
    let mut rt = opened(&dir, PHONE);
    let item = zk("p1", "W1");
    rt.update({
        let item = item.clone();
        move |s, _| {
            for p in &mut s.ov.d.projects {
                p.name = "A project whose name is far too long for the top of a phone".into();
            }
            let work = feed::derive::Work { id: "W1".into(), text: "A work item whose title is far too long for the top of a phone".into(), state: "in_review".into(), phase: "check".into(), description: format!("Run {}", "module::".repeat(20)), project: "p1".into(), ledger_key: "p1".into(), ..Default::default() };
            s.ov.d.work.insert(item, work.into());
        }
    });
    for (page, route) in [("chat", Route::session("a")), ("project", Route::project("p1")), ("work item", Route::Work { key: item })].into_iter().chain(project_pages()) {
        go(&mut rt, route);
        let [x, _, w, _] = rect(&rt, "page-title");
        let over: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("/page-title/") && e.rect[0] + e.rect[2] > x + w + 0.5).map(|e| (e.path, e.rect)).collect();
        assert!(rt.elements().iter().any(|e| e.path.contains("/page-title/")), "{page} has a title");
        assert!(over.is_empty() && x + w <= PHONE.0, "{page}: {over:?}");
        let wide: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && e.text.is_some() && e.rect[0] + e.rect[2] > PHONE.0 + 0.5).map(|e| (e.text, e.rect)).collect();
        assert!(wide.is_empty(), "{page} runs off the screen: {wide:?}");
        assert!(!rt.elements().iter().any(|e| !e.exiting && matches!(e.text.as_deref(), Some("⌘" | "C" | "J"))), "{page} shows no keyboard hints");
        whole_labels(&rt, "lanes-filter");
    }
}

#[test]
fn new_chat_on_a_phone_opens_with_the_keyboard_down_and_fields_as_wide_as_the_page() {
    if !isolated("narrow::new_chat_on_a_phone_opens_with_the_keyboard_down_and_fields_as_wide_as_the_page") {
        return;
    }
    let dir = Dir::new("narrow-new-chat");
    let mut rt = opened(&dir, PHONE);
    rt.update(|s, tx| crate::ui::new_session::open(s, Default::default(), tx));
    settle(&mut rt);
    let focused = |rt: &mut Runtime<App>| {
        rt.key(KeyEvent { key: Key::Text("x".into()), mods: Default::default() });
        settle(rt);
        crate::ui::new_session::place_for_test(&rt.state).is_some_and(|(_, message, _)| !message.is_empty())
    };
    assert!(!focused(&mut rt), "nothing is typed until a field is tapped");
    for key in ["new-session-place", "new-session-options", "new-session-message"] {
        let [x, _, w, h] = rect(&rt, key);
        assert_eq!((x, w), (16.0, PHONE.0 - 32.0), "{key}");
        assert!(h >= form::TARGET, "{key}: {h}");
    }
    assert_eq!(rt.elements().iter().filter(|e| !e.exiting && e.text.as_deref() == Some("New chat")).count(), 1, "the page is named once, in its bar");
    press(&mut rt, "new-session-message");
    assert!(focused(&mut rt));
}

#[test]
fn decisions_on_a_phone_stay_inside_its_width_and_keep_each_age_whole() {
    if !isolated("narrow::decisions_on_a_phone_stay_inside_its_width_and_keep_each_age_whole") {
        return;
    }
    let dir = Dir::new("narrow-decisions");
    let mut rt = opened(&dir, PHONE);
    rt.update(|s, _| {
        for p in &mut s.ov.d.projects {
            p.name = "A project whose name is far too long for a phone".into();
        }
        let decision = serde_json::from_value(json!({"key": "ask:q1", "group": "waiting", "sessionId": "a", "sessionAlias": "a-helper-with-a-very-long-name", "projectId": "p1", "kind": "ask", "reason": "Which one?", "since": "2026-11-27T08:58:00Z", "answerable": true, "requests": []})).unwrap();
        s.ov.inbox.inbox = Some(feed::decisions::Inbox { decisions: vec![decision], read: vec![String::new()], decided: vec![String::new()], ..Default::default() });
    });
    for route in [Route::Project { key: "p1".into(), view: agenthail_ui::nav::ProjectView::Decisions }, Route::Home] {
        go(&mut rt, route.clone());
        let elements: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && e.text.is_some() && e.rect[2] > 0.0).collect();
        let wide: Vec<_> = elements.iter().filter(|e| e.rect[0] + e.rect[2] > PHONE.0 - 15.5 && !e.path.contains("page-title")).map(|e| (&e.text, e.rect)).collect();
        assert!(wide.is_empty(), "{route:?}: {wide:?}");
        let age = elements.iter().find(|e| e.path.contains("ask-card-") && e.text.as_deref().is_some_and(|t| t.starts_with("· ")));
        let age = age.unwrap_or_else(|| panic!("{route:?} shows the decision's age"));
        let whole = rune::text::advance(age.text.as_deref().unwrap(), rune_kit::Kit::neutral(true).with_text_scale(form::text_scale()).text(agenthail_ui::theme::META));
        assert!(age.rect[2] >= whole - 1.0, "{route:?}: {:?} is {} of {whole}", age.text, age.rect[2]);
    }
}

fn covered(bounds: [f32; 4]) -> DisplayFeature {
    DisplayFeature::fold(bounds, DisplayFeatureOrientation::Vertical, DisplayFeatureState::Flat).with_occlusion(rune::DisplayFeatureOcclusion::Full)
}

#[test]
fn a_message_box_below_the_clock_is_as_wide_as_the_screen_and_a_long_draft_stays_under_it() {
    if !isolated("narrow::a_message_box_below_the_clock_is_as_wide_as_the_screen_and_a_long_draft_stays_under_it") {
        return;
    }
    let dir = Dir::new("narrow-clock");
    let (w, h, clock, clock_bottom) = (466.0, 678.0, 84.0, 174.0);
    let mut rt = opened(&dir, (w, h));
    rt.update(|s, _| {
        for p in &mut s.ov.d.projects {
            p.lead = Some("b".into());
        }
    });
    rt.set_safe_area([0.0, clock, 34.0, 0.0]);
    rt.set_display_features([covered([400.0, 29.0, 37.0, 37.0]), covered([w - clock, 0.0, clock, clock_bottom])]);
    for route in [Route::session("a"), Route::project("p1")] {
        go(&mut rt, route.clone());
        for keyboard in [0.0, 335.0] {
            rt.set_keyboard_inset(keyboard);
            for draft in ["", &"a line of a long draft\n".repeat(30)] {
                rt.update({
                    let draft = draft.to_string();
                    move |s, _| crate::ui::paste::set_composer(s, &draft)
                });
                settle(&mut rt);
                let [x, y, wide, tall] = rect(&rt, "composer-box");
                let edge = if matches!(route, Route::Session { .. }) { crate::ui::chat_look::COLUMN_PAD } else { 16.0 };
                assert_eq!((x, x + wide), (edge, w - edge), "{route:?}: the box shares the page's text edges");
                assert!(y >= clock_bottom && y + tall <= h - keyboard, "{route:?} with a keyboard of {keyboard}: {y} {tall}");
            }
        }
        rt.set_keyboard_inset(0.0);
        for e in rt.elements().iter().filter(|e| !e.exiting && e.text.is_some() && e.rect[1] < clock_bottom) {
            assert!(e.rect[0] + e.rect[2] <= w - clock + 0.5, "{route:?}: {:?} runs under the clock: {:?}", e.text, e.rect);
        }
    }
    go(&mut rt, Route::Sessions { filter: Default::default(), project: None });
    assert!(shown(&rt, "chats-scope"));
    whole_labels(&rt, "chats-scope");

    rt.set_viewport(SIDEWAYS, 1.0);
    rt.set_display_features([covered([SIDEWAYS.0 - clock, 0.0, clock, clock_bottom])]);
    rt.update(|s, _| crate::ui::paste::set_composer(s, ""));
    for route in [Route::session("a"), Route::project("p1")] {
        go(&mut rt, route.clone());
        let ([x, _, wide, _], [page, _, all, _]) = (rect(&rt, "composer-box"), rect(&rt, "main-pane"));
        assert!(x >= page && x + wide <= page + all, "{route:?} on an open phone: {x} {wide} in {page} {all}");
        assert!(page + all <= SIDEWAYS.0 - clock);
    }
}

#[test]
fn a_finger_beside_the_clock_scrolls_the_page_and_a_tap_there_does_nothing() {
    if !isolated("narrow::a_finger_beside_the_clock_scrolls_the_page_and_a_tap_there_does_nothing") {
        return;
    }
    let dir = Dir::new("narrow-beside-clock");
    let (w, h, clock) = (466.0, 330.0, 84.0);
    form::follow_width();
    let ids: Vec<String> = ["a", "b"].into_iter().map(String::from).chain((0..24).map(|i| format!("c{i}"))).collect();
    let mut rt = runtime(app(sessions(&ids.iter().map(String::as_str).collect::<Vec<_>>()), &dir), (w, h));
    rt.update(|s, _| crate::shell::narrow::launched(s));
    rt.set_safe_area([0.0, clock, 34.0, 0.0]);
    rt.set_display_features([covered([w - clock, 0.0, clock, 100.0])]);
    let work = feed::derive::Work { id: "W1".into(), text: "A work item".into(), state: "in_review".into(), phase: "check".into(), description: "A line about the work.\n\n".repeat(30), project: "p1".into(), ledger_key: "p1".into(), ..Default::default() };
    rt.update(move |s, _| {
        let alpha = s.ov.d.projects[0].clone();
        s.ov.d.projects.extend((2..10).map(|i| crate::over::Project { key: format!("p{i}"), ..alpha.clone() }));
        s.ov.d.work.insert(zk("p1", "W1"), work.into());
        crate::load_pane(s, "a");
        let said: Vec<_> = (0..30).map(|i| json!({"id": format!("m{i}"), "kind": "message", "role": "user", "text": format!("Message {i}")})).collect();
        if let Some(pane) = s.panes.get_mut("a") {
            pane.transcript.prepend(serde_json::from_value(said.into()).unwrap());
            pane.rebuild(&mut 0);
        }
    });
    let mut at = 0.0;
    let mut stroke = |rt: &mut Runtime<App>, from: f32, to: f32| {
        at += 1.0;
        let x = w - clock / 2.0;
        rt.touch(7, rune::TouchPhase::Started, x, from, at);
        for i in 1..=10 {
            at += 0.03;
            rt.touch(7, rune::TouchPhase::Moved, x, from + (to - from) * i as f32 / 10.0, at);
            rt.frame(DT);
        }
        at += 0.3;
        rt.touch(7, rune::TouchPhase::Moved, x, to, at);
        rt.touch(7, rune::TouchPhase::Ended, x, to, at + 0.01);
        settle(rt);
    };
    let pages = [
        (Route::Home, "home-page"),
        (Route::Work { key: zk("p1", "W1") }, "work-p1-W1"),
        (Route::session("a"), "transcript-a"),
        (Route::Sessions { filter: Default::default(), project: None }, "sessions"),
    ];
    go(&mut rt, Route::project("p1"));
    let [_, y, wide, tall] = rect(&rt, "board");
    assert_eq!(wide, w, "the project page runs below the clock to the edge");
    let before = rt.scroll_offset_f64("board").unwrap().1;
    stroke(&mut rt, y + tall * 0.6, y + tall * 0.1);
    assert!((rt.scroll_offset_f64("board").unwrap().1 - before).abs() > 20.0, "the project page scrolls from beside the clock");
    let mut tried = |rt: &mut Runtime<App>, list: &str| {
        let [x, y, wide, tall] = rect(rt, list);
        assert_eq!(x + wide, w, "{list} takes a finger as far as the edge");
        let end = rt.scroll_offset_f64(list).unwrap().1 > 0.0;
        let (low, high) = (y + tall * 0.6, y + tall * 0.1);
        let before = rt.scroll_offset_f64(list).unwrap().1;
        if end { stroke(rt, high, low) } else { stroke(rt, low, high) }
        let after = rt.scroll_offset_f64(list).unwrap().1;
        assert!((after - before).abs() > 20.0, "{list} scrolls: {before} to {after}");
        assert!(rt.presented("clock-band").is_some(), "{list}: what scrolls beside the clock is covered");
        let (route, drawer) = (rt.state.route().cloned(), rt.state.ov.drawer.open);
        for part in [0.1, 0.5, 0.9] {
            let (x, y) = (w - clock / 2.0, y + (form::clock_bottom() - y) * part);
            rt.touch(8, rune::TouchPhase::Started, x, y, 1000.0);
            rt.touch(8, rune::TouchPhase::Ended, x, y, 1000.05);
            settle(rt);
        }
        assert_eq!((rt.state.route().cloned(), rt.state.ov.drawer.open), (route, drawer), "{list}: a tap opened something");
    };
    for (route, list) in pages {
        go(&mut rt, route);
        if list == "sessions" {
            super::phone_frame::with_rows(&mut rt, "chats");
        }
        tried(&mut rt, list);
    }
    rt.update(|s, _| s.ov.drawer.open = true);
    settle(&mut rt);
    tried(&mut rt, "sidebar-scroll");
    rt.update(|s, _| s.ov.drawer.open = false);
    go(&mut rt, Route::session("a"));
    super::panel_card::with_an_edit(&mut rt, "a");
    rt.update(|s, _| {
        let lines: String = (0..200).map(|i| format!("line {i}\n")).collect();
        s.diff.set_files(vec![rune_kit::diff::FileDiff::from_texts("notes.md", "", &lines)]);
        s.ov.inspector.set_open(true);
        crate::ui::panel::select(s, crate::ui::panel::CHANGES);
    });
    settle(&mut rt);
    let [x, y, wide, tall] = rect(&rt, "changes-panel");
    let first = rect(&rt, "diff")[1];
    assert!(x + wide == w && first >= form::clock_bottom() - 0.5, "the changes are full width and start below the clock: {:?}, {first}", [x, y, wide, tall]);
    let at = |rt: &Runtime<App>| rt.scroll_offset_f64("diff/scroll").unwrap().1;
    stroke(&mut rt, y + tall * 0.8, y + tall * 0.2);
    let down = at(&rt);
    assert!(down > 20.0, "the changes scroll from beside the clock: {down}");
    stroke(&mut rt, y + tall * 0.4, y + tall * 0.9);
    assert!(at(&rt) < down - 20.0, "and back: {down} to {}", at(&rt));
}

#[test]
fn a_finger_beside_the_clock_scrolls_an_open_or_bent_phone_and_a_tap_there_does_nothing() {
    if !isolated("narrow::a_finger_beside_the_clock_scrolls_an_open_or_bent_phone_and_a_tap_there_does_nothing") {
        return;
    }
    let dir = Dir::new("narrow-beside-clock-open");
    let ((w, h), clock) = (SIDEWAYS, 84.0);
    form::follow_width();
    let ids: Vec<String> = ["a", "b"].into_iter().map(String::from).chain((0..40).map(|i| format!("c{i}"))).collect();
    let mut rt = runtime(app(sessions(&ids.iter().map(String::as_str).collect::<Vec<_>>()), &dir), SIDEWAYS);
    rt.update(|s, _| crate::shell::narrow::launched(s));
    let work = feed::derive::Work { id: "W1".into(), text: "A work item".into(), state: "in_review".into(), phase: "check".into(), proof: (0..60).map(|i| feed::derive::proof::Step { title: format!("Check {i}"), ..Default::default() }).collect(), project: "p1".into(), ledger_key: "p1".into(), ..Default::default() };
    rt.update(move |s, _| {
        for i in 0..40 {
            let id = format!("L{i}");
            s.ov.d.work.insert(zk("p1", &id), feed::derive::Work { id: id.clone(), text: format!("Piece {i}"), ..work.clone() }.into());
        }
        s.ov.d.work.insert(zk("p1", "W1"), work.into());
        s.ov.lanes.insert("p1".into(), Some(1));
        crate::load_pane(s, "a");
        let said: Vec<_> = (0..60).map(|i| json!({"id": format!("m{i}"), "kind": "message", "role": "user", "text": format!("Message {i}")})).collect();
        if let Some(pane) = s.panes.get_mut("a") {
            pane.transcript.prepend(serde_json::from_value(said.into()).unwrap());
            pane.rebuild(&mut 0);
        }
    });
    super::panel_card::with_an_edit(&mut rt, "a");
    let x = w - clock / 2.0;
    let mut at = 0.0;
    let mut tried = |rt: &mut Runtime<App>, strip: &str, list: &str| {
        let [left, y, wide, tall] = rect(rt, strip);
        assert!(left + wide == w && wide == clock && tall > 200.0, "{strip} fills the column: {:?}", [left, y, wide, tall]);
        let before = rt.scroll_offset_f64(list).unwrap_or_else(|| panic!("{list} is on screen")).1;
        let way = if before > 0.0 { 1.0 } else { -1.0 };
        let (from, by) = (y + tall * 0.5, way * tall * 0.3);
        at += 10.0;
        rt.touch(7, rune::TouchPhase::Started, x, from, at);
        for i in 1..=10 {
            rt.touch(7, rune::TouchPhase::Moved, x, from + by * i as f32 / 10.0, at + 0.03 * i as f64);
            rt.frame(DT);
        }
        rt.touch(7, rune::TouchPhase::Ended, x, from + by, at + 0.31);
        settle(rt);
        let moved = rt.scroll_offset_f64(list).unwrap().1 - before;
        assert!(moved.abs() > 20.0 && (moved < 0.0) == (way > 0.0), "{list} follows the finger from {strip}: {moved}");
        let was = (rt.state.route().cloned(), rt.state.ov.drawer.open, rt.state.ov.inspector.is_open());
        for part in [0.1, 0.5, 0.9] {
            rt.touch(8, rune::TouchPhase::Started, x, y + tall * part, at + 5.0 + part as f64);
            rt.touch(8, rune::TouchPhase::Ended, x, y + tall * part, at + 5.05 + part as f64);
            settle(rt);
        }
        assert_eq!((rt.state.route().cloned(), rt.state.ov.drawer.open, rt.state.ov.inspector.is_open()), was, "{strip}: a tap did something");
    };
    for across in [None, Some(false), Some(true)] {
        rt.set_safe_area([0.0, clock, 34.0, 0.0]);
        let fold = across.map(|across| {
            let middle = if across { h } else { w } / 2.0 - 10.0;
            let (bounds, way) = if across { ([0.0, middle, w, 20.0], DisplayFeatureOrientation::Horizontal) } else { ([middle, 0.0, 20.0, h], DisplayFeatureOrientation::Vertical) };
            DisplayFeature::fold(bounds, way, DisplayFeatureState::HalfOpened)
        });
        rt.set_display_features(fold.into_iter().chain([covered([w - clock, 0.0, clock, 100.0])]).collect::<Vec<_>>());
        rt.update(|s, _| s.ov.inspector.set_open(false));
        let page = if across.is_none() { "wide-beside-clock" } else { "page-beside-clock" };
        for (route, list) in [(Route::Work { key: zk("p1", "W1") }, "work-p1-W1"), (Route::session("a"), "transcript-a"), (Route::Project { key: "p1".into(), view: agenthail_ui::nav::ProjectView::Work }, "lanes")] {
            go(&mut rt, route);
            tried(&mut rt, page, list);
        }
        if across == Some(true) {
            tried(&mut rt, "side-beside-clock", "sidebar-scroll");
        }
        go(&mut rt, Route::session("a"));
        rt.update(|s, _| {
            s.ov.inspector.set_open(true);
            crate::ui::panel::select(s, crate::ui::panel::CHANGES);
        });
        settle(&mut rt);
        rt.update(|s, _| {
            let lines: String = (0..200).map(|i| format!("line {i}\n")).collect();
            s.diff.set_files(vec![rune_kit::diff::FileDiff::from_texts("notes.md", "", &lines)]);
        });
        settle(&mut rt);
        tried(&mut rt, if across.is_none() { "wide-beside-clock" } else { "side-beside-clock" }, "diff/scroll");
    }
}

#[test]
fn the_strip_beside_the_clock_names_the_list_each_page_shows() {
    if !isolated("narrow::the_strip_beside_the_clock_names_the_list_each_page_shows") {
        return;
    }
    let dir = Dir::new("narrow-beside-clock-lists");
    let mut rt = opened(&dir, SIDEWAYS);
    rt.update(|s, _| {
        let work = feed::derive::Work { id: "W1".into(), text: "A work item".into(), project: "p1".into(), ledger_key: "p1".into(), ..Default::default() };
        s.ov.d.work.insert(zk("p1", "W1"), work.into());
        crate::load_pane(s, "a");
        if let Some(pane) = s.panes.get_mut("a") {
            pane.transcript.prepend(serde_json::from_value(json!([{"id": "m1", "kind": "message", "role": "user", "text": "Hello"}])).unwrap());
            pane.rebuild(&mut 0);
        }
    });
    let project = |view| Route::Project { key: "p1".into(), view };
    use agenthail_ui::nav::ProjectView;
    for route in [Route::Home, Route::project("p1"), project(ProjectView::Work), project(ProjectView::Decisions), Route::Work { key: zk("p1", "W1") }, Route::session("a"), Route::Sessions { filter: Default::default(), project: None }, Route::Apps, Route::NewSession { project: None }] {
        go(&mut rt, route.clone());
        let Some(crate::shell::beside::Under::List(list)) = crate::shell::beside::page(&rt.state) else { panic!("{route:?} names a list") };
        assert!(rt.scroll_offset_f64(&list).is_some(), "{route:?}: {list} is not a list on the page");
    }
    go(&mut rt, Route::session("a"));
    rt.update(|s, _| s.ov.inspector.set_open(true));
    settle(&mut rt);
    let Some(crate::shell::beside::Under::List(list)) = crate::shell::beside::panel(&rt.state) else { panic!("the panel names a list") };
    assert!(rt.scroll_offset_f64(&list).is_some(), "{list} is not a list in the panel");
}

#[test]
fn a_touch_on_an_empty_part_of_the_panel_leaves_it_open() {
    if !isolated("narrow::a_touch_on_an_empty_part_of_the_panel_leaves_it_open") {
        return;
    }
    let dir = Dir::new("narrow-panel-empty");
    let mut at = 0.0;
    for size in [PHONE, (466.0, 678.0), UPRIGHT] {
        let mut rt = opened(&dir, size);
        if size.0 == 466.0 {
            rt.set_safe_area([0.0, 84.0, 34.0, 0.0]);
            rt.set_display_features([covered([382.0, 0.0, 84.0, 174.0])]);
        }
        go(&mut rt, Route::session("a"));
        for tab in [crate::ui::panel::OVERVIEW, crate::ui::panel::CHANGES] {
            rt.update(move |s, _| {
                s.ov.inspector.set_open(true);
                crate::ui::panel::select(s, tab);
            });
            settle(&mut rt);
            let [x, y, wide, tall] = rect(&rt, "panel-sheet");
            for (across, moved) in [(0.5, 0.0), (0.95, 0.0), (0.5, -60.0), (0.95, -60.0), (0.95, 60.0)] {
                let (x, y) = (x + wide * across, y + tall * 0.8);
                at += 1.0;
                rt.touch(9, rune::TouchPhase::Started, x, y, at);
                rt.frame(DT);
                if moved != 0.0 {
                    rt.touch(9, rune::TouchPhase::Moved, x, y + moved, at + 0.2);
                    rt.frame(DT);
                }
                rt.touch(9, rune::TouchPhase::Ended, x, y + moved, at + 0.4);
                settle(&mut rt);
                assert!(rt.state.ov.inspector.is_open(), "{size:?} {tab:?}: a touch at {across} moved by {moved} closed the panel");
            }
        }
        if size.0 < 600.0 {
            rt.touch(9, rune::TouchPhase::Started, size.0 / 3.0, 4.0, at + 1.0);
            rt.touch(9, rune::TouchPhase::Ended, size.0 / 3.0, 4.0, at + 1.1);
            settle(&mut rt);
            assert!(!rt.state.ov.inspector.is_open(), "{size:?}: a tap on the page above the sheet still closes it");
        }
    }
}

#[test]
fn a_touch_anywhere_beside_the_attach_button_puts_the_caret_in_the_message() {
    if !isolated("narrow::a_touch_anywhere_beside_the_attach_button_puts_the_caret_in_the_message") {
        return;
    }
    let dir = Dir::new("narrow-field");
    let mut rt = opened(&dir, PHONE);
    rt.update(|s, _| {
        for p in &mut s.ov.d.projects {
            p.lead = Some("b".into());
        }
    });
    let mut at = 0.0;
    for route in [Route::session("a"), Route::project("p1")] {
        go(&mut rt, route.clone());
        for low in [false, true] {
            rt.update(|s, _| s.chat_mut().composer.focused = false);
            settle(&mut rt);
            let [x, y, w, h] = rect(&rt, "composer-row");
            let (x, y) = (x + w / 2.0, if low { y + h - 8.0 } else { y + 8.0 });
            at += 1.0;
            rt.touch(1, rune::TouchPhase::Started, x, y, at);
            rt.touch(1, rune::TouchPhase::Ended, x, y, at + 0.05);
            settle(&mut rt);
            assert!(rt.state.chat().composer.focused, "{route:?} at {x},{y}");
        }
    }
}

#[test]
fn an_open_phones_toolbar_keeps_clear_of_its_camera() {
    if !isolated("narrow::an_open_phones_toolbar_keeps_clear_of_its_camera") {
        return;
    }
    let dir = Dir::new("narrow-camera");
    let mut rt = opened(&dir, SIDEWAYS);
    rt.set_safe_area([20.0, 0.0, 20.0, 0.0]);
    for camera in [[884.0, 29.0, 37.0, 37.0], [30.0, 29.0, 37.0, 37.0], [30.0, 603.0, 37.0, 37.0]] {
        rt.set_display_features([covered(camera)]);
        for (route, sidebar, panel) in [(Route::Home, true, false), (Route::Home, false, false), (Route::session("a"), true, false), (Route::session("a"), true, true)] {
            go(&mut rt, route.clone());
            rt.update(move |s, _| {
                s.ov.sidebar.set_open(sidebar);
                s.ov.inspector.set_open(panel);
            });
            settle(&mut rt);
            let [cx, cy, cw, ch] = camera;
            let under: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && (e.text.is_some() || e.role == "button") && !e.path.contains("sidebar-list") && (panel || !e.path.contains("inspector")) && e.rect[0] < cx + cw && e.rect[0] + e.rect[2] > cx && e.rect[1] < cy + ch && e.rect[1] + e.rect[3] > cy).map(|e| (e.path, e.rect)).collect();
            assert!(under.is_empty(), "{route:?} sidebar {sidebar} panel {panel} camera {camera:?}: {under:?}");
        }
    }
}

#[test]
fn an_open_phone_fits_every_choice_of_works_filter_and_its_sidebar() {
    if !isolated("narrow::an_open_phone_fits_every_choice_of_works_filter_and_its_sidebar") {
        return;
    }
    let dir = Dir::new("narrow-open-fits");
    let mut rt = opened(&dir, SIDEWAYS);
    rt.update(|s, _| {
        let work = feed::derive::Work { id: "W1".into(), text: "A work item".into(), state: "in_review".into(), phase: "check".into(), project: "p1".into(), ledger_key: "p1".into(), ..Default::default() };
        s.ov.d.work.insert(zk("p1", "W1"), work.into());
    });
    let clock = 84.0;
    for (size, safe) in [(UPRIGHT, [82.0, 0.0, 34.0, 0.0]), (SIDEWAYS, [0.0, clock, 20.0, 0.0])] {
        rt.set_viewport(size, 1.0);
        rt.set_safe_area(safe);
        settle(&mut rt);
        go(&mut rt, Route::Project { key: "p1".into(), view: agenthail_ui::nav::ProjectView::Work });
        let ([x, _, w, _], [page, _, all, _]) = (rect(&rt, "lanes-filter"), rect(&rt, if size == SIDEWAYS { "main-pane" } else { "page" }));
        assert!(x >= page && x + w <= page + all + 0.5, "{size:?}: the filter {x} {w} fits the page {page} {all}");
        whole_labels(&rt, "lanes-filter");
    }
    assert_eq!(rt.state.ov.sidebar.width(), rt.state.ov.sidebar.default_width(), "the sidebar keeps its width beside the page");
    rt.update(|s, tx| crate::ui::new_session::open(s, Default::default(), tx));
    settle(&mut rt);
    let ([x, _, w, _], [page, _, all, _]) = (rect(&rt, "new-session-message"), rect(&rt, "main-pane"));
    assert!(x >= page + 16.0 && x + w <= page + all - 16.0, "New chat's message fits beside the sidebar: {x} {w} in {page} {all}");
}

#[test]
fn a_phones_button_icons_grow_with_its_text() {
    if !isolated("narrow::a_phones_button_icons_grow_with_its_text") {
        return;
    }
    let dir = Dir::new("narrow-icons");
    let _rt = opened(&dir, PHONE);
    let sized = |scale: f32| {
        let m = crate::look::finger_sized(rune_kit::Kit::neutral(true).with_text_scale(scale)).metrics;
        let (push, square) = (m.button.unwrap().small, m.icon_button.unwrap().small);
        assert!(push.height >= form::TARGET && square.size >= form::TARGET, "{scale}: {} {}", push.height, square.size);
        (push.icon, square.icon)
    };
    let (small, large) = (sized(1.0), sized(1.6));
    assert!(large.0 > small.0 * 1.4 && large.1 > small.1 * 1.4, "{small:?} {large:?}");
}

#[test]
fn an_unbroken_word_in_a_work_item_wraps_on_a_phone_and_is_left_whole_on_a_desktop() {
    if !isolated("narrow::an_unbroken_word_in_a_work_item_wraps_on_a_phone_and_is_left_whole_on_a_desktop") {
        return;
    }
    let long = format!("Run {}", "module::".repeat(80));
    let tall = |rt: &mut Runtime<App>| {
        let work = feed::derive::Work { id: "W1".into(), text: "A work item".into(), state: "in_review".into(), phase: "check".into(), description: long.clone(), project: "p1".into(), ledger_key: "p1".into(), ..Default::default() };
        rt.update(move |s, _| {
            s.ov.d.work.insert(zk("p1", "W1"), work.into());
        });
        go(rt, Route::Work { key: zk("p1", "W1") });
        rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref() == Some(long.as_str())).expect("the description is on screen").rect[3]
    };
    let dir = Dir::new("narrow-long-word");
    let mut desktop = runtime(app(sessions(&["a", "b"]), &dir), (1280.0, 800.0));
    settle(&mut desktop);
    let desktop = tall(&mut desktop);
    let phone = tall(&mut opened(&dir, PHONE));
    assert!(desktop <= 50.0, "a desktop keeps the word on its own line: {desktop}");
    assert!(phone > 200.0, "a phone breaks it: {phone}");
}

struct Finger(f64);

impl Finger {
    fn touch(&mut self, rt: &mut Runtime<App>, phase: rune::TouchPhase, x: f32, y: f32, dt: f64) {
        self.0 += dt;
        rt.touch(7, phase, x, y, self.0);
        rt.frame(DT);
        rt.frame(DT);
    }

    fn pull(&mut self, rt: &mut Runtime<App>, from: f32, to: f32, y: f32) {
        self.touch(rt, rune::TouchPhase::Started, from, y, 1.0);
        for i in 1..=10 {
            self.touch(rt, rune::TouchPhase::Moved, from + (to - from) * i as f32 / 10.0, y, 0.05);
        }
    }

    fn lift(&mut self, rt: &mut Runtime<App>, x: f32, y: f32) {
        self.touch(rt, rune::TouchPhase::Moved, x, y, 0.3);
        self.touch(rt, rune::TouchPhase::Ended, x, y, 0.01);
        std::thread::sleep(std::time::Duration::from_millis(350));
        settle(rt);
    }
}

#[test]
fn a_swipe_from_the_edge_carries_the_page_with_the_finger_over_the_one_before() {
    if !isolated("narrow::a_swipe_from_the_edge_carries_the_page_with_the_finger_over_the_one_before") {
        return;
    }
    let dir = Dir::new("narrow-swipe");
    let mut rt = opened(&dir, PHONE);
    let mut finger = Finger(0.0);
    go(&mut rt, Route::project("p1"));
    go(&mut rt, Route::session("a"));
    rt.update(|s, _| crate::ui::paste::set_composer(s, "a draft for a"));
    settle(&mut rt);
    let deep = crate::shell::narrow::depth(&rt.state);
    let (front, under) = (format!("page-{deep}"), format!("page-{}", deep - 1));
    assert!(!shown(&rt, &under));

    finger.pull(&mut rt, 4.0, 204.0, 300.0);
    assert!((rect(&rt, &front)[0] - 200.0).abs() < 1.0, "the page is under the finger: {:?}", rect(&rt, &front));
    let behind = rect(&rt, &under)[0];
    assert!(behind < 0.0 && behind > -PHONE.0, "the page before shows from behind: {behind}");
    assert_eq!(rt.state.route(), Some(&Route::session("a")), "nothing moves on until the finger lifts");
    finger.touch(&mut rt, rune::TouchPhase::Moved, 24.0, 300.0, 0.1);
    assert!((rect(&rt, &front)[0] - 20.0).abs() < 1.0, "the page goes back with the finger");
    finger.lift(&mut rt, 24.0, 300.0);
    assert_eq!((rt.state.route(), rect(&rt, &front)[0], shown(&rt, &under)), (Some(&Route::session("a")), 0.0, false));
    assert_eq!(rt.state.chat().composer.text, "a draft for a");

    finger.pull(&mut rt, 4.0, 204.0, 300.0);
    finger.lift(&mut rt, 204.0, 300.0);
    assert_eq!((rt.state.route(), rect(&rt, &under)[0], shown(&rt, &front)), (Some(&Route::project("p1")), 0.0, false));
    go(&mut rt, Route::session("a"));
    assert_eq!(rt.state.chat().composer.text, "a draft for a");
}

fn deep(rt: &mut Runtime<App>) -> (String, String) {
    go(rt, Route::project("p1"));
    go(rt, Route::session("a"));
    let deep = crate::shell::narrow::depth(&rt.state);
    (format!("page-{deep}"), format!("page-{}", deep - 1))
}

#[test]
fn a_swipe_from_the_middle_of_a_page_goes_back_folded_and_unfolded() {
    if !isolated("narrow::a_swipe_from_the_middle_of_a_page_goes_back_folded_and_unfolded") {
        return;
    }
    let dir = Dir::new("narrow-swipe-middle");
    for (size, fold) in [(PHONE, None), (UPRIGHT, None), (SIDEWAYS, None), (UPRIGHT, Some(true)), (SIDEWAYS, Some(false)), (UPRIGHT, Some(false))] {
        let what = format!("{size:?} {fold:?}");
        let mut rt = opened(&dir, size);
        if let Some(across) = fold {
            bend(&mut rt, size, across);
        }
        let mut finger = Finger(0.0);
        let (front, under) = deep(&mut rt);
        rt.update(|s, _| crate::ui::paste::set_composer(s, "a draft for a"));
        settle(&mut rt);
        let [x, y, w, h] = rect(&rt, &front);
        let (from, at) = (x + w * 0.4, y + h * 0.4);

        finger.pull(&mut rt, from, from + 100.0, at);
        assert!((rect(&rt, &front)[0] - x - 100.0).abs() < 1.0, "{what}: the page is under the finger: {:?} from {x}", rect(&rt, &front));
        assert!(rect(&rt, &under)[0] < x, "{what}: the page before shows from behind");
        finger.touch(&mut rt, rune::TouchPhase::Moved, from + 20.0, at, 0.1);
        finger.lift(&mut rt, from + 20.0, at);
        assert_eq!((rt.state.route(), rect(&rt, &front)[0], shown(&rt, &under)), (Some(&Route::session("a")), x, false), "{what}: it stays when the finger comes back");

        finger.pull(&mut rt, from, from + 100.0, at);
        finger.lift(&mut rt, from + 100.0, at);
        assert_eq!((rt.state.route(), rect(&rt, &under)[0], shown(&rt, &front)), (Some(&Route::project("p1")), x, false), "{what}");
        go(&mut rt, Route::session("a"));
        assert_eq!(rt.state.chat().composer.text, "a draft for a", "{what}");

        let own = form::one_page() && fold.is_none();
        for bar in [(own || fold.is_some()).then_some(if own { y + 20.0 } else { y - 16.0 }), rt.presented("session-header").map(|(r, _)| r[1] + r[3] / 2.0)].into_iter().flatten() {
            finger.pull(&mut rt, from, from + 100.0, bar);
            assert!((rect(&rt, &front)[0] - x - 100.0).abs() < 1.0, "{what}: the page follows a finger on its bar at {bar}");
            finger.lift(&mut rt, from + 100.0, bar);
            assert_eq!(rt.state.route(), Some(&Route::project("p1")), "{what}: from the bar at {bar}");
            go(&mut rt, Route::session("a"));
        }
        for (at_x, at_y) in [(x - 200.0, 300.0), (from, y + h + 60.0)] {
            if at_x > 0.0 && at_y < size.1 {
                finger.pull(&mut rt, at_x, at_x + 100.0, at_y);
                assert!(!crate::shell::swipe::sliding(&rt.state), "{what}: a finger beside the page leaves it");
                finger.lift(&mut rt, at_x + 100.0, at_y);
            }
        }
    }
}

#[test]
fn the_outline_round_an_unfolded_page_shows_at_rest_and_during_a_swipe() {
    if !isolated("narrow::the_outline_round_an_unfolded_page_shows_at_rest_and_during_a_swipe") {
        return;
    }
    let dir = Dir::new("narrow-swipe-outline");
    let mut rt = opened(&dir, SIDEWAYS);
    let mut finger = Finger(0.0);
    let (front, _) = deep(&mut rt);
    let [x, y, w, h] = rect(&rt, "main-pane");
    let mut screen = super::text_scale::Capture::sized(SIDEWAYS);
    let mut outlined = |rt: &mut Runtime<App>, when: &str| {
        let rgba = screen.pixels(rt);
        let at = |x: f32, y: f32| {
            let i = (y as usize * SIDEWAYS.0 as usize + x as usize) * 4;
            [rgba[i], rgba[i + 1], rgba[i + 2]]
        };
        let (middle, low) = (x + w / 2.0, y + h - 60.0);
        for (side, line, inside) in [("left", at(x + 0.5, low), at(x + 2.5, low)), ("right", at(x + w - 0.5, low), at(x + w - 2.5, low)), ("bottom", at(middle, y + h - 0.5), at(middle, y + h - 2.5))] {
            assert_ne!(line, inside, "{when}: the {side} outline shows");
        }
        (at(x + 0.5, low), at(x + w - 0.5, low), at(middle, y + h - 0.5))
    };
    let rest = outlined(&mut rt, "at rest");
    let from = x + w * 0.4;
    finger.pull(&mut rt, from, from + 100.0, 300.0);
    assert!(rect(&rt, &front)[0] > x + 90.0);
    assert_eq!(outlined(&mut rt, "during a swipe"), rest);
}

#[test]
fn only_a_finger_going_sideways_takes_the_page_and_the_edge_alone_pulls_a_sidebar_over_it() {
    if !isolated("narrow::only_a_finger_going_sideways_takes_the_page_and_the_edge_alone_pulls_a_sidebar_over_it") {
        return;
    }
    let dir = Dir::new("narrow-swipe-only");
    for size in [PHONE, UPRIGHT, SIDEWAYS] {
        let mut rt = opened(&dir, size);
        let mut finger = Finger(0.0);
        let (x, y) = (size.0 * 0.6, 300.0);
        finger.pull(&mut rt, x, x + 120.0, y);
        assert_eq!(crate::shell::swipe::sliding(&rt.state), size == PHONE, "{size:?}: the first page");
        finger.lift(&mut rt, x + 120.0, y);
        assert_eq!(rt.state.ov.drawer.open, size == PHONE, "{size:?}: the first page");

        let mut rt = opened(&dir, size);
        let (front, _) = deep(&mut rt);
        let whole = rect(&rt, &front);
        finger.touch(&mut rt, rune::TouchPhase::Started, x, y, 1.0);
        for i in 1..=10 {
            finger.touch(&mut rt, rune::TouchPhase::Moved, x + 3.0 * i as f32, y + 12.0 * i as f32, 0.05);
        }
        assert!(!crate::shell::swipe::sliding(&rt.state), "{size:?}: a finger going down scrolls");
        finger.lift(&mut rt, x + 30.0, y + 120.0);
        finger.pull(&mut rt, x + 100.0, x - 60.0, y);
        assert!(!crate::shell::swipe::sliding(&rt.state), "{size:?}: a finger going left leaves the page");
        finger.lift(&mut rt, x - 60.0, y);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        for i in 1..=10 {
            rt.pointer_move(x + 15.0 * i as f32, y);
            rt.frame(DT);
        }
        assert!(!crate::shell::swipe::sliding(&rt.state), "{size:?}: a mouse selects");
        rt.pointer_up(x + 150.0, y);
        settle(&mut rt);
        assert_eq!((rt.state.route(), rect(&rt, &front)), (Some(&Route::session("a")), whole), "{size:?}");
    }
}

#[test]
fn a_swipe_that_turned_round_or_outlived_its_screen_leaves_everything_as_it_was() {
    if !isolated("narrow::a_swipe_that_turned_round_or_outlived_its_screen_leaves_everything_as_it_was") {
        return;
    }
    let dir = Dir::new("narrow-swipe-turned");
    for (size, other) in [(PHONE, UPRIGHT), (UPRIGHT, PHONE), (SIDEWAYS, UPRIGHT)] {
        let mut rt = opened(&dir, size);
        let mut finger = Finger(0.0);
        let (front, _) = deep(&mut rt);
        rt.update(|s, _| crate::ui::paste::set_composer(s, "a draft for a"));
        settle(&mut rt);
        let [x, _, w, _] = rect(&rt, &front);
        let from = x + w * 0.4;

        finger.pull(&mut rt, from, from - 60.0, 300.0);
        for i in 1..=10 {
            finger.touch(&mut rt, rune::TouchPhase::Moved, from - 60.0 + 20.0 * i as f32, 300.0, 0.02);
            assert_eq!(rect(&rt, &front)[0], x, "{size:?}: a finger that set off the other way never takes the page");
        }
        finger.lift(&mut rt, from + 140.0, 300.0);
        assert_eq!(rt.state.route(), Some(&Route::session("a")), "{size:?}");

        finger.pull(&mut rt, from, from + 140.0, 300.0);
        finger.touch(&mut rt, rune::TouchPhase::Cancelled, from + 140.0, 300.0, 0.01);
        std::thread::sleep(std::time::Duration::from_millis(350));
        settle(&mut rt);
        assert_eq!((rt.state.route(), rect(&rt, &front)[0]), (Some(&Route::session("a")), x), "{size:?}: taken away by the system");

        finger.pull(&mut rt, from, from + 140.0, 300.0);
        rt.set_viewport(other, 1.0);
        settle(&mut rt);
        assert!(!crate::shell::swipe::sliding(&rt.state), "{size:?}: folding ends the swipe");
        finger.touch(&mut rt, rune::TouchPhase::Moved, from + 150.0, 300.0, 0.05);
        assert!(!crate::shell::swipe::sliding(&rt.state), "{size:?}: and the finger doesn't pick it up again");
        finger.lift(&mut rt, from + 150.0, 300.0);
        assert_eq!((rt.state.route(), rt.state.chat().composer.text.as_str()), (Some(&Route::session("a")), "a draft for a"), "{size:?}");
    }
}

#[test]
fn a_swipe_on_the_first_page_pulls_the_sidebar_in_and_an_open_sheet_follows_its_grip() {
    if !isolated("narrow::a_swipe_on_the_first_page_pulls_the_sidebar_in_and_an_open_sheet_follows_its_grip") {
        return;
    }
    let dir = Dir::new("narrow-swipe-sides");
    for size in [PHONE, UPRIGHT] {
        let mut rt = opened(&dir, size);
        let mut finger = Finger(0.0);
        finger.pull(&mut rt, 4.0, 154.0, 300.0);
        let [x, _, w, _] = rect(&rt, "sidebar-screen");
        assert!((x + w - 150.0).abs() < 1.0, "the sidebar's edge is under the finger: {x} {w}");
        assert!(!rt.state.ov.drawer.open);
        finger.lift(&mut rt, 154.0, 300.0);
        assert!(rt.state.ov.drawer.open);
        assert_eq!(rect(&rt, "sidebar-screen")[0], 0.0);

        go(&mut rt, Route::session("a"));
        press(&mut rt, "show-panel");
        let [x, y, _, _] = rect(&rt, "panel-sheet");
        if size == PHONE {
            finger.pull(&mut rt, 4.0, 204.0, 300.0);
            finger.lift(&mut rt, 204.0, 300.0);
            assert!(shown(&rt, "panel-sheet"), "a sheet that came up from below stays through a sideways swipe");
            finger.touch(&mut rt, rune::TouchPhase::Started, 200.0, y + 6.0, 1.0);
            for i in 1..=10 {
                finger.touch(&mut rt, rune::TouchPhase::Moved, 200.0, y + 6.0 + 20.0 * i as f32, 0.05);
            }
            assert!((rect(&rt, "panel-sheet")[1] - y - 200.0).abs() < 1.0, "the sheet is under the finger");
            finger.lift(&mut rt, 200.0, y + 206.0);
        } else {
            finger.pull(&mut rt, 4.0, 154.0, 300.0);
            assert!((rect(&rt, "panel-sheet")[0] - x - 150.0).abs() < 1.0, "the panel is under the finger");
            finger.lift(&mut rt, 154.0, 300.0);
            assert!(!shown(&rt, "panel-sheet"));
            press(&mut rt, "show-panel");
            finger.pull(&mut rt, x + 40.0, x + 190.0, 500.0);
            assert!((rect(&rt, "panel-sheet")[0] - x - 150.0).abs() < 1.0, "and so it is from anywhere on it");
            finger.lift(&mut rt, x + 190.0, 500.0);
        }
        assert!(!shown(&rt, "panel-sheet"));
        assert_eq!(rt.state.route(), Some(&Route::session("a")));
    }
}

#[test]
fn a_sidebar_over_the_page_follows_the_finger_away() {
    if !isolated("narrow::a_sidebar_over_the_page_follows_the_finger_away") {
        return;
    }
    let dir = Dir::new("narrow-swipe-away");
    for size in [UPRIGHT, SIDEWAYS] {
        let mut rt = opened(&dir, size);
        let mut finger = Finger(0.0);
        go(&mut rt, Route::session("a"));
        rt.update(move |s, _| {
            crate::ui::paste::set_composer(s, "half a thought");
            s.ov.inspector.set_open(size == SIDEWAYS);
        });
        settle(&mut rt);
        press(&mut rt, "show-sidebar");
        assert_eq!(rect(&rt, "sidebar-screen")[0], 0.0);

        finger.pull(&mut rt, 260.0, 60.0, 300.0);
        assert!((rect(&rt, "sidebar-screen")[0] + 200.0).abs() < 1.0, "the sidebar is under the finger: {:?}", rect(&rt, "sidebar-screen"));
        finger.lift(&mut rt, 240.0, 300.0);
        assert_eq!((rt.state.ov.drawer.open, rect(&rt, "sidebar-screen")[0]), (true, 0.0), "it comes back when the finger does");

        finger.pull(&mut rt, 260.0, 60.0, 300.0);
        finger.lift(&mut rt, 60.0, 300.0);
        assert!(!rt.state.ov.drawer.open && !shown(&rt, "sidebar-screen"));
        assert_eq!((rt.state.route(), rt.state.chat().composer.text.as_str()), (Some(&Route::session("a")), "half a thought"));
    }
}

#[test]
fn a_working_chats_buttons_leave_a_phones_draft_its_whole_line() {
    if !isolated("narrow::a_working_chats_buttons_leave_a_phones_draft_its_whole_line") {
        return;
    }
    let dir = Dir::new("narrow-steer");
    form::follow_width();
    let lead = serde_json::json!({"status": "busy", "display": {"kind": "working", "label": "Working"}, "capabilities": {"send": true, "steer": true, "interrupt": true}});
    for size in [PHONE, UPRIGHT, SIDEWAYS] {
        let mut rt = super::lead_chat::lead_chat(&dir, lead.clone(), false, size);
        for route in [Route::session("lead"), Route::project("p1")] {
            go(&mut rt, route.clone());
            rt.update(|s, _| crate::ui::paste::set_composer(s, "a draft while it works"));
            settle(&mut rt);
            let (boxed, field, steer) = (rect(&rt, "composer-box"), rect(&rt, "composer-field"), rect(&rt, "steer-now"));
            assert!(field[1] + field[3] <= steer[1] && field[2] >= boxed[2] - 32.0, "{route:?} at {size:?}: {field:?} over {steer:?} in {boxed:?}");
            for key in ["send", "stop", "steer-now"] {
                let r = rect(&rt, key);
                assert!(r[0] >= boxed[0] && r[0] + r[2] <= boxed[0] + boxed[2] && r[1] + r[3] <= boxed[1] + boxed[3], "{key}: {r:?} in {boxed:?}");
            }
        }
    }
}

#[test]
fn an_empty_message_box_keeps_its_hint_on_one_line() {
    if !isolated("narrow::an_empty_message_box_keeps_its_hint_on_one_line") {
        return;
    }
    const LONG: &str = "a chat whose name is far longer than the box is wide";
    let dir = Dir::new("narrow-hint");
    form::follow_width();
    let mut rt = super::lead_chat::lead_chat(&dir, serde_json::json!({}), false, (320.0, 669.0));
    let part = |rt: &Runtime<App>, key: &str| rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key));
    let mut at = 1.0;
    for (route, starting, key, said, called) in [(Route::session("lead"), false, "composer", "Message ", LONG), (Route::project("p1"), false, "composer", "Tell ", "Message"), (Route::project("p1"), true, "lead-first-message", "Tell ", "Message")] {
        rt.update(|s, _| {
            s.sessions = std::sync::Arc::new(s.sessions.iter().cloned().map(|mut x| { x.name = LONG.into(); x }).collect());
            if starting {
                let p = s.ov.d.projects.iter_mut().find(|p| p.key == "p1").unwrap();
                (p.lead, p.lead_pending, p.lead_name) = (None, Some(("Claude".into(), "it starts with its first message")), format!("@{LONG}"));
            }
        });
        go(&mut rt, route.clone());
        let what = format!("{route:?} {key}");
        let field = part(&rt, key).unwrap_or_else(|| panic!("{what}: the box is on screen"));
        let hint = part(&rt, "composer-hint").unwrap_or_else(|| panic!("{what}: it shows its hint"));
        assert_eq!(field.rect[3], form::TARGET, "{what}: the box is one line high");
        assert!(field.accessible_name.as_deref().is_some_and(|n| n.contains(called)), "{what}: {:?}", field.accessible_name);
        assert!(hint.text.as_deref().is_some_and(|t| t.starts_with(said)) && hint.truncate, "{what}: {:?}", hint.text);
        assert!(hint.text_cut == hint.text.as_deref().is_some_and(|t| t.contains(LONG)), "{what}: a long name ends in an ellipsis");
        assert!(hint.rect[3] < 30.0 && hint.rect[0] >= field.rect[0] - 0.5 && hint.rect[0] + hint.rect[2] <= field.rect[0] + field.rect[2] + 0.5, "{what}: {:?} in {:?}", hint.rect, field.rect);
        assert!((hint.rect[1] + hint.rect[3] / 2.0 - field.rect[1] - field.rect[3] / 2.0).abs() < 1.0, "{what}: the hint is where the first line goes");
        let (x, y) = (hint.rect[0] + 20.0, hint.rect[1] + 8.0);
        rt.touch(1, rune::TouchPhase::Started, x, y, at);
        rt.touch(1, rune::TouchPhase::Ended, x, y, at + 0.05);
        at += 1.0;
        settle(&mut rt);
        assert!(part(&rt, key).is_some_and(|f| f.focused), "{what}: a tap on the hint starts typing");
        rt.ime(rune::Ime::Preedit("に".into(), None, Vec::new()));
        settle(&mut rt);
        assert!(part(&rt, "composer-hint").is_none(), "{what}: composing takes it away");
        rt.ime(rune::Ime::Preedit(String::new(), None, Vec::new()));
        settle(&mut rt);
        assert!(part(&rt, "composer-hint").is_some(), "{what}: it returns while the box is empty");
        rt.ime(rune::Ime::Commit("x".into()));
        settle(&mut rt);
        assert!(part(&rt, "composer-hint").is_none(), "{what}: typing takes it away");
        rt.update(|s, _| crate::ui::paste::set_composer(s, ""));
        settle(&mut rt);
    }
}

#[test]
fn a_phone_on_its_side_has_no_usage_bar_and_shows_two_pieces_of_work_over_the_message_box() {
    if !isolated("narrow::a_phone_on_its_side_has_no_usage_bar_and_shows_two_pieces_of_work_over_the_message_box") {
        return;
    }
    let dir = Dir::new("narrow-sideways");
    form::follow_width();
    for changes in [2, 6] {
        let lead = serde_json::json!({"status": "busy", "display": {"kind": "working", "label": "Working"}, "capabilities": {"send": true, "steer": true, "interrupt": true}});
        let mut rt = super::lead_chat::lead_chat(&dir, lead, true, SIDEWAYS);
        rt.set_safe_area([20.0, 84.0, 20.0, 0.0]);
        rt.update(|s, _| {
            s.ov.d.hosts = ["local", "unreachable"].iter().enumerate().map(|(i, state)| serde_json::from_value(serde_json::json!({"id": format!("h{i}"), "name": format!("computer-{i}"), "state": state})).unwrap()).collect();
            let at = s.now.format(&time::format_description::well_known::Rfc3339).unwrap();
            for i in 1..=6 {
                let started = if i <= changes { serde_json::json!([{"kind": "state", "state": "in_progress", "at": at}]) } else { serde_json::json!([]) };
                let work = feed::derive::Work { id: format!("W{i}"), text: format!("Work item {i} with a title long enough to need the whole of its row and then some more"), state: "in_progress".into(), phase: "build".into(), project: "p1".into(), ledger_key: "p1".into(), timeline: serde_json::from_value(started).unwrap(), ..Default::default() };
                s.ov.d.work.insert(zk("p1", &work.id), work.into());
            }
        });
        go(&mut rt, Route::project("p1"));
        assert!(!shown(&rt, "status-bar") && !shown(&rt, "usage-meters"));
        let (side, foot) = (rect(&rt, "sidebar-list"), rect(&rt, "offline-computers"));
        assert!(foot[0] < side[0] + side[2] && foot[1] + foot[3] <= SIDEWAYS.1 - 20.0, "{foot:?} is at the foot of the sidebar {side:?}");
        let end = rect(&rt, "composer-box")[1];
        let mut rows: Vec<[f32; 4]> = rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("work-row-"))).map(|e| e.rect).collect();
        rows.sort_by(|a, b| a[1].total_cmp(&b[1]));
        assert!(rows.len() >= 2 && rows[1][1] + rows[1][3] <= end, "{changes} changes: two whole rows above {end}: {rows:?}");
        assert!(shown(&rt, "digest-line"), "{changes} changes: one line says what changed");

        go(&mut rt, Route::session("lead"));
        rt.update(|s, _| s.ov.inspector.set_open(true));
        settle(&mut rt);
        assert!(!shown(&rt, "offline-computers"), "with the sidebar away its foot is away too");
    }
}

#[test]
fn a_chat_picked_in_settings_opens_over_the_page_or_sidebar_behind() {
    if !isolated("narrow::a_chat_picked_in_settings_opens_over_the_page_or_sidebar_behind") {
        return;
    }
    let dir = Dir::new("narrow-settings-chat");
    for size in [PHONE, UPRIGHT] {
        let mut rt = opened(&dir, size);
        go(&mut rt, Route::Home);
        rt.update(|s, _| s.ov.drawer.open = true);
        settle(&mut rt);
        crate::ui::delivery::ask(crate::ui::delivery::Asked::ShowChat("a".into()));
        rt.update(|s, _| {
            crate::ui::delivery::poll(s);
        });
        settle(&mut rt);
        assert_eq!(rt.state.route(), Some(&Route::session("a")));
        assert!(!rt.state.ov.drawer.open && !shown(&rt, "sidebar-screen"));
    }
}

#[test]
fn a_long_chat_name_beside_the_sidebar_gives_way_to_the_chats_buttons() {
    if !isolated("narrow::a_long_chat_name_beside_the_sidebar_gives_way_to_the_chats_buttons") {
        return;
    }
    let dir = Dir::new("narrow-trail");
    let mut list = sessions(&["a", "b"]);
    list[0].name = "a-long-project-name-coach-lead-of-the-whole-thing".into();
    form::follow_width();
    let mut rt = runtime(app(list, &dir), SIDEWAYS);
    rt.set_safe_area([0.0, 84.0, 20.0, 0.0]);
    settle(&mut rt);
    go(&mut rt, Route::session("a"));
    rt.update(|s, _| (s.ov.inbox.inbox, s.ov.inbox.unreached) = (None, true));
    settle(&mut rt);
    let bar: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && e.rect[1] < 60.0 && e.rect[0] > 300.0 && e.text.is_some()).collect();
    let trail = bar.iter().find(|e| e.text.as_deref().is_some_and(|t| t.starts_with("a-long-project"))).expect("the chat's name is in the bar").rect;
    assert!(!bar.iter().any(|e| e.text.as_deref() == Some("Needs you")), "a chat on touch leaves what needs you to the sidebar");
    let menu = rt.presented("session-menu-trigger").expect("the chat's menu is in the bar").0;
    assert!(trail[0] + trail[2] <= menu[0], "{trail:?} runs into {menu:?}");
}

#[test]
fn the_files_a_chat_changed_follow_an_edit_that_grows() {
    if !isolated("narrow::the_files_a_chat_changed_follow_an_edit_that_grows") {
        return;
    }
    let dir = Dir::new("narrow-edit-counts");
    let mut rt = opened(&dir, SIDEWAYS);
    let edit = |new: &str| {
        let text = serde_json::json!({"file_path": "/w/alpha/a.rs", "old_string": "one\n", "new_string": new}).to_string();
        let item: feed::Item = serde_json::from_value(serde_json::json!({"id": "e1", "kind": "toolCall", "title": "Edit", "text": text})).unwrap();
        let mut pane = crate::transcript::Pane::new();
        pane.transcript.prepend(vec![item]);
        pane
    };
    let counted = |rt: &Runtime<App>| crate::ui::session::file_totals(&rt.state, "a").iter().map(|f| (f.added, f.removed, f.edits)).collect::<Vec<_>>();
    let mut first = edit("one\ntwo\n");
    rt.state.panes.insert("a".into(), std::mem::replace(&mut first, crate::transcript::Pane::new()));
    assert_eq!(counted(&rt), [(1, 0, 1)]);
    assert_eq!(counted(&rt), [(1, 0, 1)], "asked again, the same");
    rt.state.panes.get_mut("a").unwrap().transcript = edit("one\ntwo\nthree\n").transcript;
    assert_eq!(counted(&rt), [(2, 0, 1)], "the same edit with more in it is counted again");
}

#[test]
fn a_quiet_chat_with_many_edits_and_its_panel_open_compares_no_files_again() {
    if !isolated("narrow::a_quiet_chat_with_many_edits_and_its_panel_open_compares_no_files_again") {
        return;
    }
    const EDITS: usize = 200;
    use crate::ui::session::DIFFS;
    let dir = Dir::new("quiet-edits");
    let mut rt = super::lead_chat::lead_chat(&dir, serde_json::json!({}), false, (1400.0, 900.0));
    let edits: Vec<feed::Item> = (0..EDITS)
        .map(|i| {
            let text = serde_json::json!({"file_path": format!("/w/alpha/{}.rs", i % 20), "old_string": "one\n", "new_string": format!("one\n{i}\n")}).to_string();
            serde_json::from_value(serde_json::json!({"id": format!("e{i}"), "kind": "toolCall", "title": "Edit", "text": text})).unwrap()
        })
        .collect();
    rt.update(move |s, _| {
        crate::load_pane(s, "lead");
        let pane = s.panes.get_mut("lead").expect("the chat has a transcript");
        pane.transcript.prepend(edits);
        pane.rebuild(&mut 0);
        s.ov.inspector.set_open(true);
    });
    settle(&mut rt);
    for tab in [crate::ui::panel::OVERVIEW, crate::ui::panel::CHANGES] {
        rt.update(move |s, _| crate::ui::panel::select(s, tab));
        settle(&mut rt);
        assert!(crate::over::panel::is_open(&rt.state) && crate::ui::session::file_totals(&rt.state, "lead").len() == 20, "{tab}: the panel is open on the edits");
        DIFFS.set(0);
        rt.update(|s, _| {
            if crate::ui::panel::changes_shown(&s.tab) {
                crate::refresh_diff(s);
            }
        });
        settle(&mut rt);
        assert_eq!(DIFFS.get(), 0, "{tab}: drawing the chat again compares nothing already counted");
        rt.state.panes.get_mut("lead").unwrap().counted = Default::default();
        settle(&mut rt);
        assert_eq!(DIFFS.get(), 0, "{tab}: a quiet poll never counts the changes");
        crate::ui::session::file_totals(&rt.state, "lead");
        assert_eq!(DIFFS.get(), EDITS, "{tab}: the comparisons are being watched");
    }
}

#[test]
fn the_changes_view_follows_its_edits_and_a_fold_stays_with_its_file() {
    if !isolated("narrow::the_changes_view_follows_its_edits_and_a_fold_stays_with_its_file") {
        return;
    }
    let dir = Dir::new("changes-grow");
    let mut rt = super::lead_chat::lead_chat(&dir, serde_json::json!({}), false, (1400.0, 900.0));
    use crate::ui::session::DIFFS;
    let edits = |shown: &[(&str, &str)]| -> Vec<feed::Item> {
        let edit = |id: &str, new: &str| serde_json::json!({"id": id, "kind": "toolCall", "title": "Edit", "text": serde_json::json!({"file_path": format!("/w/alpha/{id}.rs"), "old_string": "one\n", "new_string": new}).to_string()});
        shown.iter().map(|(id, new)| serde_json::from_value(edit(id, new)).unwrap()).collect()
    };
    let show = |rt: &mut Runtime<App>, items: Vec<feed::Item>| {
        rt.update(move |s, _| {
            crate::load_pane(s, "lead");
            let pane = s.panes.get_mut("lead").expect("the chat has a transcript");
            pane.transcript = Default::default();
            pane.transcript.prepend(items);
            pane.rebuild(&mut 0);
            crate::refresh_diff(s);
        });
        settle(rt);
    };
    let view = |rt: &Runtime<App>| rt.state.diff.files().iter().enumerate().map(|(at, f)| format!("{} +{}{}", f.path(), f.additions(), if rt.state.diff.collapsed(at) { " folded" } else { "" })).collect::<Vec<_>>();
    let (two, three) = ("one\ntwo\n", "one\ntwo\nthree\n");
    show(&mut rt, edits(&[("e1", two), ("e2", two)]));
    crate::ui::session::file_totals(&rt.state, "lead");
    let compared = |what: &str, n: usize| assert_eq!(DIFFS.replace(0), n, "{what}");
    compared("each edit once", 2);
    rt.update(|s, _| crate::ui::panel::select(s, crate::ui::panel::CHANGES));
    settle(&mut rt);
    compared("opening the view uses what was already compared", 0);
    let name = |id: &str| crate::short_path(&rt.state, "lead", &format!("/w/alpha/{id}.rs"));
    let (e1, e2, e3) = (name("e1"), name("e2"), name("e3"));
    assert_eq!(view(&rt), [format!("{e2} +1"), format!("{e1} +1")]);
    rt.update(|s, _| s.diff.set_collapsed(1, true));
    show(&mut rt, edits(&[("e1", two), ("e2", three)]));
    assert_eq!(view(&rt), [format!("{e2} +2"), format!("{e1} +1 folded")], "the newest edit shows all it holds now");
    compared("only the edit that grew", 1);
    show(&mut rt, edits(&[("e2", three), ("e1", two)]));
    assert_eq!(view(&rt), [format!("{e1} +1 folded"), format!("{e2} +2")], "a fold moves with its file");
    show(&mut rt, edits(&[("e2", three), ("e3", two)]));
    assert_eq!(view(&rt), [format!("{e3} +1"), format!("{e2} +2")], "a fold ends with its edit");
    rt.update(|s, _| crate::ui::session::show_edits(s, "not-loaded"));
    assert!(view(&rt).is_empty(), "another chat never shows this one's files");
    rt.update(|s, _| crate::ui::session::show_edits(s, "lead"));
    assert_eq!(view(&rt), [format!("{e3} +1"), format!("{e2} +2")], "back on the chat, its files again");
    show(&mut rt, Vec::new());
    assert!(view(&rt).is_empty(), "no edits, no files");
}

#[test]
fn a_patch_of_several_files_compares_only_the_one_that_grew_and_folds_by_file() {
    if !isolated("narrow::a_patch_of_several_files_compares_only_the_one_that_grew_and_folds_by_file") {
        return;
    }
    use crate::ui::session::DIFFS;
    let dir = Dir::new("changes-patch");
    let mut rt = super::lead_chat::lead_chat(&dir, serde_json::json!({}), false, (1400.0, 900.0));
    let show = |rt: &mut Runtime<App>, files: &[(&str, &str)]| {
        let body: String = files.iter().map(|(name, lines)| format!("*** Update File: {name}\n@@\n one\n{lines}")).collect();
        let item: feed::Item = serde_json::from_value(serde_json::json!({"id": "p1", "kind": "toolCall", "title": "apply_patch", "text": format!("*** Begin Patch\n{body}*** End Patch")})).unwrap();
        rt.update(move |s, _| {
            crate::load_pane(s, "lead");
            let pane = s.panes.get_mut("lead").expect("the chat has a transcript");
            pane.transcript = Default::default();
            pane.transcript.prepend(vec![item]);
            pane.rebuild(&mut 0);
            crate::ui::session::show_edits(s, "lead");
        });
        let view = rt.state.diff.files().iter().enumerate().map(|(at, f)| format!("{} +{}{}", f.path(), f.additions(), if rt.state.diff.collapsed(at) { " folded" } else { "" })).collect::<Vec<_>>();
        (view, DIFFS.replace(0))
    };
    DIFFS.set(0);
    assert_eq!(show(&mut rt, &[("a.rs", "+two\n"), ("b.rs", "+two\n")]), (vec!["b.rs +1".to_string(), "a.rs +1".to_string()], 2));
    rt.update(|s, _| s.diff.set_collapsed(1, true));
    assert_eq!(show(&mut rt, &[("a.rs", "+two\n"), ("b.rs", "+two\n+three\n")]), (vec!["b.rs +2".to_string(), "a.rs +1 folded".to_string()], 1), "only the file that grew");
    assert_eq!(show(&mut rt, &[("b.rs", "+two\n+three\n"), ("a.rs", "+two\n")]), (vec!["a.rs +1 folded".to_string(), "b.rs +2".to_string()], 0), "a fold moves with its file");
    assert_eq!(show(&mut rt, &[("b.rs", "+two\n+three\n"), ("c.rs", "+two\n")]), (vec!["c.rs +1".to_string(), "b.rs +2".to_string()], 1), "a fold ends with its file");
}

#[test]
fn an_ended_chat_on_a_phone_keeps_every_word_inside_the_page() {
    if !isolated("narrow::an_ended_chat_on_a_phone_keeps_every_word_inside_the_page") {
        return;
    }
    use crate::ui::gone::{Look, tests::missing};
    form::follow_width();
    let dir = Dir::new("narrow-ended");
    for (size, gutter) in [((402.0, 874.0), 16.0), ((669.0, 951.0), 32.0), ((951.0, 669.0), 32.0)] {
        let mut rt = opened(&dir, size);
        let row: Session = serde_json::from_value(serde_json::json!({"id": "gone", "surface": "claude", "name": "Check the release notes", "status": "idle", "archived": true})).unwrap();
        let exchange = feed::gone::Exchange { from: "You".into(), user: "Check the release notes and say which of them still need a picture before Friday".into(), assistant: "Done: check the release notes.".into() };
        let gone = feed::gone::Gone { row, why: feed::gone::Why::Archived, fix: Some(feed::gone::Fix::Unarchive), exchanges: vec![exchange], read_error: Some("the file ends in the middle of a message".into()), history: feed::gone::History { returned: 1, cut_text: true }, incomplete: false };
        rt.update(move |s, _| {
            nav::go(s, Route::session("gone"));
            let mut m = missing(Look::Found(Box::new(gone)), 0.0);
            m.id = "gone".into();
            s.missing.insert("gone".into(), m);
        });
        settle(&mut rt);
        let page = rt.presented("page").or_else(|| rt.presented("main-pane")).expect("the page is on screen").0;
        let note = rt.presented("gone-note").expect("the note is on screen").0;
        assert_eq!((note[0] - page[0]).round(), gutter, "{size:?}: {note:?} in {page:?}");
        let fix = rt.presented("gone-fix").expect("the chat can be brought back").0;
        assert!(fix[3] >= 43.5 && fix[0] + fix[2] <= note[0] + note[2], "{size:?}: {fix:?}");
        let past: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && e.rect[2] > 0.0 && e.text.is_some() && e.rect[0] >= page[0] && e.rect[0] < page[0] + page[2] - 12.0).filter(|e| e.rect[0] + e.rect[2] > page[0] + page[2] - 12.0).map(|e| (e.text, e.rect)).collect();
        assert!(past.is_empty(), "{size:?}: {past:?}");
    }
}

#[test]
fn a_running_call_can_be_reached_from_every_page_and_from_settings() {
    if !isolated("narrow::a_running_call_can_be_reached_from_every_page_and_from_settings") {
        return;
    }
    use crate::settings::{self, Prefs};
    use crate::voice::pretend::{RETURNED, STRIP as SHOWN};
    use crate::voice::touch::{Running, STRIP};
    fn call(on: bool) {
        SHOWN.set(on.then(|| Running { title: "Listening".into(), computer: "studio".into(), failed: false }));
    }
    fn reached<S: 'static>(rt: &mut Runtime<S>, first: &str, what: &str) {
        let top = |rt: &Runtime<S>| rt.presented(first).unwrap_or_else(|| panic!("{what}: {first} shows")).0[1];
        let redraw = |rt: &mut Runtime<S>| {
            rt.update(|_, _| {});
            rt.frame(DT);
        };
        call(false);
        redraw(rt);
        assert!(rt.presented("voice-strip").is_none(), "{what}: no call, no strip");
        let before = top(rt);
        call(true);
        redraw(rt);
        let strip = rt.presented("voice-strip").unwrap_or_else(|| panic!("{what}: the strip shows")).0;
        assert_eq!((strip[1], strip[3]), (TOP, STRIP), "{what}");
        assert_eq!(top(rt), before + STRIP, "{what}: {first} moves down by the strip");
        let returned = RETURNED.get();
        let (x, y) = (strip[0] + strip[2] / 2.0, strip[1] + strip[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(DT);
        assert_eq!(RETURNED.get(), returned + 1, "{what}: a tap on the strip opens the call");
        call(false);
    }
    const TOP: f32 = 54.0;
    let dir = Dir::new("narrow-call-strip");
    let mut rt = opened(&dir, PHONE);
    rt.set_safe_area([TOP, 0.0, 34.0, 0.0]);
    for route in [Route::Home, Route::project("p1"), Route::Apps, Route::NewSession { project: None }, Route::session("a")] {
        go(&mut rt, route.clone());
        let first = if route == Route::Home { "show-sidebar" } else { "page-back" };
        reached(&mut rt, first, &format!("{route:?}"));
    }
    for size in [PHONE, UPRIGHT, SIDEWAYS] {
        let spec = AppSpec::<Prefs> { poll: None, view: settings::view, ..settings::app() };
        let mut rt = rune::App::new(spec).headless_runtime(size, Env { system_dark: true, scale: 1.0 });
        rt.set_safe_area([TOP, 0.0, 34.0, 0.0]);
        let still = |rt: &mut Runtime<Prefs>| {
            for _ in 0..90 {
                rt.frame(DT);
            }
        };
        still(&mut rt);
        reached(&mut rt, "settings-done", &format!("Settings at {size:?}"));
        for tab in [0, settings::usage::TAB] {
            rt.update(move |s, _| settings::touch::opened(s, Some(tab)));
            still(&mut rt);
            let first = if size == PHONE { "settings-back" } else { "settings-done" };
            reached(&mut rt, first, &format!("Settings page {tab} at {size:?}"));
        }
    }
}
