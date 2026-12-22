use std::collections::HashSet;

use serde_json::{Value, json};

use super::*;

const NOW: &str = "2026-11-24T12:00:00Z";

fn session(id: &str, extra: Value) -> Value {
    let mut s = json!({"id": id, "name": id, "lastActive": "2026-11-24T11:50:00Z", "project": {"id": "p", "name": "P"}, "display": {"kind": "idle"}});
    s.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s
}

fn said(at: &str, text: &str) -> Value {
    json!({"id": at, "kind": "message", "role": "user", "text": text, "timestamp": at})
}

fn world(v: Value) -> World {
    let mut base = json!({"updatedAt": NOW, "projects": [{"id": "p", "displayName": "P"}]});
    base.as_object_mut().unwrap().extend(v.as_object().unwrap().clone());
    World::from_json(&base.to_string()).unwrap()
}

#[test]
fn hands_on_skips_first_prompts_agent_messages_and_agent_started_sessions() {
    let w = world(json!({
        "sessions": [session("steered", json!({})), session("first-only", json!({})), session("relayed", json!({})), session("worker", json!({"startedBy": "steered"})), session("helper", json!({"subagent": {}}))],
        "transcripts": {
            "steered": [said("2026-11-24T10:00:00Z", "start"), said("2026-11-24T11:45:00Z", "try again")],
            "first-only": [said("2026-11-24T11:55:00Z", "start")],
            "relayed": [said("2026-11-24T10:00:00Z", "start"), said("2026-11-24T11:55:00Z", "<cross-session-message from=x>hi"), said("2026-11-24T11:56:00Z", "[from @lead] hi")],
            "worker": [said("2026-11-24T11:00:00Z", "start"), said("2026-11-24T11:55:00Z", "go")],
            "helper": [said("2026-11-24T11:00:00Z", "start"), said("2026-11-24T11:55:00Z", "go")]
        }
    }));
    let ids: Vec<&str> = w.hands_on(&[]).iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["steered"]);
}

#[test]
fn a_pinned_session_stays_hands_on_after_the_person_goes_quiet() {
    let w = world(json!({
        "sessions": [session("quiet", json!({})), session("steered", json!({}))],
        "transcripts": {"steered": [said("2026-11-24T10:00:00Z", "start"), said("2026-11-24T11:45:00Z", "go")]}
    }));
    let ids: Vec<&str> = w.hands_on(&["quiet".into()]).iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["quiet", "steered"]);
}

#[test]
fn a_worker_started_by_a_worker_is_listed_under_it() {
    let w = world(json!({"sessions": [session("lead", json!({})), session("worker", json!({"startedBy": "lead"})), session("helper", json!({"startedBy": "worker"}))]}));
    let rows: Vec<(&str, u8)> = w.ordered_with_crew(w.sessions.iter().collect(), &HashSet::new()).into_iter().map(|(s, d)| (s.id.as_str(), d)).collect();
    assert_eq!(rows, [("lead", 0), ("worker", 1), ("helper", 2)]);
}

#[test]
fn the_timeline_marks_a_move_back_to_an_earlier_phase() {
    let w = world(json!({"ledgers": {"p": [{"id": "p-W1", "state": "in_progress", "timeline": [
        {"at": "2026-11-24T09:00:00Z", "kind": "state", "state": "in_review"},
        {"at": "2026-11-24T10:00:00Z", "kind": "dep"},
        {"at": "2026-11-24T11:00:00Z", "kind": "state", "state": "in_progress"}
    ]}]}}));
    let steps = timeline::timeline(&w.work[&WorkKey::new("p", "p-W1")], 10);
    let shown: Vec<(&str, bool)> = steps.iter().map(|s| (s.what.as_str(), s.moved_back)).collect();
    assert_eq!(shown, [("Moved back to In progress", true), ("Moved to In review", false)]);
}

