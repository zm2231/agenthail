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

fn rect(rt: &Runtime<App>, key: &str) -> Option<[f32; 4]> {
    rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).map(|e| e.rect)
}

fn texts_in(rt: &Runtime<App>, key: &str) -> Vec<String> {
    let inside = format!("/{key}/");
    rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(&inside)).filter_map(|e| e.text).collect()
}

pub(super) fn lead_chat(dir: &Dir, lead: serde_json::Value, crew_busy: bool, size: (f32, f32)) -> Runtime<App> {
    lead_chat_with(dir, lead, crew_busy, Vec::new(), size)
}

fn lead_chat_with(dir: &Dir, lead: serde_json::Value, crew_busy: bool, extra: Vec<Session>, size: (f32, f32)) -> Runtime<App> {
    let mut lead = lead;
    lead["capabilities"]["send"] = json!(true);
    let busy = |id: &str, mins: u64| session(id, mins, if crew_busy { json!({"startedBy": "lead", "status": "busy", "display": {"kind": "working", "label": "Working"}}) } else { json!({"startedBy": "lead", "display": {"kind": "idle", "label": "Idle"}}) });
    let done = session("w3", 4, json!({"startedBy": "lead", "display": {"kind": "idle", "label": "Idle"}, "turnState": {"state": "done"}}));
    let mut raw = recorded(1, [vec![session("lead", 0, lead), busy("w1", 1), busy("w2", 2), done], extra].concat());
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "claude"}])).unwrap();
    let mut app = app(Vec::new(), dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, size);
    rt.update(|s, _| {
        crate::rebuild(s);
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("lead"));
    });
    for _ in 0..60 {
        rt.frame(DT);
    }
    rt
}

fn line_sits_over_the_box(rt: &Runtime<App>, what: &str) {
    let lines: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref() == Some("lead-line")).collect();
    assert_eq!(lines.len(), 1, "{what}: one copy of the line");
    assert!(lines[0].path.contains("/composer-dock/"), "{what}: the line rides with the box, outside the transcript: {}", lines[0].path);
    let (line, boxed) = (lines[0].rect, rect(rt, "composer-box").expect("the box"));
    assert!(line[1] + line[3] <= boxed[1] + 0.5, "{what}: the line {line:?} sits right above the box {boxed:?}");
    let covered = rt.state.chat().cover.composer.expect("the box tells the transcript what it covers");
    assert!(covered[1] <= line[1] + 0.5, "{what}: the transcript keeps clear of the line {line:?}, not just the box {covered:?}");
}

#[test]
fn the_crew_line_sits_over_the_box_while_crew_work_or_the_lead_waits_and_leaves_when_idle() {
    if !isolated("lead_chat::the_crew_line_sits_over_the_box_while_crew_work_or_the_lead_waits_and_leaves_when_idle") {
        return;
    }
    let dir = Dir::new("lead-line");
    for size in [(1440.0, 900.0), (1100.0, 800.0)] {
        let rt = lead_chat(&dir, json!({}), true, size);
        line_sits_over_the_box(&rt, "crew at work");
        let words = texts_in(&rt, "lead-line");
        assert!(words.iter().any(|t| t == "Crew at work:"), "{size:?}: {words:?}");
        assert!(words.iter().any(|t| t == "w1") && words.iter().any(|t| t == "w2"), "{size:?}: the busy crew are named: {words:?}");
        assert!(!words.iter().any(|t| t == "w3"), "{size:?}: finished crew are not at work: {words:?}");
        assert!(rt.elements().iter().any(|e| e.path.contains("/lead-line/") && e.key.as_deref() == Some("mark-Working")), "{size:?}: a moving mark leads the line");

        let rt = lead_chat(&dir, json!({"display": {"kind": "waiting", "label": "Waiting on w2"}}), false, size);
        line_sits_over_the_box(&rt, "waiting on");
        let words = texts_in(&rt, "lead-line");
        assert!(words.iter().any(|t| t == "Waiting on") && words.iter().any(|t| t == "w2"), "{size:?}: {words:?}");

        let rt = lead_chat(&dir, json!({}), false, size);
        assert!(rect(&rt, "lead-line").is_none(), "{size:?}: nothing to say when the crew are idle");
    }
}

