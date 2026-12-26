use feed::voice::{Call, Effect, Job, State};
use serde_json::{Value, json};

use super::{Ask, Win};

pub type Scene = fn(&mut Win);

pub const SCENES: &[(&str, Scene)] = &[
    ("ready", ready),
    ("connected", connected),
    ("speaking", speaking),
    ("muted", muted),
    ("routed", routed),
    ("transfer", transfer),
    ("transferred", transferred),
    ("stop-target", stop_target),
    ("denied", denied),
    ("occupied", occupied),
    ("elsewhere", elsewhere),
    ("unconfirmed", unconfirmed),
    ("still-held", still_held),
    ("host-ended", host_ended),
    ("new-conversation", new_conversation),
    ("briefed", briefed),
    ("details", details),
    ("route-typed", route_typed),
    ("setup-stuck", setup_stuck),
    ("picker", picker),
    ("transfer-lead", transfer_lead),
    ("operator-busy", operator_busy),
    ("operator-step", operator_step),
    ("interrupt", interrupt),
    ("tools-notice", tools_notice),
    ("tools-after-failure", tools_after_failure),
    ("live-before-words", live_before_words),
    ("second-call-connecting", second_call_connecting),
    ("second-call", second_call),
];

const TOOLS: &str = "This voice conversation was created before Agenthail's current tools: it still works sessions through the agenthail command line. Choose New conversation to use Agenthail's MCP tools; Codex cannot change an existing conversation's tools.";

pub(super) fn roster(w: &mut Win) {
    let session = |id: &str, name: &str, extra: Value| {
        let mut s = json!({"id": id, "name": name, "surface": "codex", "lastActive": "2026-11-24T11:00:00Z", "project": {"id": "shop", "name": "Shop"}, "display": {"kind": "idle", "label": "Idle"}});
        if let (Some(s), Some(extra)) = (s.as_object_mut(), extra.as_object()) {
            s.extend(extra.clone());
        }
        s
    };
    let raw = json!({
        "updatedAt": "2026-11-24T12:00:00Z",
        "projects": [{"id": "shop", "displayName": "Shop", "coordinators": [{"name": "lead", "sessionId": "shop-lead", "surface": "claude"}]}],
        "sessions": [
            session("shop-lead", "Shop lead", json!({"surface": "claude", "alias": "lead", "lastActive": "2026-11-24T10:00:00Z"})),
            session("builder", "Builder", json!({"alias": "builder", "lastActive": "2026-11-24T11:30:00Z", "status": "busy", "display": {"kind": "working", "label": "Working"}})),
            session("tester", "Checkout tests", json!({"lastActive": "2026-11-24T11:20:00Z"})),
        ]
    });
    if let Ok(world) = feed::derive::World::from_json(&raw.to_string()) {
        w.picks = world.voice_picks(&[]);
    }
}

fn picker(w: &mut Win) {
    connected(w);
    roster(w);
    w.routing = true;
    w.fill_route("sh", "");
    w.picking = Some(1);
}

fn transfer_lead(w: &mut Win) {
    connected(w);
    roster(w);
    if let Some(lead) = w.picks.first().cloned() {
        w.pick(&lead);
    }
}

fn operator_busy(w: &mut Win) {
    connected(w);
    w.activity = Some(feed::voice::Activity { busy: true, state: Some("Working".into()), latest: Some("Asking the builder to rerun the checkout tests".into()) });
}

fn operator_step(w: &mut Win) {
    connected(w);
    let raw = json!({
        "updatedAt": "2026-11-24T12:00:00Z",
        "sessions": [{"id": "operator", "name": "Agenthail orchestrator", "surface": "codex", "status": "busy", "display": {"kind": "working", "label": "Working"}, "activity": {"turnStartedAt": "2026-11-24T11:57:00Z"}}],
        "transcripts": {"operator": [
            {"id": "m1", "kind": "message", "role": "assistant", "text": "Two open projects, Shop and Docs.", "timestamp": "2026-11-24T11:58:00Z"},
            {"id": "c1", "kind": "toolCall", "title": "exec_command", "text": "{\"cmd\":\"agenthail ledger list --ready\"}", "timestamp": "2026-11-24T11:59:00Z"}
        ]}
    });
    if let Ok(world) = feed::derive::World::from_json(&raw.to_string()) {
        let activity = world.voice_activity("operator", &[]);
        super::SHARED.with_borrow_mut(|s| {
            s.watched = "operator".into();
            s.shared_for = "operator".into();
            s.activity = activity.clone();
            s.version += 1;
        });
        w.activity = activity;
    }
}

fn interrupt(w: &mut Win) {
    operator_busy(w);
    w.ask = Some(Ask::Interrupt);
}

fn tools_notice(w: &mut Win) {
    super::history::reset();
    w.call = Call::new("");
    w.call.peer("ready", "", 0.0);
    let refresh = w.call.tick(0.0);
    answer(&mut w.call, refresh, json!({"phase": "ready", "session": {"id": "operator", "name": "Agenthail orchestrator"}, "message": TOOLS}));
}