#[test]
fn a_review_past_the_window_still_waits_on_you_in_needs_and_on_the_board_but_leaves_the_digest() {
    let review = |id: &str, at: &str| json!({"id": id, "state": "in_review", "timeline": [{"at": at, "kind": "state", "state": "in_review"}]});
    let w = world(json!({
        "sessions": [session("s", json!({}))],
        "ledgers": {"p": [review("p-W1", "2026-11-24T09:00:00Z"), review("p-W2", "2026-11-20T09:00:00Z")]}
    }));
    let needs: Vec<Target> = w.needs().into_iter().map(|n| n.target).collect();
    assert_eq!(needs, [Target::Work(WorkKey::new("p", "p-W2")), Target::Work(WorkKey::new("p", "p-W1"))]);
    let board = w.board("p");
    assert_eq!(board.lanes[0].iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["p-W1", "p-W2"]);
    let recap: Vec<Target> = w.digest(w.project("p").unwrap(), 24.0 * 30.0).into_iter().filter(|l| l.kind == Happened::Waiting).map(|l| l.target).collect();
    assert_eq!(recap, [Target::Work(WorkKey::new("p", "p-W1"))], "the recap keeps only recent reviews");
}

#[test]
fn an_ended_worker_is_named_by_its_alias() {
    let w = world(json!({"actors": {"gone": {"alias": "fixer", "surface": "codex"}, "nameless": {"surface": "codex"}}}));
    assert_eq!(w.name_of("gone"), "@fixer");
    assert_eq!(w.name_of("nameless"), "Codex namele");
}

#[test]
fn ties_resolve_the_same_way_on_every_load() {
    let item = |id: &str, state: &str, at: &str| json!({"id": id, "text": "Same title", "state": state, "priority": "P1", "timeline": [{"at": at, "kind": "state", "state": state}]});
    let mut rows = Vec::new();
    for i in 0..6 {
        rows.push(item(&format!("p-R{i}"), "ready", "2026-11-24T10:00:00Z"));
        rows.push(item(&format!("p-V{i}"), "in_review", "2026-11-24T10:00:00Z"));
        rows.push(item(&format!("p-D{i}"), "done", "2026-11-24T10:00:00Z"));
    }
    let snapshot = json!({"sessions": [session("s", json!({}))], "ledgers": {"p": rows}});
    let order = || {
        let w = world(snapshot.clone());
        let p = w.project("p").unwrap().clone();
        let needs: Vec<Target> = w.needs().into_iter().map(|n| n.target).collect();
        let digest: Vec<Target> = w.digest(&p, WINDOW_HOURS).into_iter().map(|l| l.target).collect();
        let next: Vec<String> = w.board("p").lanes[2].iter().map(|x| x.id.clone()).collect();
        (needs, digest, next)
    };
    let first = order();
    assert_eq!(first.2, (0..6).map(|i| format!("p-R{i}")).collect::<Vec<_>>());
    for _ in 0..16 {
        assert_eq!(order(), first);
    }
}

fn asks(at: &str) -> Value {
    json!({"endTurn": {"headline": "Which branch should this land on?", "at": at}, "attention": {"kind": "ask", "reason": "Which branch should this land on?"}, "ask": {"askedAt": at}})
}

fn with(mut a: Value, b: Value) -> Value {
    a.as_object_mut().unwrap().extend(b.as_object().unwrap().clone());
    a
}

#[test]
fn needs_hold_up_work_only_when_something_running_waits_on_you() {
    let at = "2026-11-24T11:00:00Z";
    let w = world(json!({
        "sessions": [
            session("request", with(asks(at), json!({"attention": {"kind": "request"}}))),
            session("permission", with(asks(at), json!({"attention": {"kind": "permission"}}))),
            session("stalled", with(asks(at), json!({"turnState": {"state": "waiting_person"}}))),
            session("running", with(asks(at), json!({"status": "busy"}))),
            session("worker", with(asks(at), json!({"startedBy": "lead"}))),
            session("holder", with(asks(at), json!({"heldWork": [{"itemId": "p-W1", "projectKey": "p", "state": "ready"}]}))),
            session("queued", with(asks(at), json!({"queueCount": 2}))),
            session("idle", asks(at)),
            session("parked", with(asks(at), json!({"heldWork": [{"itemId": "p-W3", "projectKey": "p", "state": "in_progress"}]}))),
            session("lead", json!({})),
            session("finished", json!({"turnCompletion": {"headline": "Wrote the migration", "outcome": "finished", "at": "2026-11-24T11:59:00Z"}})),
        ],
        "ledgers": {"p": [
            {"id": "p-W1", "text": "Held", "state": "in_progress", "timeline": [{"at": at, "kind": "state", "state": "in_progress"}]},
            {"id": "p-W2", "text": "Review me", "state": "in_review", "timeline": [{"at": at, "kind": "state", "state": "in_review"}]},
            {"id": "p-W3", "text": "Parked", "state": "blocked", "timeline": [{"at": at, "kind": "state", "state": "blocked"}]}
        ]}
    }));
    let needs = w.needs();
    let of = |g: Group| -> Vec<String> {
        let mut ids: Vec<String> = needs.iter().filter(|n| n.group == g).map(|n| match &n.target {
            Target::Session(id) | Target::Project(id) => id.clone(),
            Target::Work(k) => k.id.clone(),
        }).collect();
        ids.sort();
        ids
    };
    assert_eq!(of(Group::Holding), ["holder", "permission", "queued", "request", "running", "stalled", "worker"]);
    assert_eq!(of(Group::Waiting), ["idle", "p-W2", "parked"], "a turn that just finished waits on no one");
    let first_waiting = needs.iter().position(|n| n.group == Group::Waiting).unwrap();
    assert!(needs[first_waiting..].iter().all(|n| n.group == Group::Waiting), "groups interleave");
}

