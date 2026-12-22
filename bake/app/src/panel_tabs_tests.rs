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

fn says(rt: &Runtime<App>, words: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(words)))
}

fn with_views(dir: &Dir) -> Runtime<App> {
    let mut rt = super::text_scale::laid_out(1.0, "session", dir);
    rt.update(|s, _| {
        let items: Vec<feed::Item> = serde_json::from_value(json!([
            {"id": "u2", "kind": "message", "role": "user", "text": "Chart the sales."},
            {"id": "c1", "kind": "toolCall", "title": "mcp__agenthail__agenthail_view", "callId": "k1", "text": "{\"name\":\"sales\"}"},
            {"id": "r1", "kind": "toolResult", "callId": "k1", "text": "{}", "view": {"name": "sales", "title": "Sales by month", "height": 240, "version": 1}},
            {"id": "c2", "kind": "toolCall", "title": "mcp__agenthail__agenthail_view", "callId": "k2", "text": "{\"name\":\"sales\"}"},
            {"id": "r2", "kind": "toolResult", "callId": "k2", "text": "{}", "view": {"name": "sales", "title": "Sales by week", "height": 240, "version": 2}},
        ]))
        .unwrap();
        if let Some(pane) = s.panes.get_mut("a") {
            pane.transcript.prepend(items);
            let mut counter = 0;
            pane.rebuild(&mut counter);
        }
    });
    for _ in 0..40 {
        rt.frame(DT);
    }
    rt
}

#[test]
fn the_session_panel_is_tabs_and_changes_moved_into_it() {
    if !isolated("panel_tabs::the_session_panel_is_tabs_and_changes_moved_into_it") {
        return;
    }
    let dir = Dir::new("panel-tabs");
    let mut rt = super::text_scale::laid_out(1.0, "session", &dir);
    for tab in ["panel-tab-overview", "panel-tab-decisions", "panel-tab-changes"] {
        assert!(rt.find(tab).is_some(), "{tab} is in the panel");
    }
    assert!(rt.find("tab-changes").is_none() && rt.find("tab-conversation").is_none(), "the conversation has no Changes switch above it");
    assert!(rt.find("rail").is_some(), "Overview shows the session's sections");
    press(&mut rt, "panel-tab-changes");
    assert_eq!(rt.state.tab, crate::ui::panel::CHANGES);
    assert!(says(&rt, "No file edits in this conversation yet"), "Changes shows in the panel");
    assert!(rt.find("rail").is_none(), "Overview's sections leave with their tab");
    rt.update(|s, _| crate::show_changes(s));
    assert!(rt.state.ov.inspector.is_open() && rt.state.tab == crate::ui::panel::CHANGES, "Show changes opens the panel on Changes");
}

fn publish(rt: &mut Runtime<App>, n: u64) {
    rt.update(|s, _| {
        let items: Vec<feed::Item> = serde_json::from_value(json!([
            {"id": format!("c{n}"), "kind": "toolCall", "title": "mcp__agenthail__agenthail_view", "callId": format!("k{n}"), "text": "{\"name\":\"sales\"}"},
            {"id": format!("r{n}"), "kind": "toolResult", "callId": format!("k{n}"), "text": "{}", "timestamp": format!("2099-01-01T00:00:0{n}Z"), "view": {"name": "sales", "title": "Sales by week", "height": 240, "version": n}},
        ]))
        .unwrap();
        if let Some(pane) = s.panes.get_mut("a") {
            pane.transcript.apply(100 + n, items.into_iter().map(feed::wire::Event::Upsert).collect());
            let mut counter = 0;
            pane.rebuild(&mut counter);
        }
    });
    for _ in 0..40 {
        rt.frame(DT);
    }
}

#[test]
fn each_view_is_its_own_tab_that_stays_closed_until_a_new_version() {
    if !isolated("panel_tabs::each_view_is_its_own_tab_that_stays_closed_until_a_new_version") {
        return;
    }
    let dir = Dir::new("panel-views");
    let mut rt = with_views(&dir);
    assert!(rt.find("view-view:r2").is_some(), "the newest showing of a view is a row");
    assert!(says(&rt, "Sales by month · shown again below"), "an earlier showing points down to the newest");
    assert!(rt.find("panel-tab-views").is_none(), "there is no Views list tab");
    assert!(rt.find("panel-tab-view:sales").is_some(), "the view has its own tab");
    assert_eq!(rt.state.tab, crate::ui::panel::OVERVIEW, "a view arriving doesn't switch the tab");
    assert!(rt.find("panel-tab-new-view:sales").is_none(), "a view already there when the chat opened isn't marked new");

    publish(&mut rt, 3);
    assert_eq!(rt.state.tab, crate::ui::panel::OVERVIEW, "a new version doesn't switch the tab either");
    assert!(rt.find("panel-tab-new-view:sales").is_some(), "its tab is marked unseen");
    press(&mut rt, "panel-tab-view:sales");
    assert_eq!(rt.state.tab, "view:sales");
    let wanted: Vec<_> = crate::views::wanted(&rt.state).into_iter().map(|(k, v)| (k.name, k.place, v)).collect();
    assert!(wanted.contains(&("sales".into(), crate::views::Place::Tab, 3)), "the tab wants version 3: {wanted:?}");
    press(&mut rt, "panel-tab-overview");
    assert!(rt.find("panel-tab-new-view:sales").is_none(), "seeing it clears the mark");

    press(&mut rt, "panel-tab-view:sales");
    press(&mut rt, "panel-tab-close-view:sales");
    assert!(rt.find("panel-tab-view:sales").is_none(), "closing removes the tab");
    assert_eq!(rt.state.tab, crate::ui::panel::OVERVIEW, "and goes back to Overview");
    publish(&mut rt, 3);
    assert!(rt.find("panel-tab-view:sales").is_none(), "the same version doesn't bring it back");
    publish(&mut rt, 4);
    assert!(rt.find("panel-tab-view:sales").is_some(), "a new version brings it back");
    press(&mut rt, "panel-tab-view:sales");
    press(&mut rt, "panel-tab-close-view:sales");
    rt.update(|s, _| crate::ui::panel::open_view(s, "sales"));
    for _ in 0..20 {
        rt.frame(DT);
    }
    assert!(rt.find("panel-tab-view:sales").is_some() && rt.state.tab == "view:sales", "reopening adds and selects it");
}

