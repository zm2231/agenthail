use std::collections::HashMap;

use feed::catalog::Session;
use feed::derive::live::Overview;
use serde_json::json;

use super::*;
use crate::ui::window;
use crate::{App, Fixtures, Screen};

fn app() -> App {
    let mut s = crate::empty(Overview::default(), false);
    s.fixtures = Some(Fixtures { dir: std::env::temp_dir().display().to_string(), streams: HashMap::new(), speed: 1.0 });
    s
}

fn pinned(id: &str) -> Session {
    serde_json::from_value(json!({"id": id, "surface": "claude", "name": format!("Work on {id}"), "alias": id, "status": "idle", "open": true, "pinnedAt": "2026-11-01T00:00:00Z"})).unwrap()
}

fn row(id: &str, archived: bool) -> Session {
    serde_json::from_value(json!({"id": id, "surface": "claude", "name": format!("Work on {id}"), "alias": id, "status": "idle", "open": true, "archived": archived, "capabilities": {"lifecycle": {"resume": true}}})).unwrap()
}

fn set_width(s: &mut App, width: f32) {
    let capacity = tabs::capacity(width);
    if capacity != s.tabs.capacity {
        s.tabs.capacity = capacity;
        fit(s);
    }
}

fn ids(s: &App) -> Vec<&str> {
    s.tabs.tabs.tabs().iter().map(|t| t.id.as_str()).collect()
}

fn open(s: &mut App, list: &[&str]) {
    for id in list {
        crate::over::open_session(s, id);
    }
}

#[test]
fn opening_sessions_in_the_main_window_opens_tabs_and_a_session_window_does_not() {
    let mut s = app();
    open(&mut s, &["a", "b"]);
    assert_eq!((ids(&s), s.tabs.tabs.active()), (vec!["a", "b"], Some("b")));
    let w = window::open(&mut s, "c");
    window::enter(&mut s, w);
    crate::select(&mut s, "c");
    window::enter(&mut s, window::MAIN);
    assert_eq!(ids(&s), ["a", "b"]);
    assert_eq!(active_tab(&s), Some("b"));
}

#[test]
fn closing_the_shown_tab_shows_its_neighbour_then_now() {
    let mut s = app();
    open(&mut s, &["a", "b", "c"]);
    activate(&mut s, "b");
    close(&mut s, "b");
    assert_eq!((s.selected.as_deref(), ids(&s)), (Some("c"), vec!["a", "c"]));
    close(&mut s, "a");
    assert_eq!(s.selected.as_deref(), Some("c"), "closing a tab that isn't shown leaves the session shown");
    close(&mut s, "c");
    assert!(s.screen == Screen::Now && ids(&s).is_empty());
}

#[test]
fn stepping_wraps_and_close_others_keeps_the_shown_one() {
    let mut s = app();
    open(&mut s, &["a", "b", "c"]);
    step(&mut s, 1);
    assert_eq!(s.selected.as_deref(), Some("a"));
    step(&mut s, -1);
    assert_eq!(s.selected.as_deref(), Some("c"));
    close_others(&mut s, "c");
    assert_eq!((ids(&s), s.selected.as_deref()), (vec!["c"], Some("c")));
}

#[test]
fn a_full_strip_closes_the_oldest_unheld_tab_and_offers_it_back_for_six_seconds() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false), row("c", false), row("d", false)].into();
    open(&mut s, &["a", "b", "c", "d"]);
    s.drafts.set("a", "keep me");
    s.clock = 10.0;
    set_width(&mut s, 380.0);
    assert_eq!(ids(&s), ["a", "c", "d"], "a tab with a draft stays, and so does c, opened just before d; the oldest other one closes");
    let (id, title, until) = s.tabs.closed.clone().unwrap();
    assert_eq!((id.as_str(), title.as_str(), until), ("b", "@b", 16.0));
    s.clock = 15.9;
    assert!(!expire(&mut s));
    reopen(&mut s);
    assert_eq!(s.selected.as_deref(), Some("b"));
    assert!(s.tabs.closed.is_some() || ids(&s).contains(&"b"));
    s.clock = 30.0;
    expire(&mut s);
    assert!(s.tabs.closed.is_none());
}

#[test]
fn an_archived_tab_closes_and_says_so() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false)].into();
    open(&mut s, &["a", "b"]);
    activate(&mut s, "a");
    s.sessions = vec![row("a", false), row("b", true)].into();
    s.clock = 5.0;
    reconcile(&mut s, true);
    assert_eq!((ids(&s), s.selected.as_deref()), (vec!["a"], Some("a")));
    assert_eq!(s.tabs.archived.as_ref().map(|a| (a.id.as_str(), a.title.as_str(), a.until)), Some(("b", "@b", 15.0)));
    s.clock = 20.0;
    expire(&mut s);
    assert!(s.tabs.archived.is_none(), "the notice goes after ten seconds");
}

#[test]
fn several_archived_at_once_keep_the_shown_one_and_gone_sessions_drop() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false), row("c", false), row("d", false)].into();
    open(&mut s, &["a", "b", "c", "d"]);
    activate(&mut s, "c");
    s.sessions = vec![row("a", false), row("b", true), row("c", true)].into();
    reconcile(&mut s, true);
    assert_eq!(ids(&s), ["a", "c"]);
    assert_eq!(s.selected.as_deref(), Some("c"));
}