fn tools_after_failure(w: &mut Win) {
    super::history::reset();
    w.call = Call::new("");
    w.call.peer("ready", "", 0.0);
    let refresh = w.call.tick(0.0);
    answer(&mut w.call, refresh, json!({"phase": "ended", "session": {"id": "operator", "name": "Agenthail orchestrator"}, "message": format!("Realtime audio failed.\n\n{TOOLS}")}));
}

fn state(mut value: Value) -> State {
    value["protocol"] = json!(1);
    let events = serde_json::from_value(value["events"].take()).unwrap_or_default();
    State { events, ..feed::reply::parse(value).unwrap_or_default() }
}

pub(super) fn job(effects: Vec<Effect>) -> Option<Job> {
    effects.into_iter().find_map(|e| if let Effect::Fetch(job) = e { Some(job) } else { None })
}

fn answer(call: &mut Call, effects: Vec<Effect>, value: Value) -> Vec<Effect> {
    match job(effects) {
        Some(job) => call.reply(job, Ok(state(value)), 0.0),
        None => Vec::new(),
    }
}

fn fresh(w: &mut Win, target: &str, name: &str) {
    super::history::reset();
    w.call = Call::new(target);
    w.name = name.to_string();
    w.fill_route(target, name);
    w.menu = false;
    w.details = false;
    w.routing = false;
    w.offer = None;
    w.ask = None;
    w.call.peer("ready", "", 0.0);
    let refresh = w.call.tick(0.0);
    answer(&mut w.call, refresh, json!({"phase": "ready", "session": {"id": "operator", "name": "Agenthail orchestrator"}}));
}

fn dial(w: &mut Win) -> String {
    let target = (!w.call.target.is_empty()).then(|| json!({"id": w.call.target, "name": w.name}));
    let base = json!({"phase": "ready", "session": {"id": "operator", "name": "Agenthail orchestrator"}, "target": target});
    let select = w.call.call();
    let prepare = answer(&mut w.call, select, base.clone());
    answer(&mut w.call, prepare, base);
    let id = w.call.attempt().unwrap_or_default().to_string();
    w.call.mic(&id, true);
    id
}

fn talk(w: &mut Win, events: Value) {
    talk_with(w, events, json!(null));
}

fn talk_with(w: &mut Win, events: Value, brief: Value) {
    let id = dial(w);
    let target = (!w.call.target.is_empty()).then(|| json!({"id": w.call.target, "name": w.name}));
    let start = w.call.peer("offer", "v=0", 0.0);
    answer(&mut w.call, start, json!({"phase": "negotiating", "attemptId": id, "target": target}));
    w.call.peer("connection", "connected", 0.0);
    let connected = w.call.peer("channel", "open", 0.0);
    answer(&mut w.call, connected, json!({"phase": "connected", "attemptId": id, "session": {"id": "operator", "name": "Agenthail orchestrator"}, "target": target, "events": events, "brief": brief, "audioProvider": "OpenAI Realtime", "codingProvider": "codex", "skillDigest": "sha256:4f1c9a07"}));
}

fn lines(open: bool) -> Value {
    let mut events = vec![
        json!({"sequence": 1, "method": "thread/realtime/transcript/done", "params": {"role": "user", "text": "What is the builder working on?"}}),
        json!({"sequence": 2, "method": "thread/realtime/transcript/done", "params": {"role": "assistant", "text": "The builder is running the fixture test suite. Two of five packages have passed so far."}}),
        json!({"sequence": 3, "method": "thread/realtime/transcript/done", "params": {"role": "user", "text": "Tell me when it finishes."}}),
    ];
    if open {
        events.push(json!({"sequence": 4, "method": "thread/realtime/transcript/delta", "params": {"role": "assistant", "delta": "I'll tell you as soon as the last package"}}));
    }
    Value::Array(events)
}

fn live_before_words(w: &mut Win) {
    fresh(w, "", "");
    talk(w, json!([]));
}

fn again(w: &mut Win, events: Value) {
    connected(w);
    super::history::end_call(w.call.state.as_ref());
    w.call = Call::new("");
    w.call.peer("ready", "", 0.0);
    let refresh = w.call.tick(0.0);
    answer(&mut w.call, refresh, json!({"phase": "ready", "session": {"id": "operator", "name": "Agenthail orchestrator"}}));
    talk(w, events);
}

fn second_call_connecting(w: &mut Win) {
    again(w, json!([]));
}

fn second_call(w: &mut Win) {
    again(w, json!([{"sequence": 1, "method": "thread/realtime/transcript/done", "params": {"role": "user", "text": "Hi again. Did it finish?"}}]));
}

fn ready(w: &mut Win) {
    fresh(w, "", "");
}

fn connected(w: &mut Win) {
    fresh(w, "", "");
    talk(w, lines(false));
}

fn speaking(w: &mut Win) {
    fresh(w, "", "");
    talk(w, lines(true));
}

fn muted(w: &mut Win) {
    connected(w);
    w.call.toggle_mute();
}

