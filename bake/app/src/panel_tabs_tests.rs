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
    with_views_at(dir, (1440.0, 900.0), 1.0)
}

pub(super) fn with_views_at(dir: &Dir, size: (f32, f32), scale: f32) -> Runtime<App> {
    let mut rt = super::text_scale::laid_out_in(scale, "session", dir, size, None);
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
    assert!(rt.find("rail").is_some(), "Overview shows the chat's sections");
    press(&mut rt, "panel-tab-changes");
    assert_eq!(rt.state.tab, crate::ui::panel::CHANGES);
    assert!(says(&rt, "No file edits in this chat yet"), "Changes shows in the panel");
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

pub(super) fn apps_daemon() -> feed::catalog::Client {
    serving(json!([{"id": "notes", "label": "Notes", "state": "loaded", "page": {"port": 1, "entry": "/"}}]), json!({"hosts": []}))
}

fn serving(apps: serde_json::Value, hosts: serde_json::Value) -> feed::catalog::Client {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (apps, hosts) = (apps.clone(), hosts.clone());
            std::thread::spawn(move || {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                let _ = reader.read_line(&mut first);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                let reply = if first.starts_with("GET /api/v1/extensions") {
                    json!({"host": "running", "extensions": apps})
                } else if first.starts_with("GET /api/v1/hosts") {
                    hosts
                } else {
                    json!({"items": []})
                }
                .to_string();
                let mut stream = stream;
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
            });
        }
    });
    feed::catalog::Client::new(&base, "t")
}

fn offered(rt: &Runtime<App>, words: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.path.contains("/panel-add-menu/") && e.text.as_deref() == Some(words))
}

fn pick(rt: &mut Runtime<App>, words: &str) {
    let started = std::time::Instant::now();
    let rect = loop {
        if let Some(e) = rt.elements().into_iter().find(|e| !e.exiting && e.path.contains("/panel-add-menu/") && e.text.as_deref() == Some(words)) {
            break e.rect;
        }
        assert!(started.elapsed() < WAIT, "{words} never showed in the menu");
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let (x, y) = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..40 {
        rt.frame(DT);
    }
}

#[test]
fn the_add_menu_offers_apps_with_a_page_and_closed_views() {
    if !isolated("panel_tabs::the_add_menu_offers_apps_with_a_page_and_closed_views") {
        return;
    }
    let dir = Dir::new("panel-add");
    let mut rt = with_views(&dir);
    rt.update(|s, _| s.hosts.connected(apps_daemon()));
    press(&mut rt, "panel-tab-view:sales");
    press(&mut rt, "panel-tab-close-view:sales");

    press(&mut rt, "panel-add-trigger");
    pick(&mut rt, "Notes");
    assert!(rt.state.tab.starts_with("ext:") && rt.state.panel.extensions.len() == 1, "picking an app adds its tab and selects it: {}", rt.state.tab);
    assert!(rt.find(&format!("panel-tab-{}", rt.state.tab)).is_some());

    press(&mut rt, "panel-add-trigger");
    assert!(!offered(&rt, "Notes"), "an app already in the strip isn't offered again");
    pick(&mut rt, "Sales by week");
    assert_eq!(rt.state.tab, "view:sales", "a closed view comes back selected");
    assert!(rt.find("panel-tab-view:sales").is_some());

    press(&mut rt, "panel-add-trigger");
    assert!(!offered(&rt, "Sales by week"), "an open view isn't listed as closed");
}

#[test]
fn two_apps_with_one_name_say_which_computer_each_is_on() {
    if !isolated("panel_tabs::two_apps_with_one_name_say_which_computer_each_is_on") {
        return;
    }
    let dir = Dir::new("panel-add-twins");
    let mut rt = with_views(&dir);
    let disk = json!([{"id": "disk", "label": "Disk", "state": "loaded", "page": {"port": 1, "entry": "/"}}]);
    let hosts = json!({"host": {"id": "h1", "name": "forge-agents"}, "hosts": [{"id": "h2", "name": "zains-mac-mini", "state": "connected"}]});
    rt.update(|s, _| s.hosts.connected(serving(disk, hosts)));
    press(&mut rt, "panel-add-trigger");
    pick(&mut rt, "Disk · zains-mac-mini");
    assert!(offered_after_reopen(&mut rt, "Disk · forge-agents"), "the other Disk is named by its computer too");
    let tab = format!("panel-tab-{}", rt.state.tab);
    let label = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(tab.as_str())).and_then(|e| e.label);
    assert_eq!(label.as_deref(), Some("Disk · zains-mac-mini"), "and the tab says which one it is");
    rt.update(|s, _| {
        let id = s.panel.extensions[0].clone();
        crate::over::extensions::toggle_pin(s, id);
        crate::over::nav::go(s, agenthail_ui::nav::Route::apps());
    });
    for _ in 0..10 {
        rt.frame(DT);
    }
    let shown: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text.or(e.label)).collect();
    for name in ["Disk · forge-agents", "Disk · zains-mac-mini"] {
        assert!(shown.iter().any(|t| t == name), "the Apps page names {name}: {shown:?}");
    }
    assert!(shown.iter().any(|t| t == "Pin Disk · forge-agents"), "and so does its pin button: {shown:?}");
    let pinned: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("pin-"))).filter_map(|e| e.label).collect();
    assert_eq!(pinned, ["Disk · zains-mac-mini"], "the pinned sidebar entry says which computer");
}

