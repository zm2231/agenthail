use super::*;

const SIZE: (f32, f32) = (1440.0, 900.0);
const TALL: (f32, f32) = (1440.0, 2400.0);

fn project(id: &str, name: &str, last: &str) -> serde_json::Value {
    json!({"id": id, "displayName": name, "lastActive": last})
}

fn shipped(id: &str, text: &str, at: &str) -> serde_json::Value {
    json!({"id": id, "text": text, "state": "done", "type": "task", "timeline": [{"kind": "state", "state": "done", "at": at, "actor": "a"}]})
}

fn started(id: &str, text: &str, at: &str) -> serde_json::Value {
    json!({"id": id, "text": text, "state": "in_progress", "type": "task", "timeline": [{"kind": "state", "state": "in_progress", "at": at, "actor": "a"}]})
}

fn ask(id: &str, session: &str, project: &str, title: &str, options: [&str; 2]) -> serde_json::Value {
    let request = json!({"id": id, "kind": "ask", "title": title, "questions": [{"question": title, "options": [{"id": format!("{id}-a"), "label": options[0]}, {"id": format!("{id}-b"), "label": options[1]}], "suggested": 0}], "actions": [{"id": format!("{id}-a"), "title": options[0]}, {"id": format!("{id}-b"), "title": options[1]}]});
    json!({"key": format!("ask:{id}"), "group": "waiting", "sessionId": session, "sessionAlias": session, "projectId": project, "kind": "ask", "reason": title, "since": "2026-11-27T09:20:00Z", "answerable": true, "requests": [request]})
}

fn review(item: &str, project: &str, session: &str, title: &str) -> serde_json::Value {
    json!({"key": format!("review:{project}:{item}"), "group": "review", "workItem": item, "workTitle": title, "ledgerKey": project, "sessionId": session, "projectId": project, "since": "2026-11-27T09:40:00Z", "submit": 1, "reason": "Checked on the installed build; over to you", "proof": {"pass": 3, "fail": 0, "pending": 0}})
}

fn many_projects() -> Vec<serde_json::Value> {
    vec![
        project("p1", "agenthail", "2026-11-27T10:00:00Z"),
        project("p2", "kalshi-stuff", "2026-11-27T08:10:00Z"),
        project("p3", "merchantry", "2026-11-26T15:00:00Z"),
        project("p4", "nannylogic", "2026-11-24T12:00:00Z"),
        project("p5", "dotfiles", "2026-11-21T09:00:00Z"),
        project("p6", "old-blog", "2026-11-10T09:00:00Z"),
        project("p7", "thesis", "2026-10-02T09:00:00Z"),
    ]
}

fn crew() -> Vec<Session> {
    let on = |id: &str, project: &str, name: &str, minutes: u64, busy: bool| session(id, minutes, json!({"name": name, "status": if busy { "busy" } else { "idle" }, "project": {"id": project, "name": project}}));
    vec![
        on("a", "p1", "@collab", 0, true),
        on("b", "p1", "@fe-home", 1, true),
        on("c", "p1", "@fe-nav", 2, true),
        on("d", "p1", "@fe-overview", 3, false),
        on("e", "p2", "@markets", 4, true),
        on("f", "p3", "@merch-lead", 5, false),
        on("g", "p4", "@nanny", 6, false),
    ]
}

fn ledgers() -> Vec<(&'static str, serde_json::Value)> {
    vec![
        ("p1", json!([shipped("W1", "Composer keeps -- and quotes as typed", "2026-11-27T09:35:00Z"), shipped("W2", "Overview replaces the Board", "2026-11-27T08:20:00Z"), started("W3", "One-column Home", "2026-11-27T09:50:00Z")])),
        ("p2", json!([started("W4", "Hedge the election book", "2026-11-27T07:30:00Z")])),
        ("p3", json!([shipped("W5", "Stripe live keys", "2026-11-27T01:30:00Z")])),
    ]
}

