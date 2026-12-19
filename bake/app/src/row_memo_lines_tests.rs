use super::*;
use agenthail_ui::rows::built;

const SIZE: (f32, f32) = (1440.0, 900.0);

fn shipped(id: &str, text: &str, at: &str) -> serde_json::Value {
    json!({"id": id, "text": text, "state": "done", "type": "task", "timeline": [{"kind": "state", "state": "done", "at": at, "actor": "a"}]})
}

pub(super) fn people() -> Vec<Session> {
    vec![
        session("a", 0, json!({"name": "Alpha one", "status": "busy"})),
        session("b", 1, json!({"name": "Bravo two", "status": "busy", "project": {"id": "p2", "name": "Beta"}})),
        session("c", 2, json!({"name": "Charlie three"})),
        session("old1", 0, json!({"name": "Old one", "lastActive": "2026-11-20T08:00:00Z", "host": {"name": "studio"}})),
        session("old2", 0, json!({"name": "Old two", "lastActive": "2026-11-19T08:00:00Z", "host": {"name": "studio"}})),
        session("m1", 0, json!({"name": "Merged one", "worktree": {"state": "settled", "settledReason": "merged", "branch": "fix/one"}})),
        session("m2", 0, json!({"name": "Merged two", "worktree": {"state": "settled", "settledReason": "merged", "branch": "fix/two"}})),
    ]
}

pub(super) fn world(dir: &Dir) -> Runtime<App> {
    let mut raw: Recorded = serde_json::from_value(json!({
        "updatedAt": "2026-11-27T10:00:00Z",
        "hostEpoch": EPOCH,
        "catalogSeq": 1,
        "projects": [{"id": "p1", "displayName": "Alpha", "lastActive": "2026-11-27T10:00:00Z"}, {"id": "p2", "displayName": "Beta", "lastActive": "2026-11-27T09:00:00Z"}],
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
    runtime(app, SIZE)
}

pub(super) fn settle(rt: &mut Runtime<App>) {
    rt.settle_all();
    rt.frame(DT);
    rt.frame(DT);
    rt.frame(DT);
}

fn rebuilt(rt: &mut Runtime<App>, prefix: &str, change: impl FnOnce(&mut App)) -> Vec<String> {
    settle(rt);
    built::take();
    rt.update(|s, _| change(s));
    rt.frame(DT);
    rt.frame(DT);
    let mut ids: Vec<String> = built::take().into_iter().filter(|id| id.starts_with(prefix)).collect();
    ids.sort();
    ids.dedup();
    ids
}

pub(super) fn work<'a>(s: &'a mut App, id: &str) -> &'a mut feed::derive::Work {
    s.ov.world_changed();
    feed::shared::own(s.ov.d.work.values_mut().find(|w| w.id == id).unwrap())
}

pub(super) fn x<'a>(s: &'a mut App, id: &str) -> &'a mut Session {
    s.ov.world_changed();
    feed::shared::own(&mut s.ov.d.sessions).iter_mut().find(|x| x.id == id).unwrap()
}

fn shown(rt: &Runtime<App>, key: &str) {
    assert!(rt.presented(key).is_some(), "{key} is on screen");
}

pub(super) fn now(rt: &mut Runtime<App>, brief: bool) {
    rt.update(|s, _| {
        crate::over::nav::go(s, agenthail_ui::nav::Route::Home);
        s.ov.now_brief = brief;
        crate::over::layout::set_collapsed(s, [false, false, false]);
        s.ov.hands_on = vec!["a".into(), "c".into()];
    });
    settle(rt);
}

fn board(rt: &mut Runtime<App>) {
    rt.update(|s, _| {
        crate::over::nav::go(s, agenthail_ui::nav::Route::project("p1"));
    });
    settle(rt);
}

