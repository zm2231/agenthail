use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use serde_json::{Value, json};

use super::kept;
use super::live::{Fetched, Ledger, Overview};
use super::wanted::Named;
use super::world::{Actor, Recorded};
use super::*;
use crate::catalog::Session;

const DAEMON: &str = "http://127.0.0.1:7412";

fn session(id: &str, project: &str, status: &str, seen: &str) -> Value {
    json!({"id": id, "name": id, "status": status, "lastActive": seen, "project": {"id": project, "name": project}})
}

fn listed(at: &str, epoch: &str, seq: u64, sessions: Vec<Value>) -> Value {
    json!({"updatedAt": at, "hostEpoch": epoch, "catalogSeq": seq, "projects": [{"id": "p", "displayName": "Pancake"}, {"id": "old", "displayName": "Old"}], "sessions": sessions})
}

fn fetched(mut raw: Value, ledgers: Vec<(&str, Result<Vec<Work>, String>)>) -> Fetched {
    let sessions: Vec<Session> = crate::reply::parse(raw["sessions"].take()).unwrap();
    let recorded: Recorded = crate::reply::parse(raw).unwrap();
    let ledgers = ledgers.into_iter().map(|(k, r)| (k.to_string(), (Instant::now(), r.map(|rows| rows.into_iter().map(Arc::new).collect())))).collect();
    Fetched { recorded, sessions: Arc::new(sessions), ledgers, held: Vec::new(), usage: None, moved: Vec::new() }
}

fn work(id: &str, state: &str, actor: &str) -> Work {
    serde_json::from_value(json!({"id": id, "text": format!("Item {id}"), "state": state, "assignee": actor, "timeline": [{"at": "2026-11-30T11:00:00Z", "actor": actor, "kind": "created"}], "proof": [{"id": "p1", "title": "Signs in", "outcome": "pass"}], "brief": {"changed": "Sign-in stays", "see": "Settings", "checked": "Signed in"}})).unwrap()
}

fn ledger(rows: Vec<Work>, labels: Value) -> Result<Ledger, String> {
    let steps = super::phase::Steps::from_reply(&json!({ "phaseLabels": labels }));
    Ok(Ledger { rows: rows.into_iter().map(Arc::new).collect(), steps })
}

fn builder() -> Named {
    let actors = HashMap::from([("w1".to_string(), Actor { alias: Some("builder".into()), name: Some("Builder".into()), surface: Some("claude".into()) })]);
    Named { actors, gone: Default::default(), asked: vec!["w1".into()], at: Instant::now() }
}

fn last_run() -> (Overview, Value) {
    let raw = listed("2026-11-30T12:00:00Z", "e1", 40, vec![session("a", "p", "busy", "2026-11-30T11:59:00Z"), session("b", "old", "idle", "2026-11-30T11:00:00Z")]);
    let mut ov = Overview::default();
    ov.refresh(fetched(raw.clone(), Vec::new()));
    ov.take_ledger("p", Instant::now(), ledger(vec![work("W1", "in_review", "w1"), work("W2", "open", "w1")], json!({"build": "Make"})));
    ov.take_ledger("old", Instant::now(), ledger(vec![work("W9", "open", "w1")], Value::Null));
    ov.take_names(builder());
    (ov, raw)
}

fn board(w: &World, project: &str) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = w.board(project).lanes.iter().flatten().map(|w| (w.id.clone(), w.state.clone())).collect();
    rows.sort();
    rows
}