fn decisions() -> Vec<serde_json::Value> {
    vec![
        ask("ask-1", "e", "p2", "Stripe is on 2020-03-02; the keys in the code are another account's. Which account should the app use?", ["Use the live account", "Keep the test account"]),
        review("W6", "p1", "b", "Home replaces Now"),
        ask("ask-2", "f", "p3", "Ship the price change today or wait for the Monday batch?", ["Ship today", "Wait for Monday"]),
        ask("ask-3", "g", "p4", "Keep the nightly backup at 2am?", ["Keep 2am", "Move to 4am"]),
        ask("ask-4", "c", "p1", "Rename Screen::Now in this change or the next?", ["This change", "The next"]),
    ]
}

struct Scene {
    projects: Vec<serde_json::Value>,
    sessions: Vec<Session>,
    ledgers: Vec<(&'static str, serde_json::Value)>,
    decisions: Option<Vec<serde_json::Value>>,
}

fn busy() -> Scene {
    Scene { projects: many_projects(), sessions: crew(), ledgers: ledgers(), decisions: Some(decisions()) }
}

fn records(scene: &mut Scene) -> feed::derive::Recorded {
    let mut raw = recorded(1, std::mem::take(&mut scene.sessions));
    raw.projects = serde_json::from_value(serde_json::Value::Array(std::mem::take(&mut scene.projects))).unwrap();
    for (key, items) in std::mem::take(&mut scene.ledgers) {
        raw.ledgers.insert(key.into(), serde_json::from_value(items).unwrap());
    }
    raw
}

fn opened(dir: &Dir, size: (f32, f32), dark: bool, mut scene: Scene) -> Runtime<App> {
    let ov = Overview::recorded(records(&mut scene));
    opened_with(dir, size, dark, ov, scene.decisions)
}

fn opened_with(dir: &Dir, size: (f32, f32), dark: bool, ov: Overview, decisions: Option<Vec<serde_json::Value>>) -> Runtime<App> {
    crate::shell::keep::forget();
    let mut app = crate::empty(ov, false);
    app.sessions = app.ov.d.sessions.clone();
    app.now = app.ov.d.now;
    app.fixtures = Some(Fixtures { dir: dir.path(), streams: HashMap::new(), speed: 1.0 });
    app.status = "fixtures".into();
    if let Some(decisions) = decisions {
        let decisions: Vec<feed::decisions::Decision> = serde_json::from_value(serde_json::Value::Array(decisions)).unwrap();
        app.ov.inbox.inbox = Some(feed::decisions::Inbox { decisions, ..Default::default() });
    }
    let spec = AppSpec::<App> {
        poll: Some(crate::poll),
        on_key: Some(crate::on_key),
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        ..AppSpec::new("Agenthail", size, crate::init, crate::ui::view)
    };
    let mut rt = rune::App::new(spec).init(move || app).headless_runtime(size, Env { system_dark: dark, scale: 1.0 });
    rt.frame(DT);
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::home()));
    if std::env::var_os(AS_A_PLUGIN).is_some() {
        draw_as_a_plugin(&mut rt);
    }
    rt.settle_all();
    for _ in 0..4 {
        rt.frame(DT);
    }
    rt
}

fn draw_as_a_plugin(rt: &mut Runtime<App>) {
    rt.update(|s, _| crate::plugins::start(s, concat!(env!("CARGO_MANIFEST_DIR"), "/../plugins").into()));
    let start = std::time::Instant::now();
    while crate::plugins::get(&rt.state, "home").is_none() {
        assert!(start.elapsed().as_secs() < 8, "the plugin loads");
        std::thread::sleep(std::time::Duration::from_millis(10));
        rt.frame(DT);
    }
    rt.frame(DT);
    assert!(rt.presented("plugin-page-home").is_some(), "the plugin draws Home");
}

