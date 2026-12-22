use serde_json::{Value, json};

use super::World;
use super::brief_reply::{Asked, Found, Reply};

const NOW: &str = "2026-11-24T12:00:00Z";
const ASKED: &str = "2026-11-24T11:58:00Z";
const ASK: &str = "Catch me up: brief the person on this project, covering everything since 2026-11-24T09:00:00Z.";

fn lead(extra: Value) -> Value {
    let mut s = json!({"id": "lead", "name": "lead", "alias": "lead", "lastActive": NOW, "project": {"id": "p", "name": "P"}, "display": {"kind": "idle", "label": "Ready"}, "status": "idle"});
    s.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s
}

fn item(id: &str, role: &str, at: &str, turn: &str, text: &str) -> Value {
    json!({"id": id, "kind": "message", "role": role, "text": text, "timestamp": at, "turnId": turn})
}

fn world(session: Value, transcript: Vec<Value>, now: &str) -> World {
    World::from_json(&json!({"updatedAt": now, "projects": [{"id": "p", "displayName": "P"}], "sessions": [session], "transcripts": {"lead": transcript}}).to_string()).unwrap()
}

fn asked(queued: bool) -> Asked {
    Asked { session: "lead".into(), who: "@lead".into(), at: ASKED.into(), notice: "Asked @lead to catch you up.".into(), queued, found: None, prior: None, stamp: None }
}

fn earlier() -> Vec<Value> {
    vec![item("u0", "user", "2026-11-24T10:00:00Z", "t0", "start"), item("a0", "assistant", "2026-11-24T10:01:00Z", "t0", "Old answer")]
}

fn with(mut base: Vec<Value>, more: Vec<Value>) -> Vec<Value> {
    base.extend(more);
    base
}

#[test]
fn a_reply_with_no_headline_shows_the_first_lines_of_its_last_message() {
    let t = with(earlier(), vec![
        item("u1", "user", "2026-11-24T11:58:01Z", "t1", ASK),
        item("a1", "assistant", "2026-11-24T11:58:30Z", "t1", "Looking now."),
        item("a2", "assistant", "2026-11-24T11:59:00Z", "t1", "Since you wrote:\n\n- W4 shipped\n- W5 waits on review\n- W6 is blocked\n- W7 started"),
    ]);
    let w = world(lead(json!({"turnCompletion": {"turnId": "msg_01Abc", "outcome": "finished", "at": "2026-11-24T11:59:05Z"}})), t, NOW);
    assert_eq!(w.brief_reply(&asked(false)), Reply::Replied { who: "@lead".into(), text: "Since you wrote:\n- W4 shipped\n- W5 waits on review".into() });
}

#[test]
fn a_reply_with_a_headline_shows_the_headline() {
    let t = with(earlier(), vec![item("u1", "user", "2026-11-24T11:58:01Z", "t1", ASK), item("a1", "assistant", "2026-11-24T11:59:00Z", "t1", "Long answer")]);
    let w = world(lead(json!({"endTurn": {"headline": "Two items shipped; one waits on you", "turnId": "t1", "at": "2026-11-24T11:59:05Z"}})), t, NOW);
    assert_eq!(w.brief_reply(&asked(false)), Reply::Replied { who: "@lead".into(), text: "Two items shipped; one waits on you".into() });
}

#[test]
fn while_the_lead_works_it_says_so_and_a_queued_ask_waits_for_the_current_turn() {
    let busy = lead(json!({"status": "busy", "display": {"kind": "working", "label": "Working"}}));
    let w = world(busy.clone(), earlier(), NOW);
    assert_eq!(w.brief_reply(&asked(true)), Reply::Working("@lead is finishing its current turn; your catch-up is next.".into()));
    let t = with(earlier(), vec![item("u1", "user", "2026-11-24T11:58:01Z", "t1", ASK)]);
    let w = world(busy, t, NOW);
    assert_eq!(w.brief_reply(&asked(true)), Reply::Working("@lead is working on your catch-up…".into()));
}