#[test]
fn the_last_run_comes_back_as_it_was_shown() {
    let (mut ov, _) = last_run();
    let before = ov.world(&[]);
    let bytes = ov.keep(DAEMON, &[]).unwrap().encode();
    let mut back = kept::decode(&bytes, DAEMON).expect("the kept state reads back");
    assert!(back.kept());
    let after = back.world(&[]);
    assert_eq!(after.sessions, before.sessions, "every session row as it was");
    assert_eq!(board(&after, "p"), board(&before, "p"));
    assert_eq!(board(&after, "old"), board(&before, "old"));
    let (was, is) = (&before.work[&WorkKey::new("p", "W1")], &after.work[&WorkKey::new("p", "W1")]);
    assert_eq!((&is.proof, &is.brief, &is.timeline, &is.assignee), (&was.proof, &was.brief, &was.timeline, &was.assignee));
    assert_eq!(is.steps.name(1), "Make", "a project's own step names come back");
    assert_eq!(after.work[&WorkKey::new("old", "W9")].steps.name(1), "Build");
    assert_eq!(after.needs().len(), before.needs().len(), "Needs you shows the same rows");
    assert_eq!(after.projects.iter().map(|p| p.name.clone()).collect::<Vec<_>>(), before.projects.iter().map(|p| p.name.clone()).collect::<Vec<_>>());
    assert_eq!((after.names, after.records, after.steps), (before.names, before.records, before.steps), "names, projects and step labels as they were");
}

#[test]
fn kept_state_from_another_daemon_or_format_is_not_shown() {
    let (ov, _) = last_run();
    let bytes = ov.keep(DAEMON, &[]).unwrap().encode();
    assert!(kept::decode(&bytes, "http://127.0.0.1:9999").is_none(), "another daemon's state is not this one's");
    let mut other: Value = serde_json::from_slice(&bytes).unwrap();
    other["version"] = json!(99);
    assert!(kept::decode(&serde_json::to_vec(&other).unwrap(), DAEMON).is_none());
    assert!(kept::decode(b"{\"version\":1", DAEMON).is_none(), "a torn file is ignored");
    assert!(Overview::default().keep(DAEMON, &[]).is_none(), "nothing is kept before an overview lands");
}

#[test]
fn the_first_live_read_replaces_everything_kept() {
    let (ov, _) = last_run();
    let mut back = kept::decode(&ov.keep(DAEMON, &[]).unwrap().encode(), DAEMON).unwrap();
    let live = listed("2026-11-30T11:00:00Z", "e2", 3, vec![session("a", "p", "idle", "2026-11-30T10:59:00Z"), session("c", "p", "busy", "2026-11-30T10:58:00Z")]);
    back.refresh(fetched(live, vec![("p", Ok(vec![work("W1", "done", "w1")]))]));
    assert!(!back.kept() && back.kept_at().is_none());
    let w = back.world(&[]);
    let rows: Vec<(String, String)> = w.sessions.iter().map(|s| (s.id.clone(), s.status.clone())).collect();
    assert_eq!(rows, [("a".to_string(), "idle".to_string()), ("c".to_string(), "busy".to_string())], "a restarted daemon's older clock and catalog still replace what was kept");
    assert_eq!(board(&w, "p"), [("W1".to_string(), "done".to_string())], "kept rows the read no longer lists are gone");
    assert!(board(&w, "old").is_empty(), "a project the read didn't cover drops its kept rows rather than showing them as live");
    assert_eq!(w.work.get(&WorkKey::new("p", "W1")).map(|w| w.steps.name(1)), Some("Build"), "step names come from the read");
}

#[test]
fn an_older_read_that_lands_after_a_newer_failure_doesnt_keep_the_kept_rows() {
    let (ov, raw) = last_run();
    let mut back = kept::decode(&ov.keep(DAEMON, &[]).unwrap().encode(), DAEMON).unwrap();
    let mut older = fetched(raw, vec![("p", Ok(vec![work("W1", "done", "w1")]))]);
    back.take_ledger("p", Instant::now(), Err("status code 500".into()));
    older.ledgers.get_mut("p").unwrap().0 = Instant::now() - std::time::Duration::from_secs(5);
    back.refresh(older);
    assert!(board(&back.world(&[]), "p").is_empty(), "nothing kept shows once the marker is gone");
}

