use super::*;

const SIZE: (f32, f32) = (1440.0, 900.0);

fn crew_member(id: &str, minutes_ago: u64, extra: serde_json::Value) -> Session {
    let mut more = json!({"startedBy": "lead", "alias": id});
    if let (Some(m), Some(e)) = (more.as_object_mut(), extra.as_object()) {
        m.extend(e.clone());
    }
    session(id, minutes_ago, more)
}

fn item(id: &str, text: &str, state: &str, assignee: &str, extra: serde_json::Value) -> serde_json::Value {
    let mut w = json!({"id": id, "text": text, "state": state, "type": "bug", "priority": "P2", "assignee": assignee, "timeline": [{"at": "2026-11-27T07:00:00Z", "kind": "state", "state": state}]});
    if let (Some(w), Some(e)) = (w.as_object_mut(), extra.as_object()) {
        w.extend(e.clone());
    }
    w
}

pub(super) fn scene() -> Recorded {
    let held = json!([
        {"itemId": "p1-W1", "projectKey": "p1", "state": "in_progress", "text": "Thin side panel for the lead chat"},
        {"itemId": "p1-W2", "projectKey": "p1", "state": "in_progress", "text": "Check the 33 fixes waiting on sign-off"},
        {"itemId": "p1-W3", "projectKey": "p1", "state": "in_review", "text": "Release the next app build"},
        {"itemId": "p1-W10", "projectKey": "p1", "state": "in_progress", "text": "Clean up the old workers' worktrees"},
        {"itemId": "p1-W11", "projectKey": "p1", "state": "in_progress", "text": "Answer the person's panel questions"},
        {"itemId": "p1-W12", "projectKey": "p1", "state": "in_progress", "text": "Hand the review batch to a reviewer"},
        {"itemId": "p1-W13", "projectKey": "p1", "state": "blocked", "text": "Ship once the release train is green"},
    ]);
    let mut all = vec![session("lead", 0, json!({"alias": "v2-lead", "name": "v2-lead", "status": "busy", "display": {"kind": "working", "label": "Working"}, "heldWork": held}))];
    all.push(crew_member("v2-leadwait", 1, json!({"status": "busy", "display": {"kind": "working", "label": "Running tests"}})));
    all.push(crew_member("v2-projpins", 3, json!({"status": "busy", "display": {"kind": "working", "label": "Working"}})));
    all.push(crew_member("v2-askdismiss", 6, json!({"display": {"kind": "idle", "label": "Idle"}, "turnState": {"state": "waiting_person", "source": "facts", "escalated": true, "reason": "Which dismiss wording do you want?"}})));
    all.push(crew_member("v2-panelbtn", 9, json!({"display": {"kind": "idle", "label": "Idle"}, "turnState": {"state": "waiting_work", "reason": "the PR's checks"}})));
    all.push(crew_member("v2-reviewnext", 14, json!({"display": {"kind": "idle", "label": "Idle"}, "turnState": {"state": "done"}, "endTurn": {"headline": "Next and Dismiss on the review page"}})));
    all.push(crew_member("v2-approver2", 20, json!({"display": {"kind": "idle", "label": "Idle"}, "turnState": {"state": "done"}, "endTurn": {"headline": "Same-name check fixed"}})));
    for i in 0..10 {
        all.push(session(&format!("old-{i}"), 40 + i, json!({"archived": true, "name": format!("v2-old-{i}"), "worktree": {"state": "settled", "settledReason": "merged", "branch": format!("ah/v2-old-{i}"), "path": format!("/work/agenthail/.worktrees/ah-v2-old-{i}")}})));
    }
    let mut raw = recorded(1, all);
    raw.projects[0].display_name = "agenthail-v2".into();
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "v2-lead", "sessionId": "lead", "surface": "claude", "hears": true}])).unwrap();
    let workers = ["v2-leadwait", "v2-projpins", "v2-askdismiss", "v2-panelbtn", "v2-reviewnext", "v2-approver2"];
    let mut work = vec![
        item("p1-W1", "Thin side panel for the lead chat", "in_progress", "lead", json!({"phase": "build"})),
        item("p1-W2", "Check the 33 fixes waiting on sign-off", "in_progress", "lead", json!({"phase": "verify"})),
        item("p1-W3", "Release the next app build", "in_review", "lead", json!({})),
        item("p1-W4", "Questions can be dismissed, or answered by replying in chat", "in_review", "v2-askdismiss", json!({"reviewPass": {"by": "lead", "reason": "Checked live on the installed app", "at": "2026-11-27T08:00:00Z"}})),
        item("p1-W5", "A lead's wait on the person vanishes once answered", "in_progress", "v2-leadwait", json!({"phase": "build"})),
        item("p1-W6", "Sidebar projects: pinned first, then recent", "in_progress", "v2-projpins", json!({"phase": "review"})),
        item("p1-W7", "Lead chat and session chats have no button to hide the side panel", "in_progress", "v2-panelbtn", json!({"phase": "ship"})),
        item("p1-W8", "Rune app: overview toasts while the bar already says slow", "open", "", json!({})),
        item("p1-W9", "Voice transfer reads back a reply the session didn't write", "open", "", json!({})),
        item("p1-W10", "Clean up the old workers' worktrees", "in_progress", "lead", json!({"phase": "build"})),
        item("p1-W11", "Answer the person's panel questions", "in_progress", "lead", json!({"phase": "scope"})),
        item("p1-W12", "Hand the review batch to a reviewer", "in_progress", "lead", json!({"phase": "review"})),
        item("p1-W13", "Ship once the release train is green", "blocked", "lead", json!({})),
    ];
    for i in 0..31 {
        work.push(item(&format!("p1-W{}", 20 + i), &format!("Visual audit fix {} for the installed app", i + 1), "in_review", workers[i % workers.len()], json!({})));
    }
    raw.ledgers.insert("p1".into(), serde_json::from_value(serde_json::Value::Array(work)).unwrap());
    raw
}