#[test]
fn an_app_added_to_the_panel_is_a_tab_that_closes_and_is_kept() {
    if !isolated("panel_tabs::an_app_added_to_the_panel_is_a_tab_that_closes_and_is_kept") {
        return;
    }
    let dir = Dir::new("panel-apps");
    let mut rt = super::text_scale::laid_out(1.0, "session", &dir);
    rt.update(|s, _| crate::ui::panel::pin_extension(s, "local/forge/page"));
    for _ in 0..20 {
        rt.frame(DT);
    }
    assert!(rt.find("panel-tab-ext:local/forge/page").is_some(), "the app is a panel tab");
    assert!(says(&rt, "This app isn't on any computer this app can reach."), "a missing app says so in its tab");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&crate::over::layout::encode(&rt.state)).unwrap()["panelExtensions"], json!(["local/forge/page"]), "the tab is kept with the layout");
    press(&mut rt, "panel-tab-close-ext:local/forge/page");
    assert!(rt.find("panel-tab-ext:local/forge/page").is_none() && rt.state.panel.extensions.is_empty(), "closing removes it");
}

#[test]
fn only_the_newest_views_stay_live_and_older_ones_open_in_the_panel() {
    if !isolated("panel_tabs::only_the_newest_views_stay_live_and_older_ones_open_in_the_panel") {
        return;
    }
    let dir = Dir::new("panel-many-views");
    let mut rt = super::text_scale::laid_out(1.0, "session", &dir);
    rt.update(|s, _| {
        let items: Vec<feed::Item> = (0..9)
            .map(|i| serde_json::from_value(json!({"id": format!("r{i}"), "kind": "toolResult", "callId": format!("k{i}"), "text": "{}", "view": {"name": format!("v{i}"), "title": format!("View {i}"), "version": 1}})).unwrap())
            .collect();
        if let Some(pane) = s.panes.get_mut("a") {
            pane.transcript.prepend(items);
            let mut counter = 0;
            pane.rebuild(&mut counter);
        }
    });
    for _ in 0..40 {
        rt.frame(DT);
    }
    let live: Vec<bool> = (0..9).map(|i| rt.state.views.is_live(&crate::views::Key::new("a", &format!("v{i}"), crate::views::Place::Inline))).collect();
    assert_eq!(live, [false, false, false, true, true, true, true, true, true], "the six newest views are live");
    assert!(rt.state.views.pages() <= 16, "web views stay bounded: {}", rt.state.views.pages());
    assert!(rt.find("view-parked-view:r0").is_some(), "an older view waits behind Open in panel");
    assert!(rt.find("view-open-v0").is_some(), "it offers Open in panel");
    rt.update(|s, _| crate::ui::panel::open_view(s, "v0"));
    for _ in 0..20 {
        rt.frame(DT);
    }
    assert_eq!(rt.state.tab, "view:v0");
    assert!(rt.state.views.is_live(&crate::views::Key::new("a", "v0", crate::views::Place::Tab)), "opening it in the panel makes it live there");
}

#[test]
fn each_window_drives_the_extension_tab_its_own_panel_shows() {
    if !isolated("panel_tabs::each_window_drives_the_extension_tab_its_own_panel_shows") {
        return;
    }
    let dir = Dir::new("panel-tabs-windows");
    let mut rt = super::text_scale::laid_out(1.0, "session", &dir);
    rt.update(|s, _| {
        s.panel.extensions = vec!["notes".into(), "board".into()];
        crate::ui::panel::select(s, "ext:notes");
        let main = s.windows.current();
        let other = crate::ui::window::open(s, "a");
        crate::ui::window::within(s, other, |s| crate::ui::panel::select(s, "ext:board"));

        let mut shown = crate::ui::window::extension_panels(s);
        shown.sort();
        let mut both = vec![main, other];
        both.sort();
        assert_eq!(shown, both, "both windows show an extension tab");
        let mut tabs = Vec::new();
        for w in crate::ui::window::extension_panels(s) {
            crate::ui::window::within(s, w, |s| tabs.push((w, crate::ui::panel::extension_tab(s).map(str::to_string))));
        }
        tabs.sort();
        let mut want = vec![(main, Some("notes".to_string())), (other, Some("board".to_string()))];
        want.sort();
        assert_eq!(tabs, want, "each window drives its own tab's extension");
        assert_eq!(s.windows.current(), main, "driving the other window returns to this one");
        assert_eq!(crate::ui::panel::extension_tab(s), Some("notes"));

        crate::ui::window::within(s, other, |s| s.ov.inspector.set_open(false));
        assert_eq!(crate::ui::window::extension_panels(s), vec![main], "a window whose panel is closed drives nothing");
    });
}