#[test]
fn a_work_change_rebuilds_only_its_digest_line() {
    if !isolated("rows_memo_lines::a_work_change_rebuilds_only_its_digest_line") {
        return;
    }
    let dir = Dir::new("rows-digest");
    let mut rt = world(&dir);
    now(&mut rt, false);
    let line = |id: &str| format!("d-p1-Shipped-w:p1|{id}");
    shown(&rt, &line("W1"));
    shown(&rt, &line("W2"));
    assert_eq!(rebuilt(&mut rt, "d-", |_| {}), Vec::<String>::new(), "nothing changed");
    assert_eq!(rebuilt(&mut rt, "d-", |s| work(s, "W2").text = "Check the import again".into()), [line("W2")], "its text");
}

#[test]
fn a_work_change_rebuilds_only_its_catch_up_line() {
    if !isolated("rows_memo_lines::a_work_change_rebuilds_only_its_catch_up_line") {
        return;
    }
    let dir = Dir::new("rows-since");
    let mut rt = world(&dir);
    board(&mut rt);
    let card = |id: &str| format!("digest-Shipped-w:p1|{id}");
    shown(&rt, &card("W1"));
    assert_eq!(rebuilt(&mut rt, "digest-", |_| {}), Vec::<String>::new(), "nothing changed");
    let changed = rebuilt(&mut rt, "digest-", |s| work(s, "W1").text = "Wire the export again".into());
    assert_eq!(changed, [card("W1")], "its text");
}

#[test]
fn a_busy_change_rebuilds_only_its_project_chip() {
    if !isolated("rows_memo_lines::a_busy_change_rebuilds_only_its_project_chip") {
        return;
    }
    let dir = Dir::new("rows-chips");
    let mut rt = world(&dir);
    now(&mut rt, false);
    shown(&rt, "chip-p1");
    shown(&rt, "chip-p2");
    assert_eq!(rebuilt(&mut rt, "chip-", |_| {}), Vec::<String>::new(), "nothing changed");
    assert_eq!(rebuilt(&mut rt, "chip-", |s| x(s, "c").status = "busy".into()), ["chip-p1"], "its count");
}

#[test]
fn a_session_change_rebuilds_only_its_strip_tab() {
    if !isolated("rows_memo_lines::a_session_change_rebuilds_only_its_strip_tab") {
        return;
    }
    let dir = Dir::new("rows-tabs");
    let mut rt = world(&dir);
    now(&mut rt, true);
    shown(&rt, "tab-a");
    shown(&rt, "tab-c");
    assert_eq!(rebuilt(&mut rt, "tab-", |_| {}), Vec::<String>::new(), "nothing changed");
    assert_eq!(rebuilt(&mut rt, "tab-", |s| x(s, "c").status = "busy".into()), ["tab-c"], "busy");
    assert_eq!(rebuilt(&mut rt, "tab-", |s| x(s, "a").project.as_mut().unwrap().display_name = "Renamed".into()), ["tab-a"], "its project");
}

#[test]
fn a_session_change_rebuilds_only_its_earlier_row() {
    if !isolated("rows_memo_lines::a_session_change_rebuilds_only_its_earlier_row") {
        return;
    }
    let dir = Dir::new("rows-earlier");
    let mut rt = world(&dir);
    board(&mut rt);
    let (x0, y0) = rt.find("earlier-disclosure").expect("the Earlier disclosure is in the Overview");
    rt.pointer_move(x0, y0);
    rt.pointer_down(x0, y0);
    rt.pointer_up(x0, y0);
    settle(&mut rt);
    let (x0, y0) = rt.find("earlier-toggle-p1").expect("the Earlier toggle is in the Overview");
    rt.pointer_move(x0, y0);
    rt.pointer_down(x0, y0);
    rt.pointer_up(x0, y0);
    settle(&mut rt);
    shown(&rt, "earlier-row-old1");
    shown(&rt, "earlier-row-old2");
    assert_eq!(rebuilt(&mut rt, "earlier-row-", |_| {}), Vec::<String>::new(), "nothing changed");
    assert_eq!(rebuilt(&mut rt, "earlier-row-", |s| x(s, "old2").host.name = "forge".into()), ["earlier-row-old2"], "its host");
}

