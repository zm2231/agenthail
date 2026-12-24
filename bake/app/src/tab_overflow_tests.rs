use agenthail_ui::nav::{Event, Route};

use super::rows_memo_lines::settle;
use super::*;

const SAVED: usize = 22;
const ACTIVE: usize = 16;

fn ids() -> Vec<String> {
    (0..=SAVED).map(|i| format!("c{i:02}")).collect()
}

fn chats() -> Vec<Session> {
    ids().iter().enumerate().map(|(i, id)| session(id, i as u64 % 50, json!({"name": format!("Chat number {i} with a long working title")}))).collect()
}

fn support() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Application Support/Agenthail")
}

fn write_layout(older: bool) {
    let saved: Vec<String> = ids().into_iter().take(SAVED).collect();
    let layout = if older {
        json!({"tabs": {"tabs": saved.iter().map(|id| json!({"id": id, "kept": true})).collect::<Vec<_>>(), "active": saved[ACTIVE], "used": [], "on": true}})
    } else {
        json!({"navTabs": {"tabs": saved.iter().map(|id| json!({"url": format!("agenthail://session/{id}"), "title": id})).collect::<Vec<_>>(), "active": ACTIVE, "on": true}})
    };
    std::fs::create_dir_all(support()).unwrap();
    std::fs::write(support().join("layout.json"), layout.to_string()).unwrap();
}

fn launched(dir: &Dir, size: (f32, f32), panel: bool) -> Runtime<App> {
    let mut a = app(chats(), dir);
    crate::over::layout::load(&mut a);
    a.ov.persist = true;
    let mut rt = runtime(a, size);
    rt.update(move |s, _| {
        crate::over::nav::restored(s);
        s.ov.inspector.set_open(panel);
    });
    settle(&mut rt);
    settle(&mut rt);
    rt
}

fn rect(rt: &Runtime<App>, key: &str) -> Option<[f32; 4]> {
    rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).map(|e| e.rect)
}

fn active_inside(rt: &Runtime<App>, at: &str) {
    let id = rt.state.chat().nav.ids()[rt.state.chat().nav.active()];
    let strip = rect(rt, "session-tabs-scroll").unwrap_or_else(|| panic!("{at}: the strip is shown"));
    let tab = rect(rt, &format!("t-tab-{id}")).unwrap_or_else(|| panic!("{at}: the active tab is built"));
    assert!(tab[0] >= strip[0] - 0.5 && tab[0] + tab[2] <= strip[0] + strip[2] + 0.5, "{at}: the active tab {tab:?} is inside the strip {strip:?}");
    assert!((tab[2] - 96.0).abs() < 0.5, "{at}: an overflowing strip has shrunk its tabs to 96 points: {tab:?}");
}

fn kept(rt: &Runtime<App>, n: usize, at: &str) {
    let open: Vec<Route> = rt.state.chat().nav.tabs().iter().filter_map(|t| t.route().cloned()).collect();
    let want: Vec<Route> = ids().into_iter().take(n).map(Route::session).collect();
    assert_eq!(open, want, "{at}: every tab is kept, in order");
    assert!(rt.state.chat().strip.closed.is_none(), "{at}: nothing was closed for room");
}

#[test]
fn twenty_two_saved_tabs_are_all_kept_and_the_active_one_stays_in_view() {
    if !isolated("tab_overflow::twenty_two_saved_tabs_are_all_kept_and_the_active_one_stays_in_view") {
        return;
    }
    for older in [true, false] {
        for size in [(1440.0, 900.0), (951.0, 639.0)] {
            for panel in [false, true] {
                let at = format!("{} at {}, panel {}", if older { "older tabs" } else { "navTabs" }, size.0, if panel { "open" } else { "closed" });
                let dir = Dir::new("tab-overflow");
                write_layout(older);
                let mut rt = launched(&dir, size, panel);
                kept(&rt, SAVED, &format!("{at}, after launch"));
                assert_eq!(rt.state.chat().nav.active(), ACTIVE, "{at}: the saved tab is active");
                active_inside(&rt, &format!("{at}, after launch"));
                rt.update(move |s, _| s.ov.inspector.set_open(!panel));
                settle(&mut rt);
                active_inside(&rt, &format!("{at}, after the panel toggles"));

                rt.update(|s, _| crate::over::nav::send(s, Event::NewTab(Route::session(format!("c{SAVED:02}")))));
                settle(&mut rt);
                kept(&rt, SAVED + 1, &format!("{at}, after a 23rd"));
                active_inside(&rt, &format!("{at}, after a 23rd"));
                rt.update(|s, _| crate::over::nav::send(s, Event::ActivateTab(3)));
                settle(&mut rt);
                active_inside(&rt, &format!("{at}, after switching to an early tab"));

                rt.update(|s, _| crate::over::layout::save_now(s).unwrap());
                let mut again = launched(&dir, size, panel);
                kept(&again, SAVED + 1, &format!("{at}, after a save and reload"));
                assert_eq!(again.state.chat().nav.active(), 3, "{at}: the active tab comes back");
                active_inside(&again, &format!("{at}, after a save and reload"));
                again.update(|s, _| crate::over::nav::send(s, Event::ActivateTab(SAVED)));
                settle(&mut again);
                active_inside(&again, &format!("{at}, after switching to the last tab"));
            }
        }
    }
}

