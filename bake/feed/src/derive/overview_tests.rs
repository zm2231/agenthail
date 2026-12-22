use serde_json::json;

use super::World;
use super::digest::{Happened, Line};
use super::needs::Target;
use super::overview::{DIGEST_CAP, Lead, changes_since, collapsed, digest_rows, lead};

fn line(kind: Happened, title: &str, at: &str) -> Line {
    Line { kind, text: title.into(), detail: String::new(), at: at.into(), target: Target::Work(super::WorkKey::new("p", title)) }
}

#[test]
fn the_digest_reads_waiting_failed_shipped_moved_said_newest_first_within_each() {
    let lines = vec![
        line(Happened::Said, "said", "2026-12-19T11:00:00Z"),
        line(Happened::Shipped, "shipped old", "2026-12-19T08:00:00Z"),
        line(Happened::Moved, "moved", "2026-12-19T10:00:00Z"),
        line(Happened::Shipped, "shipped new", "2026-12-19T09:30:00Z"),
        line(Happened::Failed, "failed", "2026-12-19T07:00:00Z"),
        line(Happened::Waiting, "waiting", "2026-12-19T06:00:00Z"),
    ];
    let shown: Vec<&str> = digest_rows(&lines, false).shown.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(shown, ["waiting", "failed", "shipped new", "shipped old", "moved", "said"]);
}

#[test]
fn the_digest_shows_eight_rows_until_opened_and_counts_the_rest() {
    let lines: Vec<Line> = (0..23).map(|i| line(if i % 2 == 0 { Happened::Shipped } else { Happened::Waiting }, &format!("w{i}"), &format!("2026-12-19T{:02}:00:00Z", i))).collect();
    let folded = digest_rows(&lines, false);
    assert_eq!((folded.shown.len(), folded.hidden), (DIGEST_CAP, 15));
    assert!(folded.shown.iter().all(|l| l.kind == Happened::Waiting), "the cap keeps the most urgent group");
    let open = digest_rows(&lines, true);
    assert_eq!((open.shown.len(), open.hidden), (23, 0));
}

#[test]
fn a_written_catch_up_folds_after_a_day_or_after_twenty_changes() {
    assert!(!collapsed(3.0, 12));
    assert!(!collapsed(24.0, 20), "exactly a day and exactly twenty still show");
    assert!(collapsed(24.5, 0));
    assert!(collapsed(1.0, 21));
}

#[test]
fn changes_since_counts_only_records_after_the_catch_up_was_written() {
    let lines = vec![line(Happened::Shipped, "before", "2026-12-19T08:00:00Z"), line(Happened::Shipped, "after", "2026-12-19T10:00:00Z"), line(Happened::Said, "after too", "2026-12-19T11:00:00Z")];
    assert_eq!(changes_since(&lines, "2026-12-19T09:00:00Z"), 2);
}

#[test]
fn a_project_lead_is_live_pending_or_absent() {
    let session = |id: &str| json!({"id": id, "name": id, "lastActive": "2026-12-19T11:00:00Z", "project": {"id": "p", "name": "P"}, "display": {"kind": "idle", "label": "Ready"}});
    let world = |coordinators: serde_json::Value| World::from_json(&json!({"updatedAt": "2026-12-19T12:00:00Z", "projects": [{"id": "p", "displayName": "P", "coordinators": coordinators}], "sessions": [session("lead"), session("w1")]}).to_string()).unwrap();
    let live = world(json!([{"name": "collab", "sessionId": "lead", "surface": "claude"}]));
    assert_eq!(lead(live.project("p").unwrap()), Lead::Live("lead"));
    let pending = world(json!([{"name": "collab", "surface": "claude"}]));
    assert!(matches!(lead(pending.project("p").unwrap()), Lead::Pending { .. }));
    let none = world(json!([]));
    assert_eq!(lead(none.project("p").unwrap()), Lead::None);
    let agents: Vec<&str> = live.agents(live.project("p").unwrap(), &[]).iter().map(|(x, _)| x.id.as_str()).collect();
    assert_eq!(agents, ["w1"], "the lead is not listed among the project's agents");
}

#[test]
fn a_projects_agents_include_its_leads_running_crew_from_other_projects() {
    let session = |id: &str, project: &str, by: Option<&str>, kind: &str| json!({"id": id, "name": id, "busy": kind == "working", "startedBy": by, "lastActive": "2026-12-19T11:00:00Z", "project": {"id": project, "name": project}, "display": {"kind": kind, "label": if kind == "working" { "Working" } else { "Ready" }}});
    let world = World::from_json(&json!({"updatedAt": "2026-12-19T12:00:00Z", "projects": [{"id": "p", "displayName": "P", "coordinators": [{"name": "boss", "sessionId": "lead", "surface": "claude"}]}, {"id": "q", "displayName": "Q"}], "sessions": [
        session("lead", "p", None, "working"),
        session("here", "p", Some("lead"), "working"),
        session("away", "q", Some("lead"), "working"),
        session("away-idle", "q", Some("lead"), "idle"),
        session("stranger", "q", None, "working"),
        {"id": "away-old", "name": "away-old", "busy": true, "startedBy": "lead", "lastActive": "2026-12-17T11:00:00Z", "project": {"id": "q", "name": "q"}, "display": {"kind": "working", "label": "Working"}},
    ]}).to_string()).unwrap();
    let mut agents: Vec<&str> = world.agents(world.project("p").unwrap(), &[]).iter().map(|(x, _)| x.id.as_str()).collect();
    agents.sort_unstable();
    assert_eq!(agents, ["away", "away-old", "here"], "crew working in another project is listed once, however long ago it last moved; idle crew there and other chats are not");
}