#[test]
fn a_failed_activity_read_doesnt_carry_kept_counts_into_live_projects() {
    let raw = json!({"updatedAt": "2026-11-30T12:00:00Z", "projects": [{"id": "p", "displayName": "Pancake", "sessionCount": 7, "lastActive": "2026-11-30T11:00:00Z"}], "sessions": [session("a", "p", "busy", "2026-11-30T11:59:00Z")]});
    let mut ov = Overview::default();
    ov.refresh(fetched(raw, Vec::new()));
    let mut back = kept::decode(&ov.keep(DAEMON, &[]).unwrap().encode(), DAEMON).unwrap();
    let mut live = fetched(json!({"updatedAt": "2026-11-30T12:05:00Z", "projects": [{"id": "p", "displayName": "Pancake"}], "sessions": []}), Vec::new());
    live.recorded.activity_missing = true;
    back.refresh(live);
    let w = back.world(&[]);
    assert_eq!(w.records.iter().map(|r| (r.session_count, r.last_active.as_str())).collect::<Vec<_>>(), [(0, "")]);
}

#[test]
fn a_failed_first_read_drops_the_kept_rows_for_that_project() {
    let (ov, raw) = last_run();
    let mut back = kept::decode(&ov.keep(DAEMON, &[]).unwrap().encode(), DAEMON).unwrap();
    back.refresh(fetched(raw, vec![("p", Err("status code 500".into()))]));
    assert!(board(&back.world(&[]), "p").is_empty());
}

#[test]
fn the_session_list_takes_the_first_live_catalog_whatever_its_place() {
    let (ov, _) = last_run();
    let mut back = kept::decode(&ov.keep(DAEMON, &[]).unwrap().encode(), DAEMON).unwrap();
    let older: Vec<Session> = crate::reply::parse(json!([session("a", "p", "idle", "2026-11-30T10:00:00Z")])).unwrap();
    assert!(back.take_sessions("2026-11-30T10:00:00Z", "e1", 2, older.clone()), "the live list wins over the kept one even with an older stamp");
    assert!(back.kept(), "projects and rows are still the kept ones until the overview lands");
    assert_eq!(back.kept_at(), crate::catalog::parse_time("2026-11-30T12:00:00Z"), "and they still say when their overview was read");
    assert!(!back.take_sessions("2026-11-30T09:00:00Z", "e1", 1, older), "after that, the usual order holds");
}

#[test]
fn a_kept_row_keeps_only_its_latest_timeline() {
    let mut ov = Overview::default();
    let mut long = work("W1", "in_review", "w1");
    long.timeline = (0..30).map(|i| serde_json::from_value(json!({"at": format!("2026-11-30T11:{i:02}:00Z"), "actor": "w1", "kind": "log", "text": format!("step {i}")})).unwrap()).collect();
    ov.take_ledger("p", Instant::now(), ledger(vec![long], Value::Null));
    ov.refresh(fetched(listed("2026-11-30T12:00:00Z", "e1", 1, vec![session("a", "p", "busy", "2026-11-30T11:59:00Z")]), Vec::new()));
    let mut back = kept::decode(&ov.keep(DAEMON, &[]).unwrap().encode(), DAEMON).unwrap();
    let w = back.world(&[]);
    let texts: Vec<String> = w.work[&WorkKey::new("p", "W1")].timeline.iter().filter_map(|t| t.text.clone()).collect();
    assert_eq!(texts.len(), 12);
    assert_eq!((texts.first().map(String::as_str), texts.last().map(String::as_str)), (Some("step 18"), Some("step 29")));
}

