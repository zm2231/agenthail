use super::*;
use agenthail_ui::nav::{ProjectView, Route};
use crate::over::nav;

const UP_NEXT: usize = 8;

fn ledger(rt_items: usize) -> serde_json::Value {
    let mut items: Vec<serde_json::Value> = (1..=rt_items).map(|i| json!({"id": format!("p1-W{i}"), "text": format!("Queued item number {i}"), "type": "task", "priority": "P2", "state": "open"})).collect();
    items.push(json!({"id": "p1-W100", "text": "Build the lanes", "type": "task", "priority": "P1", "state": "in_progress", "phase": "build", "assignee": "a"}));
    serde_json::Value::Array(items)
}

fn opened(dir: &Dir, size: (f32, f32), at: impl FnOnce(&mut App)) -> Runtime<App> {
    opened_with(dir, size, true, Some(ledger(UP_NEXT)), at)
}

fn opened_with(dir: &Dir, size: (f32, f32), dark: bool, items: Option<serde_json::Value>, at: impl FnOnce(&mut App)) -> Runtime<App> {
    let mut raw = recorded(1, vec![session("a", 0, json!({"name": "fe-work"})), session("b", 1, json!({"name": "fe-overview"}))]);
    raw.projects[0].ledger_key = "shared:p1".into();
    if let Some(items) = items {
        raw.ledgers.insert("p1".into(), serde_json::from_value(items).unwrap());
    }
    let mut app = crate::empty(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    app.now = app.ov.d.now;
    app.fixtures = Some(Fixtures { dir: dir.path(), streams: HashMap::new(), speed: 1.0 });
    app.status = "fixtures".into();
    let spec = AppSpec::<App> {
        poll: Some(crate::poll),
        on_key: Some(crate::on_key),
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        ..AppSpec::new("Agenthail", size, crate::init, crate::ui::view)
    };
    let mut rt = rune::App::new(spec).init(move || app).headless_runtime(size, Env { system_dark: dark, scale: 1.0 });
    rt.frame(DT);
    rt.update(|s, _| at(s));
    rt.settle_all();
    for _ in 0..4 {
        rt.frame(DT);
    }
    rt
}

fn rows_shown(rt: &Runtime<App>) -> usize {
    let s = &rt.state;
    s.ov.d.works().filter(|w| w.state == "open").filter(|w| rt.find(&format!("work-row-{}-{}", w.ledger_key(), w.id)).is_some()).count()
}

fn press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..4 {
        rt.frame(DT);
    }
}

#[test]
fn the_work_page_lists_every_item_in_a_lane_holding_more_than_five() {
    if !isolated("lanes::the_work_page_lists_every_item_in_a_lane_holding_more_than_five") {
        return;
    }
    let dir = Dir::new("lanes-uncapped");
    for size in [(1440.0, 900.0), (900.0, 900.0)] {
        let rt = opened(&dir, size, |s| crate::over::lanes::open(s, "p1", None));
        assert!(rt.presented("lanes").is_some(), "the Work page is shown at {size:?}");
        let columns = size.0 >= 1440.0;
        assert_eq!((rt.presented("lanes-columns").is_some(), rt.presented("lanes-stacked").is_some()), (columns, !columns), "lanes sit in columns only when the page is wide enough, at {size:?}");
        assert_eq!(rows_shown(&rt), UP_NEXT, "all {UP_NEXT} items up next are listed at {size:?}");
        assert!(!rt.elements().into_iter().any(|e| e.text.as_deref() == Some("Anyone")), "rows nobody holds name no holder at {size:?}");
        let rt = opened(&dir, size, |s| crate::over::lanes::open(s, "p1", Some(2)));
        assert_eq!(rows_shown(&rt), UP_NEXT, "the Up next filter lists all {UP_NEXT} at {size:?}");
        assert!(rt.presented("lane-1").is_none(), "the filter hides the other lanes");
    }
}

