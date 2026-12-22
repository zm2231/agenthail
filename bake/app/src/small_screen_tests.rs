use super::rows_memo_lines::settle;
use super::text_scale::laid_out_in;
use super::*;

const LONG: &str = "Fix the flaky decisions test for other computers' inbox notes";
const ZAIN: (f32, f32) = (951.0, 639.0);

fn found(rt: &Runtime<App>, key: &str) -> Option<[f32; 4]> {
    rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).map(|e| e.rect)
}

fn lead_chat(dir: &Dir, size: (f32, f32), panel: bool) -> Runtime<App> {
    let mut rt = laid_out_in(1.0, "lead", dir, size, Some(LONG));
    rt.update(move |s, _| {
        let mut all = s.ov.d.sessions.to_vec();
        for x in all.iter_mut().filter(|x| x.id == "a") {
            x.checkout.branch = Some("ah/keep-the-toolbar-title-when-narrow".into());
            x.host.name = "zains-mac-mini".into();
        }
        s.ov.d.sessions = all.into();
        s.sessions = s.ov.d.sessions.clone();
        s.ov.inspector.set_open(panel);
    });
    settle(&mut rt);
    rt
}

fn apart(a: [f32; 4], b: [f32; 4]) -> bool {
    a[2] < 0.5 || b[2] < 0.5 || a[0] + a[2] <= b[0] + 0.5 || b[0] + b[2] <= a[0] + 0.5
}

#[test]
fn the_chat_header_gives_up_its_place_then_cuts_the_name_without_overlapping() {
    if !isolated("small_screen::the_chat_header_gives_up_its_place_then_cuts_the_name_without_overlapping") {
        return;
    }
    let dir = Dir::new("small-header");
    let full = found(&lead_chat(&dir, (1900.0, 900.0), false), "session-title").expect("the chat is named")[2];
    for width in [900.0, 951.0, 1100.0] {
        for panel in [false, true] {
            let rt = lead_chat(&dir, (width, 700.0), panel);
            let title = found(&rt, "session-title").expect("the chat is named");
            let slot = found(&rt, "session-place").expect("the place slot is laid out");
            let place = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains("zains-mac-mini"))).map(|e| e.rect).filter(|r| r[1] < slot[1] + slot[3] - 0.5).unwrap_or_default();
            let parts = [("name", title), ("Lead", found(&rt, "lead-pill").expect("the lead is marked")), ("status", found(&rt, "session-status").expect("the status shows")), ("place", place), ("Focus", found(&rt, "focus-switch").expect("Focus shows"))];
            for (i, (a, ra)) in parts.iter().enumerate() {
                for (b, rb) in &parts[i + 1..] {
                    assert!(apart(*ra, *rb), "{width} panel {panel}: {a} {ra:?} and {b} {rb:?} don't overlap");
                }
            }
            assert!(title[2] >= 80.0 - 0.5, "{width} panel {panel}: the name keeps at least 80 pt: {title:?}");
            if title[2] < full - 0.5 {
                assert!(place[2] < 0.5, "{width} panel {panel}: the place gives way before the name is cut: name {title:?} place {place:?}");
            }
        }
    }
}

#[test]
fn a_small_screen_shrinks_the_sidebar_before_the_panel() {
    if !isolated("small_screen::a_small_screen_shrinks_the_sidebar_before_the_panel") {
        return;
    }
    let dir = Dir::new("small-panes");
    let rt = lead_chat(&dir, ZAIN, true);
    let (side, rail) = (rt.state.ov.sidebar, rt.state.ov.inspector);
    assert_eq!((side.shown_width().round(), rail.shown_width().round()), (side.min_width(), rail.min_width()), "at 951x639 the sidebar and panel are at their smallest");
    let panel = found(&rt, "inspector-pane").expect("the panel is open");
    assert!(panel[0] + panel[2] <= ZAIN.0 + 0.5, "the panel ends inside the window: {panel:?}");
    let composer = found(&rt, "composer-box").expect("the message box shows");
    assert!(composer[1] + composer[3] <= ZAIN.1 + 0.5 && composer[0] + composer[2] <= panel[0] + 0.5, "the message box is inside the window and left of the panel: {composer:?}");
    let dir = Dir::new("small-panes-wider");
    let rt = lead_chat(&dir, (1200.0, 700.0), true);
    let (side, rail) = (rt.state.ov.sidebar, rt.state.ov.inspector);
    assert!(side.shown_width() < side.default_width() - 0.5 && (rail.shown_width() - rail.default_width()).abs() < 0.5, "a little short of room only the sidebar gives way: {} {}", side.shown_width(), rail.shown_width());
}