/// Set for these same tests to run with Home drawn by the plugin in `bake/plugins`.
const AS_A_PLUGIN: &str = "AGENTHAIL_HOME_AS_A_PLUGIN";

fn press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..4 {
        rt.frame(DT);
    }
}

fn says(rt: &Runtime<App>, words: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.text.as_deref() == Some(words))
}

fn project_rows(rt: &Runtime<App>) -> Vec<String> {
    let mut rows: Vec<(f32, String)> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.key.filter(|k| k.starts_with("home-project-") && k != "home-projects").map(|k| (e.rect[1], k))).collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, k)| k.trim_start_matches("home-project-").to_string()).collect()
}

fn cards(rt: &Runtime<App>) -> usize {
    let ids = ["ask:ask-1", "review:p1:W6", "ask:ask-2", "ask:ask-3", "ask:ask-4"].map(|id| format!("ask-card-{id}"));
    rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_ref().is_some_and(|k| ids.contains(k))).count()
}

fn texts(rt: &Runtime<App>) -> Vec<String> {
    rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).collect()
}

#[test]
fn home_lists_the_weeks_projects_newest_first_and_folds_the_quiet_ones() {
    if !isolated("home::home_lists_the_weeks_projects_newest_first_and_folds_the_quiet_ones") {
        return;
    }
    let dir = Dir::new("home-projects");
    let mut rt = opened(&dir, TALL, true, busy());
    assert_eq!(project_rows(&rt), ["p1", "p2", "p3", "p4", "p5"], "every project active in the last 7 days, most recent first");
    assert!(says(&rt, "Quiet projects (2)"), "the rest fold under one line");
    assert!(says(&rt, "3 working") && says(&rt, "shipped 26m ago"), "a row says what is running and when it last shipped: {:?}", texts(&rt));
    assert!(rt.elements().iter().any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.starts_with("Shipped \u{201c}Composer keeps"))), "and its digest line names what shipped");
    press(&mut rt, "home-quiet");
    assert_eq!(project_rows(&rt), ["p1", "p2", "p3", "p4", "p5", "p6", "p7"], "opening the fold lists the quiet projects too");
    press(&mut rt, "home-project-p2");
    assert_eq!(rt.state.route(), Some(&agenthail_ui::nav::Route::project("p2")), "a row opens its project's Overview");
}

#[test]
fn a_middle_click_on_a_project_row_opens_its_overview_in_a_new_tab() {
    if !isolated("home::a_middle_click_on_a_project_row_opens_its_overview_in_a_new_tab") {
        return;
    }
    let dir = Dir::new("home-project-tab");
    let mut rt = opened(&dir, TALL, true, busy());
    let tabs = rt.state.chat().nav.ids().len();
    let (x, y) = rt.find("home-project-p3").expect("p3 is listed");
    rt.pointer_move(x, y);
    rt.frame(DT);
    rt.button_down(x, y, rune::PointerButton::Middle);
    rt.button_up(x, y, rune::PointerButton::Middle);
    rt.settle_all();
    rt.frame(DT);
    assert_eq!(rt.state.chat().nav.ids().len(), tabs + 1, "a middle click opens a new tab");
    assert_eq!(rt.state.route(), Some(&agenthail_ui::nav::Route::project("p3")), "showing the project's Overview");
}

#[test]
fn your_move_shows_three_answerable_cards_and_the_rest_on_request() {
    if !isolated("home::your_move_shows_three_answerable_cards_and_the_rest_on_request") {
        return;
    }
    let dir = Dir::new("home-your-move");
    let mut rt = opened(&dir, TALL, true, busy());
    assert!(says(&rt, "5 need you"), "the header counts what needs you");
    assert_eq!(cards(&rt), 3, "three decision cards show");
    assert!(says(&rt, "Use the live account"), "a question is answerable in place");
    assert!(says(&rt, "Show 2 more"));
    press(&mut rt, "home-more-moves");
    assert_eq!(cards(&rt), 5, "Show more lists every decision");
    assert!(rt.find("ask-card-review:p1:W6-approve").is_some(), "and a review is answerable in place too");
    assert!(says(&rt, "Show fewer"));
}