#[test]
fn unarchiving_keeps_the_notice_until_it_lands_and_offers_a_retry_when_it_does_not() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false)].into();
    open(&mut s, &["a", "b"]);
    activate(&mut s, "a");
    s.sessions = vec![row("a", false), row("b", true)].into();
    reconcile(&mut s, true);
    unarchive(&mut s);
    let a = s.tabs.archived.clone().expect("the notice stays while it is unarchived");
    assert!(!a.unarchiving && a.failed, "nothing was sent (no daemon), so it offers Try Again");
    s.clock = 100.0;
    expire(&mut s);
    assert!(s.tabs.archived.is_some(), "a failed unarchive doesn't time out");
    s.sessions = vec![row("a", false), row("b", false)].into();
    expire(&mut s);
    assert!(s.tabs.archived.is_none());
    assert_eq!((s.selected.as_deref(), s.tabs.tabs.active()), (Some("b"), Some("b")));
}

#[test]
fn reopen_waits_for_its_answer_then_opens_the_session_or_says_it_did_not_reopen() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false)].into();
    open(&mut s, &["a", "b"]);
    activate(&mut s, "a");
    s.sessions = vec![row("a", false), row("b", true)].into();
    reconcile(&mut s, true);
    s.menus.busy.insert(("b".into(), "menu"));
    unarchive(&mut s);
    assert!(s.tabs.archived.as_ref().is_some_and(|a| !a.unarchiving && !a.failed), "another change to it is running, so Reopen waits to be pressed again");
    s.tabs.archived.as_mut().unwrap().unarchiving = true;
    s.sessions = vec![row("a", false), row("b", false)].into();
    expire(&mut s);
    assert!(s.tabs.archived.as_ref().is_some_and(|a| a.unarchiving), "unarchived but not yet started: it still says Reopening");
    assert_eq!(s.selected.as_deref(), Some("a"));
    s.menus.busy.clear();
    reopened(&mut s, "b", Err(false));
    let a = s.tabs.archived.clone().unwrap();
    assert!(a.failed && !a.unarchiving);
    assert_eq!(notice_words(&s, Notice::Archived).unwrap(), ("@b didn't reopen ·".to_string(), "Try Again"));
    s.tabs.archived.as_mut().unwrap().unsure = true;
    assert_eq!(notice_words(&s, Notice::Archived).unwrap(), ("@b may not have reopened ·".to_string(), "Try Again"));
    s.clock = 1000.0;
    let mut stopped = row("b", false);
    stopped.open = false;
    s.sessions = vec![row("a", false), stopped].into();
    expire(&mut s);
    assert!(s.tabs.archived.as_ref().is_some_and(|a| a.failed), "unarchived but not running: it still says it didn't reopen");
    s.sessions = vec![row("a", false), row("b", false)].into();
    expire(&mut s);
    assert!(s.tabs.archived.is_none() && s.selected.as_deref() == Some("b"), "once it runs, the notice opens it");
    s.sessions = vec![row("a", false), row("b", true)].into();
    reconcile(&mut s, true);
    activate(&mut s, "a");
    s.tabs.archived = Some(Archived { id: "b".into(), title: "@b".into(), until: s.clock + ARCHIVED_SECS, unarchiving: true, failed: false, unsure: false });
    reopened(&mut s, "b", Ok(()));
    assert!(s.tabs.archived.is_none());
    assert_eq!(s.selected.as_deref(), Some("b"), "a reopen that worked opens the session");
}

#[test]
fn a_draft_typed_just_before_switching_keeps_its_tab() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false), row("c", false)].into();
    open(&mut s, &["a", "b"]);
    set_width(&mut s, 380.0);
    activate(&mut s, "a");
    crate::ui::paste::set_composer(&mut s, "unsaved words");
    crate::over::open_session(&mut s, "c");
    assert_eq!(ids(&s), ["a", "c"], "b closes, not a, whose draft was still in the composer");
}

#[test]
fn restored_tabs_show_on_now() {
    let mut s = app();
    s.sessions = vec![row("a", false)].into();
    open(&mut s, &["a"]);
    crate::over::go(&mut s, Screen::Now);
    let spec = rune::AppSpec::<App> { ..rune::AppSpec::new("Agenthail", (1440.0, 900.0), crate::init, crate::ui::view) };
    let mut rt = rune::App::new(spec).init(move || s).headless_runtime((1440.0, 900.0), rune::Env { system_dark: true, scale: 1.0 });
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.presented("session-tabs").is_some());
    assert_eq!(rt.state.tabs.capacity, usize::MAX, "the Now toolbar doesn't size the strip");
}

#[test]
fn a_moved_session_keeps_its_tab() {
    let mut s = app();
    open(&mut s, &["old", "b"]);
    s.rekeyed.insert("old".into(), "new".into());
    s.sessions = vec![row("new", false), row("b", false)].into();
    reconcile(&mut s, true);
    assert_eq!(ids(&s), ["new", "b"]);
}

#[test]
fn a_tab_opens_in_its_own_window() {
    let mut s = app();
    open(&mut s, &["a", "b"]);
    to_window(&mut s, "b");
    assert_eq!(ids(&s), ["a"]);
    assert!(s.windows.holds("b"));
    assert_eq!(window::take_to_show(&mut s).len(), 1);
}

#[test]
fn close_tab_key_closes_a_tab_only_on_the_session_screen() {
    let mut s = app();
    assert_eq!(active_tab(&s), None);
    open(&mut s, &["a"]);
    assert_eq!(active_tab(&s), Some("a"));
    crate::over::go(&mut s, Screen::Now);
    assert_eq!(active_tab(&s), None);
}

#[test]
fn tabs_save_and_load() {
    let mut s = app();
    open(&mut s, &["a", "b"]);
    let saved = saved(&s);
    let mut t = app();
    load(&mut t, &saved);
    assert_eq!((ids(&t), t.tabs.tabs.active()), (vec!["a", "b"], Some("b")));
    load(&mut t, &json!("junk"));
    assert_eq!(ids(&t), ["a", "b"]);
}