#[test]
fn the_file_is_written_whole() {
    let dir = std::env::temp_dir().join(format!("agenthail-kept-{}", std::process::id()));
    let path = kept::path(&dir);
    let (ov, _) = last_run();
    kept::write(&path, &ov.keep(DAEMON, &[]).unwrap().encode()).unwrap();
    assert!(path.ends_with("Library/Application Support/Agenthail/last-seen.json"));
    assert!(!path.with_extension("json.part").exists());
    assert!(kept::load(&path, DAEMON).is_some_and(|o| o.kept()));
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600, "only this user can read it");
    kept::write(&path, &vec![b' '; kept::MOST + 1]).unwrap();
    assert!(!path.exists(), "a state too big to keep isn't kept, and the older one goes with it");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn rows_read_live_before_the_first_overview_stay() {
    let (ov, raw) = last_run();
    let mut back = kept::decode(&ov.keep(DAEMON, &[]).unwrap().encode(), DAEMON).unwrap();
    back.take_ledger("p", Instant::now(), ledger(vec![work("W1", "done", "w1"), work("W3", "open", "w1")], Value::Null));
    back.refresh(Fetched { held: vec!["p".into()], ..fetched(raw, Vec::new()) });
    let w = back.world(&[]);
    assert_eq!(board(&w, "p"), [("W1".to_string(), "done".to_string()), ("W3".to_string(), "open".to_string())], "a project the overview held keeps its live rows");
    assert!(board(&w, "old").is_empty());
    assert!(!back.missing_ledgers().contains("p"));
    assert!(back.missing_ledgers().contains("old"), "a dropped kept project is read again like any other");
}

#[test]
fn only_what_the_app_reads_is_kept() {
    let mut raw = listed("2026-11-30T12:00:00Z", "e1", 1, vec![session("a", "p", "busy", "2026-11-30T11:59:00Z")]);
    raw["sessions"][0]["environment"] = json!({"TOKEN": "s3cret"});
    raw["sessions"][0]["checkout"] = json!({"path": "/work", "branch": "main", "id": "checkout-s3cret"});
    raw["projects"][0]["secretPath"] = json!("/private");
    let mut ov = Overview::default();
    ov.refresh(fetched(raw, Vec::new()));
    let bytes = ov.keep(DAEMON, &[]).unwrap().encode();
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert!(!text.contains("s3cret") && !text.contains("/private"), "{text}");
    let back = kept::decode(&bytes, DAEMON).unwrap();
    let a = &back.sessions()[0];
    assert_eq!((a.id.as_str(), a.status.as_str(), a.checkout.branch.as_deref()), ("a", "busy", Some("main")));
}

#[test]
fn a_session_comes_back_exactly_as_it_was_read() {
    let read: Session = crate::reply::parse(serde_json::from_str(include_str!("../../tests/kept_session.json")).unwrap()).unwrap();
    let back: Session = crate::reply::parse(serde_json::to_value(&read).unwrap()).unwrap();
    assert_eq!(back, read);
    assert!(read.capabilities.reaches_as_note && read.attention.is_some() && !read.prs.is_empty() && read.plan.is_some() && read.worktree.is_some());
}

#[test]
fn the_newest_session_list_is_what_is_kept() {
    let (mut ov, _) = last_run();
    let newer: Vec<Session> = crate::reply::parse(json!([session("c", "p", "busy", "2026-11-30T12:01:00Z")])).unwrap();
    assert!(ov.take_sessions("2026-11-30T12:01:30Z", "e1", 41, newer));
    let back = kept::decode(&ov.keep(DAEMON, &[]).unwrap().encode(), DAEMON).unwrap();
    assert_eq!(back.sessions().iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["c"], "a catalog that landed after the overview is what the next launch shows");
}

#[test]
fn a_state_too_big_to_keep_whole_keeps_what_needs_you_first() {
    let mut ov = Overview::default();
    ov.refresh(fetched(listed("2026-11-30T12:00:00Z", "e1", 1, vec![session("a", "p", "busy", "2026-11-30T11:59:00Z")]), Vec::new()));
    let mut long = work("W1", "in_review", "w1");
    long.description = "x".repeat(kept::MOST);
    ov.take_ledger("p", Instant::now(), ledger(vec![long, work("W2", "done", "w1")], Value::Null));
    let bytes = ov.keep(DAEMON, &[]).unwrap().encode();
    assert!(bytes.len() <= kept::MOST);
    let mut back = kept::decode(&bytes, DAEMON).unwrap();
    let w = back.world(&[]);
    assert_eq!(w.work.values().map(|w| (w.id.as_str(), w.state.as_str())).collect::<Vec<_>>(), [("W1", "in_review")], "open rows stay, finished ones go");
    assert!(w.work[&WorkKey::new("p", "W1")].description.is_empty());
    assert_eq!(w.sessions.len(), 1);
}