#[test]
fn an_overview_lane_head_opens_the_work_page_on_that_lane_and_back_returns_to_the_overview() {
    if !isolated("lanes::an_overview_lane_head_opens_the_work_page_on_that_lane_and_back_returns_to_the_overview") {
        return;
    }
    let dir = Dir::new("lanes-nav");
    let work = Route::Project { key: "p1".into(), view: ProjectView::Work };
    let mut rt = opened(&dir, (1440.0, 900.0), |s| nav::go(s, Route::project("p1")));
    press(&mut rt, "board-lane-2");
    assert_eq!((rt.state.route(), crate::over::lanes::shown(&rt.state).and_then(|l| l.lane)), (Some(&work), Some(2)));
    assert_eq!(rows_shown(&rt), UP_NEXT);
    let mut stepped = false;
    rt.update(|s, _| stepped = nav::back(s));
    assert!(stepped, "the Overview is a step back");
    for _ in 0..4 {
        rt.frame(DT);
    }
    assert_eq!(rt.state.route(), Some(&Route::project("p1")));
    assert!(rt.presented("lanes").is_none() && rt.presented("board").is_some(), "back shows the Overview again");
    press(&mut rt, "board-all-work");
    assert_eq!((rt.state.route(), crate::over::lanes::shown(&rt.state).and_then(|l| l.lane)), (Some(&work), None));
    rt.update(|s, _| nav::send(s, agenthail_ui::nav::Event::ProjectRow("p1".into())));
    assert_eq!(rt.state.route(), Some(&Route::project("p1")), "the project's row leaves the Work page for the Overview");
    rt.update(|s, _| crate::over::lanes::open(s, "p1", None));
    rt.update(|s, _| nav::go(s, Route::session("a")));
    assert!(crate::over::lanes::shown(&rt.state).is_none(), "opening a chat from the Work page leaves it behind");
}

fn busy() -> serde_json::Value {
    let at = |m: u32| format!("2026-11-27T{:02}:{:02}:00Z", 9 - (m / 60).min(9), 59 - m % 60);
    let mut items = Vec::new();
    let building = ["Keep the sidebar width when the window is resized below the minimum", "Show the decision count in the dock badge", "Retry a failed ledger read after the daemon restarts", "Move the usage meters into the status menu", "Let the composer keep a draft per chat", "Make the Work page's lane filter keep its place on back", "Draw the phase meter at text size 1.3 without clipping"];
    let phases = ["build", "review", "verify", "build", "scope", "verify", "build"];
    for (i, t) in building.iter().enumerate() {
        items.push(json!({"id": format!("p1-W{}", 10 + i), "text": t, "type": "task", "priority": "P2", "state": "in_progress", "phase": phases[i], "assignee": if i % 2 == 0 { "a" } else { "b" }, "timeline": [{"at": at(i as u32 * 17), "actor": "a", "kind": "state", "text": "started"}]}));
    }
    for i in 0..9 {
        items.push(json!({"id": format!("p1-W{}", 30 + i), "text": format!("Queued follow-up {} from the visual audit of the installed app", i + 1), "type": if i % 3 == 0 { "bug" } else { "task" }, "priority": format!("P{}", 1 + i % 3), "state": "open"}));
    }
    for i in 0..6 {
        items.push(json!({"id": format!("p1-W{}", 50 + i), "text": format!("Shipped change {} for the desktop redesign", i + 1), "type": "task", "priority": "P2", "state": "done", "phase": "ship", "timeline": [{"at": at(60 + i * 40), "actor": "a", "kind": "state", "text": "done"}]}));
    }
    items.push(proved());
    serde_json::Value::Array(items)
}

fn proved() -> serde_json::Value {
    json!({
        "id": "p1-W7", "text": "List every item for a project on one Work page, grouped by lane with no cap", "type": "feature", "priority": "P1",
        "state": "in_review", "phase": "check", "assignee": "a",
        "description": "Open a project's full ledger from the Board. Each lane lists all of its items, so nothing hides behind a \"5 more\" fold. The page reads the same lanes as the Board and adds no new ledger states.",
        "acceptance": "Every open item appears in its lane. Lane heads on the Board open the page filtered to that lane.",
        "proof": [
            {"id": "s1", "title": "A lane with eight items lists all eight", "expected": "Up next shows 8 rows", "observed": "8 rows at 1440 and 900 wide", "outcome": "pass", "revision": "bbec243ae1"},
            {"id": "s2", "title": "Back from the Work page returns to the Board", "expected": "The Board shows again", "observed": "Back landed on the Board with its lanes", "outcome": "pass", "revision": "bbec243ae1"},
            {"id": "s3", "title": "Light mode keeps the phase meter visible", "expected": "Done segments read against the row fill", "observed": "Segments too faint on the cream ground", "outcome": "fail", "revision": "bbec243ae1"},
            {"id": "s4", "title": "Text size 1.3 keeps two-line titles", "expected": "No clipped second line", "outcome": ""}
        ],
        "timeline": [
            {"at": "2026-11-27T08:10:00Z", "actor": "b", "kind": "created", "text": "filed"},
            {"at": "2026-11-27T08:40:00Z", "actor": "a", "kind": "state", "text": "Moved to Build"},
            {"at": "2026-11-27T09:30:00Z", "actor": "a", "kind": "comment", "text": "Lanes are uncapped; the Board keeps its fold."},
            {"at": "2026-11-27T09:55:00Z", "actor": "a", "kind": "state", "text": "Submitted for review"}
        ]
    })
}