fn relaunched(tabs: &[&str], active: &str) -> App {
    let mut s = app();
    open(&mut s, tabs);
    activate(&mut s, active);
    crate::over::go(&mut s, Screen::Now);
    let saved = saved(&s);
    let mut t = app();
    load(&mut t, &saved);
    show_restored(&mut t);
    t
}

fn list_abc(s: &mut App) {
    s.sessions = vec![row("a", false), row("b", false), row("c", false)].into();
    listed(s);
    reconcile(s, true);
}

fn tabs_on(on: bool) -> Option<tabs::Setting> {
    Some(tabs::Setting { on, ..tabs::Setting::default() })
}

#[test]
fn relaunching_shows_the_selected_tab_once_tabs_are_known_to_be_on() {
    let mut s = relaunched(&["a", "b", "c"], "b");
    list_abc(&mut s);
    s.ov.looked_now = Some("2026-11-29T10:00:00Z".into());
    assert!(!settle_restore(&mut s, None));
    assert!(s.screen == Screen::Now, "nothing moves before the tabs setting is known");
    assert!(settle_restore(&mut s, tabs_on(true)));
    assert!(s.screen == Screen::Session);
    assert_eq!((ids(&s), active_tab(&s), s.selected.as_deref()), (vec!["a", "b", "c"], Some("b"), Some("b")));
    assert_eq!(s.ov.looked_now.as_deref(), Some("2026-11-29T10:00:00Z"), "Now keeps when it was last looked at");
    crate::over::go(&mut s, Screen::Now);
    assert!(!settle_restore(&mut s, tabs_on(true)));
    assert!(s.screen == Screen::Now, "it restores once");
}

#[test]
fn relaunching_with_tabs_off_or_after_moving_on_stays_put() {
    let mut s = relaunched(&["a", "b", "c"], "b");
    list_abc(&mut s);
    assert!(!settle_restore(&mut s, tabs_on(false)));
    assert!(s.screen == Screen::Now && s.selected.is_none());
    let mut s = relaunched(&["a", "b", "c"], "b");
    list_abc(&mut s);
    crate::over::open_session(&mut s, "c");
    assert!(!settle_restore(&mut s, tabs_on(true)));
    assert_eq!(s.selected.as_deref(), Some("c"), "a session opened before the setting arrives stays shown");
}

#[test]
fn going_somewhere_and_back_to_now_before_the_setting_arrives_cancels_the_restore() {
    let mut s = relaunched(&["a", "b", "c"], "b");
    list_abc(&mut s);
    crate::over::go(&mut s, Screen::Sessions);
    assert!(!settle_restore(&mut s, None));
    crate::over::go(&mut s, Screen::Now);
    assert!(!settle_restore(&mut s, tabs_on(true)));
    assert!(s.screen == Screen::Now && s.selected.is_none());
}

#[test]
fn the_selected_tab_opens_from_the_last_run_kept_before_the_first_live_list() {
    let mut s = relaunched(&["a", "b", "c"], "b");
    s.sessions = vec![row("a", false), row("b", false)].into();
    reconcile(&mut s, false);
    assert!(settle_restore(&mut s, tabs_on(true)), "the kept list has the selected session, so it opens at once");
    assert_eq!((active_tab(&s), s.selected.as_deref()), (Some("b"), Some("b")));
    assert_eq!(ids(&s), ["a", "b", "c"], "a tab the kept list doesn't have stays until a live list says it's gone");
    let mut s = relaunched(&["a", "b", "c"], "c");
    s.sessions = vec![row("a", false), row("b", false)].into();
    assert!(!settle_restore(&mut s, tabs_on(true)), "a session the kept list doesn't have waits for the live list");
}

#[test]
fn the_last_known_tabs_setting_stands_in_only_while_the_window_shows_kept_state() {
    let mut s = app();
    open(&mut s, &["a"]);
    s.tabs.last_on = Some(true);
    let saved = saved(&s);
    let mut t = app();
    load(&mut t, &saved);
    assert_eq!(setting(&t, None).map(|x| x.on), None, "live state waits for the real setting");
    let raw: feed::derive::Recorded = serde_json::from_value(json!({"updatedAt": "2026-11-30T12:00:00Z", "projects": [{"id": "p"}]})).unwrap();
    t.ov.live = feed::derive::live::Overview::last_seen(raw, None, Default::default());
    assert_eq!(setting(&t, None).map(|x| x.on), Some(true), "kept state reopens the tab the last run had");
    assert_eq!(setting(&t, tabs_on(false)).map(|x| x.on), Some(false), "the real setting wins once it arrives");
}

#[test]
fn restored_tabs_wait_for_the_first_session_list_before_any_close() {
    let mut s = relaunched(&["a", "b", "c"], "b");
    s.rekeyed.insert("c".into(), "c2".into());
    reconcile(&mut s, false);
    assert_eq!(ids(&s), ["a", "b", "c"], "an empty list before the first listing closes nothing");
    s.sessions = vec![row("a", false), row("b", false), row("c2", false)].into();
    listed(&mut s);
    reconcile(&mut s, false);
    assert_eq!(ids(&s), ["a", "b", "c2"]);
    assert!(settle_restore(&mut s, tabs_on(true)));
    assert_eq!(active_tab(&s), Some("b"));
}