#[test]
fn an_earlier_turn_ending_is_not_taken_for_the_reply() {
    let busy = lead(json!({"status": "busy", "display": {"kind": "working", "label": "Working"}, "turnCompletion": {"turnId": "msg_00Abc", "outcome": "finished", "at": "2026-11-24T11:58:30Z"}}));
    let t = with(earlier(), vec![item("u1", "user", "2026-11-24T11:58:40Z", "t1", ASK)]);
    assert_eq!(world(busy, t, NOW).brief_reply(&asked(true)), Reply::Working("@lead is working on your catch-up…".into()));
}

#[test]
fn no_reply_is_said_plainly() {
    let late = "2026-11-24T12:20:00Z";
    assert_eq!(world(lead(json!({})), earlier(), late).brief_reply(&asked(false)), Reply::NoReply("No reply from @lead 22m after you asked.".into()));
    assert_eq!(world(lead(json!({})), earlier(), NOW).brief_reply(&asked(false)), Reply::Asked("Asked @lead to catch you up.".into()), "a moment after asking, the notice stands");
    let off = lead(json!({"display": {"kind": "offline", "label": "Offline"}}));
    assert_eq!(world(off, earlier(), NOW).brief_reply(&asked(false)), Reply::Asked("Asked @lead to catch you up.".into()));
    let stopped = lead(json!({"display": {"kind": "stopped", "label": "Stopped"}}));
    let t = with(earlier(), vec![item("u1", "user", "2026-11-24T11:58:01Z", "t1", ASK)]);
    assert_eq!(world(stopped, t, NOW).brief_reply(&asked(false)), Reply::NoReply("@lead stopped before replying (stopped).".into()));
    let gone = World::from_json(&json!({"updatedAt": late, "projects": [], "sessions": []}).to_string()).unwrap();
    assert_eq!(gone.brief_reply(&asked(false)), Reply::NoReply("No reply from @lead, which isn't listed any more.".into()));
}

#[test]
fn a_turn_that_ended_without_words_says_so_once_the_read_covers_it() {
    let done = lead(json!({"turnCompletion": {"turnId": "msg_01Abc", "outcome": "finished", "at": "2026-11-24T11:59:00Z"}}));
    let t = with(earlier(), vec![item("u1", "user", "2026-11-24T11:58:01Z", "t1", ASK), json!({"id": "x", "kind": "toolCall", "text": "ls", "timestamp": "2026-11-24T11:58:30Z", "turnId": "t1"})]);
    let mut w = world(done.clone(), t.clone(), NOW);
    w.tail_read.insert("lead".into(), "2026-11-24T11:58:30Z".into());
    assert_eq!(w.brief_reply(&asked(false)), Reply::Working("Reading @lead's reply…".into()), "a read from before the turn ended isn't the answer");
    let mut w = world(done, t, NOW);
    w.tail_read.insert("lead".into(), "2026-11-24T11:59:00Z".into());
    assert_eq!(w.brief_reply(&asked(false)), Reply::NoReply("@lead finished without writing a reply.".into()));
}

#[test]
fn a_reply_shows_even_when_the_lead_has_no_record_of_its_turn_ending() {
    let t = with(earlier(), vec![item("u1", "user", "2026-11-24T11:58:01Z", "t1", ASK), item("a1", "assistant", "2026-11-24T11:58:01Z", "t1", "W4 shipped.")]);
    let replied = Reply::Replied { who: "@lead".into(), text: "W4 shipped.".into() };
    assert_eq!(world(lead(json!({})), t.clone(), NOW).brief_reply(&asked(false)), replied);
    assert_eq!(world(lead(json!({})), t.clone(), "2026-11-24T12:30:00Z").brief_reply(&asked(false)), replied, "a late look still shows the reply, not \"no reply\"");
    let off = lead(json!({"display": {"kind": "offline", "label": "Offline"}}));
    assert_eq!(world(off, t.clone(), NOW).brief_reply(&asked(false)), replied, "a lead that went offline after replying still replied");
    let working = lead(json!({"status": "busy", "display": {"kind": "working", "label": "Working"}}));
    assert_eq!(world(working, t.clone(), NOW).brief_reply(&asked(false)), Reply::Working("@lead is working on your catch-up…".into()), "a message mid-turn isn't the reply yet");
    let unknown = lead(json!({"status": "unknown", "display": {"kind": "unavailable", "label": "Unavailable"}}));
    assert_ne!(world(unknown, t, NOW).brief_reply(&asked(false)), replied, "an unknown state may be mid-turn");
}

