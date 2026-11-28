use serde_json::{Value, json};

use super::*;

const NOW: &str = "2026-11-24T12:00:00Z";
const AT: &str = "2026-11-24T11:50:00Z";

fn session(id: &str, extra: Value) -> Value {
    let mut s = json!({"id": id, "name": id, "lastActive": AT, "project": {"id": "p", "name": "P"}, "display": {"kind": "idle"}});
    s.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s
}

fn said(headline: &str, state: &str, source: &str) -> Value {
    json!({"endTurn": {"headline": headline, "endedAt": AT}, "turnState": {"state": state, "source": source}})
}

fn needs(sessions: Vec<Value>) -> Vec<(String, NeedKind, String)> {
    let snapshot = json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P", "coordinators": [{"name": "lead", "sessionId": "lead"}]}], "sessions": sessions});
    let w = World::from_json(&snapshot.to_string()).unwrap();
    w.needs()
        .into_iter()
        .filter_map(|n| match n.target {
            Target::Session(id) => Some((id, n.kind, n.title)),
            _ => None,
        })
        .collect()
}

fn ids(sessions: Vec<Value>) -> Vec<String> {
    needs(sessions).into_iter().map(|n| n.0).collect()
}

#[test]
fn a_status_line_that_mentions_the_person_is_not_a_question() {
    let lines = [
        "Notifications checked: the new app posts them; nothing left waiting on you",
        "Merged and released; the fix is live",
        "Ready to publish once the tests pass",
        "Your call on the copy is noted; carrying on",
    ];
    for (state, source) in [("done", "judge"), ("waiting_work", "facts"), ("waiting_person", "judge")] {
        let rows = lines.iter().enumerate().map(|(i, l)| session(&format!("s{i}"), said(l, state, source))).collect();
        assert_eq!(ids(rows), Vec::<String>::new(), "{state} from {source}");
    }
}

#[test]
fn a_finished_ask_left_on_the_last_turn_is_not_a_question_once_answered() {
    let rows = vec![session("s", json!({"turnCompletion": {"headline": "Merged and released", "outcome": "needs_you", "at": AT}}))];
    assert_eq!(ids(rows), Vec::<String>::new());
}

#[test]
fn an_open_ask_is_a_question_whatever_its_headline_says() {
    let rows = vec![session("s", json!({"attention": {"kind": "ask", "reason": "Which branch should the release go on?"}, "endTurn": {"headline": "Merged and released", "endedAt": AT}}))];
    assert_eq!(needs(rows), [("s".to_string(), NeedKind::Question, "Which branch should the release go on?".to_string())]);
}

#[test]
fn a_tool_waiting_on_approval_wants_the_go_ahead() {
    let rows = vec![
        session("tool", json!({"attention": {"kind": "request", "reason": "Run git push"}, "waitingOn": {"kind": "approval", "id": "r1", "since": "2026-11-24T11:40:00Z"}})),
        session("question", json!({"attention": {"kind": "request", "reason": "Pick a colour"}, "waitingOn": {"kind": "question", "id": "r2"}})),
    ];
    let got: Vec<(String, NeedKind)> = needs(rows).into_iter().map(|n| (n.0, n.1)).collect();
    assert_eq!(got, [("question".to_string(), NeedKind::Question), ("tool".to_string(), NeedKind::Approval)]);
}

#[test]
fn a_stopped_session_says_it_stopped_rather_than_asking() {
    let rows = vec![session("s", json!({"attention": {"kind": "usageLimit", "reason": "Usage limit until 3pm"}})), session("r", json!({"attention": {"kind": "replacedRequest", "reason": "Moved"}}))];
    let got = needs(rows);
    assert_eq!(got, [("s".to_string(), NeedKind::Stopped, "Usage limit until 3pm".to_string())]);
    assert_eq!(NeedKind::Stopped.wanted(), "See why it stopped");
}

#[test]
fn a_turn_that_ended_waiting_on_the_person_is_a_question_about_what_it_waits_on() {
    let ended = |waits: &str, state: &str| json!({"endTurn": {"headline": "Draft is ready", "endedAt": AT, "waitingOn": waits, "turnId": "t1"}, "turnState": {"state": state, "source": "endTurn"}});
    let rows = vec![session("waits", ended("Pick the hero image", "waiting_person")), session("moved-on", ended("Pick the hero image", "done"))];
    assert_eq!(needs(rows), [("waits".to_string(), NeedKind::Question, "Pick the hero image".to_string())]);
}

#[test]
fn a_wait_the_lead_gave_up_on_reaches_the_person() {
    let rows = vec![session("s", json!({"turnState": {"state": "waiting_person", "source": "judge", "escalated": true, "reason": "Needs the API key"}}))];
    assert_eq!(needs(rows), [("s".to_string(), NeedKind::Question, "Needs the API key".to_string())]);
}

#[test]
fn a_wait_on_work_stays_with_the_lead_while_it_can_act() {
    let waits = json!({"endTurn": {"headline": "Built it", "endedAt": AT, "waitingOn": "The deploy", "turnId": "t1"}, "turnState": {"state": "waiting_work", "source": "endTurn"}});
    let free = vec![session("lead", json!({})), session("w", waits.clone())];
    assert_eq!(ids(free), Vec::<String>::new());
    let stuck = vec![session("lead", json!({"turnState": {"state": "waiting_person", "source": "judge"}})), session("w", waits.clone())];
    assert_eq!(ids(stuck), ["w"]);
    let gone = vec![session("lead", json!({"archived": true})), session("w", waits)];
    assert_eq!(ids(gone), ["w"]);
}

#[test]
fn a_workers_tool_request_goes_to_its_lead_but_its_ask_reaches_the_person() {
    let request = json!({"startedBy": "lead", "attention": {"kind": "request", "reason": "Run the migration"}, "waitingOn": {"kind": "approval", "id": "r1"}});
    assert_eq!(ids(vec![session("lead", json!({})), session("w", request.clone())]), Vec::<String>::new());
    assert_eq!(ids(vec![session("lead", json!({"attention": {"kind": "ask", "reason": "Ship it?"}})), session("w", request)]), ["w", "lead"]);
    let ask = json!({"startedBy": "lead", "attention": {"kind": "ask", "reason": "Which plan?"}});
    assert_eq!(ids(vec![session("lead", json!({})), session("w", ask)]), ["w"]);
}