#[test]
fn what_arrived_after_you_looked_goes_above_the_cut() {
    let w = world(json!({"sessions": [
        session("old-q", asks("2026-11-24T09:00:00Z")),
        session("new-q", asks("2026-11-24T11:30:00Z")),
        session("old-done", asks("2026-11-24T08:00:00Z")),
    ]}));
    let ids = |needs: &[Need]| -> Vec<String> { needs.iter().map(|n| match &n.target { Target::Session(id) => id.clone(), other => format!("{other:?}") }).collect() };
    let mut needs = w.needs();
    assert_eq!(ids(&needs), ["old-done", "old-q", "new-q"]);
    let looked = Some("2026-11-24T10:00:00Z");
    needs::arrange(&mut needs, looked);
    assert_eq!(ids(&needs), ["new-q", "old-done", "old-q"]);
    assert!(needs::is_new(&needs[0].at, looked) && !needs[1..].iter().any(|n| needs::is_new(&n.at, looked)));
    needs::arrange(&mut needs, None);
    assert_eq!(ids(&needs), ["old-done", "old-q", "new-q"]);
}

#[test]
fn since_you_left_reaches_back_to_when_you_looked() {
    let w = world(json!({
        "sessions": [session("s", json!({}))],
        "ledgers": {"p": [
            {"id": "p-A", "text": "Shipped long ago", "state": "done", "timeline": [{"at": "2026-11-23T20:00:00Z", "kind": "state", "state": "done"}]},
            {"id": "p-B", "text": "Shipped before you looked", "state": "done", "timeline": [{"at": "2026-11-24T09:00:00Z", "kind": "state", "state": "done"}]},
            {"id": "p-C", "text": "Shipped after", "state": "done", "timeline": [{"at": "2026-11-24T11:00:00Z", "kind": "state", "state": "done"}]},
            {"id": "p-D", "text": "Still waiting", "state": "in_review", "timeline": [{"at": "2026-11-24T08:00:00Z", "kind": "state", "state": "in_review"}]}
        ]}
    }));
    let p = w.project("p").unwrap().clone();
    let text = |lines: &[&Line]| -> Vec<String> { lines.iter().map(|l| l.text.clone()).collect() };
    assert_eq!(w.window(None), WINDOW_HOURS);
    assert_eq!(w.window(Some("not a time")), WINDOW_HOURS);
    let looked = Some("2026-11-24T10:00:00Z");
    assert_eq!(w.window(looked), 2.0);
    let lines = w.digest(&p, w.window(looked));
    let (new, old) = digest::cut(lines.iter().collect(), looked);
    assert_eq!(text(&new), ["Shipped after"]);
    assert_eq!(text(&old), ["Still waiting"]);
    let all = w.digest(&p, w.window(None));
    let (new, old) = digest::cut(all.iter().collect(), None);
    assert!(new.is_empty());
    assert_eq!(text(&old), ["Shipped after", "Shipped before you looked", "Still waiting"]);
}