#[test]
fn a_restored_tab_whose_session_is_gone_hands_over_to_its_neighbour_whichever_answer_comes_first() {
    for setting_first in [false, true] {
        let mut s = relaunched(&["a", "b", "c"], "b");
        if setting_first {
            assert!(!settle_restore(&mut s, tabs_on(true)), "it waits for the session list");
        }
        s.sessions = vec![row("a", false), row("b", true), row("c", false)].into();
        listed(&mut s);
        reconcile(&mut s, true);
        assert!(settle_restore(&mut s, tabs_on(true)));
        assert!(!ids(&s).contains(&"b"));
        assert_eq!(s.tabs.archived.as_ref().map(|a| a.id.as_str()), Some("b"), "the archived tab says so");
        assert!(s.screen == Screen::Session && s.selected.is_some() && s.selected.as_deref() == active_tab(&s));
        let mut s = relaunched(&["a", "b", "c"], "b");
        if setting_first {
            assert!(!settle_restore(&mut s, tabs_on(true)));
        }
        s.sessions = vec![row("a", false), row("c", false)].into();
        listed(&mut s);
        reconcile(&mut s, true);
        assert!(settle_restore(&mut s, tabs_on(true)));
        assert_eq!(ids(&s), ["a", "c"], "a tab whose session is no longer listed closes");
        assert!(s.screen == Screen::Session && s.selected.is_some() && s.selected.as_deref() == active_tab(&s));
    }
}

#[test]
fn relaunching_with_no_saved_tab_or_a_new_session_tab_stays_on_now() {
    let mut s = app();
    show_restored(&mut s);
    assert!(!settle_restore(&mut s, tabs_on(true)));
    load(&mut s, &json!({"tabs": [{"id": tabs::NEW_SESSION, "kept": true}], "active": tabs::NEW_SESSION}));
    show_restored(&mut s);
    assert!(!settle_restore(&mut s, tabs_on(true)));
    assert!(s.screen == Screen::Now && s.selected.is_none());
}

#[test]
fn the_strip_shows_in_the_session_toolbar_and_a_right_click_offers_a_window() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false)].into();
    open(&mut s, &["a", "b"]);
    let spec = rune::AppSpec::<App> { ..rune::AppSpec::new("Agenthail", (1440.0, 900.0), crate::init, crate::ui::view) };
    let mut rt = rune::App::new(spec).init(move || s).headless_runtime((1440.0, 900.0), rune::Env { system_dark: true, scale: 1.0 });
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.presented("session-tabs").is_some(), "the tab strip is drawn");
    let (strip, trailing) = (rt.presented("session-tabs").unwrap().0, rt.presented("inspector-toggle").unwrap().0);
    assert!(rt.state.tabs.capacity >= 3, "the toolbar's free width sizes the strip, not the strip's own width {strip:?}");
    let (start, end) = (rt.state.tabs.start, rt.state.tabs.end);
    assert!(start == strip[0] && end > strip[0] && end < trailing[0], "the strip's room {start}..{end} stops before the toolbar buttons {trailing:?}");
    assert_eq!(rt.state.tabs.capacity, feed::tabs::capacity(end - start - BAR_GAP), "the toolbar buttons' room is left out");
    rt.update(|s, _| s.tabs.menu = Some(("a".into(), rune::PointerPress { x: 100.0, y: 20.0 })));
    rt.frame(1.0 / 60.0);
    assert!(rt.presented("tab-menu-menu").is_some(), "the tab menu opens");
}

#[test]
fn archiving_the_last_tab_still_shows_the_notice() {
    let mut s = app();
    s.sessions = vec![row("a", false)].into();
    open(&mut s, &["a"]);
    crate::over::go(&mut s, Screen::Now);
    s.sessions = vec![row("a", true)].into();
    reconcile(&mut s, true);
    assert!(ids(&s).is_empty() && s.screen == Screen::Now);
    let spec = rune::AppSpec::<App> { ..rune::AppSpec::new("Agenthail", (1440.0, 900.0), crate::init, crate::ui::view) };
    let mut rt = rune::App::new(spec).init(move || s).headless_runtime((1440.0, 900.0), rune::Env { system_dark: true, scale: 1.0 });
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.presented("tab-archived").is_some());
}

fn shown_at(s: App, size: (f32, f32)) -> rune::Runtime<App> {
    let spec = rune::AppSpec::<App> { ..rune::AppSpec::new("Agenthail", size, crate::init, crate::ui::view) };
    rune::App::new(spec).init(move || s).headless_runtime(size, rune::Env { system_dark: true, scale: 1.0 })
}

fn open_shown(rt: &mut rune::Runtime<App>, id: &str) {
    crate::over::open_session(&mut rt.state, id);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
}

#[test]
fn a_full_width_window_keeps_every_tab_that_fits_its_toolbar() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false), row("c", false), row("d", false), row("e", false), row("f", false), row("g", false)].into();
    let mut rt = shown_at(s, (1440.0, 900.0));
    for id in ["a", "b", "c"] {
        open_shown(&mut rt, id);
    }
    assert_eq!(ids(&rt.state), ["a", "b", "c"]);
    assert!(rt.state.tabs.closed.is_none(), "nothing closed to make room");
    for id in ["d", "e", "f", "g"] {
        open_shown(&mut rt, id);
    }
    let kept = ids(&rt.state).len();
    assert!((3..7).contains(&kept) && kept == rt.state.tabs.capacity, "a 1440 wide window keeps as many tabs as its toolbar holds: {:?}", ids(&rt.state));
    let strip = rt.presented("session-tabs").unwrap().0;
    let trailing = rt.presented("inspector-toggle").unwrap().0;
    assert!(strip[0] + strip[2] <= trailing[0], "the tabs {strip:?} end before the toolbar buttons {trailing:?}");
}

#[test]
fn starting_a_session_beside_an_open_one_keeps_both_tabs() {
    let mut s = app();
    s.sessions = vec![row("ui-n1", false), row("fresh", false)].into();
    let mut rt = shown_at(s, (1440.0, 900.0));
    open_shown(&mut rt, "ui-n1");
    open_shown(&mut rt, "fresh");
    assert_eq!(ids(&rt.state), ["ui-n1", "fresh"]);
    assert_eq!(rt.state.selected.as_deref(), Some("fresh"));
}