#[test]
fn a_kept_name_stays_until_a_lookup_says_the_chat_is_gone() {
    let (ov, raw) = last_run();
    let mut back = kept::decode(&ov.keep(DAEMON, &[]).unwrap().encode(), DAEMON).unwrap();
    assert_eq!(back.world(&[]).names.get("w1").map(String::as_str), Some("@builder"));
    back.refresh(fetched(raw, vec![("p", Ok(vec![work("W1", "in_review", "w1")]))]));
    let w = back.world(&[]);
    assert_eq!(w.name_of("w1"), "@builder", "the live read says nothing about it");
    assert_eq!(back.wanted().take(), ["w1"], "showing it checks it");
    back.take_names(Named { actors: HashMap::new(), gone: Default::default(), asked: vec!["w1".into()], at: Instant::now() });
    assert_eq!(back.world(&[]).name_of("w1"), "@builder", "a lookup that failed says nothing either");
    back.take_names(Named { actors: HashMap::new(), gone: ["w1".to_string()].into(), asked: vec!["w1".into()], at: Instant::now() });
    assert_ne!(back.world(&[]).name_of("w1"), "@builder");
}

#[test]
fn the_age_shown_is_the_last_overview_not_a_later_session_list() {
    let (mut ov, _) = last_run();
    let later: Vec<Session> = crate::reply::parse(json!([session("a", "p", "busy", "2026-11-30T14:59:00Z")])).unwrap();
    assert!(ov.take_sessions("2026-11-30T15:00:00Z", "e1", 90, later));
    ov.take_ledger("old", Instant::now(), Err("timed out".into()));
    let mut back = kept::decode(&ov.keep(DAEMON, &[]).unwrap().encode(), DAEMON).unwrap();
    assert_eq!(back.kept_at(), crate::catalog::parse_time("2026-11-30T12:00:00Z"), "projects and rows are as old as the overview that read them");
    assert!(board(&back.world(&[]), "old").is_empty(), "rows whose last read failed aren't kept as if current");
    assert!(!board(&back.world(&[]), "p").is_empty());
}

#[test]
fn an_overview_from_before_a_daemon_restart_doesnt_end_the_kept_state() {
    let (ov, _) = last_run();
    let mut back = kept::decode(&ov.keep(DAEMON, &[]).unwrap().encode(), DAEMON).unwrap();
    let restarted: Vec<Session> = crate::reply::parse(json!([session("a", "p", "idle", "2026-11-30T12:09:00Z")])).unwrap();
    assert!(back.take_sessions("2026-11-30T12:10:00Z", "e2", 1, restarted));
    back.refresh(fetched(listed("2026-11-30T12:05:00Z", "e1", 50, vec![session("a", "p", "busy", "2026-11-30T12:04:00Z")]), vec![("p", Ok(vec![work("W1", "open", "w1")]))]));
    assert!(back.kept(), "an overview read before the restart is not the live state yet");
    assert!(back.keep(DAEMON, &[]).is_none(), "and nothing is saved from it");
    back.refresh(fetched(listed("2026-11-30T12:11:00Z", "e2", 2, vec![session("a", "p", "idle", "2026-11-30T12:09:00Z")]), vec![("p", Ok(vec![work("W1", "done", "w1")]))]));
    assert!(!back.kept());
    assert_eq!(board(&back.world(&[]), "p"), [("W1".to_string(), "done".to_string())]);
}