#[test]
fn a_worktree_change_rebuilds_only_its_worktree_row() {
    if !isolated("rows_memo_lines::a_worktree_change_rebuilds_only_its_worktree_row") {
        return;
    }
    let dir = Dir::new("rows-worktrees");
    let mut rt = world(&dir);
    board(&mut rt);
    shown(&rt, "worktree-m1");
    shown(&rt, "worktree-m2");
    let m2 = "worktree-m2".to_string();
    assert_eq!(rebuilt(&mut rt, "worktree-", |_| {}), Vec::<String>::new(), "nothing changed");
    assert_eq!(rebuilt(&mut rt, "worktree-", |s| x(s, "m2").worktree.as_mut().unwrap().branch = "fix/renamed".into()), [m2.as_str()], "its branch");
    assert_eq!(rebuilt(&mut rt, "worktree-", |s| x(s, "m2").worktree.as_mut().unwrap().cleanup_reason = "kept".into()), [m2], "what its buttons act on");
}

#[test]
fn digest_lines_follow_the_minute_and_the_last_look_without_a_poll() {
    if !isolated("rows_memo_lines::digest_lines_follow_the_minute_and_the_last_look_without_a_poll") {
        return;
    }
    let dir = Dir::new("rows-digest-minute");
    let mut rt = world(&dir);
    now(&mut rt, false);
    let line = |id: &str| format!("d-p1-Shipped-w:p1|{id}");
    assert_eq!(rt.state.ov.d.ago("2026-11-27T09:50:00Z"), "10m");
    let ticked = rebuilt(&mut rt, "d-", |s| s.outbox.send(Bg::Snapshot("2026-11-27T10:01:00Z".into(), EPOCH.into(), 2, people(), None)).unwrap());
    assert_eq!(rt.state.ov.d.ago("2026-11-27T09:50:00Z"), "11m", "a snapshot in the next minute moves the clock");
    assert_eq!(ticked, [line("W1"), line("W2")], "every shown age moves on");
    rt.update(|s, _| s.ov.looked_now = Some("2026-11-27T09:45:00Z".into()));
    settle(&mut rt);
    shown(&rt, &line("W1"));
    assert!(rt.presented(&line("W2")).is_none(), "a line from before the last look leaves Since you left");
    rt.update(|s, _| s.ov.looked_now = None);
    settle(&mut rt);
    shown(&rt, &line("W2"));
}