#[test]
fn the_window_moves_and_shrinks_into_the_visible_screen() {
    use crate::shell::onscreen::inside;
    let work = ((0.0, 25.0), (951.0, 639.0));
    assert_eq!(inside(((50.0, 50.0), (900.0, 600.0)), work), None, "a window already inside stays put");
    assert_eq!(inside(((0.0, 25.0), (1440.0, 900.0)), work), Some(((0.0, 25.0), (951.0, 639.0))), "a window larger than the screen shrinks to it");
    assert_eq!(inside(((750.0, 450.0), (500.0, 400.0)), work), Some(((451.0, 264.0), (500.0, 400.0))), "a window hanging off the right and bottom moves back whole, keeping its outer size");
    assert_eq!(inside(((-400.0, -10.0), (800.0, 600.0)), work), Some(((0.0, 25.0), (800.0, 600.0))), "a window above and left of the screen moves in");
    assert!(crate::shell::onscreen::MIN_SIZE.0 <= ZAIN.0 && crate::shell::onscreen::MIN_SIZE.1 <= ZAIN.1, "the smallest window fits a 951x639 screen");
}

#[test]
fn shot() {
    let Some(out) = std::env::var_os("AGENTHAIL_SHOT_DIR") else { return };
    if !isolated("small_screen::shot") {
        return;
    }
    let out = std::path::PathBuf::from(out);
    let dir = Dir::new("small-shot");
    for (name, panel) in [("chat-panel-open", true), ("chat-panel-closed", false)] {
        let mut rt = lead_chat(&dir, ZAIN, panel);
        rt.set_system_dark(true);
        settle(&mut rt);
        super::text_scale::render(&mut rt, ZAIN, &out.join(format!("small-{name}.png")));
    }
    let mut rt = super::lead_chat::lead_chat(&dir, json!({}), true, ZAIN);
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::project("p1")));
    rt.set_system_dark(true);
    for _ in 0..60 {
        rt.frame(DT);
    }
    super::text_scale::render(&mut rt, ZAIN, &out.join("small-project-lead.png"));
    for screen in ["project", "now"] {
        let mut rt = laid_out_in(1.0, screen, &dir, ZAIN, None);
        rt.set_system_dark(true);
        settle(&mut rt);
        super::text_scale::render(&mut rt, ZAIN, &out.join(format!("small-{}.png", if screen == "now" { "home" } else { screen })));
    }
}