#[test]
fn a_narrow_window_still_closes_the_oldest_tab_to_fit() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false), row("c", false), row("d", false)].into();
    let mut rt = shown_at(s, (760.0, 700.0));
    for id in ["a", "b", "c", "d"] {
        open_shown(&mut rt, id);
    }
    assert!(ids(&rt.state).len() < 4, "a narrow window can't hold four tabs: {:?}", ids(&rt.state));
    assert_eq!(rt.state.tabs.tabs.active(), Some("d"));
}

#[test]
fn an_archived_tab_says_so_while_a_closed_tab_is_still_offered_back() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false), row("c", false)].into();
    let mut rt = shown_at(s, (1440.0, 900.0));
    for id in ["a", "b", "c"] {
        open_shown(&mut rt, id);
    }
    rt.update(|s, _| activate(s, "b"));
    rt.update(|s, _| {
        s.tabs.closed = Some(("z".into(), "@z".into(), s.clock + REOPEN_SECS));
        s.sessions = vec![row("a", false), row("b", false), row("c", true)].into();
        reconcile(s, true);
    });
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let said: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).collect();
    assert!(said.iter().any(|t| t == "@c was archived ·"), "the archived tab says so: {said:?}");
    assert!(rt.presented("tab-archived").is_some() && rt.presented("tab-reopen").is_some(), "both notices show");
    assert_eq!(rt.state.selected.as_deref(), Some("b"));
}

#[test]
fn widening_the_window_on_now_keeps_the_tabs_a_narrow_session_window_measured() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false)].into();
    let mut rt = shown_at(s, (760.0, 700.0));
    open_shown(&mut rt, "a");
    rt.update(|s, _| crate::over::go(s, Screen::Now));
    rt.frame(1.0 / 60.0);
    rt.set_viewport((1440.0, 900.0), 1.0);
    rt.frame(1.0 / 60.0);
    open_shown(&mut rt, "b");
    assert_eq!(ids(&rt.state), ["a", "b"], "the narrow window's old measure doesn't close a tab in the wide one");
    assert!(rt.state.tabs.closed.is_none());
}

#[test]
fn archiving_the_shown_session_keeps_it_on_screen_with_its_tab() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false)].into();
    let mut rt = shown_at(s, (1440.0, 900.0));
    open_shown(&mut rt, "a");
    open_shown(&mut rt, "b");
    rt.update(|s, _| {
        s.sessions = vec![row("a", false), row("b", true)].into();
        reconcile(s, true);
    });
    assert_eq!((rt.state.screen == Screen::Session, rt.state.selected.as_deref()), (true, Some("b")), "the archived session stays on screen");
    assert_eq!(ids(&rt.state), ["a", "b"]);
    rt.update(|s, _| {
        s.sessions = vec![row("a", false)].into();
        reconcile(s, true);
    });
    assert_eq!(rt.state.selected.as_deref(), Some("b"), "a shown session the daemon stops listing stays on screen too");
    assert_eq!(rt.state.tabs.tabs.active(), Some("b"));
}

#[test]
fn archiving_a_tab_while_a_project_page_shows_stays_on_the_page_and_says_so() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("lead", false)].into();
    let mut rt = shown_at(s, (1440.0, 900.0));
    open_shown(&mut rt, "lead");
    open_shown(&mut rt, "a");
    rt.update(|s, _| {
        crate::over::go(s, Screen::Project("p".into()));
        s.sessions = vec![row("a", true), row("lead", false)].into();
        reconcile(s, true);
    });
    assert!(rt.state.screen == Screen::Project("p".into()), "the page stays");
    assert_eq!(ids(&rt.state), ["lead"]);
    assert_eq!(rt.state.tabs.archived.as_ref().map(|a| a.title.as_str()), Some("@a"), "the archived tab says so");
    assert_eq!(notice_words(&rt.state, Notice::Archived).map(|(_, action)| action), Some("Reopen"));
}

#[test]
fn the_close_tab_key_closes_the_shown_tab() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false)].into();
    open(&mut s, &["a", "b"]);
    s.composer.focused = false;
    let size = (1440.0, 900.0);
    let spec = rune::AppSpec::<App> { on_key: Some(crate::on_key), ..rune::AppSpec::new("Agenthail", size, crate::init, crate::ui::view) };
    let mut rt = rune::App::new(spec).init(move || s).headless_runtime(size, rune::Env { system_dark: true, scale: 1.0 });
    rt.frame(1.0 / 60.0);
    rt.key(rune::KeyEvent { key: rune::Key::Command('w'), mods: rune::Mods { cmd: true, ..rune::Mods::default() } });
    rt.frame(1.0 / 60.0);
    assert_eq!((ids(&rt.state), rt.state.selected.as_deref()), (vec!["a"], Some("a")), "the strip loses the shown tab and its neighbour shows");
}

#[test]
fn with_the_older_tabs_pinned_opening_two_keeps_both_and_stepping_closes_nothing() {
    let old = ["p1", "p2", "p3", "p4", "p5", "p6", "p7"];
    let mut s = app();
    s.sessions = old.iter().map(|id| pinned(id)).chain([row("k1", false), row("k2", false), row("k3", false)]).collect::<Vec<_>>().into();
    open(&mut s, &old);
    set_width(&mut s, 40.0 + 170.0 * 7.0);
    open(&mut s, &["k1", "k2"]);
    assert_eq!(ids(&s), ["p1", "p2", "p3", "p4", "p5", "p6", "p7", "k1", "k2"], "neither new tab closes");
    assert!(s.tabs.closed.is_none());
    step(&mut s, -1);
    assert_eq!(s.selected.as_deref(), Some("k1"));
    step(&mut s, -1);
    assert_eq!(s.selected.as_deref(), Some("p7"));
    step(&mut s, 1);
    step(&mut s, 1);
    assert_eq!(s.selected.as_deref(), Some("k2"), "previous then next comes back where it started");
    assert_eq!(ids(&s).len(), 9, "stepping between open tabs closes none");
    s.clock = 3.0;
    open(&mut s, &["k3"]);
    assert_eq!(ids(&s), ["p1", "p2", "p3", "p4", "p5", "p6", "p7", "k2", "k3"]);
    assert_eq!(s.tabs.closed.clone(), Some(("k1".to_string(), "@k1".to_string(), 3.0 + REOPEN_SECS)));
}