#[test]
fn a_review_need_rebuilds_when_its_review_changes_and_acts_on_the_review_it_showed() {
    if !isolated("rows_memo_lines::a_review_need_rebuilds_when_its_review_changes_and_acts_on_the_review_it_showed") {
        return;
    }
    use crate::over::{Group, Need, NeedKind, Target};
    use feed::decisions::{Decision, Inbox};
    let dir = Dir::new("rows-review-need");
    let mut rt = world(&dir);
    let review = |since: &str| Decision { group: "review".into(), key: "review:p1:W1".into(), work_item: "W1".into(), ledger_key: "p1".into(), since: since.into(), submit: Some(1), ..Default::default() };
    let listed = |s: &mut App, d: Decision| {
        let w1 = work(s, "W1");
        w1.state = "in_review".into();
        w1.timeline = vec![serde_json::from_value(json!({"kind": "state", "state": "in_review", "at": d.since.clone(), "actor": "a"})).unwrap()];
        s.ov.inbox.inbox = Some(Inbox { decisions: vec![d], ..Default::default() });
    };
    rt.update(|s, _| {
        let key = |id: &str| s.ov.d.work.values().find(|w| w.id == id).unwrap().key();
        let need = |kind, id: &str, title: &str| Need { kind, group: Group::Waiting, project: "Alpha".into(), project_key: "p1".into(), title: title.into(), who: "a".into(), at: "2026-11-27T09:00:00Z".into(), target: Target::Work(key(id)), host: String::new(), label: None, questions: 0 };
        s.ov.needs = vec![need(NeedKind::Approval, "W2", "Approve the import"), need(NeedKind::Check, "W1", "Check the export"), need(NeedKind::CiFailing, "W3", "Fix the menu build")];
        listed(s, review("2026-11-27T09:00:00Z"));
    });
    now(&mut rt, false);
    let row = "need-w:p1|W1".to_string();
    shown(&rt, &row);
    shown(&rt, "need-row-review:p1:W1-approve");
    let id = review("").id();
    assert_eq!(rebuilt(&mut rt, "need-", |_| {}), Vec::<String>::new(), "nothing changed");
    assert_eq!(rebuilt(&mut rt, "need-", |s| { s.ov.inbox.acting.insert(id.clone()); }), [row.as_str()], "sending");
    assert_eq!(rebuilt(&mut rt, "need-", |s| { s.ov.inbox.acting.clear(); }), [row.as_str()], "sent");
    let hold = review("2026-11-27T09:00:00Z").hold_key();
    assert_eq!(rebuilt(&mut rt, "need-", |s| { s.ov.inbox.unconfirmed.insert(hold.clone()); }), [row.as_str()], "not confirmed");
    assert_eq!(rebuilt(&mut rt, "need-", |s| { s.ov.inbox.unconfirmed.clear(); }), [row.as_str()], "confirmed");
    assert_eq!(rebuilt(&mut rt, "need-", |s| { s.ov.inbox.notes.insert(id.clone(), (hold.clone(), "Try again".into())); }), [row.as_str()], "a note on it");
    assert_eq!(rebuilt(&mut rt, "need-", |s| listed(s, review("2026-11-27T09:30:00Z"))), [row.as_str()], "a resubmitted review no longer holds the note");
    assert_eq!(rebuilt(&mut rt, "need-", |s| s.ov.inbox.inbox = None), [row.as_str()], "no review listed");
    let pr = "need-w:p1|W3".to_string();
    let failing = |s: &mut App| {
        let id = work(s, "W3").id.clone();
        let failing: feed::catalog::Pr = serde_json::from_value(json!({"number": 7, "url": "https://github.com/o/r/pull/7", "item": id, "itemLedger": "p1", "state": "open", "checks": "failing"})).unwrap();
        std::sync::Arc::make_mut(&mut s.ov.d.sessions)[0].prs.push(failing);
    };
    assert_eq!(rebuilt(&mut rt, "need-", failing), [pr], "the pull request a failing build opens");

    rt.update(|s, _| listed(s, review("2026-11-27T09:40:00Z")));
    settle(&mut rt);
    let (x, y) = rt.find("need-row-review:p1:W1-approve").expect("approve is on screen");
    rt.update(|s, _| {
        s.ov.inbox.notes.clear();
        s.ov.inbox.inbox = Some(Inbox { decisions: vec![review("2026-11-27T09:45:00Z")], ..Default::default() });
    });
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
    assert!(!rt.state.ov.inbox.notes.contains_key(&id) &&rt.state.ov.inbox.acting.is_empty(), "approve on the review it showed sends nothing once a resubmission is listed, so the new submit isn't approved unseen");
    settle(&mut rt);
    assert_eq!(rebuilt(&mut rt, "need-", |s| listed(s, review("2026-11-27T09:50:00Z"))), [row.as_str()], "a resubmission rebuilds the row its buttons act on");
}