#[test]
fn names_read_live_before_the_first_overview_stay() {
    let (ov, raw) = last_run();
    let mut back = kept::decode(&ov.keep(DAEMON, &[]).unwrap().encode(), DAEMON).unwrap();
    back.take_ledger("p", Instant::now(), ledger(vec![work("W1", "done", "w1")], Value::Null));
    back.refresh(Fetched { held: vec!["p".into()], ..fetched(raw, Vec::new()) });
    assert_eq!(back.world(&[]).names.get("w1").map(String::as_str), Some("@builder"));
}

#[test]
fn a_question_keeps_only_what_the_app_reads_of_it() {
    let mut raw = listed("2026-11-30T12:00:00Z", "e1", 1, vec![session("a", "p", "busy", "2026-11-30T11:59:00Z")]);
    raw["sessions"][0]["ask"] = json!({"id": "a1", "routedTo": "person", "askedAt": "2026-11-30T11:58:00Z", "title": "Which s3cret branch?", "origin": "agenthail_ask"});
    raw["sessions"][0]["waitingOn"] = json!({"kind": "approval", "since": "2026-11-30T11:58:00Z", "command": "rm -rf s3cret"});
    raw["sessions"][0]["subagent"] = json!({"parentId": "lead", "prompt": "s3cret plan"});
    let mut ov = Overview::default();
    ov.refresh(fetched(raw, Vec::new()));
    let text = String::from_utf8(ov.keep(DAEMON, &[]).unwrap().encode()).unwrap();
    assert!(!text.contains("s3cret"), "{text}");
    let back = kept::decode(text.as_bytes(), DAEMON).unwrap();
    let a = &back.sessions()[0];
    assert_eq!((a.ask.as_ref().map(|q| q["routedTo"].clone()), a.waiting_on.as_ref().map(|w| w["kind"].clone())), (Some(json!("person")), Some(json!("approval"))));
    assert_eq!(crate::subagents::identity(a).map(|i| i.parent_id), Some("lead".to_string()));
}

#[test]
fn rows_from_before_a_daemon_restart_go_when_the_next_overview_cant_read_them() {
    let (ov, _) = last_run();
    let mut back = kept::decode(&ov.keep(DAEMON, &[]).unwrap().encode(), DAEMON).unwrap();
    let restarted: Vec<Session> = crate::reply::parse(json!([session("a", "p", "idle", "2026-11-30T12:09:00Z")])).unwrap();
    assert!(back.take_sessions("2026-11-30T12:10:00Z", "e2", 1, restarted));
    back.refresh(fetched(listed("2026-11-30T12:05:00Z", "e1", 50, vec![session("a", "p", "busy", "2026-11-30T12:04:00Z")]), vec![("p", Ok(vec![work("W1", "open", "w1")]))]));
    assert!(back.kept());
    back.refresh(fetched(listed("2026-11-30T12:11:00Z", "e2", 2, vec![session("a", "p", "idle", "2026-11-30T12:09:00Z")]), vec![("p", Err("timed out".into()))]));
    assert!(!back.kept());
    assert!(board(&back.world(&[]), "p").is_empty(), "rows read before the restart aren't shown as live");
}

#[test]
fn rows_read_alone_before_a_daemon_restart_go_too() {
    let (ov, _) = last_run();
    let mut back = kept::decode(&ov.keep(DAEMON, &[]).unwrap().encode(), DAEMON).unwrap();
    back.take_ledger("p", Instant::now(), ledger(vec![work("W1", "open", "w1")], Value::Null));
    let restarted: Vec<Session> = crate::reply::parse(json!([session("a", "p", "idle", "2026-11-30T12:09:00Z")])).unwrap();
    assert!(back.take_sessions("2026-11-30T12:10:00Z", "e2", 1, restarted));
    back.refresh(fetched(listed("2026-11-30T12:11:00Z", "e2", 2, vec![session("a", "p", "idle", "2026-11-30T12:09:00Z")]), vec![("p", Err("timed out".into()))]));
    assert!(!back.kept());
    assert!(board(&back.world(&[]), "p").is_empty(), "a read from before the restart isn't shown as live once the saved state ends");
}

