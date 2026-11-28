use serde_json::{Value, json};

use super::World;
use super::brief_reply::{Asked, Reply};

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
    Asked { session: "lead".into(), who: "@lead".into(), at: ASKED.into(), notice: "Asked @lead to catch you up.".into(), queued }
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
    assert_eq!(world(off, earlier(), NOW).brief_reply(&asked(false)), Reply::NoReply("@lead is offline and hasn't replied.".into()));
    let stopped = lead(json!({"display": {"kind": "stopped", "label": "Stopped"}}));
    let t = with(earlier(), vec![item("u1", "user", "2026-11-24T11:58:01Z", "t1", ASK)]);
    assert_eq!(world(stopped, t, NOW).brief_reply(&asked(false)), Reply::NoReply("@lead stopped before replying (stopped).".into()));
    let gone = World::from_json(&json!({"updatedAt": late, "projects": [], "sessions": []}).to_string()).unwrap();
    assert_eq!(gone.brief_reply(&asked(false)), Reply::NoReply("No reply from @lead, which isn't listed any more.".into()));
}

#[test]
fn a_turn_that_ended_without_words_says_so_once_the_read_covers_it() {
    let done = lead(json!({"turnCompletion": {"turnId": "msg_01Abc", "outcome": "finished", "at": "2026-11-24T11:59:00Z"}}));
    let asked_only = with(earlier(), vec![item("u1", "user", "2026-11-24T11:58:01Z", "t1", ASK)]);
    assert_eq!(world(done.clone(), asked_only, NOW).brief_reply(&asked(false)), Reply::Working("Reading @lead's reply…".into()), "a read from before the turn ended isn't the answer");
    let covered = with(earlier(), vec![item("u1", "user", "2026-11-24T11:58:01Z", "t1", ASK), json!({"id": "x", "kind": "toolCall", "text": "ls", "timestamp": "2026-11-24T11:59:00Z", "turnId": "t1"})]);
    assert_eq!(world(done, covered, NOW).brief_reply(&asked(false)), Reply::NoReply("@lead finished without writing a reply.".into()));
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