#[test]
fn a_listed_review_offers_approve_on_now_as_in_decisions_before_its_item_loads() {
    if !isolated("rows_memo_lines::a_listed_review_offers_approve_on_now_as_in_decisions_before_its_item_loads") {
        return;
    }
    use crate::over::{Group, Need, NeedKind, Target};
    use feed::decisions::{Decision, Inbox};
    let dir = Dir::new("rows-review-unloaded");
    let mut rt = world(&dir);
    let review = Decision { group: "review".into(), key: "review:p1:W9".into(), work_item: "W9".into(), ledger_key: "p1".into(), session_id: "a".into(), project_id: "p1".into(), since: "2026-11-27T09:00:00Z".into(), submit: Some(1), ..Default::default() };
    let key = feed::derive::WorkKey::new("p1", "W9");
    rt.update(|s, _| {
        s.ov.needs = vec![Need { kind: NeedKind::Check, group: Group::Waiting, project: "Alpha".into(), project_key: "p1".into(), title: "Filed by a worker".into(), who: "a".into(), at: review.since.clone(), target: Target::Work(key.clone()), host: String::new(), label: Some("W9".into()), questions: 0 }];
        s.ov.inbox.inbox = Some(Inbox { decisions: vec![review.clone()], ..Default::default() });
    });
    now(&mut rt, false);
    assert!(!rt.state.ov.d.work.contains_key(&key), "the item itself isn't loaded");
    assert!(rt.presented(&format!("decision-{}", review.id())).is_none(), "Decisions doesn't list it a second time");
    shown(&rt, "need-focus-review:p1:W9-approve");
    let (x, y) = rt.find("need-focus-review:p1:W9-approve").expect("approve is on Now");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
    assert_eq!(rt.state.ov.inbox.notes.get(&review.id()).map(|(_, n)| n.as_str()), Some("Fixture mode: not sent"), "approve on Now acts on the listed review, as Decisions does");

    let unnumbered = Decision { submit: None, ..review.clone() };
    rt.update(|s, _| {
        s.ov.inbox.notes.clear();
        s.ov.inbox.inbox = Some(Inbox { decisions: vec![unnumbered.clone()], ..Default::default() });
    });
    settle(&mut rt);
    let (x, y) = rt.find("need-focus-review:p1:W9-approve").expect("approve stays on Now");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
    assert!(rt.state.ov.inbox.notes.is_empty(), "with no submit number neither card can tell which submission it would approve");
    let said: Vec<String> = rt.elements().iter().filter(|e| !e.exiting).filter_map(|e| e.text.clone()).collect();
    assert_eq!(said.iter().filter(|t| **t == feed::review::needs_newer_note()).count(), 1, "Now says why, once: {said:?}");
}

