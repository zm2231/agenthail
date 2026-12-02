use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use serde_json::{Value, json};

use super::live::{Change, Fetched, Ledger, Overview, RETRY, STRANGERS_HELD, STRANGER_AGAIN};
use super::world::Actor;
use super::*;
use crate::catalog::Session;

fn session(id: &str, project: &str, last_active: &str, status: &str) -> Session {
    serde_json::from_value(json!({"id": id, "name": id, "status": status, "lastActive": last_active, "project": {"id": project, "name": project}})).unwrap()
}

fn work(id: &str, state: &str) -> Work {
    serde_json::from_value(json!({"id": id, "text": id, "state": state, "timeline": [{"at": "2026-11-24T11:00:00Z", "actor": "", "kind": "created"}]})).unwrap()
}

fn recorded(at: &str, sessions: Vec<Session>) -> Recorded {
    let mut r: Recorded = serde_json::from_value(json!({"updatedAt": at, "projects": [{"id": "p", "displayName": "P"}, {"id": "old", "displayName": "Old"}]})).unwrap();
    r.sessions = sessions;
    r
}

fn fetched(at: &str, sessions: Vec<Session>, ledgers: Vec<(&str, Result<Vec<Work>, String>)>) -> Fetched {
    Fetched { recorded: recorded(at, Vec::new()), sessions: Arc::new(sessions), ledgers: ledgers.into_iter().map(|(k, r)| (k.to_string(), (Instant::now(), r.map(|rows| rows.into_iter().map(Arc::new).collect())))).collect(), held: Vec::new(), asked: Vec::new(), actors_at: Instant::now(), usage: None, moved: Vec::new() }
}

fn stamped(mut f: Fetched, at: Instant) -> Fetched {
    for (read, _) in f.ledgers.values_mut() {
        *read = at;
    }
    f.actors_at = at;
    f
}

fn status(w: &World, id: &str) -> String {
    w.session(id).map(|s| s.status.clone()).unwrap_or_default()
}

fn board_ids(w: &World, project: &str) -> Vec<String> {
    let mut ids: Vec<String> = w.board(project).lanes.iter().flatten().map(|w| w.id.clone()).collect();
    ids.sort();
    ids
}

