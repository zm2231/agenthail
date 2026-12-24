use agenthail_ui::form;
use agenthail_ui::nav::Route;
use rune::{DisplayFeature, DisplayFeatureOrientation, DisplayFeatureState, TouchPhase};

use super::*;
use crate::over::nav;
use crate::shell::beside::{Slide, Under, Web, page, panel};
use crate::ui::gone::{Look, tests::missing};
use crate::web::tests::{current_finishes, current_starts, instant_pages, opened_current, slid};

const CLOCK: f32 = 84.0;
const FOLDED: (f32, f32) = (466.0, 678.0);
const SIDEWAYS: (f32, f32) = (951.0, 669.0);

fn settle(rt: &mut Runtime<App>) {
    for _ in 0..90 {
        rt.frame(DT);
    }
}

fn go(rt: &mut Runtime<App>, route: Route) {
    rt.update(move |s, _| nav::go(s, route));
    settle(rt);
}

fn with_a_clock(rt: &mut Runtime<App>, size: (f32, f32)) {
    rt.update(|s, _| crate::shell::narrow::launched(s));
    rt.set_safe_area([0.0, CLOCK, 34.0, 0.0]);
    let clock = DisplayFeature::fold([size.0 - CLOCK, 0.0, CLOCK, 100.0], DisplayFeatureOrientation::Vertical, DisplayFeatureState::Flat).with_occlusion(rune::DisplayFeatureOcclusion::Full);
    rt.set_display_features([clock]);
    settle(rt);
}

fn offset(rt: &Runtime<App>, list: &str) -> f64 {
    rt.scroll_offset_f64(list).unwrap_or_else(|| panic!("{list} is on screen")).1
}

fn slide(rt: &mut Runtime<App>, strip: &str, by: f32, at: f64) {
    let [x, y, w, h] = rt.presented(strip).unwrap_or_else(|| panic!("{strip} is on screen")).0;
    let (x, from) = (x + w / 2.0, y + h / 2.0);
    rt.touch(7, TouchPhase::Started, x, from, at);
    for i in 1..=10 {
        rt.touch(7, TouchPhase::Moved, x, from + by * i as f32 / 10.0, at + 0.02 * i as f64);
        rt.frame(DT);
    }
    rt.touch(7, TouchPhase::Ended, x, from + by, at + 0.201);
}

fn say(s: &mut App, id: &str, n: usize) {
    crate::load_pane(s, id);
    let said: Vec<_> = (0..n).map(|i| json!({"id": format!("m{i}"), "kind": "message", "role": "user", "text": format!("Message {i}")})).collect();
    let pane = s.panes.get_mut(id).expect("the chat has a transcript");
    pane.transcript.prepend(serde_json::from_value(said.into()).unwrap());
    pane.rebuild(&mut 0);
}

#[test]
fn a_finger_beside_the_clock_scrolls_what_an_ended_or_archived_chat_shows() {
    if !isolated("beside::a_finger_beside_the_clock_scrolls_what_an_ended_or_archived_chat_shows") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("beside-ended");
    let mut rt = runtime(app(sessions(&["a", "b"]), &dir), SIDEWAYS);
    with_a_clock(&mut rt, SIDEWAYS);
    let mut at = 0.0;
    for (id, archived, exchanged, list) in [("old", true, true, "gone-exchanges"), ("kept", true, false, "transcript-kept"), ("ended", false, false, "transcript-ended")] {
        let row: Session = serde_json::from_value(json!({"id": id, "surface": "claude", "name": "Release notes", "status": "idle", "archived": archived})).unwrap();
        let exchange = |i: usize| feed::gone::Exchange { from: "You".into(), user: format!("Question {i}"), assistant: "An answer.\n".repeat(4) };
        let why = if archived { feed::gone::Why::Archived } else { feed::gone::Why::Unlisted };
        let gone = feed::gone::Gone { row: row.clone(), why, fix: None, exchanges: (0..if exchanged { 30 } else { 0 }).map(exchange).collect(), read_error: None, history: Default::default(), incomplete: false };
        rt.update(move |s, _| {
            if archived {
                let mut all = s.sessions.to_vec();
                all.push(row);
                s.sessions = all.into();
            }
            nav::go(s, Route::session(id));
            say(s, id, 60);
            let mut m = missing(Look::Found(Box::new(gone)), 0.0);
            m.id = id.into();
            s.missing.insert(id.into(), m);
        });
        settle(&mut rt);
        assert_eq!(page(&rt.state), Under::list(list), "{id}");
        let before = offset(&rt, list);
        assert!(before > 0.0, "{id} opens at its end");
        at += 10.0;
        slide(&mut rt, "wide-beside-clock", 120.0, at);
        settle(&mut rt);
        assert!(offset(&rt, list) < before - 100.0, "{id}: {list} follows the finger: {before} to {}", offset(&rt, list));
    }
}