fn rect(rt: &Runtime<App>, key: &str) -> [f32; 4] {
    let key = if key == "home-page" && std::env::var_os(AS_A_PLUGIN).is_some() { "plugin-page-home" } else { key };
    rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key} is laid out")).rect
}

#[test]
fn in_a_short_window_your_move_leaves_the_projects_heading_in_view() {
    if !isolated("home::in_a_short_window_your_move_leaves_the_projects_heading_in_view") {
        return;
    }
    let dir = Dir::new("home-short");
    let mut rt = opened(&dir, (1100.0, 800.0), true, busy());
    for _ in 0..4 {
        rt.frame(DT);
    }
    let shown = cards(&rt);
    assert!((1..3).contains(&shown), "fewer cards than in a tall window, never none: {shown}");
    let page = rect(&rt, "home-page");
    let heading = rect(&rt, "home-projects");
    assert!(heading[1] + 30.0 <= page[1] + page[3], "the Projects heading is in view: {heading:?} in {page:?}");
    assert!(says(&rt, &format!("Show {} more", 5 - shown)), "the rest are one press away: {:?}", texts(&rt));
}

#[test]
fn a_decision_that_grows_or_a_scroll_keeps_the_projects_heading_in_view() {
    if !isolated("home::a_decision_that_grows_or_a_scroll_keeps_the_projects_heading_in_view") {
        return;
    }
    let dir = Dir::new("home-grow");
    let size = (1100.0, 1040.0);
    let mut rt = opened(&dir, size, true, busy());
    let before = cards(&rt);
    assert!(before >= 2, "a taller window fits more than one card: {before}");
    let long = "Stripe is on 2020-03-02; the keys in the code are another account's. ".repeat(24);
    rt.update(|s, _| {
        let inbox = s.ov.inbox.inbox.as_mut().unwrap();
        let grown: feed::decisions::Decision = serde_json::from_value(ask("ask-1", "e", "p2", &long, ["Use the live account", "Keep the test account"])).unwrap();
        inbox.decisions[0] = grown;
    });
    for _ in 0..6 {
        rt.frame(DT);
    }
    let after = cards(&rt);
    assert!(after < before, "the same decision grown taller leaves room for fewer cards: {before} then {after}");
    let in_view = |rt: &Runtime<App>| {
        let (page, heading) = (rect(rt, "home-page"), rect(rt, "home-projects"));
        heading[1] + 30.0 <= page[1] + page[3]
    };
    assert!(in_view(&rt), "the Projects heading is still in view");
    let top = |rt: &Runtime<App>| rt.presented("home-header").map(|(r, _)| r[1]).unwrap();
    let before = top(&rt);
    let page = rect(&rt, "home-page");
    rt.wheel_xy(page[0] + 8.0, page[1] + page[3] * 0.5, 0.0, -200.0);
    rt.wheel_ended();
    for _ in 0..60 {
        rt.frame(DT);
    }
    assert!(top(&rt) < before - 50.0, "the page scrolled");
    assert_eq!(cards(&rt), after, "scrolling does not change how many cards show");
}

#[test]
fn the_working_count_opens_the_working_chats() {
    if !isolated("home::the_working_count_opens_the_working_chats") {
        return;
    }
    let dir = Dir::new("home-working");
    let mut rt = opened(&dir, SIZE, true, busy());
    assert!(says(&rt, "4 working"));
    press(&mut rt, "home-count-working");
    assert!(rt.state.route().is_some_and(|r| r.is(agenthail_ui::nav::CHATS)), "the count opens the chat list");
    assert_eq!(crate::over::listing::state(&rt.state).status.as_deref(), Some("working"), "filtered to the working ones");
}