fn offered_after_reopen(rt: &mut Runtime<App>, words: &str) -> bool {
    press(rt, "panel-add-trigger");
    let started = std::time::Instant::now();
    while !offered(rt, words) && started.elapsed() < WAIT {
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let shown = offered(rt, words);
    press(rt, "panel-add-trigger");
    shown
}

#[test]
fn a_chats_selected_tab_comes_back_after_a_restart() {
    if !isolated("panel_tabs::a_chats_selected_tab_comes_back_after_a_restart") {
        return;
    }
    let dir = Dir::new("panel-restart");
    let mut rt = with_views(&dir);
    press(&mut rt, "panel-tab-view:sales");
    rt.update(|s, _| {
        s.ov.persist = true;
        crate::over::layout::save_now(s).unwrap();
    });
    let mut again = crate::empty(Overview::recorded(recorded(1, vec![session("a", 0, json!({}))])), true);
    crate::over::layout::load(&mut again);
    assert_eq!(crate::ui::panel_views::remembered(&again, "a").as_deref(), Some("view:sales"), "the chat opens on the tab it was left on");
    assert_eq!(crate::ui::panel_views::remembered(&again, "b"), None, "a chat never opened has nothing remembered");
}

#[test]
fn a_moved_chat_keeps_its_tabs() {
    if !isolated("panel_tabs::a_moved_chat_keeps_its_tabs") {
        return;
    }
    let dir = Dir::new("panel-rekey");
    let mut rt = with_views(&dir);
    press(&mut rt, "panel-tab-view:sales");
    press(&mut rt, "panel-tab-close-view:sales");
    press(&mut rt, "panel-tab-changes");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("b")));
    for _ in 0..20 {
        rt.frame(DT);
    }
    rt.update(|s, _| {
        crate::follow_rekeys(s, [("a".to_string(), "a2".to_string())]);
    });
    let saved = serde_json::from_str::<serde_json::Value>(&crate::over::layout::encode(&rt.state)).unwrap()["chatPanels"].clone();
    assert!(saved.get("a").is_none() && saved["a2"]["selected"] == "changes" && saved["a2"]["closed"]["sales"].is_u64(), "the chat's tabs move with it: {saved}");
}

#[test]
fn remembered_chats_are_bounded_and_the_oldest_go_first() {
    let saved: serde_json::Map<String, serde_json::Value> = (0..150).map(|i| (format!("c{i}"), json!({"selected": "changes", "at": i}))).collect();
    let kept = crate::ui::panel_views::Memory::from_json(&serde_json::Value::Object(saved)).to_json();
    let kept = kept.as_object().unwrap();
    assert!(kept.len() <= 100, "{} chats kept", kept.len());
    assert!(kept.contains_key("c149") && !kept.contains_key("c0"), "the most recently used chats stay");
}

#[test]
fn many_tabs_stay_on_one_scrolling_row() {
    if !isolated("panel_tabs::many_tabs_stay_on_one_scrolling_row") {
        return;
    }
    let dir = Dir::new("panel-many-tabs");
    let mut rt = with_views(&dir);
    rt.update(|s, _| {
        for app in ["notes", "board", "forge", "metrics", "deploys", "inbox"] {
            crate::ui::panel::pin_extension(s, &format!("local/{app}/page"));
        }
        crate::ui::panel::select(s, crate::ui::panel::OVERVIEW);
    });
    for _ in 0..40 {
        rt.frame(DT);
    }
    let tabs: Vec<[f32; 4]> = rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("panel-tab-") && !k.starts_with("panel-tab-close-") && !k.starts_with("panel-tab-new-"))).map(|e| e.rect).collect();
    assert!(tabs.len() >= 10, "every tab is in the strip: {}", tabs.len());
    assert!(tabs.iter().all(|r| (r[1] - tabs[0][1]).abs() < 0.5), "the tabs never wrap to a second row: {tabs:?}");
    let (strip, add) = (rt.elements().into_iter().find(|e| e.key.as_deref() == Some("panel-tabs-scroll")).unwrap().rect, rt.elements().into_iter().find(|e| e.key.as_deref() == Some("panel-add-trigger")).unwrap().rect);
    assert!(tabs.iter().any(|r| r[0] + r[2] > strip[0] + strip[2]), "the tabs overflow the strip, which scrolls");
    assert!(add[0] >= strip[0] + strip[2] - 0.5, "+ stays in view past the scrolling tabs");

    rt.update(|s, _| crate::ui::panel::select(s, "ext:local/inbox/page"));
    for _ in 0..60 {
        rt.frame(DT);
    }
    let last = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("panel-tab-ext:local/inbox/page")).unwrap().rect;
    assert!(last[0] >= strip[0] - 0.5 && last[0] + last[2] <= strip[0] + strip[2] + 0.5, "selecting a tab scrolls it into view: {last:?} in {strip:?}");
}