#[test]
fn a_crew_name_opens_its_chat() {
    if !isolated("lead_chat::a_crew_name_opens_its_chat") {
        return;
    }
    let dir = Dir::new("lead-line-open");
    let mut rt = lead_chat(&dir, json!({}), true, (1440.0, 900.0));
    press(&mut rt, "lead-line-w2");
    assert_eq!(rt.state.route(), Some(&agenthail_ui::nav::Route::session("w2")), "the name opens w2's chat");
}

#[test]
fn a_waited_on_name_links_only_to_the_one_crew_member_it_names() {
    if !isolated("lead_chat::a_waited_on_name_links_only_to_the_one_crew_member_it_names") {
        return;
    }
    let dir = Dir::new("lead-line-names");
    let others = vec![
        session("alex", 5, json!({"name": "@alex"})),
        session("t1", 6, json!({"name": "twin", "startedBy": "lead"})),
        session("t2", 7, json!({"name": "twin", "startedBy": "lead"})),
    ];
    let rt = lead_chat_with(&dir, json!({"display": {"kind": "waiting", "label": "Waiting on @alex, twin, w2"}}), false, others, (1440.0, 900.0));
    let words = texts_in(&rt, "lead-line");
    assert!(words.iter().any(|t| t == "@alex") && words.iter().any(|t| t == "twin"), "the names still show: {words:?}");
    assert!(rect(&rt, "lead-line-alex").is_none(), "a chat outside the crew that shares the name is not linked");
    assert!(rect(&rt, "lead-line-t1").is_none() && rect(&rt, "lead-line-t2").is_none(), "a name two crew members share links to neither");
    assert!(rect(&rt, "lead-line-w2").is_some(), "the one crew member named links to its chat");
}

#[test]
fn the_leads_overview_lists_its_crew_and_folds_the_finished_ones() {
    if !isolated("lead_chat::the_leads_overview_lists_its_crew_and_folds_the_finished_ones") {
        return;
    }
    let dir = Dir::new("lead-crew");
    let mut rt = lead_chat(&dir, json!({}), true, (1440.0, 900.0));
    rt.update(|s, _| s.ov.inspector.set_open(true));
    for _ in 0..40 {
        rt.frame(DT);
    }
    assert!(rect(&rt, "lead-crew-w1").is_some() && rect(&rt, "lead-crew-w2").is_some(), "the active crew are listed");
    assert!(rect(&rt, "lead-crew-w3").is_none(), "the finished one waits in the fold");
    assert!(texts_in(&rt, "lead-crew").iter().any(|t| t == "1 done"), "the fold counts it: {:?}", texts_in(&rt, "lead-crew"));
    press(&mut rt, "lead-crew-done");
    assert!(rect(&rt, "lead-crew-w3").is_some(), "opening the fold shows it");
    press(&mut rt, "lead-counts");
    assert_eq!(rt.state.route(), Some(&agenthail_ui::nav::Route::Project { key: "p1".into(), view: agenthail_ui::nav::ProjectView::Work }), "the counts line opens the project's Work");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("lead")));
    for _ in 0..40 {
        rt.frame(DT);
    }
    press(&mut rt, "lead-crew-w1");
    assert_eq!(rt.state.route(), Some(&agenthail_ui::nav::Route::session("w1")), "a crew row opens its chat");
    assert!(rect(&rt, "lead-crew").is_none() && rect(&rt, "lead-counts").is_none(), "a crew member's own Overview has no Crew section");
}

#[test]
fn the_project_overview_shows_the_crew_line_over_the_leads_box() {
    if !isolated("lead_chat::the_project_overview_shows_the_crew_line_over_the_leads_box") {
        return;
    }
    let dir = Dir::new("lead-line-overview");
    let mut rt = lead_chat(&dir, json!({}), true, (1440.0, 900.0));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::project("p1")));
    for _ in 0..60 {
        rt.frame(DT);
    }
    let (line, boxed) = (rect(&rt, "lead-line").expect("the line is on the Overview"), rect(&rt, "composer-box").expect("the lead's box"));
    assert!(line[1] + line[3] <= boxed[1] + 0.5, "the line {line:?} sits above the lead's box {boxed:?}");
    assert!(texts_in(&rt, "lead-line").iter().any(|t| t == "Crew at work:"));
    let words = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("lead-line") && e.text.is_some()).map(|e| e.rect[1]).fold(f32::INFINITY, f32::min);
    assert!(words >= line[1] + agenthail_ui::theme::space::S8 - 0.5, "the page's cards stop a clear S8 above the crew words: line {line:?} words at {words}");
}