#[test]
fn a_restart_seen_first_by_the_overview_drops_what_was_read_alone_before_it() {
    let (ov, _) = last_run();
    let mut back = kept::decode(&ov.keep(DAEMON, &[]).unwrap().encode(), DAEMON).unwrap();
    back.take_ledger("p", Instant::now(), ledger(vec![work("W1", "open", "w1")], Value::Null));
    back.refresh(fetched(listed("2026-11-30T12:11:00Z", "e2", 2, vec![session("a", "p", "idle", "2026-11-30T12:09:00Z")]), vec![("p", Err("timed out".into()))]));
    assert!(!back.kept());
    assert!(board(&back.world(&[]), "p").is_empty(), "rows read before the restart aren't shown as live");
}

#[test]
fn a_restart_while_live_marks_the_old_overview_as_updating_until_the_new_one_lands() {
    let (mut ov, _) = last_run();
    assert!(!ov.kept());
    let restarted: Vec<Session> = crate::reply::parse(json!([session("a", "p", "idle", "2026-11-30T12:09:00Z")])).unwrap();
    assert!(ov.take_sessions("2026-11-30T12:10:00Z", "e2", 1, restarted));
    assert!(ov.kept(), "projects and rows from before the restart are marked as updating");
    assert_eq!(ov.kept_at(), crate::catalog::parse_time("2026-11-30T12:00:00Z"), "and dated by the overview that read them");
    assert!(ov.keep(DAEMON, &[]).is_none(), "nothing is saved in between");
    ov.refresh(fetched(listed("2026-11-30T12:11:00Z", "e2", 2, vec![session("a", "p", "idle", "2026-11-30T12:09:00Z")]), vec![("p", Err("timed out".into()))]));
    assert!(!ov.kept());
    assert!(board(&ov.world(&[]), "p").is_empty() && board(&ov.world(&[]), "old").is_empty(), "rows the new run didn't read go");
    assert!(ov.keep(DAEMON, &[]).is_some());
}

#[test]
fn a_restart_seen_first_by_a_live_overview_is_marked_too() {
    let (mut ov, _) = last_run();
    ov.world(&[]);
    ov.refresh(fetched(listed("2026-11-30T12:11:00Z", "e2", 2, vec![session("c", "p", "idle", "2026-11-30T12:09:00Z")]), vec![("p", Ok(vec![work("W1", "done", "w1")]))]));
    assert!(ov.kept() && ov.stale(), "sessions from the old run next to the new run's projects are marked as updating and redrawn");
    assert!(ov.keep(DAEMON, &[]).is_none(), "and not saved");
    let restarted: Vec<Session> = crate::reply::parse(json!([session("c", "p", "idle", "2026-11-30T12:09:00Z")])).unwrap();
    assert!(ov.take_sessions("2026-11-30T12:12:00Z", "e2", 3, restarted));
    assert!(ov.kept(), "the new run's session list alone doesn't end it");
    ov.refresh(fetched(listed("2026-11-30T12:13:00Z", "e2", 3, vec![session("c", "p", "idle", "2026-11-30T12:09:00Z")]), vec![("p", Err("timed out".into()))]));
    assert!(!ov.kept());
    assert!(board(&ov.world(&[]), "p").is_empty(), "rows the new run hasn't confirmed go");
}

#[test]
fn a_restart_while_live_redraws_at_once() {
    let (mut ov, _) = last_run();
    ov.world(&[]);
    assert!(!ov.stale());
    let same: Vec<Session> = ov.sessions().to_vec();
    assert!(ov.take_sessions("2026-11-30T12:00:30Z", "e2", 1, same));
    assert!(ov.kept() && ov.stale(), "the updating bar shows even when the list didn't change");
}