#[test]
fn another_message_to_the_lead_is_not_taken_for_the_ask() {
    let t = with(earlier(), vec![
        item("u1", "user", "2026-11-24T11:58:01Z", "t1", "[from @w1] the build is green"),
        item("a1", "assistant", "2026-11-24T11:58:02Z", "t1", "Noted."),
        item("u2", "user", "2026-11-24T11:58:03Z", "t2", ASK),
        item("a2", "assistant", "2026-11-24T11:58:30Z", "t2", "W4 shipped."),
    ]);
    assert_eq!(world(lead(json!({})), t, NOW).brief_reply(&asked(false)), Reply::Replied { who: "@lead".into(), text: "W4 shipped.".into() });
}

#[test]
fn an_ask_delivered_before_the_receipt_came_back_is_still_found() {
    let t = with(earlier(), vec![item("u1", "user", "2026-11-24T11:57:40Z", "t1", ASK), item("a1", "assistant", "2026-11-24T11:57:50Z", "t1", "W4 shipped.")]);
    assert_eq!(world(lead(json!({})), t, NOW).brief_reply(&asked(false)), Reply::Replied { who: "@lead".into(), text: "W4 shipped.".into() });
}

#[test]
fn a_later_turn_does_not_lend_its_headline_or_words_to_the_reply() {
    let t = with(earlier(), vec![
        item("u1", "user", "2026-11-24T11:58:01Z", "t1", ASK),
        item("a1", "assistant", "2026-11-24T11:58:30Z", "t1", "W4 shipped."),
        item("u2", "user", "2026-11-24T11:59:00Z", "t2", "[from @w1] review my PR"),
        item("a2", "assistant", "2026-11-24T11:59:30Z", "t2", "Reviewed."),
    ]);
    let later = lead(json!({"endTurn": {"headline": "Reviewed the PR", "turnId": "t2", "at": "2026-11-24T11:59:40Z"}, "turnCompletion": {"turnId": "msg_02Xyz", "outcome": "finished", "at": "2026-11-24T11:59:40Z"}}));
    assert_eq!(world(later, t, NOW).brief_reply(&asked(false)), Reply::Replied { who: "@lead".into(), text: "W4 shipped.".into() });
}

#[test]
fn asking_again_follows_the_new_ask_not_the_one_before() {
    let t = with(earlier(), vec![
        item("u1", "user", "2026-11-24T11:57:50Z", "t1", ASK),
        item("a1", "assistant", "2026-11-24T11:57:55Z", "t1", "First brief."),
        item("u2", "user", "2026-11-24T11:58:01Z", "t2", ASK),
        item("a2", "assistant", "2026-11-24T11:58:20Z", "t2", "Second brief."),
    ]);
    let again = Asked { prior: Some("2026-11-24T11:57:50Z".into()), ..asked(false) };
    assert_eq!(world(lead(json!({})), t, NOW).brief_reply(&again), Reply::Replied { who: "@lead".into(), text: "Second brief.".into() });
}