fn list_items(rt: &Runtime<App>) -> Vec<rune::ElementInfo> {
    rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("tab-list-menu") && e.key.as_deref().is_some_and(|k| k.starts_with("tab-list-") && k[9..].parse::<u64>().is_ok())).collect()
}

fn press_at(rt: &mut Runtime<App>, r: [f32; 4]) {
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

#[test]
fn the_tab_count_opens_a_menu_of_every_tab_that_switches_and_closes() {
    if !isolated("tab_overflow::the_tab_count_opens_a_menu_of_every_tab_that_switches_and_closes") {
        return;
    }
    let dir = Dir::new("tab-overflow-menu");
    write_layout(false);
    let mut rt = launched(&dir, (1440.0, 900.0), false);
    let button = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("tab-list-button")).expect("an overflowing strip ends with the tab count");
    assert_eq!(button.label.as_deref(), Some("All 22 tabs"), "it names what it opens");
    assert_eq!(button.role, "button");
    assert!(button.focusable, "it is reachable by keyboard");
    let strip = rect(&rt, "session-tabs").unwrap();
    assert!(button.rect[0] + button.rect[2] <= strip[0] + strip[2] + 0.5, "it sits at the end of the strip");

    press_at(&mut rt, button.rect);
    let items = list_items(&rt);
    assert_eq!(items.len(), SAVED, "the menu lists every tab");
    let current: Vec<String> = items.iter().filter_map(|e| e.accessible_name.clone()).filter(|n| n.ends_with("current tab")).collect();
    assert_eq!(current.len(), 1, "one item is marked current: {current:?}");
    assert!(current[0].starts_with("Chat number 16"), "it is the active tab: {current:?}");

    let first = items[0].rect;
    press_at(&mut rt, first);
    assert_eq!(rt.state.chat().nav.active(), 0, "picking a tab switches to it");
    assert!(!rt.state.chat().strip.listing, "and closes the menu");
    active_inside(&rt, "after picking the first tab from the menu");

    rt.update(|s, _| s.chat_mut().strip.listing = true);
    settle(&mut rt);
    let close = rect(&rt, "tab-list-close").expect("the menu has a way to close a tab");
    rt.pointer_move(close[0] + close[2] / 2.0, close[1] + close[3] / 2.0);
    settle(&mut rt);
    rt.update(|s, _| s.chat_mut().strip.list_sub = true);
    settle(&mut rt);
    let last = format!("tab-list-close-{}", rt.state.chat().nav.ids()[SAVED - 1]);
    let target = rect(&rt, &last).expect("each tab can be closed from the menu");
    press_at(&mut rt, target);
    assert_eq!(rt.state.chat().nav.tabs().len(), SAVED - 1, "closing from the menu closes that tab");
    assert!(rt.state.chat().strip.closed.is_some(), "and offers it back");
}

fn plates(rt: &Runtime<App>) -> Vec<(String, rune::Color)> {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting && e.path.contains("/session-tabs/") && !e.path.contains("/avatar"))
        .filter(|e| e.fill.a > 0.5 && e.rect[2] >= 8.0 && e.rect[3] >= 8.0)
        .map(|e| (e.path, e.fill))
        .collect()
}

#[test]
fn the_tab_strip_paints_no_plates_over_a_wallpaper() {
    if !isolated("tab_overflow::the_tab_strip_paints_no_plates_over_a_wallpaper") {
        return;
    }
    let dir = Dir::new("tab-overflow-plates");
    write_layout(false);
    let mut rt = launched(&dir, (1440.0, 900.0), false);
    rt.set_system_dark(true);
    let view: feed::look::View = serde_json::from_value(json!({"values": {"theme": "dark", "background": "gradient: 135deg, #1b2230 0%, #4a2c8a 100%", "glass": "on", "glass.opacity": 0.3, "glass.border": 0.08}})).unwrap();
    crate::look::take_view(crate::look::ticket(), view);
    rt.update(|s, _| {
        for x in std::sync::Arc::make_mut(&mut s.sessions).iter_mut().filter(|x| x.id == "c17") {
            x.status = "busy".into();
        }
    });
    settle(&mut rt);
    assert!(plates(&rt).is_empty(), "at rest no part of a tab is painted solid: {:?}", plates(&rt));
    let id = rt.state.chat().nav.ids()[ACTIVE + 1];
    let tab = rect(&rt, &format!("t-tab-{id}")).expect("a tab beside the active one");
    rt.pointer_move(tab[0] + tab[2] - 8.0, tab[1] + tab[3] / 2.0);
    settle(&mut rt);
    assert!(plates(&rt).is_empty(), "under the pointer no part of a tab is painted solid: {:?}", plates(&rt));
    let grounds: Vec<(String, rune::Color)> = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("/session-tabs/") && matches!(e.key.as_deref(), Some("ground" | "ground-base" | "ground-rest" | "ground-hover" | "status"))).filter(|e| e.fill.a > 0.0).map(|e| (e.path, e.fill)).collect();
    assert!(grounds.is_empty(), "the trailing slot adds no square of its own over the tab's wash: {grounds:?}");
}