#[test]
fn a_finger_beside_the_clock_catches_a_page_that_is_still_coasting() {
    if !isolated("beside::a_finger_beside_the_clock_catches_a_page_that_is_still_coasting") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("beside-coast");
    let mut rt = runtime(app(sessions(&["a"]), &dir), SIDEWAYS);
    with_a_clock(&mut rt, SIDEWAYS);
    let list = "gone-exchanges";
    rt.update(|s, _| {
        let row: Session = serde_json::from_value(json!({"id": "old", "surface": "claude", "name": "Release notes", "status": "idle", "archived": true})).unwrap();
        let exchange = |i: usize| feed::gone::Exchange { from: "You".into(), user: format!("Question {i}"), assistant: "An answer.\n".repeat(4) };
        let mut all = s.sessions.to_vec();
        all.push(row.clone());
        s.sessions = all.into();
        nav::go(s, Route::session("old"));
        let gone = feed::gone::Gone { row, why: feed::gone::Why::Archived, fix: None, exchanges: (0..60).map(exchange).collect(), read_error: None, history: Default::default(), incomplete: false };
        let mut m = missing(Look::Found(Box::new(gone)), 0.0);
        m.id = "old".into();
        s.missing.insert("old".into(), m);
    });
    settle(&mut rt);
    slide(&mut rt, "wide-beside-clock", 150.0, 1.0);
    let let_go = offset(&rt, list);
    for _ in 0..6 {
        rt.frame(DT);
    }
    let coasting = offset(&rt, list);
    assert!(coasting < let_go - 10.0, "it coasts on after the finger lifts: {let_go} to {coasting}");
    let [x, y, w, h] = rt.presented("wide-beside-clock").unwrap().0;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.touch(9, TouchPhase::Started, x, y, 2.0);
    rt.frame(DT);
    let caught = offset(&rt, list);
    for _ in 0..12 {
        rt.frame(DT);
    }
    assert!((offset(&rt, list) - caught).abs() < 0.5, "a finger holds it still: {caught} to {}", offset(&rt, list));
    rt.touch(9, TouchPhase::Moved, x, y + 30.0, 2.3);
    rt.frame(DT);
    let moved = caught - offset(&rt, list);
    assert!((20.0..=31.0).contains(&moved), "and moves it from where it stopped: {moved}");
    rt.touch(9, TouchPhase::Moved, x, y + 30.0, 3.0);
    rt.touch(9, TouchPhase::Ended, x, y + 30.0, 3.1);
}