fn routed(w: &mut Win) {
    fresh(w, "builder", "Builder");
    talk(w, lines(false));
}

fn transfer(w: &mut Win) {
    connected(w);
    w.route("builder", "Builder");
}

fn transferred(w: &mut Win) {
    fresh(w, "", "");
    let before = vec![
        json!({"sequence": 1, "method": "thread/realtime/transcript/done", "params": {"role": "user", "text": "What's open right now?"}}),
        json!({"sequence": 2, "method": "thread/realtime/transcript/done", "params": {"role": "assistant", "text": "Two open projects, Shop and Docs, both idle."}}),
    ];
    talk(w, Value::Array(before.clone()));
    w.route("s-approver", "@approver");
    w.sync_route();
    let id = w.call.attempt().unwrap_or_default().to_string();
    let mut after = before;
    after.push(json!({"sequence": 0, "method": "voice/target/changed", "params": {"move": 1, "targetId": "s-approver", "targetName": "shop-d8", "targetLabel": "@approver"}}));
    after.push(json!({"sequence": 3, "method": "thread/realtime/transcript/done", "params": {"role": "assistant", "text": "You're now connected to that session."}}));
    after.push(json!({"sequence": 4, "method": "thread/realtime/transcript/done", "params": {"role": "user", "text": "Reply with one word."}}));
    after.push(json!({"sequence": 5, "method": "thread/realtime/transcript/done", "params": {"role": "assistant", "text": "Noted."}}));
    let moved = w.call.transfer("s-approver");
    answer(
        &mut w.call,
        moved,
        json!({"phase": "connected", "attemptId": id, "session": {"id": "operator", "name": "Agenthail orchestrator"}, "target": {"id": "s-approver", "name": "shop-d8"}, "targetLabel": "@approver", "message": "Voice transferred to @approver.", "messageLevel": "info", "events": after}),
    );
    w.offer = None;
    w.name = "@approver".into();
    w.fill_route("s-approver", "@approver");
}

fn stop_target(w: &mut Win) {
    routed(w);
    w.ask = w.call.stop_target().map(Ask::StopTarget);
}

fn denied(w: &mut Win) {
    fresh(w, "", "");
    let select = w.call.call();
    let prepare = answer(&mut w.call, select, json!({"phase": "ready"}));
    answer(&mut w.call, prepare, json!({"phase": "ready"}));
    let id = w.call.attempt().unwrap_or_default().to_string();
    w.call.mic(&id, false);
}

fn other(w: &mut Win, value: Value) {
    super::history::reset();
    w.call = Call::new("");
    w.call.peer("ready", "", 0.0);
    let refresh = w.call.tick(0.0);
    answer(&mut w.call, refresh, value);
}

fn occupied(w: &mut Win) {
    other(w, json!({"phase": "connected", "occupied": true}));
}

fn elsewhere(w: &mut Win) {
    other(w, json!({"phase": "connected", "attemptId": "another-window", "session": {"id": "operator", "name": "Agenthail orchestrator"}}));
}

fn unconfirmed(w: &mut Win) {
    connected(w);
    if let Some(stop) = job(w.call.hangup()) {
        w.call.reply(stop, Err("the daemon didn't answer in time".into()), 1.0);
    }
}

fn still_held(w: &mut Win) {
    unconfirmed(w);
    let id = w.call.state.as_ref().and_then(|s| s.attempt_id.clone());
    w.call.expire(100.0);
    let refresh = w.call.tick(100.0);
    answer(&mut w.call, refresh, json!({"phase": "unknown", "attemptId": id}));
}

fn host_ended(w: &mut Win) {
    fresh(w, "", "");
    let id = dial(w);
    let start = w.call.peer("offer", "v=0", 0.0);
    answer(&mut w.call, start, json!({"phase": "negotiating", "attemptId": id}));
    let refresh = w.call.tick(5.0);
    answer(&mut w.call, refresh, json!({"phase": "ended", "attemptId": id, "message": "Codex on this host is not signed in, and voice needs its login."}));
}

fn new_conversation(w: &mut Win) {
    fresh(w, "", "");
    w.ask = Some(Ask::NewConversation);
}

fn briefed(w: &mut Win) {
    fresh(w, "builder", "Builder");
    let as_of = time::OffsetDateTime::now_utc() - time::Duration::minutes(3);
    let as_of = as_of.format(&time::format_description::well_known::Rfc3339).unwrap_or_default();
    talk_with(w, lines(false), json!({"sessionId": "builder", "asOf": as_of, "bytes": 6200, "exchanges": 4, "omitted": ["2 older exchanges", "tool output"]}));
}

fn details(w: &mut Win) {
    routed(w);
    w.details = true;
}

fn route_typed(w: &mut Win) {
    fresh(w, "", "");
    w.route_edit = rune::TextEdit::new("@builder");
}

fn setup_stuck(w: &mut Win) {
    super::history::reset();
    w.call = Call::new("");
    w.call.tick(0.0);
    w.call.setup(feed::voice::Setup::Page, 0.0);
    w.call.tick(20.0);
}