#[test]
fn a_review_with_no_submit_number_cant_be_decided_even_with_its_item_loaded() {
    if !isolated("rows_memo_lines::a_review_with_no_submit_number_cant_be_decided_even_with_its_item_loaded") {
        return;
    }
    use crate::over::{Group, Need, NeedKind, Target};
    use feed::decisions::{Decision, Inbox};
    let dir = Dir::new("rows-review-unnumbered");
    let mut rt = world(&dir);
    let review = Decision { group: "review".into(), key: "review:p1:W1".into(), work_item: "W1".into(), ledger_key: "p1".into(), session_id: "a".into(), project_id: "p1".into(), since: "2026-11-27T09:00:00Z".into(), ..Default::default() };
    let key = rt.state.ov.d.work.values().find(|w| w.id == "W1").unwrap().key();
    rt.update(|s, _| {
        let w1 = work(s, "W1");
        w1.state = "in_review".into();
        w1.timeline = vec![serde_json::from_value(json!({"kind": "state", "state": "in_review", "at": review.since.clone(), "actor": "a"})).unwrap()];
        s.ov.needs = vec![Need { kind: NeedKind::Check, group: Group::Waiting, project: "Alpha".into(), project_key: "p1".into(), title: "Wire the export".into(), who: "a".into(), at: review.since.clone(), target: Target::Work(key.clone()), host: String::new(), label: Some("W1".into()), questions: 0 }];
        s.ov.inbox.inbox = Some(Inbox { decisions: vec![Decision { submit: Some(1), ..review.clone() }], ..Default::default() });
    });
    now(&mut rt, false);
    let numbered = Decision { submit: Some(1), ..review.clone() };
    rt.update(|s, _| crate::over::inbox::ask_changes(s, &numbered));
    rt.update(|s, _| s.ov.inbox.note.as_mut().expect("a numbered review opens its changes dialog").text = rune::TextEdit::new("Say why a write failed"));
    settle(&mut rt);
    let send = |rt: &Runtime<App>| rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("review-note-send")).map(|e| e.focusable);
    assert_eq!(send(&rt), Some(true), "with a note written, send is enabled while the review has its number");
    rt.update(|s, _| {
        s.ov.inbox.inbox = Some(Inbox { decisions: vec![review.clone()], ..Default::default() });
        s.ov.inbox.notes.insert(review.id(), (review.hold_key(), "It didn't send: the daemon timed out".into()));
    });
    settle(&mut rt);
    assert!(crate::over::inbox::note_outdated(&rt.state.ov.inbox, rt.state.ov.inbox.note.as_ref().unwrap()), "the open note's review is listed without a number");
    let said: Vec<String> = rt.elements().iter().filter(|e| !e.exiting).filter_map(|e| e.text.clone()).collect();
    assert_eq!(said.iter().filter(|t| **t == feed::review::needs_newer_note()).count(), 2, "the open dialog says to update, as Now does: {said:?}");
    assert_eq!(send(&rt), Some(false), "and its send button is disabled");
    rt.update(|s, _| s.ov.inbox.note = None);
    rt.update(|s, _| crate::over::inbox::review(s, &numbered, feed::review::Verdict::Approve, ""));
    rt.update(|s, _| crate::over::inbox::ask_changes(s, &numbered));
    assert_eq!(rt.state.ov.inbox.notes.get(&review.id()).map(|(_, n)| n.as_str()), Some("It didn't send: the daemon timed out"), "a button drawn while it had a number acts on the listing as it is now, so nothing goes out");
    assert!(rt.state.ov.inbox.note.is_none(), "nor does a changes dialog open");
    settle(&mut rt);
    assert!(feed::review::current(&review, &rt.state.ov.d.work[&key]), "the loaded item matches the listing");
    let button = "need-focus-review:p1:W1-approve";
    let (x, y) = rt.find(button).unwrap_or_else(|| panic!("{button} is on screen"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
    rt.update(|s, _| crate::over::inbox::review(s, &review, feed::review::Verdict::Approve, ""));
    rt.update(|s, _| crate::over::inbox::ask_changes(s, &review));
    assert!(rt.state.ov.inbox.notes.get(&review.id()).is_some_and(|(_, n)| n != "Fixture mode: not sent") && rt.state.ov.inbox.note.is_none(), "nothing is approved or sent back without a submit number");
    let said: Vec<String> = rt.elements().iter().filter(|e| !e.exiting).filter_map(|e| e.text.clone()).collect();
    assert_eq!(said.iter().filter(|t| **t == feed::review::needs_newer_note()).count(), 1, "Now says to update, over an older error: {said:?}");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: key.clone() }));
    settle(&mut rt);
    let said: Vec<String> = rt.elements().iter().filter(|e| !e.exiting).filter_map(|e| e.text.clone()).collect();
    assert!(said.iter().any(|t| *t == feed::review::needs_newer_note()), "the Work page says it too: {said:?}");
}