#[test]
fn closing_several_tabs_at_once_names_them_all() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false), row("c", false), row("d", false), row("e", false)].into();
    open(&mut s, &["a", "b", "c", "d", "e"]);
    set_width(&mut s, 380.0);
    assert_eq!(ids(&s), ["d", "e"]);
    let (id, said, _) = s.tabs.closed.clone().unwrap();
    assert_eq!((id.as_str(), said.as_str()), ("c", "@c, @b and @a"));
    assert_eq!(closed_words(&["@b".into(), "@a".into()]), "@b and @a");
}

#[test]
fn a_tab_closed_while_the_note_shows_joins_the_names_already_there() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false), row("c", false), row("d", false)].into();
    open(&mut s, &["a", "b", "c", "d"]);
    set_width(&mut s, 40.0 + 170.0 * 3.0);
    assert_eq!(s.tabs.closed.clone().map(|(_, said, _)| said), Some("@a".to_string()));
    set_width(&mut s, 40.0 + 170.0 * 2.0);
    assert_eq!(s.tabs.closed.clone().map(|(id, said, _)| (id, said)), Some(("b".to_string(), "@b and @a".to_string())));
    s.clock = 100.0;
    expire(&mut s);
    open(&mut s, &["a"]);
    assert_eq!(s.tabs.closed.clone().map(|(_, said, _)| said), Some("@c".to_string()), "a note that has gone starts over");
}

#[test]
fn a_restored_tab_with_no_session_row_closes_under_its_saved_name() {
    let mut s = app();
    load(&mut s, &json!({"tabs": [{"id": "gone-1", "kept": true, "alias": "older"}, {"id": "a", "kept": true}], "active": "a"}));
    s.sessions = vec![row("a", false), row("b", false)].into();
    open(&mut s, &["b"]);
    set_width(&mut s, 40.0 + 170.0 * 2.0);
    assert_eq!(s.tabs.closed.clone().map(|(id, said, _)| (id, said)), Some(("gone-1".to_string(), "@older".to_string())));
}

#[test]
fn a_note_naming_several_tabs_spells_them_all_out_on_hover() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false), row("c", false), row("d", false), row("e", false)].into();
    open(&mut s, &["a", "b", "c", "d", "e"]);
    set_width(&mut s, 40.0 + 170.0 * 2.0);
    assert_eq!(s.tabs.closed.clone().map(|(_, said, _)| said).as_deref(), Some("@c, @b and @a"));
    let mut rt = shown_at(s, (1440.0, 900.0));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let helps: Vec<String> = rt.elements().into_iter().filter_map(|e| e.help).collect();
    assert!(helps.iter().any(|h| h.contains("@c, @b and @a")), "hover names every closed tab: {helps:?}");
}

#[test]
fn a_note_naming_one_long_title_spells_it_out_on_hover() {
    let long = "a-session-with-an-alias-far-too-long-for-the-note-beside-the-tabs";
    let mut s = app();
    s.sessions = vec![row(long, false), row("b", false), row("c", false)].into();
    open(&mut s, &[long, "b", "c"]);
    set_width(&mut s, 40.0 + 170.0 * 2.0);
    let mut rt = shown_at(s, (760.0, 700.0));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let helps: Vec<String> = rt.elements().into_iter().filter_map(|e| e.help).collect();
    assert!(helps.iter().any(|h| h.contains(&format!("Closed @{long}."))), "hover spells out the closed tab: {helps:?}");
}

#[test]
fn a_long_closed_note_never_closes_more_tabs() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false), row("c", false)].into();
    let mut rt = shown_at(s, (1440.0, 900.0));
    for id in ["a", "b", "c"] {
        open_shown(&mut rt, id);
    }
    assert_eq!(ids(&rt.state), ["a", "b", "c"]);
    rt.update(|s, _| {
        s.tabs.closed_titles = (0..12).map(|i| (format!("z{i}"), format!("@an-older-session-{i}"))).collect();
        note_closed(s, s.clock + REOPEN_SECS);
    });
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.presented("tab-reopen").is_some());
    assert_eq!(ids(&rt.state), ["a", "b", "c"], "the note shares the bar; it doesn't take a tab's place");
}

#[test]
fn toolbar_buttons_coming_and_going_close_no_tab_but_a_narrower_window_does() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false), row("c", false), row("d", false)].into();
    open(&mut s, &["a", "b", "c", "d"]);
    s.tabs.start = 100.0;
    trailing_at(&mut s, [860.0, 0.0, 60.0, 30.0]);
    assert_eq!(ids(&s), ["a", "b", "c", "d"]);
    trailing_at(&mut s, [500.0, 0.0, 420.0, 30.0]);
    assert_eq!(ids(&s), ["a", "b", "c", "d"], "the same toolbar with another button in it keeps every tab");
    trailing_at(&mut s, [520.0, 0.0, 380.0, 30.0]);
    assert_eq!(ids(&s), ["c", "d"], "a narrower window closes the oldest, even at the capacity the buttons already left");
}