#[test]
fn a_read_from_before_the_turn_ended_is_not_the_answer() {
    let ended = lead(json!({"turnCompletion": {"turnId": "msg_01Abc", "outcome": "finished", "at": "2026-11-24T11:59:00Z"}}));
    let partial = with(earlier(), vec![item("u1", "user", "2026-11-24T11:58:01Z", "t1", ASK), item("a1", "assistant", "2026-11-24T11:58:10Z", "t1", "Looking now.")]);
    let mut w = world(ended.clone(), partial.clone(), NOW);
    w.tail_read.insert("lead".into(), "2026-11-24T11:58:10Z".into());
    assert_eq!(w.brief_reply(&asked(false)), Reply::Working("Reading @lead's reply…".into()));
    assert_eq!(w.brief_final(&asked(false)), None, "nothing is kept from a read that ends before the turn did");
    let mut w = world(ended.clone(), with(earlier(), vec![item("u1", "user", "2026-11-24T11:58:01Z", "t1", ASK)]), NOW);
    w.tail_read.insert("lead".into(), "2026-11-24T11:58:01Z".into());
    assert_eq!(w.brief_reply(&asked(false)), Reply::Working("Reading @lead's reply…".into()), "an ask-only read isn't \"finished without a reply\"");
    let full = with(partial, vec![item("a2", "assistant", "2026-11-24T11:58:59Z", "t1", "W4 shipped.")]);
    let mut w = world(ended, full, NOW);
    w.tail_read.insert("lead".into(), "2026-11-24T11:59:00Z".into());
    assert_eq!(w.brief_final(&asked(false)), Some(Reply::Replied { who: "@lead".into(), text: "W4 shipped.".into() }));
}

#[test]
fn an_idle_state_from_before_the_lead_spoke_does_not_make_its_words_the_reply() {
    let t = with(earlier(), vec![item("u1", "user", "2026-11-24T11:58:01Z", "t1", ASK), item("a1", "assistant", "2026-11-24T11:58:30Z", "t1", "Looking now.")]);
    let old = lead(json!({"lastActive": "2026-11-24T11:57:00Z"}));
    assert_eq!(world(old, t.clone(), NOW).brief_reply(&asked(false)), Reply::Working("@lead has your request.".into()));
    let fresh = lead(json!({"lastActive": "2026-11-24T11:58:31Z"}));
    let w = world(fresh, t, NOW);
    assert_eq!(w.brief_reply(&asked(false)), Reply::Replied { who: "@lead".into(), text: "Looking now.".into() });
    assert_eq!(w.brief_final(&asked(false)), Some(Reply::Replied { who: "@lead".into(), text: "Looking now.".into() }), "a live read that covers the lead going idle keeps it");
}

#[test]
fn a_found_ask_that_scrolled_out_still_leads_to_its_reply() {
    let found = Found { id: "u1".into(), turn: "t1".into(), at: "2026-11-24T11:58:01Z".into() };
    let t = vec![item("x1", "assistant", "2026-11-24T11:58:40Z", "t1", "Reading the ledger."), item("a1", "assistant", "2026-11-24T11:59:00Z", "t1", "W4 shipped.")];
    let done = lead(json!({"turnCompletion": {"turnId": "msg_01Abc", "outcome": "finished", "at": "2026-11-24T11:59:05Z"}}));
    let w = world(done, t, "2026-11-24T12:20:00Z");
    assert_eq!(w.brief_final(&Asked { found: Some(found), ..asked(false) }), Some(Reply::Replied { who: "@lead".into(), text: "W4 shipped.".into() }));
}

#[test]
fn a_reply_without_a_turn_end_is_kept_once_the_read_covers_the_lead_going_idle() {
    let t = with(earlier(), vec![item("u1", "user", "2026-11-24T11:58:01Z", "t1", ASK), item("a1", "assistant", "2026-11-24T11:58:30Z", "t1", "W4 shipped.")]);
    let idle = lead(json!({"lastActive": "2026-11-24T11:58:31Z"}));
    let mut w = world(idle.clone(), t.clone(), NOW);
    w.tail_read.insert("lead".into(), "2026-11-24T11:58:31Z".into());
    assert_eq!(w.brief_final(&asked(false)), Some(Reply::Replied { who: "@lead".into(), text: "W4 shipped.".into() }));
    let mut w = world(idle, t, NOW);
    w.tail_read.insert("lead".into(), "2026-11-24T11:58:30Z".into());
    assert_eq!(w.brief_final(&asked(false)), None, "a read from before the lead's last activity may miss a later message");
}