#[test]
fn an_item_that_left_review_says_where_it_stands_instead_of_asking_for_a_verdict() {
    if !isolated("lanes::an_item_that_left_review_says_where_it_stands_instead_of_asking_for_a_verdict") {
        return;
    }
    let dir = Dir::new("lanes-left-review");
    for (state, said) in [("done", "Done. Nothing waits on you."), ("closed", "Closed without shipping. Reopen it to put it back on the board."), ("parked", "Parked. It's off the board until someone unparks it.")] {
        let items = json!([{"id": "p1-W1", "text": "Left review", "type": "task", "priority": "P2", "state": state, "phase": "check"}]);
        for approved_here in [false, true] {
            let rt = opened_with(&dir, (1440.0, 900.0), true, Some(items.clone()), |s| {
                let w = s.ov.d.work.values().find(|w| w.id == "p1-W1").expect("p1-W1 is recorded");
                let (key, submitted, project) = (w.key(), w.submitted_at(), w.project.clone());
                if approved_here {
                    s.ov.inbox.reviewed.insert(key.clone(), crate::over::inbox::Sent { outcome: feed::review::Verdict::Approve.outcome().to_string(), submitted, project });
                }
                nav::go(s, Route::Work { key });
            });
            let texts: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).collect();
            assert!(texts.iter().any(|t| t == said), "a {state} item says so (approved here earlier: {approved_here}): {texts:?}");
            assert!(rt.presented("work-your-move").is_none(), "a {state} item shows no review card");
        }
    }
}

#[test]
fn a_work_row_is_named_by_its_title_first() {
    if !isolated("lanes::a_work_row_is_named_by_its_title_first") {
        return;
    }
    let dir = Dir::new("lanes-row-name");
    let rt = opened_with(&dir, (1440.0, 900.0), true, Some(busy()), |s| crate::over::lanes::open(s, "p1", None));
    let w = rt.state.ov.d.works().find(|w| w.id == "p1-W10").expect("p1-W10 is recorded");
    let key = format!("work-row-{}-{}", w.ledger_key(), w.id);
    let row = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key.as_str())).expect("the row is on screen");
    let name = row.label.unwrap_or_default();
    assert!(name.starts_with(&format!("{}, ", w.text)), "a screen reader hears the item first: {name:?}");
    assert!(name.contains("Build"), "then where it stands: {name:?}");
    let tree = rt.accessibility_json().to_string();
    let start: String = w.text.chars().take(24).collect();
    assert_eq!(tree.matches(start.as_str()).count(), 1, "the row is announced once, not again by its own text");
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
    if !isolated("lanes::shot") {
        return;
    }
    let out = std::path::PathBuf::from(out);
    let dir = Dir::new("lanes-shot");
    let item = |s: &mut App| {
        let key = s.ov.d.work.keys().find(|k| k.id == "p1-W7").cloned().expect("p1-W7 is recorded");
        nav::go(s, Route::Work { key });
    };
    for (name, dark) in [("dark", true), ("light", false)] {
        for size in [(1440.0, 900.0), (1100.0, 800.0)] {
            let tag = format!("{name}-{}", size.0 as u32);
            let mut rt = opened_with(&dir, size, dark, Some(busy()), |s| crate::over::lanes::open(s, "p1", None));
            snap(&mut rt, size, &out.join(format!("work-page-{tag}.png")));
            let mut rt = opened_with(&dir, size, dark, Some(busy()), |s| crate::over::lanes::open(s, "p1", Some(2)));
            snap(&mut rt, size, &out.join(format!("work-page-up-next-{tag}.png")));
            let mut rt = opened_with(&dir, size, dark, Some(busy()), item);
            snap(&mut rt, size, &out.join(format!("item-{tag}.png")));
            let tall = (size.0, 1800.0);
            let mut rt = opened_with(&dir, tall, dark, Some(busy()), item);
            snap(&mut rt, tall, &out.join(format!("item-full-{tag}.png")));
            let mut rt = opened_with(&dir, size, dark, None, |s| crate::over::lanes::open(s, "p1", None));
            snap(&mut rt, size, &out.join(format!("work-page-empty-{tag}.png")));
            let mut rt = opened_with(&dir, size, dark, Some(busy()), |s| {
                nav::go(s, Route::project("p1"));
            });
            snap(&mut rt, size, &out.join(format!("overview-{tag}.png")));
        }
    }
}