#[test]
fn coming_back_from_now_to_an_open_tab_closes_none_but_tabs_opened_meanwhile_fit() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false), row("c", false), row("d", false), row("e", false)].into();
    open(&mut s, &["a", "b", "c", "d"]);
    s.tabs.start = 100.0;
    trailing_at(&mut s, [860.0, 0.0, 60.0, 30.0]);
    trailing_at(&mut s, [500.0, 0.0, 420.0, 30.0]);
    crate::over::go(&mut s, Screen::Now);
    activate(&mut s, "b");
    s.tabs.start = 100.0;
    trailing_at(&mut s, [500.0, 0.0, 420.0, 30.0]);
    assert_eq!(ids(&s), ["a", "b", "c", "d"], "the window didn't change, so going back to a tab closes nothing");
    crate::over::go(&mut s, Screen::Now);
    crate::over::open_session(&mut s, "e");
    s.tabs.start = 100.0;
    trailing_at(&mut s, [500.0, 0.0, 420.0, 30.0]);
    assert_eq!(ids(&s), ["b", "e"], "a tab opened before the strip was measured again is fitted once it is");
}

fn key(rt: &mut rune::Runtime<App>, c: char) {
    rt.key(rune::KeyEvent { key: rune::Key::Command(c), mods: rune::Mods { cmd: true, ..rune::Mods::default() } });
    rt.frame(1.0 / 60.0);
}

#[test]
fn new_tab_opens_new_session_in_its_own_tab_where_jump_and_close_tab_still_work() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false)].into();
    open(&mut s, &["a", "b"]);
    s.composer.focused = false;
    let size = (1440.0, 900.0);
    let spec = rune::AppSpec::<App> { on_key: Some(crate::on_key), ..rune::AppSpec::new("Agenthail", size, crate::init, crate::ui::view) };
    let mut rt = rune::App::new(spec).init(move || s).headless_runtime(size, rune::Env { system_dark: true, scale: 1.0 });
    rt.frame(1.0 / 60.0);
    key(&mut rt, 't');
    assert_eq!((ids(&rt.state), rt.state.tabs.tabs.active()), (vec!["a", "b", tabs::NEW_SESSION], Some(tabs::NEW_SESSION)));
    assert!(rt.state.screen == Screen::NewSession && rt.state.new_session.is_some());
    rt.frame(1.0 / 60.0);
    assert!(rt.presented("new-session").is_some() && rt.presented("session-tabs").is_some(), "the form shows under the strip");
    key(&mut rt, 'n');
    assert_eq!(ids(&rt.state).len(), 3, "a second New Session goes to the open one");
    key(&mut rt, 'k');
    assert!(rt.state.ov.jump.is_some(), "Jump opens over New Session");
    rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: rune::Mods::default() });
    rt.frame(1.0 / 60.0);
    assert!(rt.state.ov.jump.is_none() && rt.state.screen == Screen::NewSession, "Escape closes Jump and leaves the form");
    key(&mut rt, 'w');
    assert_eq!((ids(&rt.state), rt.state.selected.as_deref()), (vec!["a", "b"], Some("b")));
    assert!(rt.state.screen == Screen::Session && rt.state.new_session.is_none(), "closing the tab cancels it");
}

#[test]
fn cancelling_new_session_puts_back_the_tab_it_made_room_for() {
    let mut s = app();
    open(&mut s, &["a", "b", "c"]);
    activate(&mut s, "b");
    s.tabs.capacity = 3;
    crate::ui::new_session::show(&mut s);
    assert_eq!(ids(&s), ["b", tabs::NEW_SESSION, "c"], "a, used longest ago, made room");
    assert!(s.tabs.closed.is_some());
    close(&mut s, tabs::NEW_SESSION);
    assert_eq!((ids(&s), s.tabs.tabs.active(), s.selected.as_deref()), (vec!["a", "b", "c"], Some("b"), Some("b")));
    assert!(s.tabs.closed.is_none(), "the closed note goes with it");
    crate::ui::new_session::show(&mut s);
    activate(&mut s, "c");
    assert_eq!(ids(&s), ["a", "b", "c"], "switching away from an untouched one puts it back too");
}

#[test]
fn a_saved_layout_leaves_out_new_session() {
    let mut s = app();
    open(&mut s, &["a", "b"]);
    crate::ui::new_session::show(&mut s);
    let mut t = app();
    load(&mut t, &saved(&s));
    assert_eq!((ids(&t), t.tabs.tabs.active()), (vec!["a", "b"], Some("b")));
}

#[test]
fn close_other_tabs_closes_a_tab_new_session_made_room_for_and_a_save_keeps_it() {
    let mut s = app();
    open(&mut s, &["a", "b", "c"]);
    s.tabs.capacity = 3;
    crate::ui::new_session::show(&mut s);
    assert_eq!(ids(&s), ["b", "c", tabs::NEW_SESSION]);
    let mut t = app();
    load(&mut t, &saved(&s));
    assert_eq!((ids(&t), t.tabs.tabs.active()), (vec!["a", "b", "c"], Some("c")), "a save while New Session shows keeps the tab it made room for");
    close_others(&mut s, "b");
    assert_eq!((ids(&s), s.selected.as_deref()), (vec!["b"], Some("b")));
    assert!(s.new_session.is_none());
}

#[test]
fn cancelling_new_session_keeps_an_earlier_closed_note() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false), row("c", false), row("d", false)].into();
    open(&mut s, &["a", "b", "c", "d"]);
    s.tabs.capacity = 3;
    fit(&mut s);
    assert_eq!((ids(&s), s.tabs.closed.as_ref().map(|(id, _, _)| id.as_str())), (vec!["b", "c", "d"], Some("a")));
    crate::ui::new_session::show(&mut s);
    assert_eq!(ids(&s), ["c", "d", tabs::NEW_SESSION]);
    close(&mut s, tabs::NEW_SESSION);
    assert_eq!(ids(&s), ["b", "c", "d"]);
    assert_eq!(s.tabs.closed.as_ref().map(|(id, words, _)| (id.as_str(), words.as_str())), Some(("a", "@a")), "the note still offers back the tab closed before");
}