#[test]
fn a_decision_change_rebuilds_only_its_line_on_now() {
    if !isolated("rows_memo_lines::a_decision_change_rebuilds_only_its_line_on_now") {
        return;
    }
    use feed::decisions::{Decision, Inbox, LeadHandled};
    let dir = Dir::new("rows-decisions");
    let mut rt = world(&dir);
    let review = |item: &str| Decision { group: "review".into(), key: format!("review:p1:{item}"), work_item: item.into(), ledger_key: "p1".into(), session_id: "a".into(), project_id: "p1".into(), since: "2026-11-27T09:00:00Z".into(), submit: Some(1), ..Default::default() };
    let waiting = Decision { group: "waiting".into(), kind: "turn".into(), session_id: "c".into(), project_id: "p1".into(), reason: "Which branch?".into(), since: "2026-11-27T09:10:00Z".into(), ..Default::default() };
    let lead = |item: &str| LeadHandled { session_id: "b".into(), held_by: "a".into(), reason: "Checking it first".into(), work_item: item.into(), ledger_key: "p1".into(), ..Default::default() };
    rt.update(|s, _| s.ov.inbox.inbox = Some(Inbox { decisions: vec![review("W1"), review("W2"), waiting.clone()], lead_handling: vec![lead("W3"), lead("W4")], read: vec![String::new()], decided: vec![String::new()], ..Default::default() }));
    crate::rebuild(&mut rt.state);
    now(&mut rt, true);
    let line = |rt: &Runtime<App>, d: &Decision| {
        let s = &rt.state;
        s.ov.needs.iter().find(|n| crate::over::need_acts::backing(s, n).is_some_and(|b| b.id() == d.id())).map_or_else(|| format!("decision-{}", d.id()), |n| format!("need-{}", agenthail_ui::rows::target_id(&n.target)))
    };
    let [w1, w2, wait] = [review("W1"), review("W2"), waiting.clone()].map(|d| line(&rt, &d));
    for key in [&w1, &w2, &wait] {
        shown(&rt, key);
    }
    let built = |rt: &mut Runtime<App>, change: &dyn Fn(&mut App)| {
        let mut ids: Vec<String> = rebuilt(rt, "", change).into_iter().filter(|id| id.starts_with("decision-") || id.starts_with("lead-handled-") || id.starts_with("need-") && !id.starts_with("need-group") && !id.starts_with("need-new")).collect();
        ids.sort();
        ids
    };
    assert_eq!(built(&mut rt, &|_| {}), Vec::<String>::new(), "nothing changed");
    assert_eq!(built(&mut rt, &|s| s.ov.inbox.inbox.as_mut().unwrap().decisions[1].work_title = "Check the import again".into()), [w2.as_str()], "its title");
    assert_eq!(built(&mut rt, &|s| s.ov.inbox.inbox.as_mut().unwrap().decisions[2].reason = "Which branch, again?".into()), [wait.as_str()], "its reason");
    assert_eq!(built(&mut rt, &|s| { s.ov.inbox.acting.insert(review("W1").id()); }), [w1.as_str()], "sending");
    assert_eq!(built(&mut rt, &|s| { let hold = s.ov.inbox.inbox.as_ref().unwrap().decisions[2].hold_key(); s.ov.inbox.unconfirmed.insert(hold); }), [wait.as_str()], "not confirmed");
    assert_eq!(built(&mut rt, &|s| { s.ov.inbox.notes.insert(review("W2").id(), (review("W2").hold_key(), "Not sent".into())); }), [w2.as_str()], "a note on it");
    let renamed = |s: &mut App| {
        let mut all = people();
        all[2].name = "Charlie renamed".into();
        s.outbox.send(Bg::Snapshot("2026-11-27T10:00:00Z".into(), EPOCH.into(), 2, all, None)).unwrap();
    };
    assert_eq!(built(&mut rt, &renamed), [wait.as_str()], "who it waits on");
    let mut all: Vec<String> = [&wait, &w1, &w2].into_iter().filter(|k| k.starts_with("decision-")).cloned().collect();
    all.sort();
    assert_eq!(built(&mut rt, &|s| s.ov.d.projects.iter_mut().for_each(|p| p.name = "Renamed".into())), all, "its project, for the lines that read it from the project; a need takes it when needs are derived again");
    rt.update(|s, _| s.ov.inbox.inbox.as_mut().unwrap().decisions.insert(0, review("W0")));
    settle(&mut rt);
    let w0 = line(&rt, &review("W0"));
    rt.update(|s, _| { s.ov.inbox.inbox.as_mut().unwrap().decisions.remove(0); });
    settle(&mut rt);
    assert_eq!(built(&mut rt, &|s| s.ov.inbox.inbox.as_mut().unwrap().decisions.insert(0, review("W0"))), [w0], "a decision arriving above the others builds only itself");
    assert_eq!(built(&mut rt, &|s| s.ov.inbox.inbox.as_mut().unwrap().lead_handling[0].reason = "Still checking".into()), Vec::<String>::new(), "a lead's reason, which Now doesn't show");
}