#[test]
fn a_clicked_project_scrolls_clear_of_the_sidebars_top_fade() {
    if !isolated("small_screen::a_clicked_project_scrolls_clear_of_the_sidebars_top_fade") {
        return;
    }
    let dir = Dir::new("small-sidebar-fade");
    let mut raw = recorded(1, (0..96).map(|i| session(&format!("s{i}"), i % 50, json!({"project": {"id": format!("p{}", i % 24), "name": format!("Project {}", i % 24)}}))).collect());
    raw.projects = serde_json::from_value(json!((0..24).map(|i| json!({"id": format!("p{i}"), "displayName": format!("Project {i}"), "lastActive": at(1)})).collect::<Vec<_>>())).unwrap();
    let mut app = crate::empty(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    app.fixtures = Some(Fixtures { dir: dir.path(), streams: HashMap::new(), speed: 1.0 });
    let mut rt = runtime(app, ZAIN);
    rt.update(|s, _| {
        for i in 0..24 {
            crate::shell::go::toggle(s, &format!("p{i}"), false);
        }
    });
    settle(&mut rt);
    let fade = 28.0;
    let view = found(&rt, "sidebar-scroll").expect("the sidebar scrolls");
    let rows: Vec<(String, [f32; 4])> = rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("p-p"))).filter_map(|e| Some((e.key?, e.rect))).collect();
    let (key, at) = rows.iter().find(|(_, r)| r[1] > view[1] + 200.0).cloned().expect("a project is listed well down the sidebar");
    let offset = at[1] - view[1] - 10.0;
    rt.update(move |_, tx| tx.scroll_to_instant("sidebar-scroll", 0.0, offset));
    settle(&mut rt);
    let under = found(&rt, &key).expect("the project is still listed");
    assert!(under[1] < view[1] + fade && under[1] + under[3] > view[1] + 4.0, "{key} sits under the top fade: {under:?} view {view:?}");
    rt.pointer_move(under[0] + 40.0, under[1] + under[3] - 3.0);
    rt.pointer_down(under[0] + 40.0, under[1] + under[3] - 3.0);
    rt.pointer_up(under[0] + 40.0, under[1] + under[3] - 3.0);
    for _ in 0..60 {
        rt.frame(DT);
    }
    let after = found(&rt, &key).expect("the clicked project stays in the sidebar");
    assert!(after[1] >= view[1] + fade - 0.5, "{key} scrolls clear of the top fade ({fade} pt from {}): {after:?}", view[1]);
}

#[test]
fn a_short_chat_name_takes_only_its_own_width() {
    if !isolated("small_screen::a_short_chat_name_takes_only_its_own_width") {
        return;
    }
    let dir = Dir::new("small-short-name");
    let rt = laid_out_in(1.0, "session", &dir, (1440.0, 900.0), None);
    let (name, status) = (found(&rt, "session-title").expect("the chat is named"), found(&rt, "session-status").expect("the status shows"));
    assert!(name[2] < 40.0 && status[0] - (name[0] + name[2]) <= 8.5, "the name 'a' isn't padded out to the 80 pt floor: name {name:?} status {status:?}");
}

#[test]
fn closing_the_panel_gives_the_sidebar_back_its_own_width() {
    if !isolated("small_screen::closing_the_panel_gives_the_sidebar_back_its_own_width") {
        return;
    }
    let dir = Dir::new("small-restore");
    let mut rt = lead_chat(&dir, ZAIN, true);
    let chosen = rt.state.ov.sidebar.default_width();
    assert_eq!(rt.state.ov.sidebar.shown_width().round(), rt.state.ov.sidebar.min_width(), "with the panel open the sidebar is squeezed");
    rt.update(|s, _| s.ov.inspector.set_open(false));
    settle(&mut rt);
    assert_eq!(rt.state.ov.sidebar.shown_width().round(), chosen, "closing the panel gives the sidebar back its width");
    assert_eq!(rt.state.ov.chosen.sidebar.chosen(), Some(chosen), "the squeezed width never becomes the person's choice");
    rt.update(|s, _| s.ov.inspector.set_open(true));
    settle(&mut rt);
    rt.update(|s, _| s.ov.inspector.set_open(false));
    settle(&mut rt);
    assert_eq!(rt.state.ov.sidebar.shown_width().round(), chosen, "and again after a second open and close");
}

#[test]
fn the_place_beside_the_chat_name_shows_whole_or_not_at_all() {
    if !isolated("small_screen::the_place_beside_the_chat_name_shows_whole_or_not_at_all") {
        return;
    }
    let dir = Dir::new("small-place");
    for width in [900.0, 951.0, 1100.0, 1440.0] {
        for panel in [false, true] {
            let rt = lead_chat(&dir, (width, 700.0), panel);
            let row = found(&rt, "session-place").expect("the place slot is laid out");
            let place = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains("zains-mac-mini"))).expect("the place is built").rect;
            let whole = place[0] >= row[0] - 0.5 && place[0] + place[2] <= row[0] + row[2] + 0.5 && place[1] >= row[1] - 0.5 && place[1] + place[3] <= row[1] + row[3] + 0.5;
            let gone = place[1] >= row[1] + row[3] - 0.5;
            assert!(whole || gone, "{width} panel {panel}: the place shows whole or not at all: row {row:?} place {place:?}");
            if width >= 1440.0 && !panel {
                assert!(whole, "with room the place shows: {place:?}");
            }
        }
    }
}