#[test]
fn with_nothing_to_decide_home_says_so_and_with_no_projects_it_offers_to_add_one() {
    if !isolated("home::with_nothing_to_decide_home_says_so_and_with_no_projects_it_offers_to_add_one") {
        return;
    }
    let dir = Dir::new("home-empty");
    let rt = opened(&dir, SIZE, true, Scene { decisions: Some(Vec::new()), ..busy() });
    assert!(says(&rt, "Nothing needs you. 4 agents are working."));
    assert!(rt.find("home-count-needs").is_none() && says(&rt, "4 working"), "the header leaves out a zero need count: {:?}", texts(&rt));
    assert_eq!(cards(&rt), 0);
    assert_eq!(project_rows(&rt).len(), 5, "the projects still list below");
    let rt = opened(&dir, SIZE, true, Scene { projects: Vec::new(), sessions: Vec::new(), ledgers: Vec::new(), decisions: Some(Vec::new()) });
    assert!(says(&rt, "Add a project to start") && rt.find("home-add-project").is_some());
    assert!(says(&rt, "Nothing needs you."));
    let mut rt = opened(&dir, SIZE, true, Scene { decisions: Some(Vec::new()), ..busy() });
    rt.update(|s, _| s.ov.inbox.inbox.as_mut().unwrap().notes = vec!["The laptop didn't answer.".into()]);
    rt.frame(DT);
    assert!(says(&rt, "Nothing needs you on the computers that answered. 4 agents are working."), "a computer that didn't answer may hold more: {:?}", texts(&rt));
    let rt = opened(&dir, SIZE, true, Scene { projects: Vec::new(), sessions: Vec::new(), ledgers: Vec::new(), decisions: Some(Vec::new()) });
    assert!(says(&rt, "across 0 projects") && rt.find("home-count-projects").is_some(), "the header still counts projects: {:?}", texts(&rt));
}

#[test]
fn a_digest_line_on_a_project_row_opens_what_it_names() {
    if !isolated("home::a_digest_line_on_a_project_row_opens_what_it_names") {
        return;
    }
    let dir = Dir::new("home-digest-link");
    let mut rt = opened(&dir, SIZE, true, busy());
    let link = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("home-digest-p1-")) && e.text.as_deref().is_some_and(|t| t.starts_with("Shipped \u{201c}Composer keeps")))
        .and_then(|e| e.key)
        .unwrap_or_else(|| panic!("p1's digest names what shipped as a link: {:?}", texts(&rt)));
    press(&mut rt, &link);
    assert!(rt.state.route().and_then(|at| at.work_key()).is_some_and(|key| key.id == "W1"), "the line opens the item it names, not the project: {:?}", rt.state.route());
}

#[test]
fn a_work_item_waiting_on_you_shows_on_home_and_in_its_projects_count() {
    if !isolated("home::a_work_item_waiting_on_you_shows_on_home_and_in_its_projects_count") {
        return;
    }
    let dir = Dir::new("home-work-need");
    let waiting = json!({"id": "W9", "text": "Approve the importer", "state": "in_review", "phase": "check", "type": "task", "assignee": "e", "timeline": [{"kind": "state", "state": "in_review", "at": "2026-11-27T09:45:00Z", "actor": "e"}]});
    let mut ledgers = ledgers();
    ledgers.retain(|(key, _)| *key != "p2");
    ledgers.push(("p2", json!([waiting])));
    let rt = opened(&dir, SIZE, true, Scene { decisions: Some(Vec::new()), ledgers, ..busy() });
    assert!(says(&rt, "Approve the importer"), "Home's Your move lists it: {:?}", texts(&rt));
    let count = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("needs") && e.path.contains("p-p2")).and_then(|e| e.text);
    assert_eq!(count.as_deref(), Some("1"), "the sidebar counts it against its project");
}