#[test]
fn jump_finds_every_listed_session_with_or_without_a_project() {
    let w = world(json!({"sessions": [
        session("busyprobe", json!({"project": null})),
        session("helper-run", json!({"project": null, "alias": "probe-helper", "name": "<task>"})),
        session("old-probe", json!({"archived": true})),
        session("closed-probe", json!({"display": {"kind": "idle", "label": "Closed"}})),
        session("other", json!({}))
    ]}));
    let found = |q: &str| -> Vec<Target> { w.jump(q, &[], &[], true).into_iter().filter(|h| h.group == "Sessions").map(|h| h.target).collect() };
    assert_eq!(found("busyprobe"), [Target::Session("busyprobe".into())]);
    assert_eq!(found("probe-helper"), [Target::Session("helper-run".into())]);
    assert_eq!(found("old-probe"), [Target::Session("old-probe".into())]);
    assert_eq!(found("closed-probe"), [Target::Session("closed-probe".into())], "a closed session is found by name");
    assert!(!found("").contains(&Target::Session("closed-probe".into())), "closed sessions don't crowd the list before you type");
    let hit = w.jump("busyprobe", &[], &[], true).into_iter().find(|h| h.group == "Sessions").unwrap();
    assert_eq!(hit.badge, "No project");
}

#[test]
fn jump_adds_the_daemons_matches_it_does_not_already_list() {
    let w = world(json!({"sessions": [session("listed-probe", json!({}))]}));
    let found: Vec<crate::catalog::Session> = vec![
        serde_json::from_value(json!({"id": "listed-probe", "surface": "claude", "name": "Listed"})).unwrap(),
        serde_json::from_value(json!({"id": "dead1", "surface": "claude", "name": "Ended work", "alias": "dead1", "display": {"kind": "offline", "label": "Offline"}})).unwrap(),
        serde_json::from_value(json!({"id": "ghost", "surface": "claude", "name": "<task-notification>"})).unwrap(),
    ];
    let hits = w.jump_found(&found, &[], |id| w.session(id).is_some());
    let shown: Vec<(&str, String, String)> = hits.iter().map(|(h, x)| (x.id.as_str(), h.title.clone(), h.status.clone())).collect();
    assert_eq!(shown, [("dead1", "@dead1".to_string(), "Idle".to_string())]);
}

#[test]
fn jump_finds_a_session_by_a_word_only_in_its_last_reply_headline_or_held_work() {
    let reply = json!({"id": "r", "kind": "message", "role": "assistant", "text": "Done.\n\nThe flamingo check passed.", "timestamp": "2026-11-24T11:40:00Z"});
    let w = world(json!({
        "sessions": [
            session("replied", json!({})),
            session("asked", json!({"attention": {"kind": "question", "reason": "Pick one"}, "endTurn": {"headline": "Pick one\n| walrus | ready |", "endedAt": "2026-11-24T11:30:00Z"}})),
            session("holding", json!({"heldWork": [{"text": "First item"}, {"text": "Second: the pelican fix"}]})),
            session("twice", json!({"endTurn": {"headline": "Newer turn", "endedAt": "2026-11-24T11:45:00Z"}, "turnCompletion": {"turnId": "t", "headline": "Older otter turn", "outcome": "done", "at": "2026-11-24T11:00:00Z"}}))
        ],
        "transcripts": {"replied": [reply]}
    }));
    let ids = |q: &str| w.jump(q, &[], &[], true).into_iter().filter(|h| h.group == "Sessions").map(|h| h.title).collect::<Vec<_>>();
    assert_eq!(ids("flamingo"), ["replied"]);
    assert_eq!(ids("walrus"), ["asked"]);
    assert_eq!(ids("pelican"), ["holding"]);
    assert_eq!(ids("OTTER"), ["twice"]);
    assert!(ids("narwhal").is_empty());
}

#[test]
fn a_session_name_with_line_breaks_reads_as_one_line_and_is_found_with_spaces() {
    let w = world(json!({"sessions": [session("broken", json!({"name": "Fix the\nimporter\n\nnow"})), session("named", json!({"name": "x", "alias": "scout"}))]}));
    let x = w.session("broken").unwrap();
    assert_eq!((x.title(), w.title(x)), ("Fix the importer now".to_string(), "Fix the importer now".to_string()));
    let hits = w.jump("the importer now", &[], &[], true);
    assert_eq!(hits.iter().filter(|h| h.group == "Sessions").map(|h| h.title.as_str()).collect::<Vec<_>>(), ["Fix the importer now"]);
    let found: Vec<crate::catalog::Session> = vec![serde_json::from_value(json!({"id": "old", "surface": "claude", "name": "Old\nwork"})).unwrap()];
    assert_eq!(w.jump_found(&found, &[], |_| false)[0].0.title, "Old work");
}

#[test]
fn jump_says_a_daemon_match_is_archived() {
    let w = world(json!({"sessions": []}));
    let found: Vec<crate::catalog::Session> = vec![serde_json::from_value(json!({"id": "old", "surface": "claude", "name": "Old work", "archived": true})).unwrap()];
    let hits = w.jump_found(&found, &[], |_| false);
    assert_eq!(hits.iter().map(|(h, _)| h.status.as_str()).collect::<Vec<_>>(), ["Archived"]);
}