const PINNED: [(&str, &str); 3] = [("overview", "Overview"), ("decisions", "Decisions"), ("changes", "Changes")];

fn tab_rect(rt: &Runtime<App>, key: &str) -> Option<[f32; 4]> {
    rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).map(|e| e.rect)
}

fn worded(rt: &Runtime<App>, id: &str, word: &str) -> bool {
    let inside = format!("/panel-tab-{id}/");
    rt.elements().iter().any(|e| !e.exiting && e.path.contains(&inside) && e.text.as_deref().is_some_and(|t| t.starts_with(word)))
}

fn pinned_stay_whole(rt: &Runtime<App>, what: &str) {
    let tabs = tab_rect(rt, "panel-tabs").unwrap();
    let edge = tab_rect(rt, "panel-tabs-scroll").map_or_else(|| tab_rect(rt, "panel-add-trigger").unwrap()[0], |r| r[0]);
    for (id, word) in PINNED {
        let r = tab_rect(rt, &format!("panel-tab-{id}")).unwrap_or_else(|| panic!("{what}: {id} is laid out"));
        assert!(r[0] >= tabs[0] - 0.5 && r[0] + r[2] <= edge + 0.5, "{what}: {id} {r:?} stays whole, left of {edge}");
        let tab = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(&format!("panel-tab-{id}"))).unwrap();
        assert!(tab.label.as_deref().is_some_and(|l| l.starts_with(word)), "{what}: {id} keeps its name for assistive tech: {:?}", tab.label);
    }
}

#[test]
fn the_pinned_tabs_show_their_words_when_nothing_else_needs_the_room() {
    if !isolated("panel_tabs::the_pinned_tabs_show_their_words_when_nothing_else_needs_the_room") {
        return;
    }
    let dir = Dir::new("panel-words");
    for scale in [1.0, 1.3] {
        for size in [(1100.0, 800.0), (1440.0, 900.0)] {
            let mut rt = super::text_scale::laid_out_in(scale, "session", &dir, size, None);
            for _ in 0..40 {
                rt.frame(DT);
            }
            let what = format!("{size:?} at {scale}");
            if size.0 < 1440.0 {
                pinned_stay_whole(&rt, &what);
                assert!(PINNED.iter().any(|(id, word)| worded(&rt, id, word)), "{what}: words show as far as they fit");
                continue;
            }
            for (id, word) in PINNED {
                assert!(worded(&rt, id, word), "{what}: {id} shows its word with room to spare: {:?}", rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("panel-tab") || k == "panel-add-trigger")).map(|e| (e.key, e.rect)).collect::<Vec<_>>());
            }
            pinned_stay_whole(&rt, &what);
        }
    }
}