#[test]
fn a_chat_stopped_by_an_api_error_shows_a_plain_reason_with_the_full_text_on_hover() {
    if !isolated("home::a_chat_stopped_by_an_api_error_shows_a_plain_reason_with_the_full_text_on_hover") {
        return;
    }
    let dir = Dir::new("home-api-error");
    let raw = "Claude API error: API Error: 400 Claude Code 2.1.280 does not support this model; version 2.1.290 or newer is required. Run 'claude update', or update the Claude desktop app, then try again.";
    let short = feed::derive::stopped::TOO_OLD;
    let stopped = session("x", 2, json!({"name": "@perf-app", "status": "idle", "project": {"id": "p2", "name": "p2"}, "attention": {"kind": "stopped", "reason": raw}, "display": {"kind": "stopped", "label": "Stopped", "detail": raw}}));
    let daemon = json!({"key": "stopped:x", "group": "stopped", "sessionId": "x", "projectId": "p2", "kind": "stopped", "reason": raw, "since": "2026-11-27T09:40:00Z"});
    for decisions in [vec![daemon], Vec::new()] {
        let from_daemon = !decisions.is_empty();
        let mut sessions = crew();
        sessions.push(stopped.clone());
        let mut rt = opened(&dir, SIZE, true, Scene { sessions, decisions: Some(decisions), ..busy() });
        rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::home()));
        rt.settle_all();
        rt.frame(DT);
        let shown = rt.elements().into_iter().filter(|e| !e.exiting).collect::<Vec<_>>();
        assert!(!shown.iter().any(|e| e.text.as_deref().is_some_and(|t| t.starts_with("Claude API error"))), "no raw error text shows (from the daemon's list: {from_daemon}): {:?}", texts(&rt));
        let title = shown.iter().find(|e| e.text.as_deref() == Some(short)).unwrap_or_else(|| panic!("the card says {short:?} (from the daemon's list: {from_daemon}): {:?}", texts(&rt)));
        assert_eq!(title.help.as_deref(), Some(raw), "and keeps the daemon's text as its tooltip");
        rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::project("p2")));
        rt.settle_all();
        rt.frame(DT);
        let second: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("s-x")).filter_map(|e| e.text).collect();
        assert!(second.iter().any(|t| t == short) && !second.iter().any(|t| t.starts_with("Claude API error")), "the sidebar row's second line says it plainly (from the daemon's list: {from_daemon}): {second:?}");
    }
}

#[test]
fn every_one_of_these_tests_passes_with_home_drawn_by_a_plugin() {
    if std::env::var_os(AS_A_PLUGIN).is_some() || std::env::var_os("AGENTHAIL_LOOP_CHILD").is_some() {
        return;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["loop_tests::home::", "--skip", "phone", "--skip", "shot"]).env(AS_A_PLUGIN, "1").output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && said.contains(" passed") && !said.contains(" 0 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
}

/// What the page says and where, right of the sidebar.
fn laid(rt: &Runtime<App>) -> Vec<(String, [i32; 4])> {
    let mut laid: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && !e.path.contains("sidebar")).filter_map(|e| Some((e.text?, e.rect.map(|v| (v * 2.0).round() as i32)))).collect();
    laid.sort_by_key(|(text, at)| (at[1], at[0], text.clone()));
    laid
}

fn press_words(rt: &mut Runtime<App>, words: &str) {
    let [x, y, w, h] = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref() == Some(words)).unwrap_or_else(|| panic!("{words:?} is on screen: {:?}", texts(rt))).rect;
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.settle_all();
    for _ in 0..4 {
        rt.frame(DT);
    }
}

