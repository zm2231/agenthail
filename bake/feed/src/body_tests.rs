use serde_json::json;

use super::*;
use crate::mock::{daemon, replies};

fn paths(seen: &std::sync::mpsc::Receiver<(String, Value)>) -> Vec<String> {
    seen.try_iter().map(|(path, _)| path).collect()
}

const BASE: &str = "/api/v1/session-stream-body?id=s1&ref=body%2Fa";

#[test]
fn a_body_that_fits_in_one_reply_takes_one_request_with_no_version() {
    let (client, seen) = daemon(replies(&[(200, r#"{"version":7,"start":0,"end":5,"total":5,"body":"hello","truncated":false}"#)]));
    assert_eq!(client.full_body("s1", "body/a", None).unwrap().text, "hello");
    assert_eq!(paths(&seen), [format!("{BASE}&start=0")]);
}

#[test]
fn later_ranges_send_the_version_the_first_reply_returned_and_follow_its_end() {
    let (client, seen) = daemon(replies(&[
        (200, r#"{"version":7,"start":0,"end":12,"total":21,"body":"��héllo","truncated":true}"#),
        (200, r#"{"version":7,"start":12,"end":21,"total":21,"body":" — done","truncated":false}"#),
    ]));
    assert_eq!(client.full_body("s1", "body/a", None).unwrap().text, "\u{FFFD}\u{FFFD}héllo — done");
    assert_eq!(paths(&seen), [format!("{BASE}&start=0"), format!("{BASE}&start=12&version=7")]);
}

#[test]
fn a_body_rewritten_while_loading_starts_again_and_ends_with_the_new_text() {
    let (client, seen) = daemon(replies(&[
        (200, r#"{"version":7,"start":0,"end":4,"total":8,"body":"old ","truncated":true}"#),
        (409, r#"{"error":{"code":"body_rewritten","message":"The body was rewritten."},"version":9,"total":3}"#),
        (200, r#"{"version":9,"start":0,"end":3,"total":3,"body":"new","truncated":false}"#),
    ]));
    assert_eq!(client.full_body("s1", "body/a", None).unwrap().text, "new");
    assert_eq!(paths(&seen), [format!("{BASE}&start=0"), format!("{BASE}&start=4&version=7"), format!("{BASE}&start=0")]);
    let rewritten = r#"{"error":{"code":"body_rewritten","message":"The body was rewritten."}}"#;
    let (client, seen) = daemon(replies(&[(409, rewritten), (409, rewritten), (409, rewritten)]));
    assert!(matches!(client.full_body("s1", "body/a", None), Err(Miss::Failed(_))), "restarts are bounded");
    assert_eq!(paths(&seen).len(), 3);
}

#[test]
fn a_result_that_grows_while_loading_ends_with_all_of_it() {
    let (client, _seen) = daemon(replies(&[
        (200, r#"{"version":7,"start":0,"end":4,"total":8,"body":"one ","truncated":true}"#),
        (200, r#"{"version":7,"start":4,"end":8,"total":12,"body":"two ","truncated":true}"#),
        (200, r#"{"version":7,"start":8,"end":12,"total":12,"body":"tri.","truncated":false}"#),
    ]));
    assert_eq!(client.full_body("s1", "body/a", None).unwrap().text, "one two tri.");
}

#[test]
fn unreadable_and_no_longer_kept_bodies_say_which() {
    let (client, _seen) = daemon(replies(&[
        (503, r#"{"error":{"code":"body_unreadable","message":"History could not be read."}}"#),
        (404, r#"{"error":{"code":"body_unavailable","message":"The retained body is unavailable."}}"#),
        (400, r#"{"error":{"code":"invalid_range","message":"bad range"}}"#),
    ]));
    assert_eq!(client.full_body("s1", "x", None), Err(Miss::Unreadable));
    assert_eq!(client.full_body("s1", "x", None), Err(Miss::Unavailable));
    assert_eq!(client.full_body("s1", "x", None), Err(Miss::Failed("bad range".into())));
}

#[test]
fn an_older_daemon_without_versions_is_read_twice_and_only_kept_when_both_agree() {
    let piece = |start: usize, total: usize, text: &str, more: bool| json!({"start": start, "end": start + text.len(), "total": total, "body": text, "truncated": more}).to_string();
    let list = [piece(0, 4, "ab", true), piece(2, 4, "cd", false), piece(0, 4, "ab", true), piece(2, 4, "cd", false)];
    let (client, seen) = daemon(list.iter().map(|b| (200, b.clone())).collect());
    assert_eq!(client.full_body("s1", "body/a", None).unwrap().text, "abcd");
    assert!(paths(&seen).iter().all(|p| !p.contains("version=")));
    let resized = [piece(0, 4, "ab", true), piece(2, 6, "cd", true), piece(0, 2, "ok", false)];
    let (client, _seen) = daemon(resized.iter().map(|b| (200, b.clone())).collect());
    assert_eq!(client.full_body("s1", "body/a", None).unwrap().text, "ok", "a body that changed size between pieces is read again");
    let one = [piece(0, 2, "ok", false)];
    let (client, seen) = daemon(one.iter().map(|b| (200, b.clone())).collect());
    assert_eq!(client.full_body("s1", "body/a", None).unwrap().text, "ok");
    assert_eq!(paths(&seen).len(), 1, "one piece is one read");
}

#[test]
fn a_body_stops_at_the_cap_and_when_the_daemon_stops_moving() {
    let mut starts = Vec::new();
    let read = read_body(None, |start, _| {
        starts.push(start);
        Ok(json!({"version": 1, "end": start + (4 << 20), "total": 64 << 20, "body": "x", "truncated": true}))
    });
    assert_eq!(read, Err(Miss::Failed("it is larger than the daemon keeps".into())));
    assert_eq!(starts, [0, 4 << 20, 8 << 20]);
    let stuck = read_body(None, |start, _| Ok(json!({"version": 1, "end": start, "total": 9, "body": "", "truncated": true})));
    assert_eq!(stuck, Err(Miss::Failed("the daemon stopped returning more of it".into())));
}

#[test]
fn a_body_that_only_grew_is_read_from_the_end_of_the_held_text() {
    let (client, seen) = daemon(replies(&[(200, r#"{"version":"v7","start":6,"end":10,"total":10,"body":" two","truncated":false}"#)]));
    let held = Held { text: "one is", version: "v7" };
    assert_eq!(client.full_body("s1", "body/a", Some(held)).unwrap(), Body { text: "one is two".into(), version: Some("v7".into()) });
    assert_eq!(paths(&seen), [format!("{BASE}&start=6&version=v7")]);
}

#[test]
fn a_held_text_whose_body_was_rewritten_shrank_or_refused_is_read_whole_again() {
    let whole = r#"{"version":"v9","start":0,"end":3,"total":3,"body":"new","truncated":false}"#;
    let cases = [
        (409, r#"{"error":{"code":"body_rewritten","message":"The body was rewritten."},"version":"v9","total":3}"#),
        (200, r#"{"version":"v9","start":6,"end":9,"total":9,"body":"abc","truncated":false}"#),
        (200, r#"{"version":"v7","start":6,"end":6,"total":3,"body":"","truncated":false}"#),
        (400, r#"{"error":{"code":"invalid_range","message":"The body range is invalid."}}"#),
    ];
    for (code, first) in cases {
        let (client, seen) = daemon(replies(&[(code, first), (200, whole)]));
        let read = client.full_body("s1", "body/a", Some(Held { text: "one is", version: "v7" }));
        assert_eq!(read.unwrap(), Body { text: "new".into(), version: Some("v9".into()) }, "{first}");
        assert_eq!(paths(&seen), [format!("{BASE}&start=6&version=v7"), format!("{BASE}&start=0")]);
    }
}

#[test]
fn a_body_with_no_version_comes_back_without_one() {
    let (client, _seen) = daemon(replies(&[(200, r#"{"start":0,"end":2,"total":2,"body":"ok","truncated":false}"#)]));
    assert_eq!(client.full_body("s1", "body/a", None).unwrap(), Body { text: "ok".into(), version: None });
}