#[test]
fn dragged_sidebar_and_panel_widths_are_back_after_a_restart() {
    if !isolated("small_screen::dragged_sidebar_and_panel_widths_are_back_after_a_restart") {
        return;
    }
    let wide = (1440.0, 900.0);
    let kept = |rt: &Runtime<App>| serde_json::from_str::<serde_json::Value>(&crate::over::layout::encode(&rt.state)).unwrap();
    let widths = |rt: &Runtime<App>| (rt.state.ov.sidebar.width(), rt.state.ov.inspector.width());
    let restarted = |name: &str, size, saved: serde_json::Value| {
        let dir = Dir::new(name);
        let file = std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Application Support/Agenthail/layout.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, saved.to_string()).unwrap();
        let mut rt = lead_chat(&dir, (2000.0, 900.0), true);
        rt.update(|s, _| crate::over::layout::load(s));
        rt.set_viewport(size, 1.0);
        settle(&mut rt);
        rt
    };
    let dir = Dir::new("pane-widths");
    let mut rt = lead_chat(&dir, wide, true);
    assert_eq!(kept(&rt)["paneWidths"], json!({}), "widths nobody changed aren't saved");
    let drag = |rt: &mut Runtime<App>, from: f32, to: f32| {
        rt.pointer_move(from, 500.0);
        rt.pointer_down(from, 500.0);
        for step in 1..=4 {
            rt.pointer_move(from + (to - from) * step as f32 / 4.0, 500.0);
            rt.frame(DT);
        }
        rt.pointer_up(to, 500.0);
        settle(rt);
    };
    let edges: Vec<f32> = rt.elements().into_iter().filter(|e| !e.exiting && e.role == "separator" && e.rect[3] > 400.0).map(|e| e.rect[0] + e.rect[2] / 2.0).collect();
    let [side, panel] = edges[..] else { panic!("the sidebar and the panel each have an edge to drag: {edges:?}") };
    drag(&mut rt, panel, panel - 80.0);
    drag(&mut rt, side, side - 40.0);
    assert_eq!(widths(&rt), (260.0, 420.0), "both edges were dragged");
    let saved = kept(&rt);
    assert_eq!(saved["paneWidths"], json!({"sidebar": 260.0, "inspector": 420.0}));

    let mut again = restarted("pane-widths-again", ZAIN, saved.clone());
    assert!(widths(&again).1 < 420.0, "a small window still narrows the panel: {:?}", widths(&again));
    assert_eq!(kept(&again)["paneWidths"], saved["paneWidths"], "the narrowed widths never replace the ones that were dragged");
    again.set_viewport(wide, 1.0);
    settle(&mut again);
    assert_eq!(widths(&again), (260.0, 420.0), "and a larger window shows them");
    again.update(|s, _| s.ov.inspector.reset_width());
    settle(&mut again);
    assert_eq!(kept(&again)["paneWidths"], json!({"sidebar": 260.0}), "resetting the panel forgets its width");

    for odd in [json!({}), json!({"paneWidths": {"sidebar": "wide", "inspector": null}})] {
        assert_eq!(widths(&restarted("pane-widths-odd", wide, odd)), (300.0, 340.0), "a file without widths opens at the usual ones");
    }
    assert_eq!(widths(&restarted("pane-widths-huge", (2400.0, 900.0), json!({"paneWidths": {"sidebar": 9000.0, "inspector": 1.0}}))), (480.0, 260.0), "a width out of range is held to it");
}