#[test]
fn an_overview_fetched_before_a_newer_session_snapshot_keeps_the_newer_sessions() {
    let mut ov = Overview::default();
    ov.refresh(fetched("2026-11-24T12:00:00Z", vec![session("a", "p", "2026-11-24T11:59:00Z", "idle")], vec![]));
    assert!(ov.take_sessions("2026-11-24T12:00:04Z", "", 0, vec![session("a", "p", "2026-11-24T12:00:03Z", "busy")]));
    ov.refresh(fetched("2026-11-24T12:00:02Z", vec![session("a", "p", "2026-11-24T11:59:00Z", "idle")], vec![("p", Ok(vec![work("w1", "open")]))]));
    let w = ov.world(&[]);
    assert_eq!(status(&w, "a"), "busy");
    assert_eq!(board_ids(&w, "p"), ["w1"], "the rest of the older refresh still lands");
    assert!(!ov.take_sessions("2026-11-24T12:00:03Z", "", 0, vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")]));
    assert_eq!(status(&ov.world(&[]), "a"), "busy");
    ov.refresh(fetched("2026-11-24T12:00:04Z", vec![session("a", "p", "2026-11-24T11:59:00Z", "idle")], vec![]));
    assert_eq!(status(&ov.world(&[]), "a"), "busy", "a refresh stamped the same time keeps the sessions held");
    ov.refresh(fetched("2026-11-24T12:00:10Z", vec![session("a", "p", "2026-11-24T12:00:09Z", "idle")], vec![]));
    assert_eq!(status(&ov.world(&[]), "a"), "idle", "a newer overview replaces the sessions");
}

#[test]
fn a_failed_ledger_fetch_keeps_the_last_rows_marked_stale_until_the_next_success() {
    let sessions = || vec![session("a", "p", "2026-11-24T11:59:00Z", "idle")];
    let mut ov = Overview::default();
    ov.refresh(fetched("2026-11-24T12:00:00Z", sessions(), vec![("p", Ok(vec![work("w1", "open"), work("w2", "in_progress")]))]));
    assert_eq!(ov.world(&[]).rows.get("p"), None);
    ov.refresh(fetched("2026-11-24T12:00:20Z", sessions(), vec![("p", Err("timed out".into()))]));
    let w = ov.world(&[]);
    assert_eq!(board_ids(&w, "p"), ["w1", "w2"]);
    assert_eq!(w.rows.get("p"), Some(&Rows::Stale));
    ov.refresh(fetched("2026-11-24T12:00:40Z", sessions(), vec![("p", Ok(vec![work("w3", "open")]))]));
    let w = ov.world(&[]);
    assert_eq!(board_ids(&w, "p"), ["w3"]);
    assert_eq!(w.rows.get("p"), None);
}

#[test]
fn a_ledger_that_never_loaded_is_unavailable_rather_than_empty() {
    let mut ov = Overview::default();
    ov.refresh(fetched("2026-11-24T12:00:00Z", vec![session("a", "p", "2026-11-24T11:59:00Z", "idle")], vec![("p", Err("refused".into()))]));
    assert_eq!(ov.world(&[]).rows.get("p"), Some(&Rows::Unavailable));
}

#[test]
fn a_project_with_no_ledger_has_no_work_and_any_other_refusal_is_still_unavailable() {
    let missing = r#"{"error":{"code":"project_not_found","message":"No project implicit:/w in this Agenthail; see agenthail projects."}}"#;
    let first = r#"{"work":[{"id":"W1","text":"W1","state":"open","timeline":[{"at":"2099-01-01T00:00:00Z","actor":"","kind":"created"}]}],"nextCursor":"c2"}"#;
    let (client, seen) = crate::mock::daemon(crate::mock::replies(&[(404, missing), (404, r#"{"error":{"code":"unknown_route"}}"#), (500, r#"{"error":{"code":"projects_unavailable","message":"disk"}}"#), (200, first), (404, missing)]));
    let known = super::live::Known::default();
    let mut ov = Overview::default();
    let read = super::live::ledger(&client, "implicit:/w", &known);
    assert_eq!(seen.recv().unwrap().0, "/api/v1/ledger?projectKey=implicit%3A%2Fw&view=work&limit=100");
    assert_eq!(read.as_ref().err().map(String::as_str), Some(super::live::NO_LEDGER));
    assert!(ov.wants("implicit:/w"));
    ov.take_ledger("implicit:/w", Instant::now(), read);
    assert!(!ov.wants("implicit:/w"), "reopening it waits for a change or a retry");
    let w = ov.world(&[]);
    assert_eq!(w.rows.get("implicit:/w"), None, "no note, just an empty board");
    assert!(board_ids(&w, "implicit:/w").is_empty());
    for other in ["older", "disk", "No project implicit:/w"] {
        let read = super::live::ledger(&client, "p", &known);
        assert!(read.as_ref().err().is_some_and(|e| e.contains(other)), "{:?}", read.as_ref().err());
        assert!(ov.wants("p"));
        ov.take_ledger("p", Instant::now(), read);
        assert_eq!(ov.world(&[]).rows.get("p"), Some(&Rows::Unavailable));
    }
}

#[test]
fn a_project_whose_ledger_goes_missing_keeps_the_work_it_showed_as_stale() {
    let gone = || Err(super::live::NO_LEDGER.to_string());
    let sessions = || vec![session("a", "p", "2026-11-24T11:59:00Z", "idle"), session("b", "old", "2026-11-24T11:59:00Z", "idle")];
    let mut ov = Overview::default();
    ov.refresh(fetched("2026-11-24T12:00:00Z", sessions(), vec![("p", Ok(vec![work("w1", "open")])), ("old", gone())]));
    let w = ov.world(&[]);
    assert_eq!((board_ids(&w, "p"), w.rows.get("p")), (vec!["w1".to_string()], None));
    assert!(w.project("old").is_some() && board_ids(&w, "old").is_empty());
    assert_eq!(w.rows.get("old"), None, "a project that never had a ledger is empty, not failed");
    ov.refresh(fetched("2026-11-24T12:00:20Z", sessions(), vec![("p", gone())]));
    let w = ov.world(&[]);
    assert_eq!(board_ids(&w, "p"), ["w1"]);
    assert_eq!(w.rows.get("p"), Some(&Rows::Stale));
    ov.take_ledger("p", Instant::now(), Err(super::live::NO_LEDGER.into()));
    let w = ov.world(&[]);
    assert_eq!((board_ids(&w, "p"), w.rows.get("p")), (vec!["w1".to_string()], Some(&Rows::Stale)), "the single read keeps them too");
    let mut known = super::live::Known::default();
    known.read("q", Instant::now(), &Err(super::live::NO_LEDGER.into()));
    assert!(known.next_retry().is_some(), "a missing ledger is read again later");
}

#[test]
fn a_listed_project_without_recent_sessions_gets_its_board_when_opened() {
    let sessions = || vec![session("a", "p", "2026-11-24T11:59:00Z", "idle"), session("b", "old", "2026-11-10T09:00:00Z", "idle")];
    let mut ov = Overview::default();
    ov.refresh(fetched("2026-11-24T12:00:00Z", sessions(), vec![("p", Ok(vec![]))]));
    assert!(ov.world(&[]).project("old").is_some(), "the project is listed");
    assert!(!ov.wants("p"), "refreshes already cover it");
    assert!(ov.wants("old"));
    assert!(!ov.wants("old"), "one fetch at a time");
    assert_eq!(ov.world(&[]).rows.get("old"), Some(&Rows::Loading));
    ov.take_ledger("old", Instant::now(), Ok(Ledger { rows: vec![work("w9", "open").into()], actors: HashMap::new(), asked: Vec::new(), actors_at: Instant::now(), steps: Default::default() }));
    let w = ov.world(&[]);
    assert_eq!(board_ids(&w, "old"), ["w9"]);
    assert_eq!(w.rows.get("old"), None);
    ov.refresh(fetched("2026-11-24T12:00:20Z", sessions(), vec![("p", Ok(vec![]))]));
    assert_eq!(board_ids(&ov.world(&[]), "old"), ["w9"], "a refresh that skips the project keeps its rows");
    assert!(!ov.wants("old"), "while open, the ledger stream says when it changes");
}

#[test]
fn a_recording_shows_every_ledger_it_holds() {
    let raw: Value = json!({"updatedAt": "2026-11-24T12:00:00Z", "projects": [{"id": "p", "displayName": "P"}], "sessions": [{"id": "a", "lastActive": "2026-11-01T00:00:00Z", "project": {"id": "p", "name": "P"}}], "ledgers": {"p": [{"id": "w1", "state": "open", "timeline": []}]}});
    let mut ov = Overview::recorded(serde_json::from_value(raw).unwrap());
    assert!(!ov.wants("p"));
    assert_eq!(board_ids(&ov.world(&[]), "p"), ["w1"]);
}

#[test]
fn an_overview_without_a_valid_time_never_replaces_the_held_sessions() {
    let mut ov = Overview::default();
    assert!(!ov.take_sessions("", "", 0, vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")]));
    ov.refresh(fetched("2026-11-24T12:00:00Z", vec![session("a", "p", "2026-11-24T11:59:00Z", "busy")], vec![]));
    assert!(!ov.take_sessions("not a time", "", 0, vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")]));
    ov.refresh(fetched("", vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")], vec![]));
    assert_eq!(status(&ov.world(&[]), "a"), "busy");
}

#[test]
fn a_ledger_fetch_that_started_earlier_never_overwrites_a_later_one() {
    let sessions = || vec![session("a", "p", "2026-11-24T11:59:00Z", "idle")];
    let (earlier, later) = (Instant::now(), Instant::now() + std::time::Duration::from_millis(1));
    let mut ov = Overview::default();
    ov.take_ledger("p", later, Ok(Ledger { rows: vec![work("new", "open").into()], actors: HashMap::new(), asked: Vec::new(), actors_at: later, steps: Default::default() }));
    ov.refresh(stamped(fetched("2026-11-24T12:00:00Z", sessions(), vec![("p", Ok(vec![work("old", "open")]))]), earlier));
    assert_eq!(board_ids(&ov.world(&[]), "p"), ["new"], "a refresh that started first and landed last");
    ov.take_ledger("p", earlier, Err("timed out".into()));
    assert_eq!(ov.world(&[]).rows.get("p"), None, "nor does its failure mark the newer rows stale");
    let latest = later + std::time::Duration::from_millis(1);
    ov.refresh(stamped(fetched("2026-11-24T12:00:20Z", sessions(), vec![("p", Ok(vec![work("newest", "open")]))]), latest));
    ov.take_ledger("p", later, Ok(Ledger { rows: vec![work("new", "open").into()], actors: HashMap::new(), asked: Vec::new(), actors_at: later, steps: Default::default() }));
    assert_eq!(board_ids(&ov.world(&[]), "p"), ["newest"], "an on-demand fetch that started first and landed last");
}

fn actor(alias: &str) -> HashMap<String, Actor> {
    [("helper-1".to_string(), Actor { alias: Some(alias.into()), name: None, surface: None })].into()
}

#[test]
fn actors_from_a_fetch_that_started_earlier_never_replace_later_ones() {
    let sessions = || vec![session("a", "p", "2026-11-24T11:59:00Z", "idle")];
    let (earlier, later) = (Instant::now(), Instant::now() + std::time::Duration::from_millis(1));
    let mut ov = Overview::default();
    ov.take_ledger("p", later, Ok(Ledger { rows: vec![], actors: actor("fresh"), asked: Vec::new(), actors_at: later, steps: Default::default() }));
    let mut stale = fetched("2026-11-24T12:00:00Z", sessions(), vec![]);
    stale.recorded.actors = actor("stale");
    ov.refresh(stamped(stale, earlier));
    assert!(ov.world(&[]).name_of("helper-1").contains("fresh"), "a refresh that started first and landed last");
    let latest = later + std::time::Duration::from_millis(1);
    let mut newest = fetched("2026-11-24T12:00:20Z", sessions(), vec![]);
    newest.recorded.actors = actor("newest");
    ov.refresh(stamped(newest, latest));
    ov.take_ledger("p", later, Ok(Ledger { rows: vec![], actors: actor("fresh"), asked: Vec::new(), actors_at: later, steps: Default::default() }));
    assert!(ov.world(&[]).name_of("helper-1").contains("newest"), "an on-demand fetch that started first and landed last");
}

#[test]
fn a_burst_of_arrivals_leaves_one_rebuild_pending() {
    let sessions = || vec![session("a", "p", "2026-11-24T11:59:00Z", "idle")];
    let mut ov = Overview::default();
    ov.refresh(fetched("2026-11-24T12:00:00Z", sessions(), vec![]));
    ov.world(&[]);
    assert!(!ov.stale());
    assert!(!ov.take_sessions("2026-11-24T11:00:00Z", "", 0, sessions()));
    assert!(!ov.stale(), "a snapshot that changes nothing asks for no rebuild");
    for id in ["t1", "t2", "t3"] {
        ov.take_tail(id, "2026-11-24T11:59:00Z".into(), Err("timed out".into()), None);
    }
    ov.take_ledger("p", Instant::now(), Ok(Ledger { rows: vec![work("w1", "open").into()], actors: HashMap::new(), asked: Vec::new(), actors_at: Instant::now(), steps: Default::default() }));
    ov.refresh(fetched("2026-11-24T12:00:20Z", sessions(), vec![]));
    assert!(ov.stale());
    ov.world(&[]);
    assert!(!ov.stale(), "one rebuild covers every arrival before it");
    assert!(ov.wants("old"));
    assert!(ov.stale(), "a project opened for loading asks for a rebuild to show it");
}

#[test]
fn a_confirmed_change_outlasts_a_stale_row_until_the_daemon_shows_it() {
    use crate::menu::Patch;
    let mut ov = Overview::default();
    assert!(ov.take_sessions("2026-11-24T12:00:00Z", "", 0, vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")]));
    assert!(ov.patch("a", Patch::Alias(Some("scout".into())), Instant::now()));
    let w = ov.world(&[]);
    assert_eq!(w.title(w.session("a").unwrap()), "@scout", "names follow the change");
    assert!(ov.take_sessions("2026-11-24T12:00:04Z", "", 0, vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")]));
    assert_eq!(ov.sessions()[0].alias.as_deref(), Some("scout"), "a row read before the change");
    let mut shown = session("a", "p", "2026-11-24T11:00:00Z", "idle");
    shown.alias = Some("scout".into());
    assert!(ov.take_sessions("2026-11-24T12:00:06Z", "", 0, vec![shown]));
    assert!(ov.take_sessions("2026-11-24T12:00:08Z", "", 0, vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")]));
    assert_eq!(ov.sessions()[0].alias, None, "once shown, the daemon's later word wins");
}

#[test]
fn a_pull_request_change_holds_only_that_pull_request_until_the_daemon_shows_it() {
    use crate::catalog::Pr;
    use crate::menu::Patch;
    let pr = |n: u64, watch: bool, checks: &str| Pr { number: n, url: format!("https://github.com/o/r/pull/{n}"), watch, checks: checks.into(), ..Default::default() };
    let row = |prs: Vec<Pr>| {
        let mut x = session("a", "p", "2026-11-24T11:00:00Z", "idle");
        x.prs = prs;
        x
    };
    let mut ov = Overview::default();
    assert!(ov.take_sessions("2026-11-24T12:00:00Z", "", 0, vec![row(vec![pr(12, false, "pending"), pr(13, false, "")])]));
    assert!(ov.patch("a", Patch::Pr { pr: pr(12, true, "pending"), linked: true }, Instant::now()));
    assert!(ov.patch("a", Patch::Pr { pr: pr(13, false, ""), linked: false }, Instant::now()), "a change to another pull request is its own");
    assert!(ov.take_sessions("2026-11-24T12:00:04Z", "", 0, vec![row(vec![pr(12, false, "failing"), pr(13, false, "")])]));
    let shown: Vec<(u64, bool, String)> = ov.sessions()[0].prs.iter().map(|p| (p.number, p.watch, p.checks.clone())).collect();
    assert_eq!(shown, vec![(12, true, "failing".to_string())], "a stale row keeps both changes but its newer checks still show");
    assert!(ov.take_sessions("2026-11-24T12:00:06Z", "", 0, vec![row(vec![pr(12, true, "passing")])]));
    assert!(ov.take_sessions("2026-11-24T12:00:08Z", "", 0, vec![row(vec![pr(12, false, "passing"), pr(14, false, "")])]));
    let shown: Vec<(u64, bool)> = ov.sessions()[0].prs.iter().map(|p| (p.number, p.watch)).collect();
    assert_eq!(shown, vec![(12, false), (14, false)], "once shown, the daemon's later word wins");
}

#[test]
fn the_same_pull_request_change_confirmed_twice_keeps_its_hold() {
    use crate::catalog::Pr;
    use crate::menu::Patch;
    let pr = |checks: &str, watch: bool| Pr { number: 12, url: "https://github.com/o/r/pull/12".into(), watch, checks: checks.into(), ..Default::default() };
    let row = |prs: Vec<Pr>| {
        let mut x = session("a", "p", "2026-11-24T11:00:00Z", "idle");
        x.prs = prs;
        x
    };
    let mut ov = Overview::default();
    assert!(ov.take_sessions("2026-11-24T12:00:00Z", "", 0, vec![row(Vec::new())]));
    assert!(ov.patch("a", Patch::Pr { pr: pr("pending", true), linked: true }, Instant::now()));
    ov.patch("a", Patch::Pr { pr: pr("passing", true), linked: true }, Instant::now());
    assert!(ov.take_sessions("2026-11-24T12:00:04Z", "", 0, vec![row(Vec::new())]));
    assert_eq!(ov.sessions()[0].prs.len(), 1, "a stale row still shows the linked pull request");
}

#[test]
fn a_change_the_daemon_never_shows_gives_way() {
    use crate::menu::Patch;
    let mut ov = Overview::default();
    assert!(ov.take_sessions("2026-11-24T12:00:00Z", "", 0, vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")]));
    let long_ago = Instant::now().checked_sub(super::live::EXPECT_HOLD).unwrap();
    assert!(!ov.patch("a", Patch::Archived(true), long_ago), "an expired change is not shown");
    assert!(!ov.sessions()[0].archived);
    assert!(!ov.patch("missing", Patch::Archived(true), Instant::now()));
}

#[test]
fn a_late_confirmation_does_not_undo_what_the_daemon_already_shows() {
    use crate::menu::Patch;
    let mut ov = Overview::default();
    let mut pinned = session("a", "p", "2026-11-24T11:00:00Z", "idle");
    pinned.pinned_at = Some("2026-11-24T12:00:01Z".into());
    assert!(ov.take_sessions("2026-11-24T12:00:02Z", "", 0, vec![pinned]));
    assert!(!ov.patch("a", Patch::Pinned(Some("2026-11-24T12:00:03Z".into())), Instant::now()));
    assert_eq!(ov.sessions()[0].pinned_at.as_deref(), Some("2026-11-24T12:00:01Z"));
    assert!(ov.take_sessions("2026-11-24T12:00:04Z", "", 0, vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")]));
    assert!(ov.sessions()[0].pinned_at.is_none(), "an unpin after it wins");
}

#[test]
fn an_older_overview_does_not_count_as_the_daemon_showing_a_change() {
    use crate::menu::Patch;
    let mut ov = Overview::default();
    assert!(ov.take_sessions("2026-11-24T12:00:05Z", "", 0, vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")]));
    assert!(ov.patch("a", Patch::Archived(true), Instant::now()));
    ov.refresh(fetched("2026-11-24T12:00:01Z", vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")], vec![]));
    assert!(ov.sessions()[0].archived);
    assert!(ov.take_sessions("2026-11-24T12:00:07Z", "", 0, vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")]));
    assert!(ov.sessions()[0].archived, "a row read before the archive");
    ov.refresh(fetched("2026-11-24T12:00:09Z", vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")], vec![]));
    assert!(ov.sessions()[0].archived, "a newer overview with the old row still holds");
}

#[test]
fn a_repeated_confirmation_keeps_the_change_held() {
    use crate::menu::Patch;
    let mut ov = Overview::default();
    assert!(ov.take_sessions("2026-11-24T12:00:00Z", "", 0, vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")]));
    assert!(ov.patch("a", Patch::Pinned(Some("2026-11-24T12:00:01Z".into())), Instant::now()));
    assert!(ov.patch("a", Patch::Pinned(Some("2026-11-24T12:00:02Z".into())), Instant::now()));
    assert!(ov.take_sessions("2026-11-24T12:00:03Z", "", 0, vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")]));
    assert!(ov.sessions()[0].pinned(), "a row read before both pins");
    assert!(ov.patch("a", Patch::Pinned(None), Instant::now()));
    assert!(!ov.sessions()[0].pinned());
}

#[test]
fn a_held_change_gives_way_after_the_hold_without_a_newer_snapshot() {
    use crate::menu::Patch;
    let mut ov = Overview::default();
    assert!(ov.take_sessions("2026-11-24T12:00:00Z", "", 0, vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")]));
    let almost = Instant::now().checked_sub(super::live::EXPECT_HOLD - std::time::Duration::from_millis(300)).unwrap();
    assert!(ov.patch("a", Patch::Archived(true), almost));
    assert!(!ov.expire());
    assert!(ov.sessions()[0].archived);
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert!(!ov.take_sessions("2026-11-24T12:00:00Z", "", 0, vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")]), "the same cached snapshot");
    assert!(ov.expire());
    assert!(!ov.sessions()[0].archived, "the daemon's last value");
    assert!(!ov.expire());
}

#[test]
fn chained_read_marks_hold_against_a_row_older_than_both() {
    use crate::action::ReadState;
    use crate::menu::Patch;
    let mut ov = Overview::default();
    let mut at_a = session("a", "p", "2026-11-24T11:00:00Z", "idle");
    at_a.read_state = Some(ReadState { first_unread: "item-1".into(), revision: "A".into() });
    assert!(ov.take_sessions("2026-11-24T12:00:00Z", "", 0, vec![at_a.clone()]));
    assert!(ov.patch("a", Patch::Read { receipt: ReadState { first_unread: String::new(), revision: "B".into() }, from: vec!["A".into()] }, Instant::now()));
    assert!(ov.patch("a", Patch::Read { receipt: ReadState { first_unread: "item-1".into(), revision: "C".into() }, from: vec!["B".into()] }, Instant::now()));
    assert!(ov.take_sessions("2026-11-24T12:00:03Z", "", 0, vec![at_a]));
    assert_eq!(ov.sessions()[0].read_state.as_ref().unwrap().revision, "C");
}

#[test]
fn ledgers_held_from_the_change_stream_survive_an_overview_that_skips_them() {
    let mut ov = Overview::default();
    let sessions = || vec![session("s", "p", "2026-11-24T11:00:00Z", "idle")];
    ov.refresh(fetched("2026-11-24T12:00:00Z", sessions(), vec![("p", Ok(vec![work("p-W1", "open")]))]));
    ov.refresh(Fetched { held: vec!["p".into()], ..fetched("2026-11-24T12:01:00Z", sessions(), Vec::new()) });
    assert_eq!(board_ids(&ov.world(&[]), "p"), vec!["p-W1".to_string()]);
    assert!(!ov.wants("p"));
}

#[test]
fn sessions_are_ordered_by_catalog_position_not_by_whose_clock_is_later() {
    let mut ov = Overview::default();
    assert!(ov.take_sessions("2026-11-24T12:00:00Z", "e", 100, vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")]));
    assert!(ov.take_sessions("2026-11-24T12:00:01Z", "e", 105, vec![session("a", "p", "2026-11-24T11:59:00Z", "busy")]));
    let mut older = fetched("2026-11-24T12:00:09Z", vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")], Vec::new());
    older.recorded.host_epoch = "e".into();
    older.recorded.catalog_seq = 101;
    ov.refresh(older);
    assert_eq!(ov.sessions()[0].status, "busy", "a later read of an earlier catalog position doesn't undo a change");
    assert!(!ov.take_sessions("2026-11-24T12:00:10Z", "e", 104, vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")]));
    assert!(ov.take_sessions("2026-11-24T11:00:00Z", "e2", 3, vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")]), "the catalog follower's move to a new epoch wins whatever the clocks say");
    let mut stale = fetched("2026-11-24T11:30:00Z", vec![session("a", "p", "2026-11-24T11:59:00Z", "busy")], Vec::new());
    stale.recorded.host_epoch = "e".into();
    stale.recorded.catalog_seq = 200;
    ov.refresh(stale);
    assert_eq!(ov.sessions()[0].status, "idle", "an overview read from the old epoch doesn't undo it");
}

#[test]
fn an_overview_skips_ledgers_read_after_their_stream_settled_and_retries_failures_later() {
    let mut known = super::live::Known::default();
    let settled = Some(Instant::now() - std::time::Duration::from_secs(1));
    let mut f = Fetched { asked: vec!["found".into(), "gone".into()], ..fetched("2026-11-24T12:00:00Z", Vec::new(), vec![("p", Ok(Vec::new())), ("h2::p", Err("status code 404".into()))]) };
    f.recorded.actors.insert("found".into(), Actor::default());
    assert!(!known.learn(&f));
    assert!(known.skips_ledger("p", settled), "a read ledger waits for the stream to say it changed");
    assert!(!known.skips_ledger("p", None), "without the stream every overview reads it");
    assert!(!known.skips_ledger("p", Some(Instant::now())), "a stream that settled after the read, after a reconnect say, can't vouch for it");
    assert!(known.skips_ledger("h2::p", settled) && known.skips_ledger("h2::p", None), "a failed read waits a minute");
    assert!(!known.skips_ledger("q", settled));
    assert!(known.skips_actor("found") && known.skips_actor("gone") && !known.skips_actor("new"));
}

fn keyed(started: Instant) -> Fetched {
    let mut f = stamped(fetched("2026-11-24T12:00:00Z", Vec::new(), vec![("p", Ok(vec![work("p-W1", "open")]))]), started);
    f.recorded.projects[0].ledger_key = "shared:x".into();
    f
}

#[test]
fn a_ledger_that_changes_during_an_overview_read_is_read_again() {
    let mut known = super::live::Known::default();
    let f = keyed(Instant::now() - std::time::Duration::from_millis(10));
    assert_eq!(known.changed("shared:x", Instant::now()), Change::Nothing, "nothing is known yet; the read in flight checks for itself");
    assert!(known.learn(&f), "the read began before the change, so it goes again");
    assert!(!known.skips_ledger("p", Some(f.actors_at)));
    assert_eq!(known.changed("shared:x", Instant::now()), Change::Overview, "a wanted ledger that isn't held needs the overview");
}

#[test]
fn a_change_heard_after_the_overview_began_but_before_that_ledger_was_read_is_already_in_it() {
    let mut known = super::live::Known::default();
    let began = Instant::now() - std::time::Duration::from_millis(20);
    let heard = began + std::time::Duration::from_millis(5);
    let mut f = keyed(began);
    f.ledgers.get_mut("p").unwrap().0 = heard + std::time::Duration::from_millis(5);
    assert_eq!(known.changed("shared:x", heard), Change::Nothing);
    assert!(!known.learn(&f), "its own read started after the change, so it isn't read again");
}

#[test]
fn a_change_heard_after_the_read_landed_reads_that_ledger_alone() {
    let mut known = super::live::Known::default();
    let heard_at = Instant::now();
    let started = heard_at - std::time::Duration::from_millis(10);
    assert!(!known.learn(&keyed(started)));
    assert_eq!(known.changed("shared:x", heard_at), Change::Read("p".into()), "a change that happened during the read, processed after it");
    assert_eq!(known.changed("shared:x", started - std::time::Duration::from_millis(1)), Change::Nothing, "a change older than the read is already in it");
    assert_eq!(known.changed("project:elsewhere", Instant::now()), Change::Overview, "a ledger no listed project names asks for the overview, which shows a moved or new project");
    assert_eq!(known.changed("project:elsewhere", Instant::now()), Change::Nothing, "and no more than once a minute");
    let at = Instant::now();
    let read = Ok(Ledger { rows: vec![work("p-W1", "open").into()], actors: HashMap::new(), asked: vec!["missing".into()], actors_at: at, steps: Default::default() });
    known.read("p", at, &read);
    assert!(known.skips_ledger("p", Some(at)) && known.skips_actor("missing"), "a single read also records its failed lookups");
}

#[test]
fn a_project_opened_outside_the_overview_hears_its_ledger_change_by_key() {
    let mut known = super::live::Known::default();
    let mut f = fetched("2026-11-24T12:00:00Z", Vec::new(), Vec::new());
    f.recorded.projects[1].ledger_key = "project:old".into();
    known.learn(&f);
    let opened = Instant::now() - std::time::Duration::from_millis(10);
    known.read("old", opened, &Ok(Ledger { rows: Vec::new(), actors: HashMap::new(), asked: Vec::new(), actors_at: opened, steps: Default::default() }));
    assert_eq!(known.changed("project:old", Instant::now()), Change::Read("old".into()));
}

#[test]
fn a_failed_read_of_an_opened_project_is_tried_again_on_its_own_timer() {
    let mut known = super::live::Known::default();
    known.learn(&fetched("2026-11-24T12:00:00Z", Vec::new(), vec![("p", Ok(Vec::new()))]));
    let at = Instant::now();
    known.read("old", at, &Err("daemon down".into()));
    let due = known.next_retry().expect("a retry is scheduled");
    assert!(due > at);
    assert!(known.retries_due(at).is_empty());
    assert_eq!(known.retries_due(due), ["old".to_string()]);
    assert_eq!(known.changed("old", Instant::now()), Change::Nothing, "a change to a failed one waits for its retry");
    known.read("old", Instant::now(), &Ok(Ledger { rows: Vec::new(), actors: HashMap::new(), asked: Vec::new(), actors_at: Instant::now(), steps: Default::default() }));
    assert_eq!(known.next_retry(), None);
}

#[test]
fn failed_lookups_come_due_when_the_next_overview_starts() {
    let mut known = super::live::Known::default();
    let started = Instant::now() - std::time::Duration::from_secs(61);
    let f = stamped(Fetched { asked: vec!["gone".into()], ..fetched("2026-11-24T12:00:00Z", Vec::new(), vec![("h2::p", Err("status code 404".into()))]) }, started);
    known.learn(&f);
    assert!(!known.skips_actor("gone") && !known.skips_ledger("h2::p", None), "retries count from when the read started");
}

#[test]
fn a_reopened_ledger_stream_reads_opened_projects_again() {
    let mut known = super::live::Known::default();
    known.learn(&fetched("2026-11-24T12:00:00Z", Vec::new(), vec![("p", Ok(Vec::new()))]));
    known.read("old", Instant::now(), &Ok(Ledger { rows: Vec::new(), actors: HashMap::new(), asked: Vec::new(), actors_at: Instant::now(), steps: Default::default() }));
    known.read("p", Instant::now(), &Ok(Ledger { rows: Vec::new(), actors: HashMap::new(), asked: Vec::new(), actors_at: Instant::now(), steps: Default::default() }));
    assert_eq!(known.opened(), ["old".to_string()], "projects the overview reads anyway aren't read twice");
}

#[test]
fn opening_a_project_the_overview_already_reads_keeps_following_it_after_it_goes_quiet() {
    let mut known = super::live::Known::default();
    known.learn(&fetched("2026-11-24T12:00:00Z", Vec::new(), vec![("p", Ok(Vec::new()))]));
    assert!(!known.open("p"), "its rows are already held");
    assert!(known.open("new"), "a project with nothing held is read");
    known.learn(&fetched("2026-11-24T12:01:00Z", Vec::new(), Vec::new()));
    let mut opened = known.opened();
    opened.sort();
    assert_eq!(opened, ["new", "p"]);
    assert_eq!(known.changed("p", Instant::now()), Change::Read("p".into()), "once out of the overview, its changes still read it");
}

#[test]
fn a_reset_keeps_every_opened_project_but_forgets_what_was_read() {
    let mut known = super::live::Known::default();
    known.learn(&fetched("2026-11-24T12:00:00Z", Vec::new(), vec![("p", Ok(Vec::new()))]));
    known.open("p");
    known.read("old", Instant::now(), &Ok(Ledger { rows: Vec::new(), actors: HashMap::new(), asked: vec!["gone".into()], actors_at: Instant::now(), steps: Default::default() }));
    assert_eq!(known.opened(), ["old".to_string()], "only projects outside the overview are read again");
    let mut fresh = known.carry();
    assert_eq!(fresh.opened(), ["old".to_string()], "the overview still reads the other");
    assert_eq!(fresh.changed("old", Instant::now()), Change::Read("old".into()), "both stay followed");
    assert!(!fresh.skips_ledger("p", Some(Instant::now() - std::time::Duration::from_secs(5))) && !fresh.skips_actor("gone"));
    assert!(fresh.open("p"), "nothing is held any more");
}

#[test]
fn a_failed_lookup_sets_the_overview_retry_timer() {
    let mut known = super::live::Known::default();
    let at = Instant::now();
    known.read("old", at, &Ok(Ledger { rows: Vec::new(), actors: HashMap::new(), asked: vec!["gone".into()], actors_at: at, steps: Default::default() }));
    assert_eq!(known.next_retry(), Some(at + super::live::RETRY));
    assert!(!known.actors_due(at) && known.actors_due(at + super::live::RETRY));
}

#[test]
fn a_due_lookup_retires_once_an_overview_no_longer_asks_for_it_and_a_failed_overview_waits() {
    let mut known = super::live::Known::default();
    let long_ago = Instant::now() - std::time::Duration::from_secs(120);
    known.read("old", long_ago, &Ok(Ledger { rows: Vec::new(), actors: HashMap::new(), asked: vec!["listed-now".into()], actors_at: long_ago, steps: Default::default() }));
    known.unread(Instant::now());
    assert!(!known.actors_due(Instant::now()), "a failed overview read puts due retries off a minute");
    assert!(known.skips_actor("listed-now"));
    let mut known = super::live::Known::default();
    known.read("old", long_ago, &Ok(Ledger { rows: Vec::new(), actors: HashMap::new(), asked: vec!["listed-now".into()], actors_at: long_ago, steps: Default::default() }));
    assert!(known.actors_due(Instant::now()));
    known.learn(&fetched("2026-11-24T12:00:00Z", Vec::new(), Vec::new()));
    assert!(!known.actors_due(Instant::now()) && known.next_retry().is_none(), "an overview that no longer asks retires it");
}

#[test]
fn an_opened_project_that_drops_out_of_the_overview_after_a_reset_is_read_on_its_own() {
    let mut known = super::live::Known::default();
    known.learn(&fetched("2026-11-24T12:00:00Z", Vec::new(), vec![("p", Ok(Vec::new()))]));
    known.open("p");
    let mut known = known.carry();
    assert!(known.orphans().is_empty(), "the overview after a reset reads it with the rest");
    known.learn(&fetched("2026-11-24T12:01:00Z", Vec::new(), Vec::new()));
    assert_eq!(known.orphans(), ["p".to_string()], "the overview no longer reads it, so it is read alone");
    assert_eq!(known.changed("p", Instant::now()), Change::Read("p".into()));
    known.read("p", Instant::now(), &Ok(Ledger { rows: Vec::new(), actors: HashMap::new(), asked: Vec::new(), actors_at: Instant::now(), steps: Default::default() }));
    assert!(known.orphans().is_empty());
}

#[test]
fn an_opened_project_reads_its_ledger_under_the_snapshots_key() {
    let mut known = super::live::Known::default();
    assert_eq!(known.ledger_key_of("p"), "p", "before any overview the id is all there is");
    known.learn(&keyed(Instant::now()));
    assert_eq!(known.ledger_key_of("p"), "shared:x");
    assert_eq!(known.ledger_key_of("q"), "q");
    for key in ["repo:github.com/o/new", "repo:github.com/o/newer"] {
        let mut moved = keyed(Instant::now());
        moved.recorded.projects[0].ledger_key = key.into();
        known.learn(&moved);
        assert_eq!(known.ledger_key_of("p"), key, "a moved ledger is read under its latest key, never an older one");
    }
}

#[test]
fn a_project_whose_ledger_key_moved_is_read_again_even_when_its_stream_is_quiet() {
    let mut known = super::live::Known::default();
    let settled = Some(Instant::now() + std::time::Duration::from_secs(60));
    let read = keyed(Instant::now() + std::time::Duration::from_secs(120));
    known.learn(&read);
    assert!(known.holds("p", "shared:x", settled), "the same key with a quiet stream keeps the rows it has");
    assert!(!known.holds("p", "repo:github.com/o/moved", settled), "a new key means the rows on screen belong to the old ledger");
}

#[test]
fn usage_read_in_one_overview_is_kept_for_two_minutes() {
    let mut known = super::live::Known::default();
    let t0 = Instant::now();
    assert_eq!(known.usage_kept(t0), None);
    let meters = vec![serde_json::json!({"provider": "claude", "percent": 12})];
    let read_at = t0 + std::time::Duration::from_secs(20);
    known.learn(&stamped(Fetched { usage: Some((read_at, Some(meters.clone()))), ..fetched("2026-11-24T12:00:00Z", Vec::new(), Vec::new()) }, t0));
    assert_eq!(known.usage_kept(t0 + std::time::Duration::from_secs(60)), Some(meters.clone()), "an overview a minute later, after an actor retry say, reuses it");
    assert_eq!(known.usage_kept(t0 + super::live::USAGE_EVERY), Some(meters.clone()), "two minutes run from the usage read itself, not from the overview that began earlier");
    known.learn(&stamped(fetched("2026-11-24T12:01:00Z", Vec::new(), Vec::new()), t0 + std::time::Duration::from_secs(60)));
    assert_eq!(known.usage_kept(t0 + std::time::Duration::from_secs(90)), Some(meters.clone()), "an overview that reused it doesn't extend it");
    assert_eq!(known.usage_kept(read_at + super::live::USAGE_EVERY), None);
    let failed_at = read_at + super::live::USAGE_EVERY;
    known.learn(&stamped(Fetched { usage: Some((failed_at, None)), ..fetched("2026-11-24T12:03:00Z", Vec::new(), Vec::new()) }, failed_at));
    assert_eq!(known.usage_kept(failed_at + std::time::Duration::from_secs(5)), Some(meters), "a failed read waits two minutes too, as the Mac app does, and the last figures stay");
}

#[test]
fn a_moved_ledger_key_drops_the_old_rows_even_when_the_new_read_fails_or_the_project_is_quiet() {
    let mut known = super::live::Known::default();
    let first = keyed(Instant::now());
    known.learn(&first);
    assert!(!known.open("p"), "its rows are held");
    let keys: HashMap<String, String> = [("p".to_string(), "repo:github.com/o/moved".to_string())].into();
    assert_eq!(known.moved(&keys), vec!["p".to_string()]);
    let mut quiet = fetched("2026-11-24T12:05:00Z", Vec::new(), Vec::new());
    quiet.recorded.projects = first.recorded.projects.clone();
    quiet.recorded.projects[0].ledger_key = "repo:github.com/o/moved".into();
    quiet.moved = vec!["p".into()];
    known.learn(&quiet);
    assert_eq!(known.orphans(), vec!["p".to_string()], "an opened project outside the overview is read again under the new key");
    let mut ov = Overview::default();
    ov.refresh(first);
    assert_eq!(board_ids(&ov.world(&[]), "p"), vec!["p-W1".to_string()]);
    let mut failed = fetched("2026-11-24T12:05:00Z", Vec::new(), vec![("p", Err("status code 503".into()))]);
    failed.recorded.projects = quiet.recorded.projects.clone();
    failed.moved = vec!["p".into()];
    ov.refresh(failed);
    assert!(board_ids(&ov.world(&[]), "p").is_empty(), "a failed read under the new key never shows the old ledger's work as the new one's");
}

#[test]
fn a_reconnect_keeps_the_usage_wait() {
    let mut known = super::live::Known::default();
    let t0 = Instant::now();
    let meters = vec![serde_json::json!({"provider": "claude", "percent": 3})];
    known.learn(&stamped(Fetched { usage: Some((t0, Some(meters.clone()))), ..fetched("2026-11-24T12:00:00Z", Vec::new(), Vec::new()) }, t0));
    let fresh = known.carry();
    assert_eq!(fresh.usage_kept(t0 + std::time::Duration::from_secs(30)), Some(meters));
}

#[test]
fn a_ledger_change_waits_out_a_failed_reads_retry() {
    let mut known = super::live::Known::default();
    let t0 = Instant::now();
    assert!(known.open("p"));
    known.read("p", t0, &Err("status code 503".into()));
    assert!(matches!(known.changed("p", t0 + std::time::Duration::from_secs(1)), Change::Nothing), "a change inside the wait leaves it to the retry");
}

#[test]
fn every_project_the_daemon_lists_is_kept_and_older_ones_are_dated() {
    let projects = json!([{"id": "p", "displayName": "P"}, {"id": "quiet", "displayName": "Quiet"}, {"id": "gone", "displayName": "Gone"}]);
    let activity: Vec<crate::activity::ProjectActivity> = serde_json::from_value(json!([{"id": "quiet", "lastActive": "2026-11-01T00:00:00Z", "sessionCount": 3}, {"id": "gone", "sessionCount": 0}])).unwrap();
    let merged = super::live::with_activity(projects, activity);
    assert_eq!(merged[1]["sessionCount"], json!(3));
    assert_eq!(merged[2].get("lastActive"), None);
    let mut r: Recorded = serde_json::from_value(json!({"updatedAt": "2026-11-24T12:00:00Z", "projects": merged})).unwrap();
    r.sessions = vec![session("a", "p", "2026-11-24T11:59:00Z", "idle")];
    let w = World::new(r);
    let keys: Vec<&str> = w.projects.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(keys, vec!["p", "quiet", "gone"], "a project the daemon lists stays reachable even with only archived sessions, sorted last");
    assert_eq!(w.project("quiet").unwrap().last_active, "2026-11-01T00:00:00Z");
    assert!(w.project("gone").unwrap().sessions.is_empty());
}

#[test]
fn a_failed_activity_read_keeps_the_last_counts() {
    let mut ov = Overview::default();
    let mut first = fetched("2026-11-24T12:00:00Z", vec![], vec![]);
    first.recorded.projects[1].session_count = 2;
    first.recorded.projects[1].last_active = "2026-11-01T00:00:00Z".into();
    ov.refresh(first);
    assert!(ov.world(&[]).project("old").is_some());
    let mut second = fetched("2026-11-24T12:00:20Z", vec![], vec![]);
    second.recorded.activity_missing = true;
    ov.refresh(second);
    let w = ov.world(&[]);
    assert_eq!(w.project("old").map(|p| p.last_active.as_str()), Some("2026-11-01T00:00:00Z"));
    let mut third = fetched("2026-11-24T12:00:40Z", vec![], vec![]);
    third.recorded.activity_missing = false;
    ov.refresh(third);
    let old = ov.world(&[]).project("old").map(|p| p.last_active.clone());
    assert!(old.as_deref().is_some_and(|at| at != "2026-11-01T00:00:00Z"), "a read that answers replaces the counts, and the project stays listed: {old:?}");
}

#[test]
fn the_person_reads_as_you_wherever_they_acted() {
    let w = Overview::default().world(&[]);
    assert_eq!(w.name_of(crate::ledger::PERSON), "You");
    assert_eq!(w.name_of(""), "Someone");
}

#[test]
fn the_command_line_and_agenthail_read_by_name() {
    let w = Overview::default().world(&[]);
    assert_eq!(w.name_of("agenthail-cli"), "Command line");
    assert_eq!(w.name_of("agenthail"), "Agenthail");
}

#[test]
fn open_work_in_a_project_with_no_lead_is_anyones_move() {
    let mut ov = Overview::default();
    ov.refresh(fetched("2026-11-24T12:00:00Z", vec![session("a", "p", "2026-11-24T11:59:00Z", "idle")], vec![("p", Ok(vec![work("w1", "open")]))]));
    let w = ov.world(&[]);
    assert_eq!(w.whose_move(&w.work[&WorkKey::new("p", "w1")]), "Anyone");
}

#[test]
fn the_persons_move_reads_as_yours() {
    assert_eq!(super::phase::move_of("You"), "Your move");
    assert_eq!(super::phase::move_of("@lead"), "@lead's move");
}

#[test]
fn work_the_person_holds_is_their_move_whoever_logged_before() {
    let mut held = work("w1", "in_progress");
    held.assignee = Some(crate::ledger::PERSON.into());
    held.timeline.push(serde_json::from_value(json!({"at": "2026-11-24T11:30:00Z", "actor": "a", "kind": "log", "text": "started"})).unwrap());
    let mut ov = Overview::default();
    ov.refresh(fetched("2026-11-24T12:00:00Z", vec![session("a", "p", "2026-11-24T11:59:00Z", "idle")], vec![("p", Ok(vec![held]))]));
    let w = ov.world(&[]);
    assert_eq!(w.whose_move(&w.work[&WorkKey::new("p", "w1")]), "You");
}

#[test]
fn a_search_finds_settled_work_after_the_active_work() {
    let mut ov = Overview::default();
    let items = vec![work("w1 export", "in_progress"), work("w2 export", "closed"), work("w3 export", "done"), work("w4 export", "parked"), work("w5 other", "closed"), work("w6 export", "blocked")];
    ov.refresh(fetched("2026-11-24T12:00:00Z", vec![session("a", "p", "2026-11-24T11:59:00Z", "idle")], vec![("p", Ok(items))]));
    let w = ov.world(&[]);
    let found: Vec<(String, String)> = w.jump("export", &[], &[], true).into_iter().filter(|h| h.group == "Work").map(|h| (h.title, h.status.split(" · ").next().unwrap_or_default().to_string())).collect();
    assert_eq!(found[0].0, "w1 export");
    let mut settled: Vec<(String, String)> = found[1..].to_vec();
    settled.sort();
    assert_eq!(settled, [("w2 export".into(), "Closed".into()), ("w3 export".into(), "Done".into()), ("w4 export".into(), "Parked".into()), ("w6 export".into(), "Blocked".into())]);
    assert!(w.jump("", &[], &[], true).iter().all(|h| h.title != "w2 export"), "an empty search lists only active work");
}

#[test]
fn parked_and_closed_work_is_no_ones_move() {
    let mut ov = Overview::default();
    ov.refresh(fetched("2026-11-24T12:00:00Z", vec![session("a", "p", "2026-11-24T11:59:00Z", "idle")], vec![("p", Ok(vec![work("w1", "parked"), work("w2", "closed")]))]));
    let w = ov.world(&[]);
    assert_eq!(w.whose_move(&w.work[&WorkKey::new("p", "w1")]), "No one");
    assert_eq!(super::phase::move_of(&w.whose_move(&w.work[&WorkKey::new("p", "w2")])), "No one's move");
}

#[test]
fn a_parked_step_shows_why_it_waits() {
    let mut w = work("w1", "parked");
    w.timeline.push(serde_json::from_value(json!({"at": "2026-11-24T11:30:00Z", "actor": "agenthail-person", "kind": "state", "state": "parked", "text": "parked (later): after the release"})).unwrap());
    w.timeline.push(serde_json::from_value(json!({"at": "2026-11-24T11:40:00Z", "actor": "x", "kind": "state", "state": "parked", "text": "handoff: done []"})).unwrap());
    let steps = super::timeline::timeline(&w, 5);
    assert_eq!(steps[1].what, "Parked: after the release");
    let mut semi = work("w2", "parked");
    semi.timeline.push(serde_json::from_value(json!({"at": "2026-11-24T11:30:00Z", "actor": "x", "kind": "state", "state": "parked", "text": "took over; parked (later): wait for release; then check logs; handoff: done [\"a\"], remaining [], decisions [], uncertain []"})).unwrap());
    assert_eq!(super::timeline::timeline(&semi, 5)[0].what, "Parked: wait for release; then check logs");
    let words = |text: &str| {
        let mut w = work("w3", "parked");
        w.timeline.push(serde_json::from_value(json!({"at": "2026-11-24T11:30:00Z", "actor": "x", "kind": "state", "state": "parked", "text": text})).unwrap());
        super::timeline::timeline(&w, 5)[0].what.clone()
    };
    assert_eq!(words("parked (later): wait; handoff: ask Sam"), "Parked: wait; handoff: ask Sam");
    assert_eq!(words("parked (later): wait; handoff: ask Sam; handoff: done [\"a\"], remaining [], decisions [], uncertain []"), "Parked: wait; handoff: ask Sam");
    assert_eq!(words("parked (later): wait; handoff: done [ask Sam]"), "Parked: wait; handoff: done [ask Sam]");
    assert!(steps[0].what.starts_with("Moved to "), "{}", steps[0].what);
}

#[test]
fn a_session_is_left_to_its_own_reads_only_once_its_project_ledger_is_held() {
    let mut ov = Overview::default();
    let sessions = || vec![session("s", "p", "2026-11-24T11:00:00Z", "idle"), session("quiet", "old", "2026-11-01T11:00:00Z", "idle")];
    ov.refresh(fetched("2026-11-24T12:00:00Z", sessions(), vec![("p", Ok(vec![work("p-W1", "open")]))]));
    assert!(ov.holds_ledger_of("s"));
    assert!(!ov.holds_ledger_of("quiet"), "a change can bring a quiet project's work into the overview");
    assert!(!ov.holds_ledger_of("unknown"));
}

#[test]
fn a_quiet_session_turning_active_asks_for_its_project_work() {
    let mut ov = Overview::default();
    let held = || session("s", "p", "2026-11-24T11:00:00Z", "idle");
    ov.refresh(fetched("2026-11-24T12:00:00Z", vec![held(), session("quiet", "old", "2026-11-01T11:00:00Z", "idle")], vec![("p", Ok(vec![work("p-W1", "open")]))]));
    assert!(ov.missing_ledgers().is_empty(), "every recent project's work is held");
    assert!(ov.take_sessions("2026-11-24T12:00:05Z", "", 0, vec![held(), session("quiet", "old", "2026-11-24T12:00:04Z", "busy")]));
    assert_eq!(ov.missing_ledgers().into_iter().collect::<Vec<_>>(), ["old"], "the change list alone brought a quiet project back");
    assert!(ov.wants("old"));
    assert!(ov.missing_ledgers().is_empty(), "asked for once");
}

#[test]
fn a_project_unarchived_by_its_session_comes_back_with_the_session_list() {
    let mut ov = Overview::default();
    let row = |archived: bool, last: &str| {
        let mut x = session("s", "old", last, "idle");
        x.project.as_mut().unwrap().archived = Some(archived);
        x
    };
    let mut first = fetched("2026-11-24T12:00:00Z", vec![row(true, "2026-11-01T11:00:00Z")], vec![]);
    first.recorded.projects.iter_mut().filter(|p| p.id == "old").for_each(|p| p.archived = true);
    ov.refresh(first);
    assert!(ov.missing_ledgers().is_empty());
    let _ = ov.world(&[]);
    assert!(ov.take_sessions("2026-11-24T12:00:05Z", "", 0, vec![row(false, "2026-11-24T12:00:04Z")]));
    assert!(ov.stale());
    assert_eq!(ov.missing_ledgers().into_iter().collect::<Vec<_>>(), ["old"], "the session's word on its project is taken at once");
    assert!(ov.world(&[]).projects.iter().any(|p| p.key == "old"));
}

#[test]
fn a_revived_project_stays_shown_whatever_the_row_order_or_an_older_overview_says() {
    let mut ov = Overview::default();
    let row = |id: &str, archived: bool, last: &str| {
        let mut x = session(id, "old", last, "idle");
        x.project.as_mut().unwrap().archived = Some(archived);
        x
    };
    let archived = |at: &str, sessions: Vec<Session>| {
        let mut f = fetched(at, sessions, vec![]);
        f.recorded.projects.iter_mut().filter(|p| p.id == "old").for_each(|p| p.archived = true);
        f
    };
    ov.refresh(archived("2026-11-24T12:00:00Z", vec![row("a", true, "2026-11-01T11:00:00Z"), row("b", true, "2026-11-01T11:00:00Z")]));
    assert!(ov.take_sessions("2026-11-24T12:00:05Z", "", 0, vec![row("a", false, "2026-11-24T12:00:04Z"), row("b", true, "2026-11-01T11:00:00Z")]));
    assert_eq!(ov.missing_ledgers().len(), 1, "one row's word is enough, before or after the others");
    ov.refresh(archived("2026-11-24T12:00:02Z", vec![row("a", true, "2026-11-01T11:00:00Z"), row("b", true, "2026-11-01T11:00:00Z")]));
    assert!(ov.world(&[]).projects.iter().any(|p| p.key == "old"), "an overview read before the revival doesn't hide it again");
    assert_eq!(ov.missing_ledgers().len(), 1);
}

#[test]
fn a_project_archived_after_its_work_was_read_reads_it_again_when_revived() {
    let mut ov = Overview::default();
    let row = |archived: bool, last: &str| {
        let mut x = session("s", "old", last, "idle");
        x.project.as_mut().unwrap().archived = Some(archived);
        x
    };
    ov.refresh(fetched("2026-11-24T12:00:00Z", vec![row(false, "2026-11-24T11:00:00Z")], vec![("old", Ok(vec![work("old-W1", "open")]))]));
    assert!(ov.holds_ledger_of("s"));
    let mut archived = fetched("2026-11-24T12:01:00Z", vec![row(true, "2026-11-24T11:00:00Z")], vec![]);
    archived.recorded.projects.iter_mut().filter(|p| p.id == "old").for_each(|p| p.archived = true);
    ov.refresh(archived);
    assert!(!ov.holds_ledger_of("s"), "an archived project's work is let go");
    assert!(ov.take_sessions("2026-11-24T12:02:00Z", "", 0, vec![row(false, "2026-11-24T12:01:59Z")]));
    assert_eq!(ov.missing_ledgers().into_iter().collect::<Vec<_>>(), ["old"], "revived, its work is read again");
}

#[test]
fn a_reread_ledger_hands_back_the_same_rows_except_the_one_whose_value_changed() {
    let steps = super::phase::Steps::default();
    let rows = || vec![work("w1", "open"), work("w2", "open"), work("w3", "open")];
    let first = super::live::shared_rows(None, "p", "shared:p", &steps, rows());
    let again = super::live::shared_rows(Some(&first), "p", "shared:p", &steps, rows());
    assert!(first.iter().zip(&again).all(|(a, b)| Arc::ptr_eq(a, b)), "an unchanged read is the same rows");
    let mut changed = rows();
    changed[1].timeline[0].actor = "someone".into();
    let next = super::live::shared_rows(Some(&again), "p", "shared:p", &steps, changed.clone());
    assert!(Arc::ptr_eq(&next[0], &again[0]) && Arc::ptr_eq(&next[2], &again[2]));
    assert!(!Arc::ptr_eq(&next[1], &again[1]), "one field deep in one item makes only that item new");
    assert_eq!(next[1].timeline[0].actor, "someone");
    let moved = super::live::shared_rows(Some(&next), "p", "shared:q", &steps, changed);
    assert!(moved.iter().zip(&next).all(|(a, b)| !Arc::ptr_eq(a, b)), "a new ledger key is a new value for every row");
    assert!(moved.iter().all(|w| w.ledger_key == "shared:q" && w.project == "p"));
}

#[test]
fn an_unchanged_session_list_is_the_same_list() {
    let list = || vec![session("a", "p", "2026-11-24T11:00:00Z", "idle"), session("b", "p", "2026-11-24T11:00:00Z", "busy")];
    let first = super::live::shared_sessions(&Arc::default(), list());
    assert!(Arc::ptr_eq(&first, &super::live::shared_sessions(&first, list())));
    let mut busy = list();
    busy[0].status = "busy".into();
    let next = super::live::shared_sessions(&first, busy);
    assert!(!Arc::ptr_eq(&first, &next));
    assert_eq!(status_of(&next, "a"), "busy");
}

fn status_of(sessions: &[Session], id: &str) -> String {
    sessions.iter().find(|x| x.id == id).map(|x| x.status.clone()).unwrap_or_default()
}

#[test]
fn the_overview_shows_the_same_world_as_the_recording_it_holds() {
    let mut raw: Recorded = serde_json::from_value(json!({"updatedAt": "2026-11-24T12:00:00Z", "projects": [{"id": "p", "displayName": "P", "ledgerKey": "shared:p"}], "phaseLabels": {"p": {"build": "Craft"}}})).unwrap();
    raw.sessions = vec![session("a", "p", "2026-11-24T11:00:00Z", "idle")];
    raw.ledgers.insert("p".into(), vec![work("p-W1", "open"), work("p-W2", "in_progress")]);
    raw.transcripts.insert("a".into(), Vec::new());
    let recorded = World::new(raw.clone());
    let shown = Overview::recorded(raw).world(&[]);
    assert_eq!(*recorded.sessions, *shown.sessions);
    assert_eq!(recorded.work, shown.work);
    assert!(shown.work.values().all(|w| w.ledger_key == "shared:p" && w.project == "p" && w.steps == recorded.steps_of("p")));
    assert_eq!(recorded.names, shown.names);
    assert_eq!(recorded.transcripts, shown.transcripts);
    assert_eq!(recorded.projects.iter().map(|p| &p.key).collect::<Vec<_>>(), shown.projects.iter().map(|p| &p.key).collect::<Vec<_>>());
}

#[test]
fn rows_read_before_their_project_had_a_ledger_key_take_it_when_it_arrives() {
    let mut ov = Overview::default();
    ov.refresh(fetched("2026-11-24T12:00:00Z", Vec::new(), vec![("p", Ok(vec![work("p-W1", "open")]))]));
    assert!(ov.world(&[]).work.contains_key(&WorkKey::new("p", "p-W1")));
    let mut keyed = fetched("2026-11-24T12:01:00Z", Vec::new(), vec![]);
    keyed.recorded.projects[0].ledger_key = "shared:p".into();
    ov.refresh(keyed);
    let w = ov.world(&[]);
    assert!(w.work.contains_key(&WorkKey::new("shared:p", "p-W1")) && !w.work.contains_key(&WorkKey::new("p", "p-W1")));
}

#[test]
fn the_watcher_keeps_rows_only_for_projects_it_still_reads() {
    let mut known = super::live::Known::default();
    let read = |held: &[&str], ledgers: Vec<(&str, Result<Vec<Work>, String>)>| {
        let mut f = Fetched { held: held.iter().map(|x| x.to_string()).collect(), ..fetched("2026-11-24T12:00:00Z", Vec::new(), ledgers) };
        f.recorded.projects.push(serde_json::from_value(json!({"id": "opened"})).unwrap());
        f
    };
    known.learn(&read(&[], vec![("p", Ok(vec![work("p-W1", "open")])), ("old", Ok(vec![work("old-W1", "open")]))]));
    assert_eq!(known.rows_held().into_iter().collect::<Vec<_>>(), ["old", "p"]);
    known.read("opened", Instant::now(), &Ok(Ledger { rows: vec![work("o-W1", "open").into()], actors: HashMap::new(), asked: Vec::new(), actors_at: Instant::now(), steps: Default::default() }));
    known.learn(&read(&["p"], vec![]));
    assert_eq!(known.rows_held().into_iter().collect::<Vec<_>>(), ["opened", "p"], "a project no longer read lets its rows go; held and opened ones keep theirs");
    let mut archived = read(&["p"], vec![]);
    archived.recorded.projects.iter_mut().filter(|p| p.id == "opened").for_each(|p| p.archived = true);
    known.learn(&archived);
    assert_eq!(known.rows_held().into_iter().collect::<Vec<_>>(), ["p"], "an opened project archived since lets its rows go");
    known.read("opened", Instant::now(), &Ok(Ledger { rows: vec![work("o-W1", "open").into()], actors: HashMap::new(), asked: Vec::new(), actors_at: Instant::now(), steps: Default::default() }));
    let mut removed = read(&["p"], vec![]);
    removed.recorded.projects.retain(|p| p.id != "opened");
    known.learn(&removed);
    assert_eq!(known.rows_held().into_iter().collect::<Vec<_>>(), ["p"], "so does one no longer listed at all");
}

#[test]
fn a_read_that_finds_nothing_new_within_the_minute_asks_for_no_rebuild() {
    let sessions = || vec![session("a", "p", "2026-11-24T11:59:00Z", "idle")];
    let rows = || vec![("p", Ok(vec![work("w1", "open")]))];
    let mut ov = Overview::default();
    ov.refresh(fetched("2026-11-24T12:00:00Z", sessions(), rows()));
    ov.world(&[]);
    ov.refresh(fetched("2026-11-24T12:00:10Z", sessions(), rows()));
    assert!(!ov.stale(), "the same overview read again within the minute");
    let ledger = |state: &str| Ledger { rows: vec![work("w1", state).into()], actors: HashMap::new(), asked: Vec::new(), actors_at: Instant::now(), steps: Default::default() };
    ov.take_ledger("p", Instant::now(), Ok(ledger("open")));
    assert!(!ov.stale(), "the same ledger read again");

    let changes: Vec<(&str, Box<dyn Fn(&mut Fetched)>)> = vec![
        ("a new minute", Box::new(|f| f.recorded.updated_at = "2026-11-24T12:01:00Z".into())),
        ("a session's status", Box::new(|f| f.sessions = Arc::new(vec![session("a", "p", "2026-11-24T11:59:00Z", "busy")]))),
        ("a work item's state", Box::new(|f| f.ledgers.insert("p".into(), (Instant::now(), Ok(vec![Arc::new(work("w1", "done"))]))).map(drop).unwrap_or(()))),
        ("a failed ledger read", Box::new(|f| f.ledgers.insert("p".into(), (Instant::now(), Err("down".into()))).map(drop).unwrap_or(()))),
        ("a project's name", Box::new(|f| f.recorded.projects[0].display_name = "Renamed".into())),
        ("an actor", Box::new(|f| f.recorded.actors = HashMap::from([("x".to_string(), Actor { alias: Some("helper".into()), name: None, surface: None })]))),
        ("usage", Box::new(|f| f.recorded.usage = vec![serde_json::from_value(json!({"provider": "claude", "label": "5h", "percent": 40.0})).unwrap()])),
        ("a host", Box::new(|f| f.recorded.hosts = vec![serde_json::from_value(json!({"id": "h", "name": "mini", "state": "up"})).unwrap()])),
        ("a moved project", Box::new(|f| {
            f.moved = vec!["p".into()];
            f.ledgers.clear();
        })),
    ];
    for (i, (what, change)) in changes.iter().enumerate() {
        let mut ov = Overview::default();
        ov.refresh(fetched("2026-11-24T12:00:00Z", sessions(), rows()));
        ov.world(&[]);
        let mut next = fetched(&format!("2026-11-24T12:00:{:02}Z", 10 + i), sessions(), rows());
        change(&mut next);
        ov.refresh(next);
        assert!(ov.stale(), "{what} asks for a rebuild");
    }

    let mut ov = Overview::default();
    ov.refresh(fetched("2026-11-24T12:00:00Z", sessions(), rows()));
    ov.world(&[]);
    ov.take_ledger("p", Instant::now(), Ok(ledger("done")));
    assert!(ov.stale(), "a ledger read with a changed row asks for a rebuild");
    ov.world(&[]);
    ov.take_ledger("p", Instant::now(), Err("down".into()));
    assert!(ov.stale(), "a failed ledger read marks the rows stale");
    ov.world(&[]);
    assert!(ov.wants("old"));
    ov.world(&[]);
    ov.take_ledger("old", Instant::now(), Ok(Ledger { rows: vec![], actors: HashMap::new(), asked: Vec::new(), actors_at: Instant::now(), steps: Default::default() }));
    assert!(ov.stale(), "a project that was loading shows its rows");
}

fn read_overview(snapshot: Value, usage: Value, hosts: Value, activity: Value) -> anyhow::Result<Fetched> {
    let bodies = [snapshot, usage, hosts, activity].map(|v| v.to_string());
    let (client, _seen) = crate::mock::daemon(crate::mock::replies(&bodies.iter().map(|b| (200, b.as_str())).collect::<Vec<_>>()));
    super::live::fetch(&client, &super::live::Known::default(), None)
}

#[test]
fn a_fresh_daemon_with_no_projects_reads_as_an_empty_overview() {
    let snapshot = json!({"updatedAt": "2026-11-28T03:04:30Z", "hostEpoch": "e", "catalogSeq": 3, "sessions": [], "signin": [{"id": "notion", "profileId": null}], "tileOrder": {"order": [], "pinned": [], "revision": 0}});
    let usage = json!({"sets": [{"name": "default", "provider": "claude", "meters": []}]});
    let hosts = json!({"host": {"id": "h", "name": "forge", "state": "local"}, "hosts": []});
    let fetched = read_overview(snapshot, usage, hosts, json!({"projects": []})).unwrap();
    assert!(fetched.recorded.projects.is_empty());
    assert_eq!(fetched.recorded.hosts.len(), 1);
}

#[test]
fn a_snapshot_without_its_stamps_reads_with_empty_ones() {
    let hosts = json!({"host": {"id": "h", "name": "forge", "state": "local"}, "hosts": []});
    let fetched = read_overview(json!({"sessions": []}), json!({"sets": []}), hosts, json!({"projects": []})).unwrap();
    assert_eq!((fetched.recorded.updated_at.as_str(), fetched.recorded.host_epoch.as_str(), fetched.recorded.catalog_seq, fetched.recorded.tile_order.is_none()), ("", "", 0, true));
}

#[test]
fn every_list_the_overview_reads_may_arrive_as_null() {
    let snapshot = json!({"updatedAt": "2026-11-28T03:04:30Z", "projects": [{"id": "p", "displayName": "P", "coordinators": null, "checkouts": null, "mcp": null}], "sessions": null, "tileOrder": {"order": null, "pinned": null, "revision": 0}});
    let usage = json!({"sets": [{"name": "default", "meters": null}]});
    let hosts = json!({"host": {"id": "h", "name": "forge", "state": "local"}, "hosts": null});
    let fetched = read_overview(snapshot, usage, hosts, json!({"projects": null})).unwrap();
    let p = &fetched.recorded.projects[0];
    assert_eq!((p.id.as_str(), p.coordinators.len(), p.checkouts.len(), p.mcp.as_deref()), ("p", 0, 0, None));
    let tiles = fetched.recorded.tile_order.unwrap();
    assert!(tiles.order.is_empty() && tiles.pinned.is_empty());
    assert!(fetched.sessions.is_empty());
    assert!(!fetched.recorded.activity_missing, "an activity reply with no projects is still a reply");
}

#[test]
fn ledger_rows_with_a_null_timeline_read_as_empty() {
    let reply = json!({"work": [{"id": "w", "state": "open", "assignee": null, "timeline": null}], "phaseLabels": null, "nextCursor": null}).to_string();
    let (client, _seen) = crate::mock::daemon(crate::mock::replies(&[(200, &reply)]));
    let ledger = super::live::ledger(&client, "p", &super::live::Known::default()).unwrap();
    assert_eq!((ledger.rows[0].id.as_str(), ledger.rows[0].timeline.len(), ledger.rows[0].assignee.clone()), ("w", 0, None));
}

#[test]
fn an_item_read_back_after_a_review_shows_until_a_ledger_read_started_after_it_lands() {
    let ledger = |rows: Vec<Work>, at: Instant| Ok(Ledger { rows: rows.into_iter().map(Arc::new).collect(), actors: HashMap::new(), asked: Vec::new(), actors_at: at, steps: Default::default() });
    let state = |ov: &mut Overview| ov.world(&[]).work.get(&WorkKey::new("p", "W1")).map(|w| w.state.clone());
    let k = WorkKey::new("p", "W1");
    let t0 = Instant::now();
    let ms = |n| t0 + std::time::Duration::from_millis(n);
    let mut ov = Overview::default();
    ov.take_ledger("p", t0, ledger(vec![work("W1", "in_review"), work("W2", "open")], t0));
    assert_eq!(state(&mut ov).as_deref(), Some("in_review"));
    assert!(ov.take_item(&k, None, ms(2), work("W1", "done")));
    assert!(ov.stale(), "the read-back rebuilds what shows");
    assert_eq!(state(&mut ov).as_deref(), Some("done"), "the item shows its state at once");
    ov.take_ledger("p", ms(1), ledger(vec![work("W1", "in_review"), work("W2", "in_progress")], ms(1)));
    let w = ov.world(&[]);
    assert_eq!(w.work[&WorkKey::new("p", "W1")].state, "done", "a ledger read that started before the read-back doesn't bring the old state back");
    assert_eq!(w.work[&WorkKey::new("p", "W2")].state, "in_progress", "its other rows still land");
    ov.take_ledger("p", ms(3), ledger(vec![work("W1", "in_progress"), work("W2", "in_progress")], ms(3)));
    assert_eq!(state(&mut ov).as_deref(), Some("in_progress"), "a ledger read started after it wins");
    ov.take_ledger("p", ms(4), ledger(vec![work("W1", "in_review")], ms(4)));
    assert_eq!(state(&mut ov).as_deref(), Some("in_review"), "the read-back is spent once a later read lands");
    assert!(!ov.take_item(&WorkKey::new("p", "W9"), None, ms(5), work("W9", "done")), "an item no ledger holds isn't added");
    assert!(ov.take_item(&k, None, ms(0), work("W1", "done")), "a read-back older than the ledger read is known but ignored");
    assert_eq!(state(&mut ov).as_deref(), Some("in_review"));
}

#[test]
fn a_failed_ledger_read_or_an_older_item_read_does_not_undo_a_read_back() {
    let ledger = |rows: Vec<Work>, at: Instant| Ok(Ledger { rows: rows.into_iter().map(Arc::new).collect(), actors: HashMap::new(), asked: Vec::new(), actors_at: at, steps: Default::default() });
    let k = WorkKey::new("p", "W1");
    let state = |ov: &mut Overview| ov.world(&[]).work.get(&WorkKey::new("p", "W1")).map(|w| w.state.clone());
    let t0 = Instant::now();
    let ms = |n| t0 + std::time::Duration::from_millis(n);
    let mut ov = Overview::default();
    ov.take_ledger("p", t0, ledger(vec![work("W1", "in_review")], t0));
    ov.take_ledger("p", ms(5), Err("timed out".into()));
    assert!(ov.take_item(&k, None, ms(2), work("W1", "done")));
    assert_eq!(state(&mut ov).as_deref(), Some("done"), "a failed ledger read started later doesn't outrank the read-back");
    assert!(ov.take_item(&k, None, ms(1), work("W1", "in_review")));
    assert_eq!(state(&mut ov).as_deref(), Some("done"), "an item read started earlier that lands later is dropped");
    assert!(ov.take_item(&k, None, ms(3), work("W1", "in_progress")));
    assert_eq!(state(&mut ov).as_deref(), Some("in_progress"), "a newer item read lands");
    ov.touch();
    assert!(ov.stale());
}

#[test]
fn an_older_ledger_read_that_leaves_out_a_read_back_item_keeps_it() {
    let ledger = |rows: Vec<Work>, at: Instant| Ok(Ledger { rows: rows.into_iter().map(Arc::new).collect(), actors: HashMap::new(), asked: Vec::new(), actors_at: at, steps: Default::default() });
    let t0 = Instant::now();
    let ms = |n| t0 + std::time::Duration::from_millis(n);
    let mut ov = Overview::default();
    ov.take_ledger("p", t0, ledger(vec![work("W1", "in_review"), work("W2", "open")], t0));
    assert!(ov.take_item(&WorkKey::new("p", "W1"), None, ms(2), work("W1", "done")));
    ov.take_ledger("p", ms(1), ledger(vec![work("W2", "open")], ms(1)));
    assert_eq!(ov.world(&[]).work.get(&WorkKey::new("p", "W1")).map(|w| w.state.clone()).as_deref(), Some("done"), "a ledger read from before the read-back doesn't drop the item");
    ov.take_ledger("p", ms(3), ledger(vec![work("W2", "open")], ms(3)));
    assert!(!ov.world(&[]).work.contains_key(&WorkKey::new("p", "W1")), "a later ledger read that leaves it out does");
}

#[test]
fn a_read_back_follows_its_project_to_a_new_ledger_key() {
    let t0 = Instant::now();
    let ms = |n| t0 + std::time::Duration::from_millis(n);
    let mut ov = Overview::default();
    ov.refresh(stamped(fetched("2026-11-24T12:00:00Z", Vec::new(), vec![("p", Ok(vec![work("p-W1", "in_review")]))]), t0));
    assert!(ov.take_item(&WorkKey::new("p", "p-W1"), None, ms(2), work("p-W1", "done")));
    let mut keyed = stamped(fetched("2026-11-24T12:01:00Z", Vec::new(), vec![("p", Ok(vec![work("p-W1", "in_review")]))]), ms(1));
    keyed.recorded.projects[0].ledger_key = "shared:p".into();
    ov.refresh(keyed);
    let w = ov.world(&[]);
    assert!(!w.work.contains_key(&WorkKey::new("p", "p-W1")), "the old key is gone");
    assert_eq!(w.work.get(&WorkKey::new("shared:p", "p-W1")).map(|w| w.state.as_str()), Some("done"), "the new key carries the read-back over an older read");
    assert_eq!(w.work.values().filter(|x| x.id == "p-W1").count(), 1);
}

#[test]
fn a_read_back_asked_under_the_old_key_reaches_the_item_after_its_project_is_keyed() {
    let t0 = Instant::now();
    let ms = |n| t0 + std::time::Duration::from_millis(n);
    let mut ov = Overview::default();
    ov.refresh(stamped(fetched("2026-11-24T12:00:00Z", Vec::new(), vec![("p", Ok(vec![work("p-W1", "in_review")]))]), t0));
    let mut keyed = stamped(fetched("2026-11-24T12:01:00Z", Vec::new(), vec![("p", Ok(vec![work("p-W1", "in_review")]))]), ms(1));
    keyed.recorded.projects[0].ledger_key = "shared:p".into();
    ov.refresh(keyed);
    assert!(ov.take_item(&WorkKey::new("p", "p-W1"), None, ms(2), work("p-W1", "done")));
    let w = ov.world(&[]);
    assert_eq!(w.work.get(&WorkKey::new("shared:p", "p-W1")).map(|w| w.state.as_str()), Some("done"));
    assert_eq!(w.work.values().filter(|x| x.id == "p-W1").count(), 1);
}

#[test]
fn a_ledger_key_no_listed_project_has_asks_for_the_overview_at_most_once_a_minute() {
    let mut known = super::live::Known::default();
    assert_eq!(known.changed("shared:x", Instant::now()), Change::Nothing, "before the first overview every key is unknown, and that read is coming anyway");
    let started = Instant::now() - std::time::Duration::from_millis(10);
    let mut listed = stamped(fetched("2026-11-24T12:00:00Z", Vec::new(), Vec::new()), started);
    listed.recorded.projects = serde_json::from_value(json!([{"id": "p", "ledgerKey": "shared:old"}, {"id": "q"}])).unwrap();
    assert!(!known.learn(&listed));
    assert_eq!(known.changed("q", Instant::now()), Change::Nothing, "a project without a ledger key is listed by its id");
    let asked = Instant::now();
    assert_eq!(known.changed("shared:new", asked), Change::Overview, "the moved project's new key isn't listed yet");
    assert_eq!(known.changed("shared:another", Instant::now()), Change::Nothing, "a second unlisted key inside the minute waits");
    let again = known.next_retry().expect("the wait has a time");
    assert!(again >= asked + STRANGER_AGAIN - std::time::Duration::from_secs(1) && again <= Instant::now() + STRANGER_AGAIN, "the overview comes a minute after the last one it asked for");
    assert!(!known.strangers_due(Instant::now()) && known.strangers_due(again));
    listed.recorded.projects = serde_json::from_value(json!([{"id": "p2", "ledgerKey": "shared:new"}])).unwrap();
    assert!(!known.learn(&listed));
    assert!(known.next_retry().is_some(), "the key that waited isn't listed yet, so it gets one more overview");
    assert_eq!(known.changed("shared:new", Instant::now()), Change::Nothing, "once listed it is an ordinary ledger, not wanted here");
    assert_eq!(known.changed("shared:old", Instant::now()), Change::Nothing, "the overview it just took counts against the minute");
}

#[test]
fn a_key_a_removed_project_had_is_unlisted_again() {
    let mut known = super::live::Known::default();
    let mut listed = stamped(fetched("2026-11-24T12:00:00Z", Vec::new(), Vec::new()), Instant::now());
    listed.recorded.projects = serde_json::from_value(json!([{"id": "p", "ledgerKey": "shared:old"}])).unwrap();
    assert!(!known.learn(&listed));
    listed.recorded.projects = Vec::new();
    assert!(!known.learn(&listed));
    assert_eq!(known.changed("shared:old", Instant::now()), Change::Overview, "a key no project lists now asks, even if one listed it before");
}

#[test]
fn a_moved_project_s_old_key_and_a_failed_catch_up_stay_within_the_minute() {
    let mut known = super::live::Known::default();
    let mut listed = stamped(fetched("2026-11-24T12:00:00Z", Vec::new(), vec![("p", Ok(vec![work("p-W1", "open")]))]), Instant::now());
    listed.recorded.projects[0].ledger_key = "shared:old".into();
    assert!(!known.learn(&listed));
    listed.recorded.projects[0].ledger_key = "shared:new".into();
    assert!(!known.learn(&listed));
    assert_eq!(known.changed("shared:old", Instant::now()), Change::Overview, "the old key of a project still followed here isn't listed now");
    assert_eq!(known.changed("shared:gone", Instant::now()), Change::Nothing);
    let failed = known.next_retry().expect("a catch-up waits");
    known.unread(failed);
    assert!(known.next_retry().is_some_and(|at| at >= failed + STRANGER_AGAIN), "a failed catch-up waits another minute instead of retrying at once");
}

#[test]
fn a_key_the_overview_it_asked_for_doesnt_list_yet_is_tried_once_more() {
    let mut known = super::live::Known::default();
    let empty = stamped(fetched("2026-11-24T12:00:00Z", Vec::new(), Vec::new()), Instant::now());
    assert!(!known.learn(&empty));
    assert_eq!(known.changed("shared:new", Instant::now()), Change::Overview);
    known.unread(Instant::now());
    assert!(known.next_retry().is_some(), "an overview it asked for that failed is tried again in a minute");
    assert!(!known.learn(&empty));
    assert!(known.next_retry().is_some(), "an overview that doesn't list the key yet is followed by one more");
    assert!(!known.learn(&empty));
    assert!(known.next_retry().is_none(), "then it rests: a ledger kept elsewhere isn't chased");
}

#[test]
fn changes_heard_before_the_first_overview_are_kept_a_minute() {
    let mut known = super::live::Known::default();
    let old = Instant::now() - RETRY - std::time::Duration::from_secs(1);
    let mut f = keyed(old);
    assert_eq!(known.changed("shared:x", old), Change::Nothing);
    for i in 0..50 {
        assert_eq!(known.changed(&format!("shared:{i}"), Instant::now()), Change::Nothing);
    }
    f.ledgers.get_mut("p").unwrap().0 = old - std::time::Duration::from_millis(5);
    assert!(!known.learn(&f), "a change heard over a minute before the read began no longer counts against it");
}

#[test]
fn a_key_held_back_by_the_minute_is_followed_when_its_project_appears() {
    let mut known = super::live::Known::default();
    let mut f = stamped(fetched("2026-11-24T12:00:00Z", Vec::new(), Vec::new()), Instant::now());
    assert!(!known.learn(&f));
    assert_eq!(known.changed("shared:a", Instant::now()), Change::Overview);
    assert_eq!(known.changed("shared:b", Instant::now()), Change::Nothing, "held back by the minute");
    f.recorded.projects = serde_json::from_value(json!([{"id": "a", "ledgerKey": "shared:a"}])).unwrap();
    assert!(!known.learn(&f));
    let again = known.next_retry().expect("b isn't listed yet, so one more overview is due");
    assert!(known.strangers_due(again));
    f.recorded.projects = serde_json::from_value(json!([{"id": "a", "ledgerKey": "shared:a"}, {"id": "b", "ledgerKey": "shared:b"}])).unwrap();
    assert!(!known.learn(&f));
    assert!(known.next_retry().is_none(), "b is listed now");
    assert_eq!(known.changed("shared:b", Instant::now()), Change::Nothing);
}

#[test]
fn a_key_heard_again_gets_its_own_catch_up_and_an_opened_project_off_the_list_is_still_read() {
    let mut known = super::live::Known::default();
    let mut f = stamped(fetched("2026-11-24T12:00:00Z", Vec::new(), Vec::new()), Instant::now());
    assert!(!known.learn(&f));
    assert_eq!(known.changed("shared:a", Instant::now()), Change::Overview);
    assert!(!known.learn(&f));
    assert!(known.next_retry().is_some(), "not listed yet: one more");
    assert_eq!(known.changed("shared:a", Instant::now()), Change::Nothing, "heard again inside the minute");
    assert!(!known.learn(&f));
    assert!(known.next_retry().is_some(), "the newer change earns its own follow-up");
    assert!(!known.learn(&f));
    assert!(known.next_retry().is_none());

    assert!(known.open("gone"));
    assert_eq!(known.changed("gone", Instant::now()), Change::Read("gone".into()), "an opened project the overview no longer lists is still read directly");
    f.recorded.projects = serde_json::from_value(json!([{"id": "p", "ledgerKey": "shared:new"}])).unwrap();
    assert!(!known.learn(&f));
    assert!(known.open("p"));
    assert_eq!(known.changed("shared:new", Instant::now()), Change::Read("p".into()));
}

#[test]
fn many_unlisted_keys_while_the_overview_fails_stay_bounded_and_still_get_a_follow_up() {
    let mut known = super::live::Known::default();
    let mut f = stamped(fetched("2026-11-24T12:00:00Z", Vec::new(), Vec::new()), Instant::now());
    assert!(!known.learn(&f));
    for i in 0..STRANGERS_HELD * 4 {
        known.changed(&format!("shared:{i}"), Instant::now());
        known.unread(Instant::now());
    }
    assert!(known.next_retry().is_some());
    assert!(!known.learn(&f));
    assert!(known.next_retry().is_some(), "keys that didn't fit still earn one follow-up");
    assert!(!known.learn(&f));
    assert!(known.next_retry().is_none());

    f.recorded.projects = serde_json::from_value(json!([{"id": "p", "ledgerKey": "shared:old"}])).unwrap();
    assert!(!known.learn(&f));
    assert!(known.open("p"));
    f.recorded.projects = serde_json::from_value(json!([{"id": "p"}])).unwrap();
    assert!(!known.learn(&f));
    assert_eq!(known.changed("shared:old", Instant::now()), Change::Nothing, "inside the minute it waits");
    assert!(known.next_retry().is_some(), "a followed project now listed with no key doesn't claim its old key; the key waits for an overview instead");
}

#[test]
fn a_failed_overview_is_tried_again_soon_then_less_often_until_one_lands() {
    let mut known = super::live::Known::default();
    assert_eq!(known.overview_again(), None);
    let t0 = Instant::now();
    let gaps: Vec<u64> = (0..7)
        .map(|_| {
            known.unread(t0);
            known.overview_again().unwrap().duration_since(t0).as_secs()
        })
        .collect();
    assert_eq!(gaps, [1, 2, 4, 8, 16, 20, 20], "not the two-minute refresh, and never faster than it backs off");
    known.learn(&fetched("2026-11-24T12:00:00Z", Vec::new(), Vec::new()));
    assert_eq!(known.overview_again(), None, "a read that lands goes back to the usual refresh");
    known.unread(t0);
    assert_eq!(known.overview_again().map(|at| at.duration_since(t0).as_secs()), Some(1), "and the next failure starts over");
}

#[test]
fn an_overdue_retry_is_due_whatever_else_arrives() {
    let mut known = super::live::Known::default();
    let t0 = Instant::now();
    assert!(!known.overview_overdue(t0));
    known.unread(t0);
    assert!(!known.overview_overdue(t0), "not before its time");
    assert!(known.overview_overdue(t0 + std::time::Duration::from_secs(1)), "then due, checked after every request the worker takes, not only on a quiet timeout");
}

fn led(lead: Option<&str>, sessions: Vec<Session>, items: Vec<Work>) -> World {
    let mut f = fetched("2026-11-24T12:00:00Z", sessions, vec![("p", Ok(items))]);
    if let Some(id) = lead {
        f.recorded.projects[0].coordinators = serde_json::from_value(json!([{"name": "boss", "sessionId": id, "surface": "claude"}])).unwrap();
    }
    let mut ov = Overview::default();
    ov.refresh(f);
    ov.world(&[])
}

fn reviewing(id: &str, passed: bool) -> Work {
    let mut w = work(id, "in_review");
    w.assignee = Some("a".into());
    w.timeline.push(serde_json::from_value(json!({"at": "2026-11-24T11:30:00Z", "kind": "state", "state": "in_review"})).unwrap());
    if passed {
        w.review_pass = Some(json!({"by": "lead", "reason": "checked live", "at": "2026-11-24T11:40:00Z"}));
    }
    w
}

#[test]
fn work_in_review_is_the_leads_move_until_the_lead_passes_it_to_you() {
    let sessions = vec![session("lead", "p", "2026-11-24T11:59:00Z", "idle"), session("a", "p", "2026-11-24T11:59:00Z", "idle")];
    let w = led(Some("lead"), sessions.clone(), vec![reviewing("w1", false), reviewing("w2", true)]);
    let (held, passed) = (&w.work[&WorkKey::new("p", "w1")], &w.work[&WorkKey::new("p", "w2")]);
    assert_eq!(w.whose_move(held), "@boss");
    assert_eq!(super::phase::card_word(held, &w.whose_move(held)), "@boss's move");
    assert!(!w.is_waiting_on_you(held), "the lead or its reviewer signs it off");
    assert_eq!(w.whose_move(passed), "You");
    assert!(w.is_waiting_on_you(passed));
    let board = w.board("p");
    assert_eq!(board.lanes[0].iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["w2"], "the Board's Waiting on you agrees");
    assert_eq!(board.lanes[1].iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["w1"], "and the lead's review stays on the Board");
    let jumped = w.jump("w1", &[], &[], true);
    assert!(jumped.iter().any(|h| h.title == "w1" && h.status.contains("@boss's move")), "{:?}", jumped.iter().map(|h| &h.status).collect::<Vec<_>>());
    let alone = led(None, sessions, vec![reviewing("w1", false)]);
    assert_eq!(alone.whose_move(&alone.work[&WorkKey::new("p", "w1")]), "You", "with no lead it is yours");
    assert_eq!(w.counts("p"), super::board::Counts { in_review: 2, in_build: 0 });
}

#[test]
fn the_crew_folds_finished_workers_and_keeps_the_rest() {
    let crew = |id: &str, extra: Value| -> Session {
        let mut row = json!({"id": id, "name": id, "status": "idle", "lastActive": "2026-11-24T11:50:00Z", "project": {"id": "p", "name": "p"}, "startedBy": "lead", "display": {"kind": "idle", "label": "Idle"}});
        row.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        serde_json::from_value(row).unwrap()
    };
    let sessions = vec![
        session("lead", "p", "2026-11-24T11:59:00Z", "busy"),
        crew("running", json!({"status": "busy", "display": {"kind": "working", "label": "Working"}})),
        crew("waiting", json!({"turnState": {"state": "waiting_work", "reason": "CI"}})),
        crew("asking", json!({"turnState": {"state": "waiting_person"}})),
        crew("done-1", json!({"turnState": {"state": "done"}})),
        crew("done-2", json!({"turnState": {"state": "done"}})),
    ];
    let w = led(Some("lead"), sessions, Vec::new());
    let (active, done) = w.crew_fold("lead", &[]);
    let ids = |l: &[&Session]| {
        let mut v: Vec<String> = l.iter().map(|x| x.id.clone()).collect();
        v.sort();
        v
    };
    assert_eq!(ids(&active), ["asking", "running", "waiting"]);
    assert_eq!(ids(&done), ["done-1", "done-2"]);
}

#[test]
fn reviews_follow_the_lead_that_hears_this_host() {
    let sessions = vec![session("lead", "p", "2026-11-24T11:59:00Z", "idle"), session("a", "p", "2026-11-24T11:59:00Z", "idle")];
    let with = |coordinators: Value| {
        let mut f = fetched("2026-11-24T12:00:00Z", sessions.clone(), vec![("p", Ok(vec![reviewing("w1", false)]))]);
        f.recorded.projects[0].coordinators = serde_json::from_value(coordinators).unwrap();
        let mut ov = Overview::default();
        ov.refresh(f);
        let w = ov.world(&[]);
        w.reviewed_by_you(&w.work[&WorkKey::new("p", "w1")])
    };
    let here = json!({"id": "h1", "state": "local"});
    let there = json!({"id": "h2", "state": "online"});
    assert!(!with(json!([{"name": "boss", "sessionId": "lead", "host": there}, {"name": "boss", "sessionId": "lead", "host": here}])), "this host's own lead holds it");
    assert!(with(json!([{"name": "a", "sessionId": "x", "host": there}, {"name": "b", "sessionId": "y", "host": {"id": "h3", "state": "online"}}])), "no lead hears this host, so it is yours");
    assert!(with(json!([{"name": "boss", "surface": "claude"}])), "a lead that has not started yet holds nothing");
}

#[test]
fn a_lead_moving_between_hosts_still_holds_its_reviews() {
    let sessions = vec![session("lead", "p", "2026-11-24T11:59:00Z", "idle"), session("a", "p", "2026-11-24T11:59:00Z", "idle")];
    let mut f = fetched("2026-11-24T12:00:00Z", sessions, vec![("p", Ok(vec![reviewing("w1", false)]))]);
    f.recorded.projects[0].coordinators = serde_json::from_value(json!([
        {"name": "boss", "sessionId": "h1::conv", "host": {"id": "h1", "state": "online"}},
        {"name": "boss", "sessionId": "h2::conv", "host": {"id": "h2", "state": "online"}},
    ]))
    .unwrap();
    let mut ov = Overview::default();
    ov.refresh(f);
    let w = ov.world(&[]);
    assert!(!w.reviewed_by_you(&w.work[&WorkKey::new("p", "w1")]), "both rows are the same lead's conversation");
}