#[test]
fn a_displaced_tab_reopened_then_closed_stays_closed_when_new_session_is_cancelled() {
    let mut s = app();
    open(&mut s, &["a", "b", "c"]);
    s.tabs.capacity = 3;
    crate::ui::new_session::show(&mut s);
    assert_eq!(ids(&s), ["b", "c", tabs::NEW_SESSION]);
    crate::ui::new_session::touch_for_test(&mut s);
    crate::over::open_session(&mut s, "a");
    s.tabs.capacity = 3;
    fit(&mut s);
    assert_eq!(ids(&s), ["c", tabs::NEW_SESSION, "a"]);
    close(&mut s, "a");
    assert!(!saved(&s).to_string().contains("\"a\""), "closed on purpose, so a save leaves it out");
    close(&mut s, tabs::NEW_SESSION);
    assert_eq!(ids(&s), ["c"], "a, closed on purpose, stays closed; b closed to make room for a, not for New Session");
}

#[test]
fn cancelling_new_session_opened_from_a_project_page_goes_back_to_it() {
    let mut s = app();
    open(&mut s, &["a", "b"]);
    crate::over::go(&mut s, Screen::Project("proj".into()));
    crate::ui::new_session::show(&mut s);
    assert!(s.screen == Screen::NewSession);
    close(&mut s, tabs::NEW_SESSION);
    assert!(s.screen == Screen::Project("proj".into()) && s.new_session.is_none());
    assert_eq!(ids(&s), ["a", "b"]);
}

#[test]
fn a_session_started_in_the_background_keeps_its_tab_and_the_order_of_use() {
    let mut s = app();
    open(&mut s, &["a", "b"]);
    s.tabs.capacity = 2;
    add(&mut s, "c");
    assert_eq!((ids(&s), s.tabs.tabs.active()), (vec!["b", "c"], Some("b")), "the session nobody has seen yet stays; a goes");
}

#[test]
fn only_the_room_new_session_took_comes_back_and_what_no_longer_fits_is_offered_back() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false), row("c", false)].into();
    open(&mut s, &["a", "b", "c"]);
    s.tabs.capacity = 3;
    crate::ui::new_session::show(&mut s);
    assert_eq!(ids(&s), ["b", "c", tabs::NEW_SESSION]);
    s.tabs.capacity = 2;
    fit(&mut s);
    assert_eq!(ids(&s), ["c", tabs::NEW_SESSION], "a narrower window closes b the usual way");
    let mut t = std::mem::replace(&mut s, app());
    close(&mut t, tabs::NEW_SESSION);
    assert_eq!(ids(&t), ["a", "c"], "a, closed for New Session, comes back in place");
    assert_eq!(t.tabs.closed.as_ref().map(|(_, words, _)| words.as_str()), Some("@b"));
    s.sessions = vec![row("a", false), row("b", false), row("c", false)].into();
    open(&mut s, &["a", "b", "c"]);
    s.tabs.capacity = 3;
    crate::ui::new_session::show(&mut s);
    s.tabs.capacity = 1;
    fit(&mut s);
    close(&mut s, tabs::NEW_SESSION);
    assert_eq!(ids(&s), ["c"]);
    assert_eq!(s.tabs.closed.as_ref().map(|(id, words, _)| (id.as_str(), words.as_str())), Some(("a", "@a and @b")), "no room, so it's offered back");
}

#[test]
fn an_expired_closed_note_never_comes_back() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false), row("c", false)].into();
    open(&mut s, &["a", "b", "c"]);
    s.tabs.capacity = 2;
    fit(&mut s);
    assert!(s.tabs.closed.is_some());
    s.clock += REOPEN_SECS + 1.0;
    expire(&mut s);
    assert!(s.tabs.closed.is_none() && s.tabs.closed_titles.is_empty());
}

#[test]
fn a_tab_new_session_made_room_for_stays_closed_once_its_session_is_archived() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false), row("c", false)].into();
    open(&mut s, &["a", "b", "c"]);
    s.tabs.capacity = 3;
    crate::ui::new_session::show(&mut s);
    assert_eq!(ids(&s), ["b", "c", tabs::NEW_SESSION]);
    s.sessions = vec![row("a", true), row("b", false), row("c", false)].into();
    reconcile(&mut s, true);
    assert!(!saved(&s).to_string().contains("\"a\""));
    assert!(s.tabs.closed.is_none(), "the note no longer offers it back");
    close(&mut s, tabs::NEW_SESSION);
    assert_eq!(ids(&s), ["b", "c"]);
}

#[test]
fn a_tab_new_session_made_room_for_comes_back_under_its_new_id_after_a_move() {
    let mut s = app();
    s.sessions = vec![row("a", false), row("b", false), row("c", false)].into();
    open(&mut s, &["a", "b", "c"]);
    s.tabs.capacity = 3;
    crate::ui::new_session::show(&mut s);
    s.rekeyed.insert("a".into(), "a2".into());
    s.sessions = vec![row("a2", false), row("b", false), row("c", false)].into();
    reconcile(&mut s, true);
    let saved = saved(&s).to_string();
    assert!(saved.contains("\"id\":\"a2\"") && !saved.contains("\"id\":\"a\"") && !saved.contains("\"a\",\"b\""), "{saved}");
    assert_eq!(s.tabs.closed.as_ref().map(|(id, _, _)| id.as_str()), Some("a2"));
    close(&mut s, tabs::NEW_SESSION);
    assert_eq!(ids(&s), ["a2", "b", "c"]);
}