#[test]
fn a_plugin_draws_home_as_the_app_does_and_its_cards_are_answered_the_same() {
    if std::env::var_os(AS_A_PLUGIN).is_some() || !isolated("home::a_plugin_draws_home_as_the_app_does_and_its_cards_are_answered_the_same") {
        return;
    }
    for (size, scale) in [((1100.0, 800.0), 1.0), ((1440.0, 2400.0), 1.0), ((1440.0, 2400.0), 1.3)] {
        crate::look::hold_text_scale(Some(scale));
        // The first window to draw a symbol the font lacks measures it before its fallback is in, so one goes first.
        drop(opened(&Dir::new("home-same-first"), size, true, busy()));
        let (dir, other) = (Dir::new("home-same-app"), Dir::new("home-same-plugin"));
        let mut both = [opened(&dir, size, true, busy()), opened(&other, size, true, busy())];
        draw_as_a_plugin(&mut both[1]);
        let same = |both: &mut [Runtime<App>; 2], step: &str| {
            for rt in both.iter_mut() {
                rt.settle_all();
                for _ in 0..6 {
                    rt.frame(DT);
                }
            }
            let (app, plugin) = (laid(&both[0]), laid(&both[1]));
            assert!(app.len() > 20, "{step}: {app:?}");
            assert_eq!(app, plugin, "{step} at {size:?}, text {scale}");
        };
        same(&mut both, "as it opens");
        let notes = |both: &mut [Runtime<App>; 2], notes: &[&str]| {
            for rt in both.iter_mut() {
                let notes = notes.iter().map(|n| n.to_string()).collect();
                rt.update(move |s, _| s.ov.inbox.inbox.as_mut().unwrap().notes = notes);
            }
        };
        notes(&mut both, &["The laptop didn't answer.", "And the studio said a good deal more than fits on a line of this page, as computers sometimes do when they have been asked and could not find their decisions."]);
        same(&mut both, "with what other computers said");
        notes(&mut both, &[]);
        same(&mut both, "and without again");
        both.iter_mut().for_each(|rt| rt.update(|s, _| s.ov.inbox.unreached = true));
        same(&mut both, "when this computer's couldn't be read");
        both.iter_mut().for_each(|rt| rt.update(|s, _| s.ov.inbox.unreached = false));
        same(&mut both, "and once it was");
        // A request that arrives changes the counts with the cards, before everything is read again.
        let was = both[0].state.ov.needs.clone();
        both.iter_mut().for_each(|rt| {
            rt.update(|s, _| {
                let one = feed::derive::needs::Need { kind: feed::derive::needs::NeedKind::Question, group: feed::derive::needs::Group::Waiting, project: "agenthail".into(), project_key: "p1".into(), title: "May I run the migration?".into(), who: "@a".into(), at: "2026-11-27T09:45:00Z".into(), target: crate::over::Target::Session("a".into()), host: String::new(), label: None, questions: 1, full: String::new() };
                s.ov.needs.push(one);
            });
        });
        same(&mut both, "a request arrives");
        // The first card's own field, where a person was writing when it did.
        both.iter_mut().for_each(|rt| {
            let [x, y, w, h] = rt.elements().into_iter().filter(|e| !e.exiting && e.text.as_deref() == Some("") && e.path.contains("ask-card-ask:ask-1")).map(|e| e.rect).min_by(|a, b| a[1].total_cmp(&b[1])).expect("the card has a field");
            rt.pointer_move(x + w / 2.0, y + h / 2.0);
            rt.pointer_down(x + w / 2.0, y + h / 2.0);
            rt.pointer_up(x + w / 2.0, y + h / 2.0);
            rt.frame(DT);
            for word in ["Nei", "ther"] {
                word.chars().for_each(|c| {
                    rt.key(rune::KeyEvent { key: rune::Key::Text(c.into()), mods: rune::Mods::default() });
                });
                rt.frame(DT);
                rt.update(|s, _| {
                    if s.ov.needs.len() > 1 {
                        s.ov.needs.truncate(1);
                        return;
                    }
                    let one = s.ov.needs.last().unwrap().clone();
                    s.ov.needs.push(feed::derive::needs::Need { target: crate::over::Target::Session("b".into()), title: "And this one?".into(), ..one });
                });
                rt.frame(DT);
            }
            assert!(texts(rt).iter().any(|t| t == "Neither"), "as a plugin: {} what's typed goes on where it was: {:?}", rt.presented("plugin-page-home").is_some(), texts(rt));
        });
        same(&mut both, "typing in a card as another comes and goes");
        both.iter_mut().for_each(|rt| rt.update(|s, _| s.ov.needs = was.clone()));
        same(&mut both, "and is answered elsewhere");
        if size.1 < 2000.0 {
            for count in ["home-count-projects", "home-count-needs"] {
                both.iter_mut().for_each(|rt| press(rt, count));
                same(&mut both, count);
            }
            for size in [(730.0, 1850.0), (730.0, 600.0), (1440.0, 600.0), (1440.0, 1030.0)] {
                both.iter_mut().for_each(|rt| {
                    rt.set_viewport(size, 1.0);
                });
                same(&mut both, "resized");
            }
            continue;
        }
        for words in ["Show 2 more", "Quiet projects (2)", "Keep the test account", "Wait for Monday"] {
            both.iter_mut().for_each(|rt| press_words(rt, words));
            same(&mut both, words);
        }
        assert!(!texts(&both[1]).iter().any(|t| t.contains("Fixture mode")), "nothing is sent by picking");
        both.iter_mut().for_each(|rt| press_words(rt, "Send answers"));
        same(&mut both, "an answer sent");
        for rt in &both {
            assert!(texts(rt).iter().any(|t| t.contains("Fixture mode")), "it reaches the app: {:?}", texts(rt));
        }
    }
}