#[test]
fn jump_basis_moves_only_when_a_session_or_project_comes_goes_or_changes_name() {
    let w = world(json!({"sessions": [session("a", json!({})), session("b", json!({}))]}));
    let basis = w.jump_basis();
    let changed = |f: &dyn Fn(&mut World)| {
        let mut w = world(json!({"sessions": [session("a", json!({})), session("b", json!({}))]}));
        f(&mut w);
        w.jump_basis()
    };
    assert_eq!(changed(&|w| std::sync::Arc::make_mut(&mut w.sessions).reverse()), basis, "order");
    assert_eq!(changed(&|w| std::sync::Arc::make_mut(&mut w.sessions)[0].last_active = "2026-11-24T11:59:00Z".into()), basis, "activity");
    assert_ne!(changed(&|w| std::sync::Arc::make_mut(&mut w.sessions).truncate(1)), basis, "a session leaves");
    assert_ne!(changed(&|w| std::sync::Arc::make_mut(&mut w.sessions)[1].archived = true), basis, "a session is archived");
    assert_ne!(changed(&|w| std::sync::Arc::make_mut(&mut w.sessions)[0].name = "renamed".into()), basis, "a session is renamed");
    assert_ne!(changed(&|w| std::sync::Arc::make_mut(&mut w.sessions)[0].alias = Some("a1".into())), basis, "a session gets an alias");
    assert_ne!(changed(&|w| std::sync::Arc::make_mut(&mut w.sessions)[0].project = None), basis, "a session leaves its project");
    assert_ne!(changed(&|w| w.projects[0].name = "Renamed".into()), basis, "a project is renamed");
    assert_ne!(changed(&|w| w.projects.clear()), basis, "a project leaves");
}

#[test]
fn jump_lists_every_match_when_you_search_and_three_a_group_when_you_dont() {
    let w = world(json!({"sessions": [
        session("probe-1", json!({"project": null})),
        session("probe-2", json!({})),
        session("probe-3", json!({})),
        session("probe-4", json!({"project": null})),
        session("probe-5", json!({}))
    ]}));
    let sessions = |q: &str| w.jump(q, &[], &[], true).into_iter().filter(|h| h.group == "Sessions").count();
    assert_eq!(sessions("probe"), 5);
    assert_eq!(sessions(""), 3);
}

#[test]
fn jump_orders_work_by_the_step_it_shows_and_merged_review_work_stays_your_move() {
    let item = |id: &str, phase: &str, at: &str| json!({"id": id, "text": id, "state": "in_review", "phase": phase, "timeline": [{"at": at, "kind": "state", "state": "in_review"}]});
    let w = world(json!({"ledgers": {"p": [item("p-W1", "ship", "2026-11-24T09:00:00Z"), item("p-W2", "check", "2026-11-24T11:00:00Z")]}}));
    let rows: Vec<String> = w.jump("p-W", &[], &[], true).into_iter().filter(|h| h.group == "Work").map(|h| h.status).collect();
    assert_eq!(rows, ["Ship · your move · P", "Check · your move · P"]);
}

#[test]
fn work_carries_the_ledger_key_the_daemon_gives_its_project() {
    let w = world(json!({
        "projects": [{"id": "p-1", "displayName": "P", "ledgerKey": "shared:x"}, {"id": "repo:github.com/o/r", "displayName": "R"}],
        "ledgers": {"p-1": [{"id": "x-W1", "state": "open"}], "repo:github.com/o/r": [{"id": "r-W1", "state": "open"}]}
    }));
    assert_eq!(w.work[&WorkKey::new("shared:x", "x-W1")].project, "p-1");
    assert_eq!(w.work[&WorkKey::new("shared:x", "x-W1")].ledger_key(), "shared:x");
    assert_eq!(w.work[&WorkKey::new("repo:github.com/o/r", "r-W1")].ledger_key(), "repo:github.com/o/r");
}