#[test]
fn overview_decisions_and_changes_stay_in_reach_beside_scrolling_tabs() {
    if !isolated("panel_tabs::overview_decisions_and_changes_stay_in_reach_beside_scrolling_tabs") {
        return;
    }
    let dir = Dir::new("panel-reach");
    for scale in [1.0, 1.3] {
        for size in [(1100.0, 800.0), (1440.0, 900.0)] {
            let what = format!("{size:?} at {scale}");
            let mut rt = with_views_at(&dir, size, scale);
            publish(&mut rt, 3);
            rt.update(|s, _| {
                let items: Vec<feed::Item> = serde_json::from_value(json!([
                    {"id": "c9", "kind": "toolCall", "title": "mcp__agenthail__agenthail_view", "callId": "k9", "text": "{\"name\":\"latency\"}", "timestamp": "2099-01-01T00:00:09Z"},
                    {"id": "r9", "kind": "toolResult", "callId": "k9", "text": "{}", "timestamp": "2099-01-01T00:00:09Z", "view": {"name": "latency", "title": "Latency by region", "height": 240, "version": 1}},
                ]))
                .unwrap();
                if let Some(pane) = s.panes.get_mut("a") {
                    pane.transcript.apply(200, items.into_iter().map(feed::wire::Event::Upsert).collect());
                    let mut counter = 0;
                    pane.rebuild(&mut counter);
                }
                crate::ui::panel::pin_extension(s, "local/notes/page");
                crate::ui::panel::select(s, "ext:local/notes/page");
            });
            for _ in 0..60 {
                rt.frame(DT);
            }
            let rect = |key: &str| tab_rect(&rt, key).unwrap_or_else(|| panic!("{what}: {key} is laid out"));
            let (strip, add) = (rect("panel-tabs-scroll"), rect("panel-add-trigger"));
            pinned_stay_whole(&rt, &what);
            for moving in ["panel-tab-view:sales", "panel-tab-view:latency", "panel-tab-ext:local/notes/page"] {
                assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some(moving) && e.path.contains("/panel-tabs-scroll/")), "{what}: {moving} scrolls");
            }
            assert!(strip[0] + strip[2] <= add[0] + 0.5, "{what}: + never sits over a tab: {strip:?} {add:?}");
            let notes = rect("panel-tab-ext:local/notes/page");
            assert!(notes[0] >= strip[0] - 0.5 && notes[0] + notes[2] <= strip[0] + strip[2] + 0.5, "{what}: the chosen tab is scrolled into view");
            for (id, word) in PINNED {
                rt.update(move |s, _| crate::ui::panel::select(s, id));
                for _ in 0..30 {
                    rt.frame(DT);
                }
                assert_eq!(rt.state.tab, id);
                let strip = tab_rect(&rt, "panel-tabs-scroll").unwrap();
                assert!(strip[2] >= 40.0, "{what}: the strip keeps room for a tab: {strip:?}");
                let cramped = scale > 1.0 && size.0 < 1440.0;
                assert!(cramped || worded(&rt, id, word), "{what}: the chosen {id} keeps its word");
                pinned_stay_whole(&rt, &what);
            }
        }
    }
}

fn narrowest(rt: &mut Runtime<App>) {
    rt.update(|s, _| s.ov.inspector = rune_kit::shell::PaneState::new(340.0).range(260.0, 900.0).with_width(260.0));
    for _ in 0..60 {
        rt.frame(DT);
    }
}

fn inside_panel(rt: &Runtime<App>, what: &str) {
    let tabs = tab_rect(rt, "panel-tabs").unwrap();
    assert!(tabs[2] <= 260.5, "{what}: the panel is at its narrowest: {tabs:?}");
    for key in ["panel-tab-overview", "panel-tab-decisions", "panel-tab-changes", "panel-add-trigger"] {
        let r = tab_rect(rt, key).unwrap_or_else(|| panic!("{what}: {key} is laid out"));
        assert!(r[0] >= tabs[0] - 0.5 && r[0] + r[2] <= tabs[0] + tabs[2] + 0.5, "{what}: {key} {r:?} stays inside the panel {tabs:?}");
    }
}

#[test]
fn the_tab_bar_holds_together_in_the_narrowest_panel_at_the_largest_text() {
    if !isolated("panel_tabs::the_tab_bar_holds_together_in_the_narrowest_panel_at_the_largest_text") {
        return;
    }
    let dir = Dir::new("panel-narrowest");
    let mut rt = super::text_scale::laid_out_in(1.6, "session", &dir, (1440.0, 900.0), None);
    narrowest(&mut rt);
    inside_panel(&rt, "no extra tabs");
    pinned_stay_whole(&rt, "no extra tabs");

    let mut rt = with_views_at(&dir, (1440.0, 900.0), 1.6);
    publish(&mut rt, 3);
    rt.update(|s, _| {
        crate::ui::panel::pin_extension(s, "local/notes/page");
        crate::ui::panel::pin_extension(s, "local/board/page");
    });
    narrowest(&mut rt);
    let moving = ["view:sales", "ext:local/notes/page", "ext:local/board/page"];
    for chosen in PINNED.iter().map(|(id, _)| *id).chain(moving) {
        rt.update(move |s, _| crate::ui::panel::select(s, chosen));
        for _ in 0..60 {
            rt.frame(DT);
        }
        let what = format!("with {chosen} chosen");
        inside_panel(&rt, &what);
        pinned_stay_whole(&rt, &what);
        let strip = tab_rect(&rt, "panel-tabs-scroll").expect("the extra tabs have a strip");
        assert!(strip[2] >= 40.0, "{what}: the strip keeps room to show a tab: {strip:?}");
        if moving.contains(&chosen) {
            let r = tab_rect(&rt, &format!("panel-tab-{chosen}")).unwrap();
            let shown = r[0].max(strip[0]).min(r[0] + r[2]) < (r[0] + r[2]).min(strip[0] + strip[2]);
            assert!(shown, "{what}: the chosen tab {r:?} scrolls into the strip {strip:?}");
        }
    }
}
