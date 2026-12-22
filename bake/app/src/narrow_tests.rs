use agenthail_ui::form::{self, Form};
use agenthail_ui::nav::Route;
use rune::{DisplayFeature, DisplayFeatureOrientation, DisplayFeatureState};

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

    press(&mut rt, "page-back");
    assert_eq!(rect(&rt, "sidebar-screen")[2], PHONE.0, "the sidebar is a whole screen");
    press(&mut rt, "p-p1");
    assert_eq!(rt.state.route(), Some(&Route::project("p1")));
    assert!(!shown(&rt, "sidebar-screen"));
    go(&mut rt, Route::session("a"));
    press(&mut rt, "page-back");
    assert_eq!(rt.state.route(), Some(&Route::project("p1")));
    press(&mut rt, "page-back");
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
    assert!(!rt.state.composer.focused);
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
        assert_eq!(rt.state.composer.text, "half a thought");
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
    assert!(!shown(&rt, "panel-sheet") && shown(&rt, "status-bar"), "opened flat it is the wide layout again");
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