#[test]
fn an_old_read_never_says_no_reply() {
    let asked_only = with(earlier(), vec![item("u1", "user", "2026-11-24T11:58:01Z", "t1", ASK)]);
    let replied_since = lead(json!({"lastActive": "2026-11-24T11:59:00Z"}));
    let mut w = world(replied_since.clone(), asked_only, "2026-11-24T12:20:00Z");
    w.tail_read.insert("lead".into(), "2026-11-24T11:58:01Z".into());
    assert_eq!(w.brief_reply(&asked(false)), Reply::Working("Reading @lead's reply…".into()));
    let mut w = world(replied_since, earlier(), "2026-11-24T12:20:00Z");
    w.tail_read.insert("lead".into(), "2026-11-24T10:01:00Z".into());
    assert_eq!(w.brief_reply(&asked(false)), Reply::Working("Reading @lead's conversation…".into()));
    let off = lead(json!({"lastActive": "2026-11-24T11:59:00Z", "display": {"kind": "stopped", "label": "Stopped"}}));
    let mut w = world(off, earlier(), NOW);
    w.tail_read.insert("lead".into(), "2026-11-24T10:01:00Z".into());
    assert_eq!(w.brief_reply(&asked(false)), Reply::Working("Reading @lead's conversation…".into()));
}

#[test]
fn an_earlier_ask_from_elsewhere_is_told_apart_by_the_time_it_covers() {
    let earlier_ask = "Catch me up: brief the person on this project, covering everything since 2026-11-24T09:00:00Z.";
    let this_ask = "Catch me up: brief the person on this project, covering everything since 2026-11-24T11:57:58Z.";
    let t = with(earlier(), vec![
        item("u1", "user", "2026-11-24T11:57:58Z", "t1", earlier_ask),
        item("a1", "assistant", "2026-11-24T11:57:59Z", "t1", "Brief for the other window."),
        item("u2", "user", "2026-11-24T11:58:01Z", "t2", this_ask),
        item("a2", "assistant", "2026-11-24T11:58:20Z", "t2", "Brief for this press."),
    ]);
    let this = Asked { stamp: Some("2026-11-24T11:57:58Z".into()), ..asked(false) };
    assert_eq!(world(lead(json!({})), t, NOW).brief_reply(&this), Reply::Replied { who: "@lead".into(), text: "Brief for this press.".into() });
}

#[test]
fn the_receipt_names_the_time_its_ask_covers() {
    let brief: crate::brief::Brief = serde_json::from_value(json!({"ref": "@lead", "since": {"at": "2026-11-24T11:57:58.123456789Z"}, "result": {"evidence": "delivered", "sessionId": "lead"}})).unwrap();
    let now = time::OffsetDateTime::now_utc();
    assert_eq!(brief.asked(now, now).and_then(|a| a.stamp).as_deref(), Some("2026-11-24T11:57:58Z"));
}

#[test]
fn asking_again_with_a_different_stamp_before_the_first_was_seen_follows_the_second() {
    let first = "Catch me up: brief the person on this project, covering everything since 2026-11-24T09:00:00Z.";
    let second = "Catch me up: brief the person on this project, covering everything since 2026-11-24T11:57:01Z.";
    let t = with(earlier(), vec![
        item("u1", "user", "2026-11-24T11:57:01Z", "t1", first),
        item("a1", "assistant", "2026-11-24T11:57:05Z", "t1", "First brief."),
        item("u2", "user", "2026-11-24T11:58:01Z", "t2", second),
        item("a2", "assistant", "2026-11-24T11:58:20Z", "t2", "Second brief."),
    ]);
    let again = Asked { stamp: Some("2026-11-24T11:57:01Z".into()), ..asked(false) };
    assert_eq!(world(lead(json!({})), t, NOW).brief_reply(&again), Reply::Replied { who: "@lead".into(), text: "Second brief.".into() });
}