#[test]
fn two_ledgers_with_the_same_id_keep_both_items_apart() {
    let at = "2026-11-24T11:00:00Z";
    let item = |text: &str, state: &str| json!({"id": "widget-W1", "text": text, "state": state, "timeline": [{"at": at, "kind": "state", "state": state}]});
    let w = world(json!({
        "projects": [{"id": "a", "displayName": "A", "ledgerKey": "repo:a/widget"}, {"id": "b", "displayName": "B", "ledgerKey": "repo:b/widget"}],
        "sessions": [
            session("holds-a", json!({"project": {"id": "a", "name": "A"}, "heldWork": [{"itemId": "widget-W1", "projectKey": "repo:a/widget", "state": "in_progress"}], "prs": [{"number": 1, "url": "https://github.com/a/widget/pull/1", "item": "widget-W1", "itemLedger": "repo:a/widget", "state": "open", "watch": true, "checks": "passing"}]})),
            session("holds-b", json!({"project": {"id": "b", "name": "B"}, "heldWork": [{"itemId": "widget-W1", "projectKey": "repo:b/widget", "state": "in_review"}], "prs": [{"number": 2, "url": "https://github.com/b/widget/pull/2", "item": "widget-W1", "itemLedger": "repo:b/widget", "state": "open", "watch": true, "checks": "failing"}]}))
        ],
        "ledgers": {"a": [item("Fix the A widget", "in_progress")], "b": [item("Review the B widget", "in_review")]}
    }));
    let (a, b) = (WorkKey::new("repo:a/widget", "widget-W1"), WorkKey::new("repo:b/widget", "widget-W1"));
    assert_eq!((w.work[&a].text.as_str(), w.work[&a].project.as_str()), ("Fix the A widget", "a"));
    assert_eq!((w.work[&b].text.as_str(), w.work[&b].project.as_str()), ("Review the B widget", "b"));
    assert_eq!(w.board("a").lanes[1].iter().map(|x| x.text.as_str()).collect::<Vec<_>>(), ["Fix the A widget"]);
    assert_eq!(w.board("b").lanes[0].iter().map(|x| x.text.as_str()).collect::<Vec<_>>(), ["Review the B widget"]);
    assert_eq!(w.needs().into_iter().filter_map(|n| match n.target { Target::Work(k) => Some(k), _ => None }).collect::<Vec<_>>(), [b.clone()]);
    let mut hits: Vec<Target> = w.jump("widget", &[], &[], true).into_iter().filter(|h| h.group == "Work").map(|h| h.target).collect();
    hits.sort();
    assert_eq!(hits, [Target::Work(a.clone()), Target::Work(b.clone())]);
    let held = |id: &str| w.session(id).unwrap().primary_work(None).map(|h| w.work[&h.key()].text.clone());
    assert_eq!(held("holds-a").as_deref(), Some("Fix the A widget"));
    assert_eq!(held("holds-b").as_deref(), Some("Review the B widget"));
    assert_eq!(w.group(w.session("holds-b").unwrap()), Group::Waiting, "B's held item is in review, not A's in progress");
    let prs = |k: &WorkKey| w.item_prs(&w.work[k]).iter().map(|p| p.number).collect::<Vec<_>>();
    assert_eq!((prs(&a), prs(&b)), (vec![1], vec![2]), "each item's PR is its own ledger's");
    assert_eq!(w.work_pr(&w.work[&a], &[], None).map(|p| p.number), Some(1), "A's page doesn't open B's failing PR");
    assert_eq!(w.failing_pr(&w.work[&b]).map(|p| p.number), Some(2));
    let mut released = w;
    for x in std::sync::Arc::make_mut(&mut released.sessions) {
        x.held_work.clear();
    }
    let prs = |k: &WorkKey| released.item_prs(&released.work[k]).iter().map(|p| p.number).collect::<Vec<_>>();
    assert_eq!((prs(&a), prs(&b)), (vec![1], vec![2]), "once released, each PR still names its own item's ledger");
    for x in std::sync::Arc::make_mut(&mut released.sessions) {
        for p in &mut x.prs {
            p.item_ledger = None;
        }
    }
    let prs = |k: &WorkKey| released.item_prs(&released.work[k]).iter().map(|p| p.number).collect::<Vec<_>>();
    assert_eq!((prs(&a), prs(&b)), (vec![], vec![]), "a PR naming its item by id alone ties neither item to a guess");
    for t in [Target::Work(a), Target::Work(b)] {
        assert_eq!(menubar::target_of(&menubar::item_id(&t)), Some(t));
    }
}