fn shown_runtime(dark: bool) -> Runtime<App> {
    shown_on(dark, |s| crate::over::go(s, Screen::Project("p1".into())))
}

fn shown_on(dark: bool, open: impl FnOnce(&mut App)) -> Runtime<App> {
    let dir = Dir::new("thin-panel");
    let mut app = crate::empty(Overview::recorded(scene()), false);
    app.sessions = app.ov.d.sessions.clone();
    app.now = app.ov.d.now;
    app.fixtures = Some(Fixtures { dir: dir.path(), streams: HashMap::new(), speed: 1.0 });
    app.status = "fixtures".into();
    let spec = AppSpec::<App> {
        poll: Some(crate::poll),
        on_key: Some(crate::on_key),
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        ..AppSpec::new("Agenthail", SIZE, crate::init, crate::ui::view)
    };
    let mut rt = rune::App::new(spec).init(move || app).headless_runtime(SIZE, Env { system_dark: dark, scale: 1.0 });
    rt.frame(DT);
    rt.update(|s, _| open(s));
    rt.settle_all();
    rt.frame(DT);
    rt.frame(DT);
    std::mem::forget(dir);
    rt
}

fn render(rt: &mut Runtime<App>, path: &std::path::Path) {
    let gpu = rune::render::Gpu::headless();
    let mut renderer = rune::render::Renderer::new(&gpu.device, rune::render::OFFSCREEN_FORMAT);
    let target = rune::render::Offscreen::new(&gpu.device, SIZE.0 as u32, SIZE.1 as u32);
    rt.frame(DT);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, rt);
    rune::render::write_png(path, SIZE.0 as u32, SIZE.1 as u32, &target.read(&gpu.device)).unwrap();
}

#[test]
fn shot() {
    let Some(out) = std::env::var_os("AGENTHAIL_SHOT_DIR") else { return };
    if !isolated("thin_panel::shot") {
        return;
    }
    let out = std::path::PathBuf::from(out);
    for (name, dark) in [("dark", true), ("light", false)] {
        let mut rt = shown_runtime(dark);
        render(&mut rt, &out.join(format!("lead-{name}.png")));
        let mut rt = shown_on(dark, |s| {
            crate::over::go(s, Screen::Project("p1".into()));
            crate::over::nav::set_board(s, "p1", true);
        });
        render(&mut rt, &out.join(format!("board-{name}.png")));
        let mut rt = shown_on(dark, |s| {
            let key = s.ov.d.work.keys().find(|k| k.id == "p1-W1").cloned().expect("p1-W1 is recorded");
            crate::over::go(s, Screen::Work(key));
        });
        render(&mut rt, &out.join(format!("work-{name}.png")));
    }
}

fn press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.settle_all();
    rt.frame(DT);
}

fn shown(rt: &Runtime<App>, key: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some(key))
}

fn says(rt: &Runtime<App>, words: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.text.as_deref() == Some(words))
}

#[test]
fn the_lead_panel_lists_only_what_needs_you_folds_finished_crew_and_opens_the_board_from_its_counts() {
    if !isolated("thin_panel::the_lead_panel_lists_only_what_needs_you_folds_finished_crew_and_opens_the_board_from_its_counts") {
        return;
    }
    let mut rt = shown_runtime(true);
    assert!(shown(&rt, "line-p1-p1-W4"), "the review the lead passed on needs you");
    assert!(!shown(&rt, "line-p1-p1-W20"), "a review the lead still holds does not");
    assert!(shown(&rt, "project-need-s:v2-askdismiss"), "the worker asking you is listed");
    for held in ["p1-W1", "p1-W2", "p1-W3", "p1-W10", "p1-W11"] {
        assert!(shown(&rt, &format!("line-p1-{held}")), "the lead's item {held} is listed");
    }
    assert!(!shown(&rt, "line-p1-p1-W13") && says(&rt, "2 more"), "the rest of what the lead holds folds");
    press(&mut rt, "held-more");
    assert!(shown(&rt, "line-p1-p1-W12") && shown(&rt, "line-p1-p1-W13"), "and opens in place, blocked work included");
    for active in ["v2-leadwait", "v2-projpins", "v2-askdismiss", "v2-panelbtn"] {
        assert!(shown(&rt, &format!("crew-{active}")), "{active} has its line");
    }
    assert!(!shown(&rt, "crew-v2-reviewnext") && says(&rt, "2 done"), "finished workers fold");
    press(&mut rt, "crew-done");
    assert!(shown(&rt, "crew-v2-reviewnext") && shown(&rt, "crew-v2-approver2"), "and unfold");
    assert!(!shown(&rt, "worktree-old-0") && !says(&rt, "Earlier") && !says(&rt, "Folders"), "worktrees, Earlier and Folders live on the Board");
    assert!(says(&rt, "33 in review · 8 in build · 10 worktrees left behind"));
    press(&mut rt, "panel-counts");
    assert!(crate::over::layout::board_for(&rt.state, "p1"), "the counts open the Board");
    assert!(says(&rt, "Worktrees") && says(&rt, "Earlier"), "where the worktrees and earlier sessions are");
}