#[test]
fn two_asks_covering_the_same_time_follow_the_latest_even_when_the_first_scrolled_out() {
    let ask = "Catch me up: brief the person on this project, covering everything since 2026-11-24T11:50:00Z.";
    let both = with(earlier(), vec![
        item("u1", "user", "2026-11-24T11:57:50Z", "t1", ask),
        item("a1", "assistant", "2026-11-24T11:57:55Z", "t1", "First brief."),
        item("u2", "user", "2026-11-24T11:58:01Z", "t2", ask),
        item("a2", "assistant", "2026-11-24T11:58:20Z", "t2", "Second brief."),
    ]);
    let again = Asked { stamp: Some("2026-11-24T11:50:00Z".into()), ..asked(false) };
    let second = Reply::Replied { who: "@lead".into(), text: "Second brief.".into() };
    assert_eq!(world(lead(json!({})), both, NOW).brief_reply(&again), second);
    let trimmed = vec![item("u2", "user", "2026-11-24T11:58:01Z", "t2", ask), item("a2", "assistant", "2026-11-24T11:58:20Z", "t2", "Second brief.")];
    assert_eq!(world(lead(json!({})), trimmed, NOW).brief_reply(&again), second, "with the first ask gone the second is still found");
}

#[test]
fn a_lead_blocked_on_a_prompt_is_not_said_to_be_working_on_the_catch_up() {
    let form = lead(json!({"status": "busy", "display": {"kind": "waiting", "label": "Waiting on you", "detail": "Answer in Agenthail"}, "attention": {"kind": "request", "reason": "Answer in Agenthail"}}));
    let blocked = Reply::NoReply("@lead is waiting on you and can't reply yet.".into());
    assert_eq!(world(form.clone(), earlier(), NOW).brief_reply(&asked(true)), blocked);
    let t = with(earlier(), vec![item("u1", "user", "2026-11-24T11:58:01Z", "t1", ASK)]);
    assert_eq!(world(form, t, NOW).brief_reply(&asked(true)), blocked);
}

#[test]
fn a_lead_the_inbox_lists_as_needing_you_is_not_said_to_be_working_on_the_catch_up() {
    use super::needs::{Need, NeedKind, Target};
    let finishing = lead(json!({"status": "busy", "display": {"kind": "finishing", "label": "Finishing"}}));
    let needs = vec![Need { kind: NeedKind::Question, group: super::Group::Waiting, project: "P".into(), project_key: "p".into(), title: "Pick one".into(), who: "@lead".into(), at: String::new(), target: Target::Session("lead".into()), host: String::new(), label: None, questions: 0, full: String::new() }];
    assert_eq!(world(finishing.clone(), earlier(), NOW).brief_reply_with(&asked(true), &needs), Reply::Asked("Asked @lead to catch you up.".into()));
    let t = with(earlier(), vec![item("u1", "user", "2026-11-24T11:58:01Z", "t1", ASK)]);
    assert_eq!(world(finishing, t, NOW).brief_reply_with(&asked(true), &needs), Reply::Working("@lead has your request.".into()));
}

#[test]
fn a_replaced_lead_blocked_on_its_old_prompt_is_not_said_to_wait_on_you() {
    let replaced = lead(json!({"status": "busy", "display": {"kind": "waiting", "label": "Waiting on you"}, "attention": {"kind": "replacedRequest"}}));
    assert_eq!(world(replaced, earlier(), NOW).brief_reply(&asked(true)), Reply::NoReply("@lead is waiting on an answer and can't reply yet.".into()));
}