#[test]
fn a_busy_session_waiting_on_a_form_needs_you_and_is_not_moving() {
    let form = json!({"status": "busy", "display": {"kind": "waiting", "label": "Waiting on you", "detail": "Answer in Agenthail"}, "attention": {"kind": "request", "reason": "Answer in Agenthail"}});
    let w = world(json!({"sessions": [session("asking", form), session("works", json!({"status": "busy", "display": {"kind": "working"}}))]}));
    let moving: Vec<&str> = w.moving(&[], &[]).iter().map(|s| s.id.as_str()).collect();
    assert_eq!(moving, ["works"]);
    let needs: Vec<Target> = w.needs().into_iter().map(|n| n.target).collect();
    assert_eq!(needs, [Target::Session("asking".into())]);
    let hits = w.jump("", &[], &[], true);
    assert!(hits.iter().any(|h| h.title == "P" && h.status.starts_with("1 working")), "{:?}", hits.iter().map(|h| &h.status).collect::<Vec<_>>());
    let found: Vec<crate::catalog::Session> = ["asking", "works"].iter().map(|id| w.session(id).unwrap().clone()).collect();
    let status: Vec<String> = w.jump_found(&found, &[], |_| false).into_iter().map(|(h, _)| h.status).collect();
    assert!(status[0].starts_with("Needs you") && status[1].starts_with("Working"), "{status:?}");
}

#[test]
fn the_sessions_working_filter_leaves_out_a_session_waiting_on_a_form() {
    let form = json!({"status": "busy", "display": {"kind": "waiting", "label": "Waiting on you", "detail": "Answer in Agenthail"}, "attention": {"kind": "request", "reason": "Answer in Agenthail"}});
    let w = world(json!({"sessions": [session("asking", form), session("works", json!({"status": "busy", "display": {"kind": "working"}}))]}));
    let none = std::collections::HashSet::new();
    let (asking, works) = (w.session("asking").unwrap(), w.session("works").unwrap());
    assert!(!super::sessions::in_filter(1, asking, &none));
    assert!(super::sessions::in_filter(1, works, &none));
    assert!(super::sessions::in_filter(2, asking, &none));
    assert!(!super::sessions::in_filter(2, works, &none));
    assert_eq!((super::sessions::rank(asking, &none), super::sessions::rank(works, &none)), (0, 1));
}

#[test]
fn a_session_waiting_on_a_form_counts_as_needing_you_and_not_as_working() {
    let form = json!({"status": "busy", "display": {"kind": "waiting", "label": "Waiting on you", "detail": "Answer in Agenthail"}, "attention": {"kind": "request", "reason": "Answer in Agenthail"}});
    let w = world(json!({"sessions": [session("asking", form), session("works", json!({"status": "busy", "display": {"kind": "working"}}))]}));
    let asking = w.session("asking").unwrap();
    assert!(asking.waits_on_person() && !super::sessions::moving(asking));
    assert_eq!(w.working(&HashSet::new()), 1);
    assert_eq!(super::sessions::busy_by_project(&w.sessions, &HashSet::new()), [("p".to_string(), "P".to_string(), 1)]);
    let end = super::turn_end::turn_end(asking, false);
    assert!(end.needs_you && end.label == "Needs you");
}

#[test]
fn a_request_left_by_a_replaced_lead_does_not_need_you() {
    let replaced = json!({"status": "busy", "display": {"kind": "waiting", "label": "Waiting on you", "detail": "Answer in Agenthail"}, "attention": {"kind": "replacedRequest", "reason": "Answer in Agenthail"}});
    let w = world(json!({"sessions": [session("old-lead", replaced)]}));
    let x = w.session("old-lead").unwrap();
    let none = HashSet::new();
    assert!(!x.waits_on_person());
    assert_ne!(x.state(w.now), crate::catalog::State::NeedsYou);
    assert!(w.needs().is_empty());
    assert!(!super::sessions::in_filter(2, x, &none));
    assert!(!super::sessions::in_filter(1, x, &none) && super::sessions::in_filter(3, x, &none), "blocked on a prompt is not working");
    assert!(!super::sessions::moving(x) && w.moving(&[], &[]).is_empty() && w.working(&none) == 0);
    assert_eq!(super::sessions::rank(x, &none), 2);
    assert!(!super::turn_end::turn_end(x, false).needs_you);
    assert_eq!(x.state(w.now), crate::catalog::State::Idle);
    assert!(x.visible(w.now));
    let bar = super::menubar::MenuBar::build(&w, &[]);
    assert!(bar.working.is_empty() && bar.recent.len() == 1);
}