fn snap(rt: &mut Runtime<App>, size: (f32, f32), path: &std::path::Path) {
    let gpu = rune::render::Gpu::headless();
    let mut renderer = rune::render::Renderer::new(&gpu.device, rune::render::OFFSCREEN_FORMAT);
    let target = rune::render::Offscreen::new(&gpu.device, size.0 as u32, size.1 as u32);
    rt.frame(DT);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, rt);
    rune::render::write_png(path, size.0 as u32, size.1 as u32, &target.read(&gpu.device)).unwrap();
}

#[test]
fn shot() {
    let Some(out) = std::env::var_os("AGENTHAIL_SHOT_DIR") else { return };
    if !isolated("home::shot") {
        return;
    }
    let out = std::path::PathBuf::from(out);
    let dir = Dir::new("home-shot");
    for (name, dark) in [("dark", true), ("light", false)] {
        for size in [(1440.0, 900.0), (1100.0, 800.0)] {
            let tag = format!("{name}-{}", size.0 as u32);
            let mut rt = opened(&dir, size, dark, busy());
            snap(&mut rt, size, &out.join(format!("home-busy-{tag}.png")));
            let tall = (size.0, 2200.0);
            let mut rt = opened(&dir, tall, dark, busy());
            press(&mut rt, "home-quiet");
            snap(&mut rt, tall, &out.join(format!("home-busy-full-{tag}.png")));
            let mut rt = opened(&dir, size, dark, Scene { decisions: Some(Vec::new()), ..busy() });
            snap(&mut rt, size, &out.join(format!("home-nothing-{tag}.png")));
            let mut rt = opened(&dir, size, dark, Scene { projects: Vec::new(), sessions: Vec::new(), ledgers: Vec::new(), decisions: Some(Vec::new()) });
            snap(&mut rt, size, &out.join(format!("home-no-projects-{tag}.png")));
            let mut rt = opened(&dir, size, dark, Scene { decisions: None, ..busy() });
            rt.update(|s, _| {
                s.fixtures = None;
                s.hosts.connected(super::answering("{}"));
            });
            for _ in 0..3 {
                rt.frame(DT);
            }
            snap(&mut rt, size, &out.join(format!("home-loading-{tag}.png")));
        }
    }
}

#[path = "phone_home_tests.rs"]
mod phone;