#[test]
fn a_review_with_failing_checks_keeps_approve_and_ask_for_changes_on_now() {
    if !isolated("rows_memo_lines::a_review_with_failing_checks_keeps_approve_and_ask_for_changes_on_now") {
        return;
    }
    use crate::over::{Group, Need, NeedKind, Target};
    use feed::decisions::{Decision, Inbox};
    let dir = Dir::new("rows-review-failing");
    let mut rt = world(&dir);
    let review = Decision { group: "review".into(), key: "review:p1:W9".into(), work_item: "W9".into(), ledger_key: "p1".into(), session_id: "a".into(), project_id: "p1".into(), since: "2026-11-27T09:00:00Z".into(), submit: Some(1), ..Default::default() };
    let key = feed::derive::WorkKey::new("p1", "W9");
    rt.update(|s, _| {
        s.ov.needs = vec![Need { kind: NeedKind::CiFailing, group: Group::Waiting, project: "Alpha".into(), project_key: "p1".into(), title: "Checks fail".into(), who: "a".into(), at: review.since.clone(), target: Target::Work(key.clone()), host: String::new(), label: Some("W9".into()), questions: 0 }];
        s.ov.inbox.inbox = Some(Inbox { decisions: vec![review.clone()], ..Default::default() });
    });
    now(&mut rt, false);
    assert!(rt.presented(&format!("decision-{}", review.id())).is_none(), "the review shows once");
    shown(&rt, "need-focus-review:p1:W9-approve");
    rt.update(|s, _| { s.ov.inbox.notes.insert(review.id(), (review.hold_key(), "It didn't send: the daemon timed out".into())); });
    settle(&mut rt);
    let said = rt.elements().into_iter().filter(|e| !e.exiting && e.text.as_deref() == Some("It didn't send: the daemon timed out")).count();
    assert_eq!(said, 1, "a failed review says why once");
    rt.update(|s, _| { s.ov.inbox.notes.clear(); });
    let with = Decision { reason: "Checked live; over to you".into(), proof: Some(feed::derive::ProofCounts { pass: 2, fail: 0, pending: 0 }), ..review.clone() };
    rt.update(|s, _| s.ov.inbox.inbox = Some(Inbox { decisions: vec![with], ..Default::default() }));
    settle(&mut rt);
    let said: Vec<String> = rt.elements().iter().filter(|e| !e.exiting).filter_map(|e| e.text.clone()).collect();
    assert!(said.iter().any(|t| t == "Checked live; over to you") && said.iter().any(|t| t == "2 passed"), "the need keeps the submitter's words and its checks: {said:?}");
    let long = "Checked live on the installed build with the real account; the export still drops the last row when the sheet has more than ten thousand lines, which is a separate item. Also: the second sheet keeps its header, the totals row adds up, the dates read in the account's own time zone, and nothing in the log says a row was skipped, so approve it unless you want the last-row fix in this same change.";
    rt.update(|s, _| s.ov.inbox.inbox = Some(Inbox { decisions: vec![Decision { reason: long.into(), ..review.clone() }], ..Default::default() }));
    settle(&mut rt);
    let lines = rt.elements().into_iter().filter(|e| !e.exiting && e.text.as_deref() == Some(long)).map(|e| e.rect).collect::<Vec<_>>();
    let one = crate::over::ui::META.size * 1.3;
    let needed = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref() == Some(long)).and_then(|e| e.text_size).map_or(0.0, |t| t[1]);
    assert!(lines.first().is_some_and(|r| r[3] > one * 3.5 && r[3] + 0.5 >= needed), "a long review message shows whole, past three lines: {lines:?}, needs {needed}, a line is {one}");
}