#[test]
fn a_plain_working_session_counts_as_working_and_not_as_needing_you() {
    let w = world(json!({"sessions": [session("works", json!({"status": "busy", "display": {"kind": "working", "label": "Working"}}))]}));
    let x = w.session("works").unwrap();
    let none = HashSet::new();
    assert!(!x.waits_on_person() && super::sessions::moving(x));
    assert_eq!(w.working(&none), 1);
    assert!(w.needs().is_empty());
    assert!(super::sessions::in_filter(1, x, &none) && !super::sessions::in_filter(2, x, &none));
}

#[test]
fn working_matches_the_daemons_running_sessions() {
    let w = world(json!({"sessions": [
        session("parent", json!({"observedSubagents": {"count": 1, "working": 1}})),
        session("finishing", json!({"display": {"kind": "finishing"}})),
        session("decided", json!({"display": {"kind": "finishing"}})),
        session("quiet", json!({"observedSubagents": {"count": 1, "working": 0}}))
    ]}));
    let needy: HashSet<String> = ["decided".to_string()].into();
    let shown = |filter| w.sessions.iter().filter(|x| super::sessions::in_filter(filter, x, &needy)).map(|x| x.id.as_str()).collect::<Vec<_>>();
    assert_eq!(shown(1), ["parent", "finishing"]);
    assert_eq!(shown(2), ["decided"]);
    assert_eq!(shown(3), ["quiet"]);
    assert_eq!(w.working(&needy), 2);
    assert_eq!(super::sessions::busy_by_project(&w.sessions, &needy), [("p".to_string(), "P".to_string(), 2)]);
}

#[test]
fn a_busy_session_the_inbox_lists_as_needing_you_shows_nowhere_as_working() {
    let w = world(json!({"sessions": [session("decided", json!({"status": "busy", "display": {"kind": "finishing"}}))]}));
    let x = w.session("decided").unwrap();
    let inbox = crate::decisions::Inbox { decisions: vec![crate::decisions::Decision { group: "waiting".into(), session_id: "decided".into(), project_id: "p".into(), kind: "turn".into(), reason: "Pick the schema".into(), ..Default::default() }], ..Default::default() };
    let needs = w.needs_with(Some(&inbox));
    assert_eq!(needs.iter().map(|n| n.target.clone()).collect::<Vec<_>>(), [Target::Session("decided".into())]);
    let needy = super::needs::needy(&needs, None);
    assert!(!super::sessions::live(x, &needs) && w.moving(&[], &needs).is_empty());
    assert_eq!(w.working(&needy), 0);
    assert!(!super::sessions::in_filter(1, x, &needy) && super::sessions::in_filter(2, x, &needy));
    let hits = w.jump("", &needs, &[], true);
    assert!(hits.iter().any(|h| h.title == "P" && h.status.starts_with("1 needs you · quiet")), "{:?}", hits.iter().map(|h| &h.status).collect::<Vec<_>>());
    assert!(w.jump("", &needs, &[], false).iter().any(|h| h.title == "P" && h.status.starts_with("1 needs you so far · quiet")), "while this computer's decisions are still being read");
    assert!(w.jump_found(std::slice::from_ref(x), &needs, |_| false)[0].0.status.starts_with("Needs you"));
    let dismissed = HashSet::new();
    assert!(!super::sessions::in_filter(2, x, &dismissed), "once the inbox drops it, the turn alone doesn't put it in Needs you");
}

#[test]
fn a_session_judged_waiting_on_you_is_not_working_while_background_work_finishes() {
    let w = world(json!({"sessions": [session("judged", json!({"status": "idle", "display": {"kind": "finishing", "label": "Finishing"}, "turnState": {"state": "waiting_person"}}))]}));
    let x = w.session("judged").unwrap();
    let none = HashSet::new();
    assert_eq!(x.state(w.now), crate::catalog::State::NeedsYou);
    assert!(!super::sessions::moving(x) && !super::sessions::working(x) && !super::sessions::live(x, &[]));
    assert_eq!(w.working(&none), 0);
    assert!(!super::sessions::in_filter(1, x, &none));
    assert!(super::menubar::MenuBar::build(&w, &[]).working.is_empty());
    let end = super::turn_end::turn_end(x, false);
    assert!(end.needs_you && end.label == "Needs you");
    assert!(w.jump_found(std::slice::from_ref(x), &[], |_| false)[0].0.status.starts_with("Needs you"));
}
