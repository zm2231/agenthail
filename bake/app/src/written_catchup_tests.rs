use super::rows_memo_lines::{people, settle};
use super::*;
use feed::derive::brief_reply::{Asked, Reply};

const SIZE: (f32, f32) = (1440.0, 900.0);
const CATCH_UP: &str = "Export shipped and the import check is green.\n\n- The menu fix is in review\n- Nothing is blocked";

fn shipped(id: &str, text: &str, at: &str) -> serde_json::Value {
    json!({"id": id, "text": text, "state": "done", "type": "task", "timeline": [{"kind": "state", "state": "done", "at": at, "actor": "a"}]})
}

fn written_at(dir: &Dir, at: &str) -> Runtime<App> {
    let mut raw: Recorded = serde_json::from_value(json!({
        "updatedAt": "2026-11-27T10:00:00Z",
        "hostEpoch": EPOCH,
        "catalogSeq": 1,
        "projects": [{"id": "p1", "displayName": "Alpha", "lastActive": "2026-11-27T10:00:00Z", "coordinators": [{"name": "lead", "sessionId": "a", "surface": "claude"}]}],
    }))
    .unwrap();
    raw.sessions = people();
    raw.ledgers.insert(
        "p1".into(),
        serde_json::from_value(json!([
            shipped("W1", "Wire the export", "2026-11-27T09:50:00Z"),
            shipped("W2", "Check the import", "2026-11-27T09:40:00Z"),
            shipped("W3", "Fix the menu", "2026-11-27T09:30:00Z"),
        ]))
        .unwrap(),
    );
    let mut app = crate::empty(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    app.now = app.ov.d.now;
    app.fixtures = Some(Fixtures { dir: dir.path(), streams: HashMap::new(), speed: 1.0 });
    app.status = "fixtures".into();
    let asked = Asked { session: "a".into(), who: "lead".into(), at: at.into(), notice: String::new(), queued: false, found: None, prior: None, stamp: None };
    let mut brief = crate::over::inbox::BriefState::default();
    brief.asked = Some(asked);
    brief.replied = Some(Reply::Replied { who: "lead".into(), text: CATCH_UP.into() });
    app.ov.inbox.briefs.insert("p1".into(), brief);
    let mut rt = runtime(app, SIZE);
    rt.update(|s, _| {
        crate::over::nav::go(s, agenthail_ui::nav::Route::project("p1"));
    });
    settle(&mut rt);
    rt
}

fn texts(rt: &Runtime<App>) -> Vec<String> {
    rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("catchup-written")).filter_map(|e| e.text).collect()
}

fn shoot(rt: &mut Runtime<App>, name: &str) {
    if let Some(out) = std::env::var_os("AGENTHAIL_SHOT_DIR") {
        super::text_scale::render(rt, SIZE, &std::path::PathBuf::from(out).join(name));
    }
}

#[test]
fn a_written_catch_up_shows_its_age_changes_since_and_text() {
    if !isolated("written_catchup::a_written_catch_up_shows_its_age_changes_since_and_text") {
        return;
    }
    let dir = Dir::new("written-catchup");
    let mut rt = written_at(&dir, "2026-11-27T08:00:00Z");
    shoot(&mut rt, "written-catchup.png");
    let shown = texts(&rt);
    assert!(shown.iter().any(|t| t == "lead's catch-up"), "{shown:?}");
    assert!(shown.iter().any(|t| t == "written 2h ago ·"), "{shown:?}");
    assert!(shown.iter().any(|t| t == "3 changes since"), "{shown:?}");
    assert!(shown.iter().any(|t| t.contains("Export shipped")), "the catch-up text shows: {shown:?}");
    assert!(rt.presented("catchup-again").is_none(), "a fresh catch-up is not folded");
    let help = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("overview-catch-me-up")).find_map(|e| e.help);
    assert!(help.is_some_and(|h| h.starts_with("Catch me up: ask ")), "the button says what it asks for");
}

#[test]
fn a_catch_up_written_this_minute_says_just_now_and_offers_no_empty_changes_link() {
    if !isolated("written_catchup::a_catch_up_written_this_minute_says_just_now_and_offers_no_empty_changes_link") {
        return;
    }
    let dir = Dir::new("written-catchup-now");
    let rt = written_at(&dir, "2026-11-27T10:00:00Z");
    let shown = texts(&rt);
    assert!(shown.iter().any(|t| t == "written just now"), "{shown:?}");
    assert!(rt.presented("catchup-changes").is_none(), "nothing changed since, so there is nothing to jump to: {shown:?}");
}

#[test]
fn a_catch_up_older_than_a_day_folds_to_its_heading_and_catch_me_up_again() {
    if !isolated("written_catchup::a_catch_up_older_than_a_day_folds_to_its_heading_and_catch_me_up_again") {
        return;
    }
    let dir = Dir::new("written-catchup-stale");
    let mut rt = written_at(&dir, "2026-11-26T08:00:00Z");
    shoot(&mut rt, "written-catchup-stale.png");
    let shown = texts(&rt);
    assert!(shown.iter().any(|t| t == "3 changes since"), "{shown:?}");
    assert!(!shown.iter().any(|t| t.contains("Export shipped")), "the stale text is folded away: {shown:?}");
    assert!(rt.presented("catchup-again").is_some(), "Catch me up again is offered");
}

#[test]
fn the_overview_draws_only_lanes_with_items() {
    if !isolated("written_catchup::the_overview_draws_only_lanes_with_items") {
        return;
    }
    let dir = Dir::new("overview-lanes");
    let rt = written_at(&dir, "2026-11-27T08:00:00Z");
    for empty in ["lane-0", "lane-1", "lane-2"] {
        assert!(rt.presented(empty).is_none(), "{empty} has no items and no header");
    }
    assert!(rt.presented("lane-3").is_some(), "Shipped has three items");
}

#[test]
fn with_nothing_changed_catch_me_up_shows_once_in_the_header() {
    if !isolated("written_catchup::with_nothing_changed_catch_me_up_shows_once_in_the_header") {
        return;
    }
    let dir = Dir::new("catchup-quiet-once");
    let mut raw: Recorded = serde_json::from_value(json!({
        "updatedAt": "2026-11-27T10:00:00Z",
        "hostEpoch": EPOCH,
        "catalogSeq": 1,
        "projects": [{"id": "p1", "displayName": "Alpha", "lastActive": "2026-11-27T10:00:00Z", "coordinators": [{"name": "lead", "sessionId": "a", "surface": "claude"}]}],
    }))
    .unwrap();
    raw.sessions = people();
    let mut app = crate::empty(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    app.now = app.ov.d.now;
    app.fixtures = Some(Fixtures { dir: dir.path(), streams: HashMap::new(), speed: 1.0 });
    app.status = "fixtures".into();
    let mut rt = runtime(app, SIZE);
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::project("p1")));
    settle(&mut rt);
    assert!(rt.find("catchup-quiet").is_none() && rt.find(crate::over::overview::catchup::DIGEST).is_none(), "the Overview says nothing when nothing changed");
    let offers: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting && e.text.as_deref() == Some("Catch me up")).map(|e| e.path).collect();
    assert_eq!(offers.len(), 1, "Catch me up shows once: {offers:?}");
    assert!(offers[0].contains("overview-catch-me-up"), "in the header: {offers:?}");
}
