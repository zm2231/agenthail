use std::sync::{Arc, Mutex};

use feed::source::Message;

use super::redraw::{answering, live_pane, said, until_quiet};
use super::*;

#[test]
fn a_turn_that_ends_or_compacts_rereads_the_context_once_and_only_for_a_chat_on_screen() {
    if !isolated("context_refetch::a_turn_that_ends_or_compacts_rereads_the_context_once_and_only_for_a_chat_on_screen") {
        return;
    }
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let heard = asked.clone();
    let (client, reads) = answering(move |path| {
        if let Some(id) = path.strip_prefix("/api/v1/session-metadata?id=") {
            heard.lock().unwrap().push(id.to_string());
        }
        json!({})
    });
    let dir = Dir::new("context-refetch");
    let mut app = app(sessions(&["a", "b"]), &dir);
    app.fixtures = None;
    let mut rt = runtime(app, (1440.0, 900.0));
    rt.update(|s, _| {
        s.hosts.connected(client);
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("a"));
    });
    until_quiet(&mut rt, &reads);
    let a = live_pane(&mut rt, "a");
    let b = live_pane(&mut rt, "b");
    a.send(Message::CaughtUp).unwrap();
    b.send(Message::CaughtUp).unwrap();
    until_quiet(&mut rt, &reads);
    let count = |id: &str| asked.lock().unwrap().iter().filter(|x| *x == id).count();
    let start = (count("a"), count("b"));
    a.send(said(1, json!([{"id": "m1", "kind": "message", "role": "assistant", "text": "working"}]))).unwrap();
    until_quiet(&mut rt, &reads);
    assert_eq!(count("a"), start.0, "output alone doesn't read the context");
    a.send(said(2, json!([{"id": "d1", "kind": "done", "text": ""}]))).unwrap();
    a.send(Message::Batch(feed::source::Batch { seq: 3, events: vec![feed::wire::Event::Done] })).unwrap();
    until_quiet(&mut rt, &reads);
    assert_eq!(count("a"), start.0 + 1, "a finished turn reads it once");
    a.send(said(4, json!([{"id": "c1", "kind": "event", "title": "Context compacted", "text": ""}]))).unwrap();
    until_quiet(&mut rt, &reads);
    assert_eq!(count("a"), start.0 + 2, "a compaction reads it once");
    let usage = serde_json::from_value(json!({"usedTokens": 900, "contextWindow": 200000})).ok();
    let events = vec![feed::wire::Event::State(feed::wire::Streamed::Context(usage)), feed::wire::Event::Done];
    a.send(Message::Batch(feed::source::Batch { seq: 5, events })).unwrap();
    until_quiet(&mut rt, &reads);
    assert_eq!(count("a"), start.0 + 2, "a turn whose figure came on the stream isn't read again");
    a.send(said(6, json!([{"id": "d3", "kind": "done", "text": ""}]))).unwrap();
    until_quiet(&mut rt, &reads);
    assert_eq!(count("a"), start.0 + 3, "the next turn without a streamed figure reads it");
    b.send(said(1, json!([{"id": "d1", "kind": "done", "text": ""}]))).unwrap();
    until_quiet(&mut rt, &reads);
    assert_eq!(count("b"), start.1, "a chat not on screen isn't read");

    let z = live_pane(&mut rt, "z");
    rt.update(|s, _| {
        s.snapshots = 1;
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("z"));
    });
    until_quiet(&mut rt, &reads);
    assert!(rt.state.missing.contains_key("z"), "a chat Agenthail doesn't list shows as gone");
    let before = count("z");
    z.send(Message::CaughtUp).unwrap();
    z.send(said(1, json!([{"id": "d1", "kind": "done", "text": ""}]))).unwrap();
    until_quiet(&mut rt, &reads);
    assert_eq!(count("z"), before, "a gone chat's finished turn reads nothing");
}