fn said(at: &str, text: &str) -> crate::Item {
    serde_json::from_value(json!({"id": format!("m{at}"), "kind": "message", "role": "user", "text": text, "timestamp": at})).unwrap()
}

fn hands_on(w: &World) -> Vec<String> {
    let mut ids: Vec<String> = w.hands_on(&[]).iter().map(|s| s.id.clone()).collect();
    ids.sort();
    ids
}

#[test]
fn hands_on_comes_back_from_when_the_person_last_spoke() {
    let raw = listed("2026-11-30T12:00:00Z", "e1", 40, vec![session("a", "p", "idle", "2026-11-30T11:59:00Z"), session("b", "p", "idle", "2026-11-30T11:58:00Z"), session("c", "p", "idle", "2026-11-30T11:57:00Z"), session("d", "p", "idle", "2026-11-30T11:56:00Z")]);
    let mut ov = Overview::default();
    ov.refresh(fetched(raw.clone(), Vec::new()));
    for (id, at, _) in ov.due_tails(&["a".to_string()].into()) {
        let items = if id == "b" { vec![said("2026-11-30T11:40:00Z", "tulip opening")] } else { vec![said("2026-11-30T11:30:00Z", "start"), said("2026-11-30T11:52:00Z", "tulip tail")] };
        ov.take_tail(&id, at, Ok(super::tails::Tail { items: items.into(), prompted_before: false, seq: 0 }), None);
    }
    let pane = [said("2026-11-30T11:30:00Z", "start"), said("2026-11-30T11:55:00Z", "tulip pane")];
    let shown = hands_on(&ov.world(&[("a", &pane, None)]));
    assert_eq!(shown, ["a", "c", "d"]);

    let bytes = ov.keep(DAEMON, &[("a", &pane, None)]).unwrap().encode();
    assert!(!String::from_utf8_lossy(&bytes).contains("tulip"), "only when the person spoke is kept, not what they said");
    let mut back = kept::decode(&bytes, DAEMON).unwrap();
    assert_eq!(hands_on(&back.world(&[])), shown, "the first frame lists the hands-on sessions the last run showed");

    let due: HashMap<String, String> = back.due_tails(&Default::default()).into_iter().map(|(id, at, _)| (id, at)).collect();
    back.take_tail("a", due["a"].clone(), Ok(super::tails::Tail { items: vec![said("2026-11-30T11:40:00Z", "tulip opening")].into(), prompted_before: false, seq: 0 }), None);
    back.take_tail("c", due["c"].clone(), Err("timed out".to_string()), None);
    assert_eq!(hands_on(&back.world(&[])), ["c", "d"], "a live transcript replaces a kept time while the rest wait for theirs");
    let opening = [said("2026-11-30T11:30:00Z", "start")];
    assert_eq!(hands_on(&back.world(&[("d", &opening, None)])), ["c", "d"], "a pane still replaying keeps the kept time");
    back.transcript_read("d");
    assert!(back.stale(), "a pane read to the end redraws");
    assert_eq!(hands_on(&back.world(&[("d", &opening, None)])), ["c"], "and replaces the kept time");

    back.refresh(fetched(raw, Vec::new()));
    assert!(!back.kept());
    assert!(back.stale(), "settling redraws even when the read matches what was kept");
    assert!(hands_on(&back.world(&[])).is_empty(), "no kept time is shown once the window is live, even before its transcript is read");
    let saved: Value = serde_json::from_slice(&back.keep(DAEMON, &[]).unwrap().encode()).unwrap();
    assert_eq!(saved["said"], json!({}), "a kept time is never saved again");
    back.take_tail("d", due["d"].clone(), Ok(super::tails::Tail { items: vec![said("2026-11-30T11:30:00Z", "start"), said("2026-11-30T11:52:00Z", "tulip tail")].into(), prompted_before: false, seq: 0 }), None);
    assert_eq!(hands_on(&back.world(&[])), ["d"], "a read in flight at settle brings it back as live");
}
