use serde_json::{Value, json};

use super::*;
use crate::decisions::{Decision, Inbox, LeadHandled, Part, Unread};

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

fn world(sessions: Vec<Value>) -> World {
    let snapshot = json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P", "coordinators": [{"name": "lead", "sessionId": "lead"}]}], "sessions": sessions});
    World::from_json(&snapshot.to_string()).unwrap()
}

fn sessions_of(needs: Vec<Need>) -> Vec<(String, NeedKind, String)> {
    needs
        .into_iter()
        .filter_map(|n| match n.target {
            Target::Session(id) => Some((id, n.kind, n.title)),
            _ => None,
        })
        .collect()
}

fn needs(sessions: Vec<Value>) -> Vec<(String, NeedKind, String)> {
    sessions_of(world(sessions).needs())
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
fn a_turn_that_ended_waiting_on_the_person_is_a_wait_on_what_it_waits_on() {
    let ended = |waits: &str, state: &str| json!({"endTurn": {"headline": "Draft is ready", "endedAt": AT, "waitingOn": waits, "turnId": "t1"}, "turnState": {"state": state, "source": "endTurn"}});
    let rows = vec![session("waits", ended("Pick the hero image", "waiting_person")), session("moved-on", ended("Pick the hero image", "done"))];
    assert_eq!(needs(rows), [("waits".to_string(), NeedKind::Waiting, "Pick the hero image".to_string())]);
}

#[test]
fn a_need_titled_by_its_headline_reads_as_one_line_and_keeps_a_table() {
    let ended = |headline: &str| json!({"attention": {"kind": "ask", "reason": ""}, "endTurn": {"headline": headline, "endedAt": AT}});
    let rows = vec![session("a", ended("Pick one:\n\n```\nx\n```\nThen go")), session("b", ended("| a | b |\n|---|---|")), session("c", ended("```sh"))];
    let mut got = needs(rows);
    got.sort();
    assert_eq!(got, [("a".to_string(), NeedKind::Question, "Pick one: Then go".to_string()), ("b".to_string(), NeedKind::Question, "| a | b | |---|---|".to_string()), ("c".to_string(), NeedKind::Question, "```sh".to_string())]);
}

#[test]
fn a_blank_newer_headline_gives_way_to_the_older_one() {
    let rows = vec![session("s", json!({"attention": {"kind": "ask", "reason": ""}, "turnCompletion": {"headline": "Pick one", "outcome": "needs_you", "at": "2026-11-24T11:00:00Z"}, "endTurn": {"headline": " \n ", "endedAt": AT}}))];
    assert_eq!(needs(rows), [("s".to_string(), NeedKind::Question, "Pick one".to_string())]);
}

#[test]
fn a_blank_reason_gives_way_to_the_headline() {
    let rows = vec![session("s", json!({"attention": {"kind": "ask", "reason": " \n "}, "endTurn": {"headline": "Pick one", "endedAt": AT}}))];
    assert_eq!(needs(rows), [("s".to_string(), NeedKind::Question, "Pick one".to_string())]);
}

#[test]
fn a_wait_the_lead_gave_up_on_reaches_the_person() {
    let rows = vec![session("s", json!({"turnState": {"state": "waiting_person", "source": "judge", "escalated": true, "reason": "Needs the API key"}}))];
    assert_eq!(needs(rows), [("s".to_string(), NeedKind::Waiting, "Needs the API key".to_string())]);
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

#[test]
fn a_turn_that_just_finished_is_not_a_need() {
    let rows = vec![session("s", json!({"turnCompletion": {"headline": "Wrote the migration", "outcome": "finished", "at": "2026-11-24T11:59:30Z"}}))];
    assert_eq!(ids(rows), Vec::<String>::new());
}

fn decision(group: &str, session: &str, kind: &str, reason: &str) -> Decision {
    Decision { group: group.into(), key: format!("{kind}:{session}"), session_id: session.into(), project_id: "p".into(), kind: kind.into(), reason: reason.into(), since: AT.into(), ..Default::default() }
}

#[test]
fn an_inbox_decision_with_a_blank_reason_is_titled_by_the_headline_in_one_line() {
    let inbox = Inbox { decisions: vec![decision("waiting", "s", "ask", " \n ")], read: vec![String::new()], decided: vec![String::new()], ..Default::default() };
    let w = world(vec![session("s", json!({"endTurn": {"headline": "Pick\n\none", "endedAt": AT}}))]);
    assert_eq!(w.needs_with(Some(&inbox)).into_iter().map(|n| n.title).collect::<Vec<_>>(), ["Pick one"]);
}

#[test]
fn with_the_inbox_read_needs_are_what_the_inbox_lists() {
    let mut approval = decision("holding", "tool", "request", "Run git push");
    approval.requests = vec![serde_json::from_value(json!({"id": "r1", "kind": "approval"})).unwrap()];
    let inbox = Inbox {
        decisions: vec![
            approval,
            decision("waiting", "asker", "ask", "Which plan?"),
            decision("stopped", "limited", "usageLimit", "Usage limit until 3pm"),
            decision("waiting", "elsewhere", "turn", "Pick the hero image"),
            decision("review", "worker", "review", "Ready for review"),
        ],
        read: vec![String::new()], decided: vec![String::new()],
        ..Default::default()
    };
    let w = world(vec![
        session("tool", json!({})),
        session("asker", json!({})),
        session("limited", json!({})),
        session("quiet", json!({"attention": {"kind": "ask", "reason": "Answered on another screen"}})),
        session("worker", json!({})),
    ]);
    let got: Vec<(String, NeedKind, Group)> = w.needs_with(Some(&inbox)).into_iter().filter_map(|n| match n.target { Target::Session(id) => Some((id, n.kind, n.group)), _ => None }).collect();
    assert_eq!(
        got,
        [
            ("limited".to_string(), NeedKind::Stopped, Group::Holding),
            ("tool".to_string(), NeedKind::Approval, Group::Holding),
            ("elsewhere".to_string(), NeedKind::Waiting, Group::Waiting),
            ("asker".to_string(), NeedKind::Question, Group::Waiting),
        ]
    );
    let elsewhere = w.needs_with(Some(&inbox)).into_iter().find(|n| n.target == Target::Session("elsewhere".into())).unwrap();
    assert_eq!((elsewhere.title.as_str(), elsewhere.project.as_str()), ("Pick the hero image", "P"), "a session this computer can't see still names its project");
}

#[test]
fn a_review_a_lead_holds_is_not_waiting_on_the_person() {
    let review = |id: &str| json!({"id": id, "text": id, "state": "in_review", "timeline": [{"at": AT, "kind": "state", "state": "in_review"}]});
    let snapshot = json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P"}], "sessions": [session("s", json!({}))], "ledgers": {"p": [review("p-W1"), review("p-W2")]}});
    let w = World::from_json(&snapshot.to_string()).unwrap();
    let held = Inbox { lead_handling: vec![LeadHandled { session_id: "worker".into(), held_by: "lead".into(), work_item: "p-W1".into(), ledger_key: w.work[&WorkKey::new("p", "p-W1")].ledger_key().to_string(), ..Default::default() }], ..Default::default() };
    let works = |needs: Vec<Need>| -> Vec<String> { needs.into_iter().filter_map(|n| match n.target { Target::Work(k) => Some(k.id), _ => None }).collect() };
    assert_eq!(works(w.needs()), ["p-W1", "p-W2"]);
    assert_eq!(works(w.needs_with(Some(&held))), ["p-W2"]);
}

#[test]
fn a_computer_whose_inbox_was_not_read_keeps_its_sessions_own_signals() {
    let mut loose = session("loose", json!({"attention": {"kind": "ask", "reason": "Which folder?"}}));
    loose.as_object_mut().unwrap().remove("project");
    let w = world(vec![session("here", json!({"attention": {"kind": "ask", "reason": "Which plan?"}})), session("h2::there", json!({"attention": {"kind": "ask", "reason": "Which port?"}})), loose]);
    let failed = Inbox { failed: true, notes: vec!["This computer's decisions couldn't be read.".into()], ..Default::default() };
    assert_eq!(sessions_of(w.needs_with(Some(&failed))).into_iter().map(|n| n.0).collect::<Vec<_>>(), ["loose", "here", "h2::there"], "a session with no project too");
    let mut here = Inbox { read: vec![String::new()], decided: vec![String::new()], ..Default::default() };
    assert!(sessions_of(w.needs_with(Some(&here))).is_empty(), "this computer's inbox said nothing waits, and the other one hasn't answered");
    here.parts = vec![Part::of("h2", "studio", "", Err(Unread::Older))];
    assert_eq!(sessions_of(w.needs_with(Some(&here))).into_iter().map(|n| n.0).collect::<Vec<_>>(), ["h2::there"], "a version without decisions keeps its chats' own signals");
}

#[test]
fn a_session_the_inbox_lists_is_not_listed_again_from_its_own_signal() {
    let w = world(vec![session("asker", json!({"attention": {"kind": "ask", "reason": "Which plan?"}}))]);
    let unread = Inbox { decisions: vec![decision("waiting", "asker", "request", "Which port?")], ..Default::default() };
    assert_eq!(sessions_of(w.needs_with(Some(&unread))).len(), 1, "one need for the chat, the one its decision backs");
}

#[test]
fn parked_work_reads_as_parked_however_urgent_its_group() {
    let w = world(vec![session("a", json!({})), session("b", json!({}))]);
    let mut urgent = decision("stopped", "a", "parked", "Pick a bucket");
    urgent.work_item = "p-W2".into();
    let mut calm = decision("holding", "b", "parked", "Pick a colour");
    calm.work_item = "p-W3".into();
    let inbox = Inbox { decisions: vec![urgent, calm], read: vec![String::new()], decided: vec![String::new()], ..Default::default() };
    let needs = w.needs_with(Some(&inbox));
    assert_eq!(needs.iter().map(|n| (n.kind, n.group)).collect::<Vec<_>>(), [(NeedKind::Parked, Group::Holding), (NeedKind::Parked, Group::Holding)]);
    let mut prefixed = decision("stopped", "a", "parked", "p-W2 waits on you: pick a bucket");
    prefixed.work_item = "p-W2".into();
    let needs = w.needs_with(Some(&Inbox { decisions: vec![prefixed], read: vec![String::new()], decided: vec![String::new()], ..Default::default() }));
    assert_eq!(needs[0].title, "pick a bucket", "the title says what it waits on, without the item's id");
}

#[test]
fn a_stopped_session_comes_before_an_older_question() {
    let mut older = decision("holding", "asker", "request", "Pick a colour");
    older.since = "2026-11-24T09:00:00Z".into();
    let inbox = Inbox { decisions: vec![older, decision("stopped", "limited", "usageLimit", "Usage limit until 3pm")], read: vec![String::new()], decided: vec![String::new()], ..Default::default() };
    let w = world(vec![session("asker", json!({})), session("limited", json!({}))]);
    assert_eq!(sessions_of(w.needs_with(Some(&inbox))).into_iter().map(|n| n.0).collect::<Vec<_>>(), ["limited", "asker"]);
}

#[test]
fn the_latest_headline_is_the_turn_that_ended_last() {
    let w = world(vec![session("s", json!({"lastActive": "2026-11-24T09:00:00Z", "turnCompletion": {"headline": "Started the import", "outcome": "finished", "at": "2026-11-24T10:00:00Z"}, "endTurn": {"headline": "The import is done", "endedAt": "2026-11-24T11:00:00Z"}}))]);
    assert_eq!(needs::headline(w.session("s").unwrap()), Some(("The import is done".to_string(), "2026-11-24T11:00:00Z".to_string())));
}

#[test]
fn a_finer_timestamp_is_still_compared_as_a_time() {
    let w = world(vec![session("s", json!({"turnCompletion": {"headline": "Started the import", "outcome": "finished", "at": "2026-11-24T10:00:00Z"}, "endTurn": {"headline": "The import is done", "endedAt": "2026-11-24T10:00:00.5Z"}}))]);
    assert_eq!(needs::headline(w.session("s").unwrap()).map(|h| h.0), Some("The import is done".to_string()));
}

#[test]
fn now_asks_you_to_check_exactly_the_reviews_your_work_page_can_approve() {
    let review = |id: &str, at: &str| json!({"id": id, "text": id, "state": "in_review", "timeline": [{"at": at, "kind": "state", "state": "in_review"}]});
    let old = "2026-11-20T09:00:00Z";
    let snapshot = json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P"}], "sessions": [session("s", json!({}))], "ledgers": {"p": [review("p-W1", AT), review("p-W2", AT), review("p-W3", old), {"id": "p-W4", "text": "p-W4", "state": "done"}]}});
    let w = World::from_json(&snapshot.to_string()).unwrap();
    let listed = |id: &str| Decision { key: format!("review:p:{id}"), group: "review".into(), work_item: id.into(), ledger_key: "p".into(), ..Default::default() };
    let inbox = Inbox { decisions: vec![listed("p-W1"), listed("p-W3"), listed("p-W4")], read: vec![String::new()], decided: vec![String::new()], ..Default::default() };
    let checks: Vec<String> = w.needs_with(Some(&inbox)).into_iter().filter_map(|n| match n.target { Target::Work(k) => Some(k.id), _ => None }).collect();
    assert_eq!(checks, ["p-W3", "p-W1"], "an unlisted review (a lead's) is not yours, an old listed one still is, and done work is not");
    for item in w.works() {
        assert_eq!(checks.contains(&item.id), item.state == "in_review" && crate::review::find_of_work(&inbox.decisions, item).is_some(), "{}", item.id);
    }
    let unread = Decision { work_title: "Show rows in a table".into(), session_id: "worker".into(), project_id: "p".into(), since: AT.into(), ..listed("p-W9") };
    let inbox = Inbox { decisions: vec![unread], read: vec![String::new()], decided: vec![String::new()], ..Default::default() };
    let need = w.needs_with(Some(&inbox)).into_iter().find(|n| n.target == Target::Work(WorkKey::new("p", "p-W9"))).expect("a listed review whose work isn't read yet");
    assert_eq!((need.kind, need.title.as_str(), need.project.as_str(), need.at.as_str(), need.label.as_deref()), (NeedKind::Check, "Show rows in a table", "P", AT, Some("W9")));
}

#[test]
fn reviews_another_computer_listed_stay_on_now_when_this_one_could_not_be_read() {
    let review = |id: &str, at: &str| json!({"id": id, "text": id, "state": "in_review", "timeline": [{"at": at, "kind": "state", "state": "in_review"}]});
    let snapshot = json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P"}], "sessions": [session("s", json!({}))], "ledgers": {"p": [review("p-W1", AT), review("p-W2", "2026-11-20T09:00:00Z")]}});
    let w = World::from_json(&snapshot.to_string()).unwrap();
    let remote = Decision { key: "review:repo:o/r:r-W5".into(), group: "review".into(), work_item: "r-W5".into(), work_title: "Fix the remote widget".into(), ledger_key: "repo:o/r".into(), host: "h2".into(), ..Default::default() };
    let inbox = Inbox { decisions: vec![remote], read: vec!["h2".into()], decided: vec!["h2".into()], failed: true, ..Default::default() };
    let checks: Vec<String> = w.needs_with(Some(&inbox)).into_iter().filter_map(|n| match n.target { Target::Work(k) => Some(k.id), _ => None }).collect();
    assert_eq!(checks, ["r-W5", "p-W2", "p-W1"], "the other computer's list stands; this computer's own work falls back to the ledger, old reviews included as its list would");
}

#[test]
fn a_listed_review_shows_until_the_ledger_says_it_moved_on_after_that_submit() {
    let row = |id: &str, state: &str, at: &str| json!({"id": id, "text": id, "state": state, "timeline": [{"at": "2026-11-24T09:00:00Z", "kind": "state", "state": "in_review"}, {"at": at, "kind": "state", "state": state}]});
    let snapshot = json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P"}], "sessions": [session("s", json!({}))], "ledgers": {"p": [row("p-W1", "in_progress", "2026-11-24T10:00:00Z"), row("p-W2", "done", "2026-11-24T11:55:00Z")]}});
    let w = World::from_json(&snapshot.to_string()).unwrap();
    let listed = |id: &str| Decision { key: format!("review:p:{id}"), group: "review".into(), work_item: id.into(), ledger_key: "p".into(), since: AT.into(), ..Default::default() };
    let inbox = Inbox { decisions: vec![listed("p-W1"), listed("p-W2")], read: vec![String::new()], decided: vec![String::new()], ..Default::default() };
    let checks: Vec<String> = w.needs_with(Some(&inbox)).into_iter().filter_map(|n| match n.target { Target::Work(k) => Some(k.id), _ => None }).collect();
    assert_eq!(checks, ["p-W1"], "a ledger read from before the new submit doesn't hide it; one after it does");
    let need = w.needs_with(Some(&inbox)).into_iter().find(|n| n.target == Target::Work(WorkKey::new("p", "p-W1"))).unwrap();
    assert_eq!(need.at, AT, "its age is the new submit's, not the one the ledger still shows");
}

#[test]
fn work_on_another_computer_falls_back_to_its_ledger_only_when_its_version_has_no_decisions() {
    let review = |id: &str| json!({"id": id, "text": id, "state": "in_review", "timeline": [{"at": AT, "kind": "state", "state": "in_review"}]});
    let snapshot = json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P", "ledgerKey": "project:p"}, {"id": "r", "displayName": "R", "ledgerKey": "repo:o/r"}], "sessions": [session("s", json!({}))], "ledgers": {"p": [review("p-W1")], "r": [review("r-W1")]}});
    let w = World::from_json(&snapshot.to_string()).unwrap();
    let checks = |why| -> Vec<String> {
        let part = Part::of("h2", "studio", "", Err(why));
        let inbox = Inbox { read: vec![String::new()], decided: vec![String::new()], notes: part.notes.clone(), parts: vec![part], ..Default::default() };
        w.needs_with(Some(&inbox)).into_iter().filter_map(|n| match n.target { Target::Work(k) => Some(k.id), _ => None }).collect()
    };
    for why in [Unread::Failed, Unread::Away] {
        assert!(checks(why).is_empty(), "the page says its decisions aren't shown, so none are guessed");
    }
    assert_eq!(checks(Unread::Older), ["r-W1"], "this computer's own unlisted review isn't yours; the older computer's keeps its ledger signal");
}

#[test]
fn ci_failing_reads_the_items_pull_request_checks_not_its_log_wording() {
    let review = |id: &str, said: &str| json!({"id": id, "text": id, "state": "in_review", "timeline": [{"at": AT, "kind": "state", "state": "in_review"}, {"at": AT, "kind": "log", "text": said}]});
    let logged = |id: &str, said: &str| json!({"id": id, "text": id, "state": "in_review", "timeline": [{"at": AT, "kind": "state", "state": "in_review"}, {"at": AT, "kind": "log", "source": "pr-item", "text": said}]});
    let pr = |n: u64, item: &str, state: &str, checks: &str| json!({"number": n, "url": format!("https://github.com/o/r/pull/{n}"), "item": item, "itemLedger": "p", "state": state, "checks": checks});
    let sessions = vec![
        session("a", json!({"prs": [pr(1, "p-W1", "open", "failing"), pr(2, "p-W2", "open", "passing"), pr(3, "p-W3", "merged", "failing")]})),
        session("b", json!({"prs": [pr(4, "p-W5", "open", "pending"), pr(5, "", "open", "failing"), pr(6, "", "open", "failing"), pr(9, "p-W9", "open", "optional_failing")]})),
    ];
    let mut held = review("p-W6", "Working on it");
    held["assignee"] = json!("b");
    let items = [review("p-W1", "Opened the PR"), review("p-W2", "CI failed on the cache test"), review("p-W3", "CI failing"), review("p-W4", "CI is failing"), review("p-W5", "Opened"), held, logged("p-W7", "PR opened: https://github.com/o/r/pull/6"), review("p-W8", "Saw https://github.com/o/r/pull/5 fail too"), review("p-W10", "PR opened: https://github.com/o/r/pull/5"), review("p-W9", "Opened the PR")];
    let snapshot = json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P"}], "sessions": sessions, "ledgers": {"p": items}});
    let w = World::from_json(&snapshot.to_string()).unwrap();
    let failing: Vec<String> = w.needs().into_iter().filter(|n| n.kind == NeedKind::CiFailing).filter_map(|n| match n.target { Target::Work(k) => Some(k.id), _ => None }).collect();
    assert_eq!(failing, ["p-W1", "p-W7"], "only an open PR tied to the item whose checks fail; log wording, a merged PR's old checks, a holder's unrelated PR and an optional check failing don't count");
    let w1 = &w.work[&WorkKey::new("p", "p-W1")];
    assert_eq!(w.item_prs(w1).iter().map(|p| p.number).collect::<Vec<_>>(), [1], "a PR another session logged to the item belongs to it");
    assert!(w.item_prs(&w.work[&WorkKey::new("p", "p-W6")]).is_empty(), "a PR its holder linked to no item isn't this item's");
    assert_eq!(w.item_prs(&w.work[&WorkKey::new("p", "p-W7")]).iter().map(|p| p.number).collect::<Vec<_>>(), [6], "a linked PR the item's PR log line names, as the daemon's board ties them");
    assert!(w.item_pr_links(&w.work[&WorkKey::new("p", "p-W8")]).is_empty(), "a log that only mentions a PR neither ties nor links it");
    assert!(w.item_pr_links(&w.work[&WorkKey::new("p", "p-W10")]).is_empty(), "a PR line the watcher didn't write ties nothing");
}

#[test]
fn the_same_pr_on_two_sessions_reads_from_the_one_still_watched() {
    let pr = |watch: bool, checks: &str, read: &str| json!({"number": 9, "url": "https://github.com/o/r/pull/9", "item": "p-W1", "itemLedger": "p", "state": "open", "watch": watch, "checks": checks, "lastReadAt": read});
    let item = json!({"id": "p-W1", "text": "p-W1", "state": "in_review", "timeline": [{"at": AT, "kind": "state", "state": "in_review"}]});
    for (first, second) in [(pr(false, "passing", NOW), pr(true, "failing", AT)), (pr(true, "failing", AT), pr(false, "passing", NOW))] {
        let snapshot = json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P"}], "sessions": [session("a", json!({"prs": [first]})), session("b", json!({"prs": [second]}))], "ledgers": {"p": [item.clone()]}});
        let w = World::from_json(&snapshot.to_string()).unwrap();
        let w1 = &w.work[&WorkKey::new("p", "p-W1")];
        assert_eq!(w.item_prs(w1).iter().map(|p| p.checks.as_str()).collect::<Vec<_>>(), ["failing"], "in either order");
        assert!(w.ci_failing(w1));
    }
}

#[test]
fn a_copy_whose_watch_turned_back_on_waits_for_its_read_and_ties_go_to_the_first_session_by_id() {
    let pr = |watch: bool, checks: &str, read: Option<&str>| {
        let mut p = json!({"number": 9, "url": "https://github.com/o/r/pull/9", "item": "p-W1", "itemLedger": "p", "state": "open", "watch": watch, "checks": checks});
        if let Some(read) = read {
            p["lastReadAt"] = json!(read);
        }
        p
    };
    let item = json!({"id": "p-W1", "text": "p-W1", "state": "in_review", "timeline": [{"at": AT, "kind": "state", "state": "in_review"}]});
    let shown = |a: (&str, Value), b: (&str, Value)| {
        let snapshot = json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P"}], "sessions": [session(a.0, json!({"prs": [a.1]})), session(b.0, json!({"prs": [b.1]}))], "ledgers": {"p": [item.clone()]}});
        let w = World::from_json(&snapshot.to_string()).unwrap();
        w.item_prs(&w.work[&WorkKey::new("p", "p-W1")])[0].checks.clone()
    };
    for (first, second) in [(("a", pr(true, "failing", None)), ("b", pr(false, "passing", Some(AT)))), (("b", pr(false, "passing", Some(AT))), ("a", pr(true, "failing", None)))] {
        assert_eq!(shown(first, second), "passing", "a watched copy not read since its watch turned on doesn't beat a read one");
    }
    for (first, second) in [(("b", pr(true, "passing", Some(AT))), ("a", pr(true, "failing", Some(AT)))), (("a", pr(true, "failing", Some(AT))), ("b", pr(true, "passing", Some(AT))))] {
        assert_eq!(shown(first, second), "failing", "tied copies go to the chat first by id, as the work page picks them");
    }
}

#[test]
fn a_pr_the_daemon_logged_but_no_session_links_still_opens() {
    let item = json!({"id": "p-W1", "text": "p-W1", "state": "done", "timeline": [{"at": AT, "kind": "log", "source": "pr-item", "text": "PR merged: https://github.com/o/r/pull/77"}, {"at": AT, "kind": "comment", "text": "unlike https://github.com/o/r/pull/78"}]});
    let snapshot = json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P"}], "sessions": [], "ledgers": {"p": [item]}});
    let w = World::from_json(&snapshot.to_string()).unwrap();
    let links = w.item_pr_links(&w.work[&WorkKey::new("p", "p-W1")]);
    assert_eq!(links.iter().map(|p| (p.number, p.url.as_str())).collect::<Vec<_>>(), [(77, "https://github.com/o/r/pull/77")]);
}

#[test]
fn a_merge_the_watcher_logged_ends_a_pr_another_session_still_reads_as_failing() {
    let pr = |n: u64, checks: &str| json!({"number": n, "url": format!("https://github.com/o/r/pull/{n}"), "item": "p-W1", "itemLedger": "p", "state": "open", "watch": true, "checks": checks});
    let line = |text: &str| json!({"at": AT, "kind": "log", "source": "pr-item", "text": text});
    let item = |lines: Vec<Value>| {
        let mut timeline = vec![json!({"at": AT, "kind": "state", "state": "in_review"})];
        timeline.extend(lines);
        json!({"id": "p-W1", "text": "p-W1", "state": "in_review", "timeline": timeline})
    };
    let world_of = |prs: Vec<Value>, lines: Vec<Value>| World::from_json(&json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P"}], "sessions": [session("a", json!({"prs": prs}))], "ledgers": {"p": [item(lines)]}}).to_string()).unwrap();
    let key = WorkKey::new("p", "p-W1");
    let merged = world_of(vec![pr(1, "failing")], vec![line("PR opened: https://github.com/o/r/pull/1"), line("PR merged: https://github.com/o/r/pull/1")]);
    assert_eq!(merged.item_prs(&merged.work[&key])[0].state, "merged");
    assert!(!merged.ci_failing(&merged.work[&key]));
    let reopened = world_of(vec![pr(1, "failing")], vec![line("PR opened: https://github.com/o/r/pull/1"), line("PR closed unmerged: https://github.com/o/r/pull/1"), line("PR opened: https://github.com/o/r/pull/1")]);
    assert_eq!(reopened.item_prs(&reopened.work[&key])[0].state, "open", "a PR closed, reopened and linked again reads as it is now");
    assert!(reopened.ci_failing(&reopened.work[&key]));
    let listed: Vec<crate::catalog::Pr> = serde_json::from_value(json!([{"number": 1, "url": "https://github.com/o/r/pull/1", "state": "closed"}])).unwrap();
    let shown = reopened.work_pr(&reopened.work[&key], &listed, Some("1")).unwrap();
    assert_eq!((shown.state.as_str(), shown.checks.as_str()), ("open", "failing"), "the work page reads the PR as it is now, before the review's older copy");
    let two = world_of(vec![pr(1, "passing"), pr(2, "failing")], vec![]);
    assert_eq!(two.failing_pr(&two.work[&key]).map(|p| p.number), Some(2), "See the failure opens the failing one");
}

#[test]
fn the_same_pr_read_on_two_sessions_takes_the_latest_read() {
    let pr = |at: &str, checks: &str| json!({"number": 9, "url": "https://github.com/o/r/pull/9", "item": "p-W1", "itemLedger": "p", "state": "open", "watch": true, "checks": checks, "lastReadAt": at});
    let item = json!({"id": "p-W1", "text": "p-W1", "state": "in_review", "timeline": [{"at": AT, "kind": "state", "state": "in_review"}]});
    let (old, new) = ("2026-11-24T11:00:00Z", "2026-11-24T11:05:00Z");
    for (older, newer, failing) in [("failing", "passing", false), ("passing", "failing", true)] {
        for flip in [false, true] {
            let (a, b) = if flip { (pr(new, newer), pr(old, older)) } else { (pr(old, older), pr(new, newer)) };
            let snapshot = json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P"}], "sessions": [session("a", json!({"prs": [a]})), session("b", json!({"prs": [b]}))], "ledgers": {"p": [item.clone()]}});
            let w = World::from_json(&snapshot.to_string()).unwrap();
            assert_eq!(w.ci_failing(&w.work[&WorkKey::new("p", "p-W1")]), failing, "older {older}, newer {newer}, flipped {flip}");
        }
    }
}

#[test]
fn a_copy_still_read_beats_one_that_stopped_and_an_unread_copy_counts_for_nothing() {
    let pr = |watch: bool, at: Option<&str>, checks: &str| {
        let mut p = json!({"number": 9, "url": "https://github.com/o/r/pull/9", "item": "p-W1", "itemLedger": "p", "state": "open", "watch": watch, "checks": checks});
        if let Some(at) = at {
            p["lastReadAt"] = json!(at);
        }
        p
    };
    let item = json!({"id": "p-W1", "text": "p-W1", "state": "in_review", "timeline": [{"at": AT, "kind": "state", "state": "in_review"}]});
    let cases = [
        (pr(true, Some("2026-11-24T11:00:00Z"), "failing"), pr(false, Some("2026-11-24T11:05:00Z"), "passing"), "failing", "a watched copy whose reads found nothing new is still current"),
        (pr(true, None, ""), pr(false, Some("2026-11-24T11:05:00Z"), "failing"), "failing", "a just-linked copy not yet read hides nothing"),
    ];
    for (a, b, checks, why) in cases {
        for (first, second) in [(a.clone(), b.clone()), (b, a)] {
            let snapshot = json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P"}], "sessions": [session("a", json!({"prs": [first]})), session("b", json!({"prs": [second]}))], "ledgers": {"p": [item.clone()]}});
            let w = World::from_json(&snapshot.to_string()).unwrap();
            assert_eq!(w.item_prs(&w.work[&WorkKey::new("p", "p-W1")])[0].checks, checks, "{why}");
        }
    }
}

#[test]
fn an_opened_line_never_reopens_a_pr_its_freshest_copy_reads_as_closed() {
    let line = |text: &str| json!({"at": AT, "kind": "log", "source": "pr-item", "text": text});
    let item = json!({"id": "p-W1", "text": "p-W1", "state": "in_review", "timeline": [line("PR closed unmerged: https://github.com/o/r/pull/9"), line("PR opened: https://github.com/o/r/pull/9")]});
    let pr = |state: &str, watch: bool, at: &str| json!({"number": 9, "url": "https://github.com/o/r/pull/9", "item": "p-W1", "itemLedger": "p", "state": state, "watch": watch, "checks": "failing", "lastReadAt": at});
    let world_of = |prs: Vec<Value>| World::from_json(&json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P"}], "sessions": [session("a", json!({"prs": prs}))], "ledgers": {"p": [item.clone()]}}).to_string()).unwrap();
    let key = WorkKey::new("p", "p-W1");
    let linked_closed = world_of(vec![pr("closed", false, "2026-11-24T11:00:00Z")]);
    assert_eq!(linked_closed.item_prs(&linked_closed.work[&key])[0].state, "closed", "linking an already closed PR logs an opened line");
    assert!(!linked_closed.ci_failing(&linked_closed.work[&key]));
    let reopened = world_of(vec![pr("closed", false, "2026-11-24T11:00:00Z"), pr("open", true, "2026-11-24T11:05:00Z")]);
    assert_eq!(reopened.item_prs(&reopened.work[&key])[0].state, "open", "the copy that read the reopen is the freshest");
    assert!(reopened.ci_failing(&reopened.work[&key]));
}

#[test]
fn an_unlinked_pr_leaves_the_item_until_it_is_linked_again() {
    let line = |text: &str| json!({"at": AT, "kind": "log", "source": "pr-item", "text": text});
    let item = |id: &str, lines: Vec<Value>| json!({"id": id, "text": id, "state": "in_progress", "timeline": lines});
    let url = "https://github.com/o/r/pull/9";
    let pr = |item: &str| json!({"number": 9, "url": url, "item": item, "itemLedger": "p", "state": "open", "watch": true, "checks": "failing"});
    let world_of = |prs: Vec<Value>, w1: Vec<Value>, w2: Vec<Value>| World::from_json(&json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P"}], "sessions": [session("a", json!({"prs": prs}))], "ledgers": {"p": [item("p-W1", w1), item("p-W2", w2)]}}).to_string()).unwrap();
    let (w1, w2) = (WorkKey::new("p", "p-W1"), WorkKey::new("p", "p-W2"));
    let numbers = |w: &World, k: &WorkKey| w.item_pr_links(&w.work[k]).iter().map(|p| p.number).collect::<Vec<_>>();
    let shown = |w: &World, k: &WorkKey, listed: &[crate::catalog::Pr]| w.work_pr(&w.work[k], listed, crate::derive::work::pr(&w.work[k]).as_deref()).map(|p| p.number);
    let unlink = |extra: Vec<Value>| {
        let mut lines = vec![line(&format!("PR opened: {url}")), line(&format!("PR unlinked: {url}"))];
        lines.extend(extra);
        lines
    };

    let unlinked = world_of(vec![], unlink(vec![]), vec![]);
    assert!(numbers(&unlinked, &w1).is_empty(), "an unlinked PR no longer shows on the item");
    let listed: Vec<crate::catalog::Pr> = serde_json::from_value(json!([{"number": 9, "url": url, "state": "open", "checks": "failing"}])).unwrap();
    assert_eq!(shown(&unlinked, &w1, &listed), None, "a review's older copy doesn't bring it back");

    let other = |n: u64| json!({"number": n, "url": format!("https://github.com/o/r/pull/{n}"), "item": "p-W1", "itemLedger": "p", "state": "open", "watch": true, "checks": "passing"});
    let mentioned = World::from_json(&json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P"}], "sessions": [session("a", json!({"prs": [other(12)]}))], "ledgers": {"p": [item("p-W1", unlink(vec![json!({"at": AT, "kind": "comment", "text": "Still see pull/9 and PR #909"})]))]}}).to_string()).unwrap();
    assert_eq!(shown(&mentioned, &w1, &listed), Some(12), "a note still naming the unlinked PR opens the one still linked");

    let copy_left = world_of(vec![pr("")], unlink(vec![]), vec![]);
    assert!(numbers(&copy_left, &w1).is_empty(), "another session's copy that names no item doesn't tie it back");

    let moved = world_of(vec![pr("p-W2")], unlink(vec![]), vec![line(&format!("PR opened: {url}"))]);
    assert!(numbers(&moved, &w1).is_empty(), "a PR moved to another item leaves the first");
    assert_eq!(numbers(&moved, &w2), [9]);
    assert!(moved.ci_failing(&moved.work[&w2]) && !moved.ci_failing(&moved.work[&w1]));

    let relinked = world_of(vec![pr("")], unlink(vec![line(&format!("PR opened: {url}"))]), vec![]);
    assert_eq!(numbers(&relinked, &w1), [9], "linked again, it's back");
    assert_eq!(relinked.item_prs(&relinked.work[&w1])[0].state, "open");

    let mut stale = pr("p-W1");
    stale["watch"] = json!(false);
    stale["lastReadAt"] = json!("2026-11-24T11:00:00Z");
    let mut fresh = pr("");
    fresh["checks"] = json!("passing");
    fresh["lastReadAt"] = json!("2026-11-24T11:05:00Z");
    for lines in [unlink(vec![]), vec![]] {
        let both = World::from_json(&json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P"}], "sessions": [session("a", json!({"prs": [stale.clone()]})), session("b", json!({"prs": [fresh.clone()]}))], "ledgers": {"p": [item("p-W1", lines)]}}).to_string()).unwrap();
        assert_eq!(both.item_prs(&both.work[&w1])[0].checks, "passing", "while a copy still names the item, the freshest copy of it is read");
    }

    for end in ["PR merged: ", "PR closed unmerged: "] {
        let mut named = pr("p-W1");
        named["watch"] = json!(false);
        let ended = world_of(vec![named], vec![line(&format!("PR opened: {url}")), line(&format!("{end}{url}")), line(&format!("PR unlinked: {url}"))], vec![]);
        assert_ne!(ended.item_prs(&ended.work[&w1])[0].state, "open", "{end}then unlinked: a stale open copy naming the item doesn't reopen it");
        assert!(!ended.ci_failing(&ended.work[&w1]));
    }

    let closed_at_link = world_of(vec![], vec![line(&format!("PR closed unmerged: {url}"))], vec![]);
    assert_eq!(closed_at_link.item_pr_links(&closed_at_link.work[&w1])[0].state, "closed", "a PR linked after it closed reads closed");
}

#[test]
fn the_review_card_and_the_work_page_open_the_same_pr_failing_first() {
    let pr = |n: u64, state: &str, checks: &str| json!({"number": n, "url": format!("https://github.com/o/r/pull/{n}"), "item": "p-W1", "itemLedger": "p", "state": state, "watch": true, "checks": checks, "lastReadAt": AT});
    let line = |n: u64| json!({"at": AT, "kind": "log", "source": "pr-item", "text": format!("PR opened: https://github.com/o/r/pull/{n}")});
    let world_of = |prs: Vec<Value>, named: u64| {
        let timeline = vec![json!({"at": AT, "kind": "state", "state": "in_review"}), line(named)];
        World::from_json(&json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P"}], "sessions": [session("a", json!({"prs": prs}))], "ledgers": {"p": [{"id": "p-W1", "text": "p-W1", "state": "in_review", "timeline": timeline}]}}).to_string()).unwrap()
    };
    let listed: Vec<crate::catalog::Pr> = serde_json::from_value(json!([{"number": 1, "url": "https://github.com/o/r/pull/1", "state": "open", "checks": "passing"}])).unwrap();
    let review = Decision { key: "review:p:p-W1".into(), group: "review".into(), work_item: "p-W1".into(), ledger_key: "p".into(), prs: listed.clone(), ..Default::default() };
    let key = WorkKey::new("p", "p-W1");
    let cases = [
        (vec![pr(1, "open", "passing"), pr(4, "open", "failing"), pr(3, "closed", "failing")], 3, 4, "the failing PR, whichever the review lists or the item names"),
        (vec![pr(1, "open", "passing"), pr(4, "open", "pending"), pr(3, "closed", "failing")], 4, 4, "an open PR the item names"),
        (vec![pr(1, "open", "passing"), pr(3, "closed", "failing")], 3, 1, "an open PR before a closed one the item names"),
        (vec![], 3, 3, "a PR only the watcher's line ties to the item, before the review's own copy"),
        (vec![pr(1, "open", "failing"), pr(4, "open", "failing")], 4, 4, "of two failing PRs, the one the item names"),
    ];
    for (prs, named, expected, why) in cases {
        let w = world_of(prs, named);
        let work = &w.work[&key];
        let page = w.work_pr(work, &listed, crate::derive::work::pr(work).as_deref()).map(|p| p.number);
        assert_eq!((w.review_pr(&review).map(|p| p.number), page), (Some(expected), Some(expected)), "{why}");
        let any_failing = w.item_prs(work).iter().any(|p| p.state == "open" && p.checks == "failing");
        assert_eq!(w.failing_pr(work).map(|p| p.number), any_failing.then_some(expected), "See the failure opens the same PR: {why}");
    }
    let mut no_link = pr(5, "open", "failing");
    no_link["url"] = json!("");
    let w = world_of(vec![pr(1, "open", "passing"), no_link], 1);
    assert!(w.ci_failing(&w.work[&key]), "a failing PR with no link still counts as CI failing");
    assert_eq!(w.work_pr(&w.work[&key], &listed, Some("1")).map(|p| p.number), Some(1), "and the link goes to one that has one");
    let mut no_link = pr(5, "open", "failing");
    no_link["url"] = json!("");
    let w = world_of(vec![pr(4, "open", "failing"), no_link], 5);
    let work = &w.work[&key];
    assert_eq!((w.failing_pr(work).map(|p| p.number), w.work_pr(work, &listed, Some("5")).map(|p| p.number)), (Some(4), Some(4)), "See the failure opens a failing PR it can link to, though the item names one it can't");
    let unlinked = |n: u64, checks: &str| {
        let mut p = pr(n, "open", checks);
        p["url"] = json!("");
        p
    };
    let w = world_of(vec![unlinked(1, "passing"), unlinked(5, "failing")], 1);
    assert!(w.ci_failing(&w.work[&key]), "two PRs with no link are still two PRs");
    let (mut ours, mut theirs) = (unlinked(5, "passing"), unlinked(5, "failing"));
    ours["repo"] = json!("o/r");
    theirs["repo"] = json!("o/other");
    let w = world_of(vec![ours, theirs], 1);
    assert!(w.ci_failing(&w.work[&key]), "nor are two with one number in two repositories");
    let mut unnumbered = pr(4, "open", "passing");
    unnumbered["number"] = json!(0);
    let w = world_of(vec![pr(1, "open", "passing"), unnumbered], 4);
    let work = &w.work[&key];
    assert_eq!(w.work_pr(work, &listed, Some("4")).map(|p| p.url), Some("https://github.com/o/r/pull/4".to_string()), "a named PR is known by its URL as well as its number");
}

#[test]
fn a_paired_computers_decision_names_its_session_project_and_computer_without_an_id() {
    let page: crate::decisions::Page = serde_json::from_value(json!({"decisions": [
        {"group": "waiting", "key": "turn:a", "sessionId": "h2::a", "sessionAlias": "importer", "sessionName": "Fix the importer", "projectId": "repo:github.com/acme/web", "kind": "turn", "reason": "Pick a parser", "since": AT},
        {"group": "waiting", "key": "turn:b", "sessionId": "b", "sessionName": "Tidy the docs", "projectId": "p-9", "projectName": "docs", "kind": "turn", "reason": "Which tone?", "since": AT},
        {"group": "waiting", "key": "turn:c", "sessionId": "h2::c", "projectId": "p-8", "kind": "turn", "reason": "Ship it?", "since": AT},
        {"group": "waiting", "key": "turn:d", "sessionId": "d", "projectId": "repo:github.com/acme/web", "kind": "turn", "reason": "Merge?", "since": AT}
    ]}))
    .unwrap();
    let mut inbox = Inbox { read: vec![String::new()], decided: vec![String::new()], ..Default::default() };
    inbox.add(page, "h2", "forge", "h1");
    let snapshot = json!({"updatedAt": NOW, "projects": [{"id": "repo:github.com/acme/web", "displayName": "web"}], "sessions": [
        {"id": "h2::d", "name": "d", "alias": "merger", "lastActive": AT, "project": {"id": "repo:github.com/acme/web", "displayName": "web"}, "host": {"id": "h2", "name": "forge", "state": "connected"}, "display": {"kind": "idle"}}
    ]});
    let w = World::from_json(&snapshot.to_string()).unwrap();
    let mut got: Vec<(String, String, String)> = w.needs_with(Some(&inbox)).into_iter().map(|n| (n.who_on(), n.project.clone(), n.title)).collect();
    got.sort();
    assert_eq!(
        got,
        [
            ("@importer on forge".to_string(), "web".to_string(), "Pick a parser".to_string()),
            ("@merger on forge".to_string(), "web".to_string(), "Merge?".to_string()),
            ("A chat on forge".to_string(), String::new(), "Ship it?".to_string()),
            ("Tidy the docs on forge".to_string(), "docs".to_string(), "Which tone?".to_string()),
        ]
    );
}

#[test]
fn a_nameless_actor_and_an_unloaded_review_still_take_the_name_the_other_computer_sent() {
    let page: crate::decisions::Page = serde_json::from_value(json!({"decisions": [
        {"group": "waiting", "key": "turn:a", "sessionId": "h2::a", "sessionAlias": "importer", "kind": "turn", "reason": "Pick a parser", "since": AT},
        {"group": "review", "key": "review:p", "kind": "review", "ledgerKey": "p", "reviews": [
            {"workItem": "p-W1", "title": "Wire the export", "holder": "h2::w", "holderAlias": "exporter", "since": AT},
            {"workItem": "p-W2", "title": "Tidy the docs", "holder": "h2::x", "since": AT}
        ]}
    ]}))
    .unwrap();
    let mut inbox = Inbox { read: vec![String::new()], decided: vec![String::new()], ..Default::default() };
    inbox.add(page, "h2", "forge", "h1");
    let snapshot = json!({"updatedAt": NOW, "projects": [], "sessions": [], "actors": {"h2::a": {"surface": "claude"}, "h2::x": {}}});
    let w = World::from_json(&snapshot.to_string()).unwrap();
    let mut got: Vec<(String, String)> = w.needs_with(Some(&inbox)).into_iter().map(|n| (n.title.clone(), n.who_on())).collect();
    got.sort();
    assert_eq!(
        got,
        [
            ("Pick a parser".to_string(), "@importer on forge".to_string()),
            ("Tidy the docs".to_string(), "A chat on forge".to_string()),
            ("Wire the export".to_string(), "@exporter on forge".to_string()),
        ]
    );
}

#[test]
fn a_loaded_review_a_listed_session_without_a_project_and_a_nameless_actor_keep_the_real_names() {
    let page: crate::decisions::Page = serde_json::from_value(json!({"decisions": [
        {"group": "waiting", "key": "turn:s", "sessionId": "s", "projectId": "p-web", "projectName": "web", "kind": "turn", "reason": "Pick a parser", "since": AT},
        {"group": "review", "key": "review:p", "kind": "review", "ledgerKey": "p", "reviews": [{"workItem": "p-W1", "title": "Wire the export", "holder": "w9", "holderAlias": "exporter", "since": AT}]}
    ]}))
    .unwrap();
    let mut inbox = Inbox { read: vec![String::new()], decided: vec![String::new()], ..Default::default() };
    inbox.add(page, "", "", "h1");
    let item = json!({"id": "p-W1", "text": "Wire the export", "state": "in_review", "assignee": "w9", "timeline": [{"at": AT, "kind": "state", "state": "in_review"}, {"at": AT, "kind": "log", "actor": "lead", "text": "checked"}]});
    let snapshot = json!({"updatedAt": NOW, "projects": [], "sessions": [{"id": "s", "name": "Parser work", "alias": "parser", "lastActive": AT, "display": {"kind": "idle"}}], "actors": {"s": {"surface": "claude"}, "w9": {}, "lead": {"alias": "lead"}}, "ledgers": {"p": [item]}});
    let w = World::from_json(&snapshot.to_string()).unwrap();
    let mut got: Vec<(String, String, String, String)> = w.needs_with(Some(&inbox)).into_iter().map(|n| (n.title.clone(), n.who_on(), n.project.clone(), n.project_key.clone())).collect();
    got.sort();
    assert_eq!(got, [("Pick a parser".to_string(), "@parser".to_string(), "web".to_string(), "p-web".to_string()), ("Wire the export".to_string(), "@exporter".to_string(), String::new(), "p".to_string())]);
}

#[test]
fn a_review_of_a_paired_session_names_its_computer_before_the_inbox_is_read() {
    let item = json!({"id": "p-W1", "text": "Wire the export", "state": "in_review", "assignee": "h2::w", "timeline": [{"at": AT, "kind": "state", "state": "in_review"}]});
    let snapshot = json!({"updatedAt": NOW, "projects": [], "sessions": [{"id": "h2::w", "name": "w", "alias": "exporter", "lastActive": AT, "host": {"id": "h2", "name": "forge", "state": "connected"}, "display": {"kind": "idle"}}], "ledgers": {"p": [item]}});
    let w = World::from_json(&snapshot.to_string()).unwrap();
    let got: Vec<String> = w.needs().into_iter().filter(|n| matches!(n.target, Target::Work(_))).map(|n| n.who_on()).collect();
    assert_eq!(got, ["@exporter on forge"]);
}

#[test]
fn a_review_names_the_computer_its_holder_runs_on_not_the_one_that_sent_it() {
    let review = |holder: &str, alias: &str| json!({"group": "review", "key": format!("review:p:{holder}"), "kind": "review", "ledgerKey": "p", "reviews": [{"workItem": format!("p-{alias}"), "title": alias, "holder": holder, "holderAlias": alias, "since": AT}]});
    let mut inbox = Inbox { read: vec![String::new()], decided: vec![String::new()], ..Default::default() };
    inbox.add(serde_json::from_value(json!({"decisions": [review("h3::a", "attic-worker")]})).unwrap(), "h2", "forge", "h1");
    inbox.add(serde_json::from_value(json!({"decisions": [review("h2::b", "forge-worker"), review("c", "here-worker")]})).unwrap(), "", "", "h1");
    let snapshot = json!({"updatedAt": NOW, "projects": [], "sessions": [], "hosts": [{"id": "h2", "name": "forge", "state": "connected"}, {"id": "h3", "name": "attic", "state": "connected"}]});
    let w = World::from_json(&snapshot.to_string()).unwrap();
    let mut got: Vec<String> = w.needs_with(Some(&inbox)).into_iter().map(|n| n.who_on()).collect();
    got.sort();
    assert_eq!(got, ["@attic-worker on attic", "@forge-worker on forge", "@here-worker"]);
    let mut rows: Vec<String> = inbox.decisions.iter().map(|d| on_host(&w.shown_who(d).unwrap_or_default(), &w.decision_host(d))).collect();
    rows.sort();
    assert_eq!(rows, got);
}

#[test]
fn the_decisions_row_and_needs_you_name_a_loaded_review_the_same_way() {
    let page: crate::decisions::Page = serde_json::from_value(json!({"decisions": [
        {"group": "review", "key": "review:p", "kind": "review", "ledgerKey": "p", "reviews": [{"workItem": "p-W1", "title": "Wire the export", "holder": "w9", "since": AT}]}
    ]}))
    .unwrap();
    let mut inbox = Inbox { read: vec![String::new()], decided: vec![String::new()], ..Default::default() };
    inbox.add(page, "", "", "h1");
    let item = json!({"id": "p-W1", "text": "Wire the export", "state": "in_review", "assignee": "w9", "timeline": [{"at": AT, "kind": "state", "state": "in_review"}, {"at": AT, "kind": "log", "actor": "lead", "text": "checked"}]});
    let snapshot = json!({"updatedAt": NOW, "projects": [], "sessions": [], "actors": {"w9": {}, "lead": {"alias": "lead"}}, "ledgers": {"p": [item]}});
    let w = World::from_json(&snapshot.to_string()).unwrap();
    let need = w.needs_with(Some(&inbox)).into_iter().find(|n| matches!(n.target, Target::Work(_))).unwrap();
    assert_eq!(need.who, "@lead");
    assert_eq!(w.shown_who(&inbox.decisions[0]).as_deref(), Some("@lead"));
}

#[test]
fn a_review_named_by_another_worker_shows_that_workers_computer_and_replies_say_where_they_went() {
    let page: crate::decisions::Page = serde_json::from_value(json!({"decisions": [
        {"group": "review", "key": "review:p", "kind": "review", "ledgerKey": "p", "reviews": [{"workItem": "p-W1", "title": "Wire the export", "holder": "w9", "since": AT}]},
        {"group": "waiting", "key": "parked:p:p-W2", "kind": "parked", "sessionId": "a", "sessionAlias": "importer", "workItem": "p-W2", "reason": "Pick", "since": AT}
    ]}))
    .unwrap();
    let mut inbox = Inbox { read: vec![String::new()], decided: vec![String::new()], ..Default::default() };
    inbox.add(page, "h2", "forge", "h1");
    let item = json!({"id": "p-W1", "text": "Wire the export", "state": "in_review", "assignee": "h2::w9", "timeline": [{"at": AT, "kind": "state", "state": "in_review"}, {"at": AT, "kind": "log", "actor": "lead", "text": "checked"}]});
    let snapshot = json!({"updatedAt": NOW, "projects": [], "sessions": [], "actors": {"h2::w9": {}, "lead": {"alias": "lead"}}, "ledgers": {"p": [item]}, "hosts": [{"id": "h2", "name": "forge", "state": "connected"}]});
    let w = World::from_json(&snapshot.to_string()).unwrap();
    let need = w.needs_with(Some(&inbox)).into_iter().find(|n| matches!(n.target, Target::Work(_))).unwrap();
    assert_eq!(need.who_on(), "@lead");
    let review = inbox.decisions.iter().find(|d| d.is_review()).unwrap();
    assert_eq!(on_host(&w.shown_who(review).unwrap_or_default(), &w.shown_host(review)), "@lead");
    let parked = inbox.decisions.iter().find(|d| d.is_parked()).unwrap();
    assert_eq!(w.reply_name(parked), "@importer on forge");
    let local = Decision { session_id: "s".into(), session_alias: "here".into(), ..Default::default() };
    assert_eq!(w.reply_name(&local), "@here");
}

#[test]
fn a_projectless_session_draws_its_own_avatar_not_the_no_project_label() {
    let mut row = session("s", json!({"attention": {"kind": "ask", "reason": "Which parser?"}}));
    row["alias"] = json!("parser");
    row.as_object_mut().unwrap().remove("project");
    let need = world(vec![row, session("t", json!({"attention": {"kind": "ask", "reason": "Which tone?"}}))]).needs();
    let avatars: Vec<(String, String)> = need.iter().map(|n| (n.project.clone(), n.avatar_name().to_string())).collect();
    assert!(avatars.contains(&("No project".to_string(), "@parser".to_string())), "{avatars:?}");
    assert!(avatars.contains(&("P".to_string(), "P".to_string())), "{avatars:?}");
}

fn wanted_of(needs: Vec<Need>) -> Vec<(String, String)> {
    let mut got: Vec<(String, String)> = needs.into_iter().map(|n| (match &n.target {
            Target::Session(id) | Target::Project(id) => id.clone(),
            Target::Work(k) => k.id.clone(),
        }, n.wanted())).collect();
    got.sort();
    got
}

#[test]
fn each_listed_need_says_what_it_is() {
    let request = |v: Value| -> crate::catalog::OpenRequest { serde_json::from_value(v).unwrap() };
    let mut one = decision("waiting", "one", "ask", "Which plan?");
    one.requests = vec![request(json!({"id": "a1", "kind": "ask", "questions": [{"question": "Which plan?"}]}))];
    let mut two = decision("waiting", "two", "ask", "Two things");
    two.requests = vec![request(json!({"id": "a2", "kind": "ask", "questions": [{"question": "Colour?"}, {"question": "Size?"}]}))];
    let mut approval = decision("holding", "tool", "request", "Run git push");
    approval.requests = vec![request(json!({"id": "r1", "kind": "approval"}))];
    let review = Decision { group: "review".into(), key: "review:p-W1".into(), session_id: "worker".into(), project_id: "p".into(), kind: "review".into(), work_item: "p-W1".into(), ledger_key: "p".into(), since: AT.into(), ..Default::default() };
    let mut on_item = decision("waiting", "on-item", "turn", "Approve the copy");
    on_item.work_item = "p-W2".into();
    let mut parked = decision("waiting", "parker", "parked", "Pick this up after the launch");
    parked.work_item = "p-W3".into();
    let inbox = Inbox {
        decisions: vec![one, two, approval, decision("waiting", "waits", "turn", "Send the reply to the client"), on_item, parked, decision("stopped", "limited", "usageLimit", "Usage limit until 3pm"), review],
        read: vec![String::new()], decided: vec![String::new()],
        ..Default::default()
    };
    let w = world(["one", "two", "tool", "waits", "on-item", "parker", "limited", "worker"].iter().map(|id| session(id, json!({}))).collect());
    assert_eq!(
        wanted_of(w.needs_with(Some(&inbox))),
        [
            ("limited".to_string(), "See why it stopped".to_string()),
            ("on-item".to_string(), "Waiting on you".to_string()),
            ("one".to_string(), "Answer one question".to_string()),
            ("p-W1".to_string(), "Check the proof".to_string()),
            ("parker".to_string(), "Say when to pick it up".to_string()),
            ("tool".to_string(), "Give the go-ahead".to_string()),
            ("two".to_string(), "Answer 2 questions".to_string()),
            ("waits".to_string(), "Waiting on you".to_string()),
        ]
    );
}

#[test]
fn each_need_a_session_shows_says_what_it_is() {
    let ended = json!({"endTurn": {"headline": "Draft is ready", "endedAt": AT, "waitingOn": "Send the reply to the client", "turnId": "t1"}, "turnState": {"state": "waiting_person", "source": "endTurn"}});
    let rows = vec![
        session("asks", json!({"attention": {"kind": "ask", "reason": "Which plan?"}})),
        session("tool", json!({"attention": {"kind": "request", "reason": "Run git push"}, "waitingOn": {"kind": "approval", "id": "r1"}})),
        session("waits", ended),
        session("judged", json!({"turnState": {"state": "waiting_person", "source": "judge", "escalated": true, "reason": "Needs the API key"}})),
        session("limited", json!({"attention": {"kind": "usageLimit", "reason": "Usage limit until 3pm"}})),
    ];
    assert_eq!(
        wanted_of(world(rows).needs()),
        [
            ("asks".to_string(), "Answer one question".to_string()),
            ("judged".to_string(), "Waiting on you".to_string()),
            ("limited".to_string(), "See why it stopped".to_string()),
            ("tool".to_string(), "Give the go-ahead".to_string()),
            ("waits".to_string(), "Waiting on you".to_string()),
        ]
    );
}

#[test]
fn a_replayed_session_hides_its_wait_as_well_as_its_question() {
    let ended = json!({"endTurn": {"headline": "Draft is ready", "endedAt": AT, "waitingOn": "Send the reply", "turnId": "t1"}, "turnState": {"state": "waiting_person", "source": "endTurn"}});
    let listed = world(vec![session("asks", json!({"attention": {"kind": "ask", "reason": "Which plan?"}})), session("waits", ended)]).needs();
    for id in ["asks", "waits"] {
        assert!(crate::derive::needs::need_of(&listed, id, Some(id)).is_none(), "{id} replayed");
        assert!(!crate::derive::needs::needy(&listed, Some(id)).contains(id), "{id} replayed");
        assert!(crate::derive::needs::need_of(&listed, id, None).is_some() && crate::derive::needs::needy(&listed, None).contains(id), "{id} listed");
    }
}

#[test]
fn a_sessions_open_asks_make_the_need_its_card_shows() {
    let request = |v: Value| -> crate::catalog::OpenRequest { serde_json::from_value(v).unwrap() };
    let w = world(vec![session("lead", json!({})), session("gone", json!({"archived": true}))]);
    let two = request(json!({"id": "a1", "kind": "ask", "title": "Which story first?", "questions": [{"question": "Story?"}, {"question": "Angle?"}]}));
    let need = w.request_need("lead", &[&two]).unwrap();
    assert_eq!((need.kind, need.wanted(), need.title.as_str(), need.target.clone()), (NeedKind::Question, "Answer 2 questions".to_string(), "Which story first?", Target::Session("lead".into())));
    let approval = request(json!({"id": "r1", "kind": "approval", "title": "Run git push"}));
    assert!(w.request_need("lead", &[&approval]).is_none(), "a permission's route is the daemon's to say, so a card read doesn't make one a need");
    assert_eq!(w.request_need("lead", &[&approval, &two]).map(|n| n.title), Some("Which story first?".into()), "beside an ask, the need is the ask");
    let question = request(json!({"id": "q1", "kind": "question", "questions": [{"question": "Which plan?"}]}));
    assert_eq!(w.request_need("lead", &[&approval, &question]).map(|n| (n.kind, n.title)), Some((NeedKind::Question, "Which plan?".into())), "a question asked mid-turn is a question too");
    let replaced = request(json!({"id": "a3", "kind": "ask", "title": "Old", "replacedBy": "lead2"}));
    assert!(w.request_need("lead", &[&replaced]).is_none(), "a replaced lead's request no longer needs the person");
    let ask = request(json!({"id": "a2", "kind": "ask", "title": "Which plan?"}));
    assert!(w.request_need("gone", &[&ask]).is_none() && w.request_need("nobody", &[&ask]).is_none());
    let untitled = request(json!({"id": "a4", "kind": "ask", "questions": [{"question": "Which governor?"}]}));
    assert_eq!(w.request_need("lead", &[&untitled]).map(|n| n.title), Some("Which governor?".into()), "a request with no title is named by its question");
}

#[test]
fn an_archived_session_asks_nothing_and_is_not_shown_working() {
    let w = world(vec![session("kept", json!({"status": "busy"})), session("put-away", json!({"archived": true, "status": "busy"}))]);
    let ask = |id: &str| crate::derive::asks::Ask { session: id.into(), header: String::new(), question: "Ship it?".into(), options: Vec::new(), at: AT.into(), answer: None };
    assert!(w.ask_need(&ask("kept")).is_some());
    assert!(w.ask_need(&ask("put-away")).is_none(), "a replayed question on an archived session is not a need");
    let live = |id: &str| crate::derive::sessions::live(w.session(id).unwrap(), &[]);
    assert!(live("kept") && !live("put-away"), "an archived session left busy is not shown working");
}

#[test]
fn an_archived_session_with_leftover_attention_or_a_decision_is_not_a_need() {
    let w = world(vec![session("put-away", json!({"archived": true, "attention": {"kind": "request", "reason": "Which port?"}, "waitingOn": {"kind": "question", "id": "q"}}))]);
    assert!(sessions_of(w.needs()).is_empty(), "leftover attention on an archived session is not a need");
    let inbox = Inbox { decisions: vec![Decision { session_id: "put-away".into(), group: "waiting".into(), kind: "ask".into(), reason: "Which port?".into(), ..Default::default() }], ..Default::default() };
    assert!(sessions_of(w.needs_with(Some(&inbox))).is_empty(), "an older decision about an archived session is not a need");
}

#[test]
fn a_failed_read_of_this_computer_keeps_what_its_daemon_last_said() {
    use crate::decisions::{Page, Part, Read, Unread};
    let waits = |text: &str| json!({"endTurn": {"headline": text, "endedAt": AT, "waitingOn": text, "turnId": "t1"}, "turnState": {"state": "waiting_person", "reason": text, "source": "endTurn"}});
    let mut asking = waits("OK to change the shared config?");
    asking["attention"] = json!({"kind": "turn", "reason": "OK to change the shared config?"});
    let mut dismissed = waits("Say whether to set up a weekly trend check");
    dismissed["setAside"] = json!("turn");
    let w = world(vec![session("asking", asking), session("dismissed", dismissed)]);
    let page: Page = serde_json::from_value(json!({"decisions": [{"group": "waiting", "key": "turn:asking:t1", "sessionId": "asking", "kind": "turn", "reason": "OK to change the shared config?", "since": AT}], "leadHandling": []})).unwrap();
    let shown = |inbox: &Inbox| -> Vec<(String, NeedKind, Group)> {
        w.needs_with(Some(inbox)).into_iter().filter_map(|n| match n.target {
            Target::Session(id) => Some((id, n.kind, n.group)),
            _ => None,
        }).collect()
    };
    let now = std::time::Instant::now;
    let answered = Inbox::merged(None, Read::Part(Part::of("", "", "h1", Ok(page))), now());
    let want = [("asking".to_string(), NeedKind::Waiting, Group::Waiting)];
    assert_eq!(shown(&answered), want);
    let mut inbox = answered;
    for _ in 0..3 {
        inbox = Inbox::merged(Some(&inbox), Read::Part(Part::of("", "", "h1", Err(Unread::Failed))), now());
        assert_eq!(shown(&inbox), want, "a timed-out read neither brings back a dismissed wait nor regroups the one still waiting");
        assert_eq!(inbox.notes, ["This computer didn't answer this time, so what it last sent is shown."]);
    }
}

#[test]
fn a_computer_never_read_shows_no_wait_the_person_dismissed() {
    let mut dismissed = json!({"endTurn": {"headline": "Send the reply", "endedAt": AT, "waitingOn": "Send the reply", "turnId": "t1"}, "turnState": {"state": "waiting_person", "source": "endTurn"}});
    dismissed["setAside"] = json!("turn");
    let mut waiting = json!({"endTurn": {"headline": "Pick a name", "endedAt": AT, "waitingOn": "Pick a name", "turnId": "t1"}, "turnState": {"state": "waiting_person", "source": "endTurn"}});
    waiting["attention"] = json!({"kind": "turn", "reason": "Pick a name"});
    let got: Vec<(String, NeedKind)> = needs(vec![session("dismissed", dismissed), session("waiting", waiting)]).into_iter().map(|n| (n.0, n.1)).collect();
    assert_eq!(got, [("waiting".to_string(), NeedKind::Waiting)]);
}

#[test]
fn a_stop_with_no_reason_is_named_by_what_the_chat_shows_then_by_the_chat() {
    let stopped = |id: &str, label: &str| session(id, json!({"name": format!("Chat {id}"), "attention": {"kind": "stopped", "reason": ""}, "display": {"kind": "stopped", "label": label}}));
    let shown = needs(vec![stopped("a", "Which branch should I use?"), stopped("b", "")]);
    let title = |id: &str| shown.iter().find(|n| n.0 == id).map(|n| n.2.clone()).unwrap_or_else(|| panic!("{id} needs you"));
    assert_eq!(title("a"), "Which branch should I use?", "the chat's own line names the card");
    assert_eq!(title("b"), "Chat b", "with nothing else to say, the chat's name does");
    assert!(shown.iter().all(|n| !n.2.trim().is_empty()), "no card is left without a title: {shown:?}");
}

#[test]
fn a_review_with_no_title_and_no_local_item_is_named_by_its_item() {
    let w = world(vec![session("s", json!({}))]);
    let untitled = Decision { key: "review:repo:o/r:r-W5".into(), group: "review".into(), work_item: "r-W5".into(), ledger_key: "repo:o/r".into(), host: "h2".into(), ..Default::default() };
    let inbox = Inbox { decisions: vec![untitled], read: vec!["h2".into()], ..Default::default() };
    let needs = w.needs_with(Some(&inbox));
    let review = needs.iter().find(|n| n.target == Target::Work(WorkKey::new("repo:o/r", "r-W5"))).expect("the review needs you");
    assert_eq!(review.title, "Work item W5", "an untitled review still has a name");
}