#[test]
fn a_finger_beside_the_clock_scrolls_an_apps_page_and_a_tap_there_does_nothing() {
    if !isolated("beside::a_finger_beside_the_clock_scrolls_an_apps_page_and_a_tap_there_does_nothing") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("beside-app");
    let app = "local/notes/page";
    for (size, strips) in [(FOLDED, ["page-beside-clock", "panel-beside-clock"]), (SIDEWAYS, ["wide-beside-clock"; 2])] {
        let mut rt = super::panel_tabs::with_views_at(&dir, size, 1.0);
        with_a_clock(&mut rt, size);
        rt.update(move |s, _| {
            instant_pages(&mut s.panel_web);
            instant_pages(&mut s.chat_mut().web);
            s.hosts.connected(super::panel_tabs::apps_daemon());
            crate::ui::panel::pin_extension(s, app);
        });
        let web = |s: &App, panel: bool| if panel { opened_current(&s.panel_web) } else { opened_current(&s.chat().web) };
        for (in_panel, strip) in [(false, strips[0]), (true, strips[1])] {
            if in_panel {
                go(&mut rt, Route::session("a"));
                rt.update(move |s, _| crate::ui::panel::select(s, &format!("ext:{app}")));
            } else {
                go(&mut rt, Route::Page { slot: nav::slot_of(app).unwrap() });
            }
            for _ in 0..400 {
                if web(&rt.state, in_panel) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
                rt.frame(DT);
            }
            assert!(web(&rt.state, in_panel), "{size:?}: the app opens");
            rt.update(move |s, _| {
                let web = if in_panel { &s.panel_web } else { &s.chat().web };
                current_starts(web, None);
                current_finishes(web);
            });
            settle(&mut rt);
            if size == SIDEWAYS && !in_panel {
                let shown = |key: &str| rt.presented(key).unwrap_or_else(|| panic!("{key} is on screen")).0;
                let (name, host, reload) = (shown("ext-page-name"), shown("ext-page-host"), shown("ext-page-reload"));
                assert!(name[2] > 20.0 && name[0] + name[2] <= host[0] && host[0] + host[2] <= reload[0], "the title bar keeps the app's name and its buttons apart: {name:?} {host:?} {reload:?}");
            }
            let under = if in_panel { panel(&rt.state) } else { page(&rt.state) };
            assert_eq!(under, Some(Under::Web(if in_panel { Web::Panel } else { Web::Page })), "{size:?}");
            let r = rt.presented(strip).unwrap_or_else(|| panic!("{strip} at {size:?}")).0;
            assert!(r[0] + r[2] == size.0 && r[2] == CLOCK, "{strip} fills the column: {r:?}");
            slid();
            slide(&mut rt, strip, -120.0, 1.0);
            settle(&mut rt);
            let told = slid();
            assert!(told.first().is_some_and(|t| matches!(t, Slide::Down(at) if (at - 0.5).abs() < 0.01)), "{told:?}");
            assert!(told.contains(&Slide::Move(-120.0)), "the app's page follows the finger: {told:?}");
            assert!(told.last().is_some_and(|t| matches!(t, Slide::Up(speed) if *speed < 0.0)), "and coasts on: {told:?}");
            let was = (rt.state.route().cloned(), rt.state.ov.inspector.is_open());
            rt.touch(8, TouchPhase::Started, r[0] + r[2] / 2.0, r[1] + r[3] / 2.0, 20.0);
            rt.touch(8, TouchPhase::Ended, r[0] + r[2] / 2.0, r[1] + r[3] / 2.0, 20.05);
            settle(&mut rt);
            assert!(slid().iter().all(|t| matches!(t, Slide::Down(_))), "a tap moves nothing");
            assert_eq!((rt.state.route().cloned(), rt.state.ov.inspector.is_open()), was, "a tap there does nothing");
        }
    }
}

#[test]
fn a_finger_beside_the_clock_reaches_a_view_shown_as_a_tab() {
    if !isolated("beside::a_finger_beside_the_clock_reaches_a_view_shown_as_a_tab") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("beside-view");
    let mut rt = super::panel_tabs::with_views_at(&dir, FOLDED, 1.0);
    with_a_clock(&mut rt, FOLDED);
    go(&mut rt, Route::session("a"));
    rt.update(|s, _| {
        crate::ui::panel_views::open(s, "sales");
        s.ov.inspector.set_open(true);
    });
    settle(&mut rt);
    let key = crate::views::Key::new("a", "sales", crate::views::Place::Tab);
    assert_eq!(panel(&rt.state), Some(Under::Web(Web::View(key))));
    assert!(rt.presented("panel-beside-clock").is_some(), "the panel has a place to drag beside the clock");
}
