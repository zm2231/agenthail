use super::*;

fn press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..40 {
        rt.frame(DT);
    }
}

fn open(rt: &Runtime<App>) -> bool {
    if rt.state.screen == Screen::Now { rt.state.ov.now_rail.is_open() } else { rt.state.ov.inspector.is_open() }
}

fn shown(rt: &Runtime<App>, key: &str) -> bool {
    rt.presented(key).is_some_and(|(r, _)| r[2] > 1.0 && r[0] < 1440.0)
}

#[test]
fn every_screen_with_a_side_panel_has_a_toolbar_button_and_shortcut_to_hide_and_show_it() {
    if !isolated("panel_toggle::every_screen_with_a_side_panel_has_a_toolbar_button_and_shortcut_to_hide_and_show_it") {
        return;
    }
    let dir = Dir::new("panel-toggle");
    for (screen, content) in [("lead", Some("work-panel")), ("session", None), ("now", Some("now-rail"))] {
        let mut rt = super::text_scale::laid_out(1.0, screen, &dir);
        assert!(open(&rt), "{screen} opens with its panel shown");
        assert!(rt.find("inspector-toggle").is_some(), "{screen} has the panel button in its toolbar");
        assert!(rt.find("sidebar-toggle").is_some(), "{screen} has the sidebar button in its toolbar");
        if let Some(c) = content {
            assert!(shown(&rt, c), "{screen} shows {c}");
        }
        press(&mut rt, "inspector-toggle");
        assert!(!open(&rt), "the button hides the panel on {screen}");
        if let Some(c) = content {
            assert!(!shown(&rt, c), "{screen} hides {c}");
        }
        press(&mut rt, "inspector-toggle");
        assert!(open(&rt), "the button shows the panel again on {screen}");
        rt.update(|s, tx| crate::ui::keys::run(s, crate::ui::keys::Act::ToggleInspector, tx));
        assert!(!open(&rt), "the shortcut hides the panel on {screen}");
        rt.update(|s, tx| crate::ui::keys::run(s, crate::ui::keys::Act::ToggleInspector, tx));
        assert!(open(&rt), "the shortcut shows the panel again on {screen}");
        let side = rt.state.screen == Screen::Now;
        let sidebar_open = |rt: &Runtime<App>| if side { rt.state.ov.now_side.is_open() } else { rt.state.ov.sidebar.is_open() };
        assert!(sidebar_open(&rt), "{screen} opens with its sidebar shown");
        press(&mut rt, "sidebar-toggle");
        assert!(!sidebar_open(&rt), "the sidebar button hides the sidebar on {screen}");
        press(&mut rt, "sidebar-toggle");
        assert!(sidebar_open(&rt), "the sidebar button shows the sidebar again on {screen}");
    }
}

#[test]
fn screens_without_a_panel_have_no_panel_button() {
    if !isolated("panel_toggle::screens_without_a_panel_have_no_panel_button") {
        return;
    }
    let dir = Dir::new("panel-toggle-board");
    let mut rt = super::text_scale::laid_out(1.0, "lead", &dir);
    rt.update(|s, _| crate::over::layout::toggle_board(s, "p1"));
    for _ in 0..4 {
        rt.frame(DT);
    }
    assert!(rt.find("inspector-toggle").is_none(), "the board has no panel button");
    let rt = super::text_scale::laid_out(1.0, "work", &dir);
    assert!(rt.find("inspector-toggle").is_none(), "a work item keeps its side column in the page, with no panel button");
    assert!(rt.find("work-side").is_some(), "the work item's side column is on the page");
    let mut rt = super::text_scale::laid_out(1.0, "brief", &dir);
    assert!(rt.find("inspector-toggle").is_none(), "the Now brief has no panel button");
    rt.update(|s, _| s.ov.now_brief = false);
    for _ in 0..4 {
        rt.frame(DT);
    }
    assert!(rt.find("inspector-toggle").is_some(), "the Now panes have the panel button");
}

#[test]
fn shot() {
    let Some(out) = std::env::var_os("AGENTHAIL_SHOT_DIR") else { return };
    if !isolated("panel_toggle::shot") {
        return;
    }
    let out = std::path::PathBuf::from(out);
    let dir = Dir::new("panel-toggle-shot");
    for screen in ["lead", "session"] {
        let mut rt = super::text_scale::laid_out(1.0, screen, &dir);
        super::text_scale::render(&mut rt, (1440.0, 900.0), &out.join(format!("{screen}-shown.png")));
        rt.update(|s, _| s.ov.inspector.toggle());
        for _ in 0..40 {
            rt.frame(DT);
        }
        super::text_scale::render(&mut rt, (1440.0, 900.0), &out.join(format!("{screen}-hidden.png")));
    }
}
