use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use serde_json::{Value, json};

use super::kept;
use super::live::{Fetched, Ledger, Overview};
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

fn fetched(kept: Value, ledgers: Vec<(&str, Result<Vec<Work>, String>)>) -> Fetched {
    let mut raw = kept.clone();
    let sessions: Vec<Session> = crate::reply::parse(raw["sessions"].take()).unwrap();
    let recorded: Recorded = crate::reply::parse(raw).unwrap();
    let ledgers = ledgers.into_iter().map(|(k, r)| (k.to_string(), (Instant::now(), r.map(|rows| rows.into_iter().map(Arc::new).collect())))).collect();
    Fetched { recorded, sessions: Arc::new(sessions), ledgers, held: Vec::new(), asked: Vec::new(), actors_at: Instant::now(), usage: None, moved: Vec::new(), kept }
}

fn work(id: &str, state: &str, actor: &str) -> Work {
    serde_json::from_value(json!({"id": id, "text": format!("Item {id}"), "state": state, "assignee": actor, "timeline": [{"at": "2026-11-30T11:00:00Z", "actor": actor, "kind": "created"}], "proof": [{"id": "p1", "title": "Signs in", "outcome": "pass"}], "brief": {"changed": "Sign-in stays", "see": "Settings", "checked": "Signed in"}})).unwrap()
}

fn ledger(rows: Vec<Work>, labels: Value) -> Result<Ledger, String> {
    let steps = super::phase::Steps::from_reply(&json!({ "phaseLabels": labels }));
    let actors = HashMap::from([("w1".to_string(), Actor { alias: Some("builder".into()), name: Some("Builder".into()), surface: Some("claude".into()) })]);
    Ok(Ledger { rows: rows.into_iter().map(Arc::new).collect(), actors, asked: Vec::new(), actors_at: Instant::now(), steps })
}

fn last_run() -> (Overview, Value) {
    let raw = listed("2026-11-30T12:00:00Z", "e1", 40, vec![session("a", "p", "busy", "2026-11-30T11:59:00Z"), session("b", "old", "idle", "2026-11-30T11:00:00Z")]);
    let mut ov = Overview::default();
    ov.refresh(fetched(raw.clone(), Vec::new()));
    ov.take_ledger("p", Instant::now(), ledger(vec![work("W1", "in_review", "w1"), work("W2", "open", "w1")], json!({"build": "Make"})));
    ov.take_ledger("old", Instant::now(), ledger(vec![work("W9", "open", "w1")], Value::Null));
    (ov, raw)
}

fn board(w: &World, project: &str) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = w.board(project).lanes.iter().flatten().map(|w| (w.id.clone(), w.state.clone())).collect();
    rows.sort();
    rows
}

#[test]
fn the_last_run_comes_back_as_it_was_shown() {
    let (mut ov, raw) = last_run();
    let before = ov.world(&[]);
    let bytes = ov.keep(DAEMON, raw).encode();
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
    let (ov, raw) = last_run();
    let bytes = ov.keep(DAEMON, raw).encode();
    assert!(kept::decode(&bytes, "http://127.0.0.1:9999").is_none(), "another daemon's state is not this one's");
    let mut other: Value = serde_json::from_slice(&bytes).unwrap();
    other["version"] = json!(99);
    assert!(kept::decode(&serde_json::to_vec(&other).unwrap(), DAEMON).is_none());
    assert!(kept::decode(b"{\"version\":1", DAEMON).is_none(), "a torn file is ignored");
    let empty = Overview::default().keep(DAEMON, json!({"updatedAt": "2026-11-30T12:00:00Z"})).encode();
    assert!(kept::decode(&empty, DAEMON).is_none(), "nothing kept means the first-run screen");
}

#[test]
fn the_first_live_read_replaces_everything_kept() {
    let (ov, raw) = last_run();
    let mut back = kept::decode(&ov.keep(DAEMON, raw).encode(), DAEMON).unwrap();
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
fn a_failed_first_read_drops_the_kept_rows_for_that_project() {
    let (ov, raw) = last_run();
    let mut back = kept::decode(&ov.keep(DAEMON, raw.clone()).encode(), DAEMON).unwrap();
    back.refresh(fetched(raw, vec![("p", Err("status code 500".into()))]));
    assert!(board(&back.world(&[]), "p").is_empty());
}

#[test]
fn the_session_list_takes_the_first_live_catalog_whatever_its_place() {
    let (ov, raw) = last_run();
    let mut back = kept::decode(&ov.keep(DAEMON, raw).encode(), DAEMON).unwrap();
    let older: Vec<Session> = crate::reply::parse(json!([session("a", "p", "idle", "2026-11-30T10:00:00Z")])).unwrap();
    assert!(back.take_sessions("2026-11-30T10:00:00Z", "e1", 2, older.clone()), "the live list wins over the kept one even with an older stamp");
    assert!(back.kept(), "projects and rows are still the kept ones until the overview lands");
    assert_eq!(back.kept_at(), crate::catalog::parse_time("2026-11-30T12:00:00Z"), "and they still say when they were read");
    assert!(!back.take_sessions("2026-11-30T09:00:00Z", "e1", 1, older), "after that, the usual order holds");
}

#[test]
fn the_file_is_written_whole() {
    let dir = std::env::temp_dir().join(format!("agenthail-kept-{}", std::process::id()));
    let path = kept::path(&dir);
    let (ov, raw) = last_run();
    kept::write(&path, &ov.keep(DAEMON, raw).encode()).unwrap();
    assert!(path.ends_with("Library/Application Support/Agenthail/last-seen.json"));
    assert!(!path.with_extension("json.part").exists());
    assert!(kept::load(&path, DAEMON).is_some_and(|o| o.kept()));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn rows_read_live_before_the_first_overview_stay() {
    let (ov, raw) = last_run();
    let mut back = kept::decode(&ov.keep(DAEMON, raw.clone()).encode(), DAEMON).unwrap();
    back.take_ledger("p", Instant::now(), ledger(vec![work("W1", "done", "w1"), work("W3", "open", "w1")], Value::Null));
    back.refresh(Fetched { held: vec!["p".into()], ..fetched(raw, Vec::new()) });
    let w = back.world(&[]);
    assert_eq!(board(&w, "p"), [("W1".to_string(), "done".to_string()), ("W3".to_string(), "open".to_string())], "a project the overview held keeps its live rows");
    assert!(board(&w, "old").is_empty());
    assert!(!back.missing_ledgers().contains("p"));
    assert!(back.missing_ledgers().contains("old"), "a dropped kept project is read again like any other");
}
