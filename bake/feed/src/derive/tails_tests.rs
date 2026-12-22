use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::live::{Fetched, Overview};
use super::tails::{self, IN_FLIGHT, TAIL_ITEMS, Tail, Tails};
use super::*;
use crate::Item;
use crate::catalog::{Client, Session, parse_time};

fn session(id: &str, last_active: &str) -> Session {
    serde_json::from_value(json!({"id": id, "name": id, "lastActive": last_active, "project": {"id": "p", "name": "P"}})).unwrap()
}

fn said_row(id: &str, at: &str, text: &str) -> Value {
    json!({"id": id, "kind": "message", "role": "user", "text": text, "timestamp": at})
}

fn reply_row(id: &str) -> Value {
    json!({"id": id, "kind": "message", "role": "assistant", "text": "ok", "timestamp": "2026-11-24T10:30:00Z"})
}

fn said(id: &str, at: &str, text: &str) -> Item {
    serde_json::from_value(said_row(id, at, text)).unwrap()
}

fn frame(v: serde_json::Value) -> Vec<String> {
    vec![format!("data: {v}"), String::new()]
}

fn upsert(seq: u64, row: Value) -> Vec<String> {
    frame(json!({"seq": seq, "data": {"op": "upsert", "itemId": row["id"]}, "item": row}))
}

fn lines(v: Vec<String>) -> impl Iterator<Item = std::io::Result<String>> {
    v.into_iter().map(Ok)
}

fn long_conversation_steered_at(at: &str) -> Vec<Value> {
    let mut rows = vec![said_row("start", "2026-11-24T10:00:00Z", "build it")];
    rows.extend((0..TAIL_ITEMS + 10).map(|i| reply_row(&format!("r{i}"))));
    rows.push(said_row("steer", at, "use the other table"));
    rows
}

fn tail(items: Vec<Item>) -> Tail {
    Tail { items: items.into(), prompted_before: false, seq: 0 }
}

fn overview_with(sessions: Vec<Session>) -> Overview {
    let recorded: Recorded = serde_json::from_value(json!({"updatedAt": "2026-11-24T12:00:00Z", "projects": [{"id": "p", "displayName": "P"}]})).unwrap();
    let mut ov = Overview::default();
    ov.refresh(Fetched { recorded, sessions: std::sync::Arc::new(sessions), ledgers: Default::default(), held: Vec::new(), asked: Vec::new(), actors_at: Instant::now(), usage: None, moved: Vec::new() });
    ov
}

fn hands_on_ids(w: &World) -> Vec<String> {
    let mut ids: Vec<String> = w.hands_on(&[]).iter().map(|s| s.id.clone()).collect();
    ids.sort();
    ids
}

#[test]
fn a_stream_tail_rebuilds_items_with_appends_and_removals() {
    let mut v = vec![": connected".to_string(), String::new()];
    v.extend(frame(json!({"seq": 1, "data": {"op": "upsert", "itemId": "a"}, "item": {"id": "a", "kind": "message", "role": "assistant", "text": "Hel"}})));
    v.extend(frame(json!({"seq": 2, "type": "append", "itemId": "a", "from": 3, "text": "lo"})));
    v.extend(frame(json!({"seq": 3, "data": {"op": "upsert", "itemId": "b"}, "item": {"id": "b", "kind": "message", "role": "user", "text": "gone"}})));
    v.extend(frame(json!({"seq": 4, "data": {"op": "remove", "itemId": "b"}})));
    v.push(": live".into());
    let tail = tails::read(lines(v)).unwrap();
    assert_eq!(tail.items.iter().map(|i| (i.id.as_str(), i.text.as_str())).collect::<Vec<_>>(), [("a", "Hello")]);
}

#[test]
fn a_replay_cut_off_before_the_live_point_is_not_kept_and_is_read_again_later() {
    let now = parse_time("2026-11-24T12:00:00Z").unwrap();
    let sessions = vec![session("a", "2026-11-24T11:50:00Z")];
    let prefix = upsert(1, said_row("1", "2026-11-24T10:00:00Z", "start"));
    let ended = tails::read(lines(prefix.clone()));
    assert!(ended.is_err(), "a stream that closes partway is not a tail");
    let broken = tails::read(lines(prefix).chain([Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "timed out"))]));
    assert!(broken.is_err(), "a read that times out partway is not a tail");
    let mut tails = Tails::default();
    assert_eq!(tails.due(&sessions, now, &HashSet::new()).len(), 1);
    tails.take("a", "2026-11-24T11:50:00Z".into(), broken);
    assert!(tails.due(&sessions, now, &HashSet::new()).is_empty(), "a failed read waits before trying again");
    let moved = vec![session("a", "2026-11-24T11:55:00Z")];
    assert!(tails.due(&moved, now, &HashSet::new()).is_empty(), "new activity doesn't cut the wait after a failure short");
    assert!(tails.due(&[], now, &HashSet::new()).is_empty());
    assert!(tails.due(&moved, now, &HashSet::new()).is_empty(), "dropping out of the recent sessions and back doesn't cut it short either");
    tails.failed_until_now("a");
    assert_eq!(tails.due(&moved, now, &HashSet::new()).len(), 1, "once the wait is over the chat is read again");
    tails.take("a", "2026-11-24T11:55:00Z".into(), tails::read(lines(vec![": live".into()])));
    let sessions = moved;
    assert!(tails.due(&sessions, now, &HashSet::new()).is_empty(), "a complete tail is kept, even an empty one");
}

#[test]
fn a_tail_keeps_the_last_items_and_shortens_long_tool_output() {
    let mut items: Vec<Item> = (0..TAIL_ITEMS + 20).map(|i| said(&format!("m{i}"), "2026-11-24T11:00:00Z", "hi")).collect();
    let last = items.len() - 1;
    items[last].kind = "toolResult".into();
    items[last].text = "é".repeat(2000);
    let tail = tails::trim(&items);
    assert_eq!(tail.items.len(), TAIL_ITEMS);
    assert_eq!(tail.items[0].id, "m20");
    assert!(tail.items[TAIL_ITEMS - 1].text.len() <= 1200);
    assert!(tail.prompted_before);
}

#[test]
fn only_recent_sessions_without_a_pane_are_fetched_and_again_only_when_they_move() {
    let now = parse_time("2026-11-24T12:00:00Z").unwrap();
    let sessions = vec![session("fresh", "2026-11-24T11:50:00Z"), session("open", "2026-11-24T11:55:00Z"), session("old", "2026-11-20T11:00:00Z")];
    let open: HashSet<String> = ["open".to_string()].into();
    let mut tails = Tails::default();
    let due = tails.due(&sessions, now, &open);
    assert_eq!(due, [("fresh".to_string(), "2026-11-24T11:50:00Z".to_string())]);
    assert!(tails.due(&sessions, now, &open).is_empty(), "already being fetched");
    tails.take("fresh", "2026-11-24T11:50:00Z".into(), Ok(tail(vec![said("x", "2026-11-24T11:40:00Z", "go")])));
    assert!(tails.due(&sessions, now, &open).is_empty(), "nothing moved");
    let moved = vec![session("fresh", "2026-11-24T11:58:00Z")];
    assert_eq!(tails.due(&moved, now, &open).len(), 1);
}

#[test]
fn reads_in_flight_stay_bounded_when_the_recent_sessions_change() {
    let now = parse_time("2026-11-24T12:00:00Z").unwrap();
    let batch = |prefix: &str| (0..10).map(|i| session(&format!("{prefix}{i}"), "2026-11-24T11:50:00Z")).collect::<Vec<_>>();
    let mut tails = Tails::default();
    let first = tails.due(&batch("a"), now, &HashSet::new());
    assert_eq!(first.len(), IN_FLIGHT);
    assert!(tails.due(&batch("b"), now, &HashSet::new()).is_empty(), "earlier reads still count while they run");
    tails.take(&first[0].0, first[0].1.clone(), Err("timed out".into()));
    assert_eq!(tails.due(&batch("b"), now, &HashSet::new()).len(), 1);
}

#[test]
fn a_world_rebuilt_from_unchanged_panes_shows_the_same_and_a_new_line_does_not() {
    let mut ov = overview_with(vec![session("a", "2026-11-24T11:58:00Z"), session("b", "2026-11-24T11:59:00Z")]);
    let a = [said("1", "2026-11-24T10:00:00Z", "start")];
    let b = [said("1", "2026-11-24T11:00:00Z", "other")];
    let first = ov.world(&[("a", &a, Some(1)), ("b", &b, Some(1))]);
    assert!(first.same_shown(&ov.world(&[("a", &a, Some(1)), ("b", &b, Some(1))])), "the same panes again");
    let grown = [said("1", "2026-11-24T10:00:00Z", "start"), said("2", "2026-11-24T11:59:30Z", "more")];
    assert!(!first.same_shown(&ov.world(&[("a", &grown, Some(2)), ("b", &b, Some(1))])), "a chat that said more");
}

#[test]
fn hands_on_comes_from_fetched_tails_and_loaded_panes() {
    let mut ov = overview_with(vec![session("fetched", "2026-11-24T11:58:00Z"), session("paned", "2026-11-24T11:59:00Z")]);
    assert!(ov.world(&[]).hands_on(&[]).is_empty());
    let open: HashSet<String> = ["paned".to_string()].into();
    let due = ov.due_tails(&open);
    assert_eq!(due.len(), 1);
    ov.take_tail("fetched", due[0].1.clone(), Ok(tail(vec![said("1", "2026-11-24T10:00:00Z", "start"), said("2", "2026-11-24T11:50:00Z", "try again")])), None);
    let pane = [said("1", "2026-11-24T10:00:00Z", "start"), said("2", "2026-11-24T11:55:00Z", "and this")];
    assert_eq!(hands_on_ids(&ov.world(&[("paned", &pane, None)])), ["fetched", "paned"]);
}

#[test]
fn a_long_conversation_steered_once_recently_is_hands_on() {
    let mut ov = overview_with(vec![session("fetched", "2026-11-24T11:58:00Z"), session("paned", "2026-11-24T11:59:00Z"), session("quiet", "2026-11-24T11:57:00Z")]);
    let rows = long_conversation_steered_at("2026-11-24T11:50:00Z");
    let conversation: Vec<Item> = rows.iter().map(|r| serde_json::from_value(r.clone()).unwrap()).collect();
    let mut v = Vec::new();
    for (seq, row) in rows.into_iter().enumerate() {
        v.extend(upsert(seq as u64 + 1, row));
    }
    v.push(": live".into());
    let open: HashSet<String> = ["paned".to_string()].into();
    for (id, at, _) in ov.due_tails(&open) {
        let read = if id == "fetched" { tails::read(lines(v.clone())) } else { Ok(tails::trim(&conversation[conversation.len() - 20..conversation.len() - 1])) };
        ov.take_tail(&id, at, read, None);
    }
    assert_eq!(hands_on_ids(&ov.world(&[("paned", &conversation, None)])), ["fetched", "paned"], "a session whose only kept prompt is not its first still counts; one with none does not");
}

fn serve(respond: impl FnOnce(&mut std::net::TcpStream) + Send + 'static) -> Client {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        while request.read_line(&mut line).is_ok_and(|n| n > 0) && line != "\r\n" {
            line.clear();
        }
        respond(&mut stream);
    });
    Client::new(&base, "t")
}

const HEAD: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n";
const BUDGET: Duration = Duration::from_millis(1500);
const SLACK: Duration = Duration::from_millis(700);

#[test]
fn a_tail_read_ends_within_its_budget_when_headers_are_slow() {
    let client = serve(|stream| {
        std::thread::sleep(Duration::from_secs(5));
        let _ = stream.write_all(HEAD);
    });
    let start = Instant::now();
    assert!(tails::fetch(&client, "a", BUDGET, None).0.is_err());
    assert!(start.elapsed() < BUDGET + SLACK, "took {:?}", start.elapsed());
}

#[test]
fn a_tail_read_ends_within_its_budget_when_rows_trickle_in() {
    let client = serve(|stream| {
        std::thread::sleep(Duration::from_millis(800));
        let _ = stream.write_all(HEAD);
        for seq in 1..50u64 {
            let mut row = upsert(seq, reply_row(&format!("r{seq}"))).join("\n");
            row.push('\n');
            if stream.write_all(row.as_bytes()).and_then(|_| stream.flush()).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    });
    let start = Instant::now();
    assert!(tails::fetch(&client, "a", BUDGET, None).0.is_err(), "rows that never reach the live point are not a tail");
    assert!(start.elapsed() < BUDGET + SLACK, "took {:?}", start.elapsed());
}

#[test]
fn a_tail_read_returns_at_the_live_point_while_the_stream_stays_open() {
    let client = serve(|stream| {
        let mut body = HEAD.to_vec();
        body.extend(upsert(1, said_row("1", "2026-11-24T10:00:00Z", "start")).join("\n").as_bytes());
        body.extend(b"\n: live\n\n");
        let _ = stream.write_all(&body);
        std::thread::sleep(Duration::from_secs(5));
    });
    let start = Instant::now();
    let tail = tails::fetch(&client, "a", BUDGET, None).0.unwrap();
    assert_eq!(tail.items.len(), 1);
    assert!(start.elapsed() < Duration::from_millis(500), "took {:?}", start.elapsed());
}

#[test]
fn a_followed_session_is_read_even_when_it_is_not_among_the_recent_ones() {
    let now = parse_time("2026-11-24T12:00:00Z").unwrap();
    let sessions = vec![session("fresh", "2026-11-24T11:50:00Z"), session("operator", "2026-11-20T11:00:00Z")];
    let mut tails = Tails::default();
    assert!(tails.follow(Some("operator".into())), "a newly followed session asks for a read");
    assert!(!tails.follow(Some("operator".into())));
    let mut due: Vec<String> = tails.due(&sessions, now, &HashSet::new()).into_iter().map(|(id, _)| id).collect();
    due.sort();
    assert_eq!(due, ["fresh", "operator"]);
    tails.take("operator", "2026-11-20T11:00:00Z".into(), Ok(tail(vec![])));
    assert!(tails.due(&sessions, now, &HashSet::new()).is_empty(), "read again only when it moves");
    assert!(tails.follow(None));
    tails.due(&sessions, now, &HashSet::new());
    assert!(tails.held().all(|(id, _)| id != "operator"), "an unfollowed old session is let go");
}

fn journal(rows: &[(u64, Value)]) -> String {
    let mut body = String::new();
    for (seq, row) in rows {
        body.push_str(&upsert(*seq, row.clone()).join("\n"));
        body.push('\n');
    }
    body.push_str(": live\n\n");
    body
}

fn daemon(replies: Vec<String>) -> (Client, std::sync::mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (asked, paths) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for reply in replies {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            request.read_line(&mut line).unwrap();
            asked.send(line.split_whitespace().nth(1).unwrap_or_default().to_string()).unwrap();
            loop {
                line.clear();
                if request.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    (Client::new(&base, "t"), paths)
}

#[test]
fn a_tail_read_again_takes_only_what_came_after_the_last_one() {
    let head = String::from_utf8(HEAD.to_vec()).unwrap();
    let first = head.clone() + &journal(&[(1, said_row("1", "2026-11-24T10:00:00Z", "start")), (2, reply_row("2"))]);
    let second = head + &journal(&[(3, said_row("3", "2026-11-24T11:50:00Z", "and now this"))]);
    let (client, paths) = daemon(vec![first, second]);
    let (tail, at) = tails::fetch(&client, "a", BUDGET, None);
    assert_eq!(tail.unwrap().items.len(), 2);
    assert!(paths.recv().unwrap().ends_with("after=0"));
    let (tail, at) = tails::fetch(&client, "a", BUDGET, at);
    assert!(paths.recv().unwrap().ends_with("after=2"), "the second read starts where the first stopped");
    let ids: Vec<String> = tail.unwrap().items.iter().map(|i| i.id.clone()).collect();
    assert_eq!(ids, ["1", "2", "3"], "the held rows and the new one make the tail");
    assert!(at.is_some());
}

#[test]
fn a_tail_that_cannot_resume_reads_the_whole_journal_again() {
    let head = String::from_utf8(HEAD.to_vec()).unwrap();
    let first = head.clone() + &journal(&[(1, said_row("1", "2026-11-24T10:00:00Z", "start"))]);
    let gap = "HTTP/1.1 409 Conflict\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_string();
    let full = head + &journal(&[(1, said_row("1", "2026-11-24T10:00:00Z", "start")), (9, said_row("9", "2026-11-24T11:50:00Z", "later"))]);
    let (client, paths) = daemon(vec![first, gap, full]);
    let (_, at) = tails::fetch(&client, "a", BUDGET, None);
    let (tail, _) = tails::fetch(&client, "a", BUDGET, at);
    let asked: Vec<String> = paths.try_iter().collect();
    assert!(asked[1].ends_with("after=1") && asked[2].ends_with("after=0"), "{asked:?}");
    assert_eq!(tail.unwrap().items.len(), 2);
}

#[test]
fn a_held_tail_keeps_only_its_recent_rows_and_still_knows_an_early_prompt() {
    let mut rows = vec![(1, said_row("p", "2026-11-24T09:00:00Z", "the first ask"))];
    rows.extend((2..=400u64).map(|seq| (seq, reply_row(&format!("r{seq}")))));
    let head = String::from_utf8(HEAD.to_vec()).unwrap();
    let late = head.clone() + &journal(&[(401, reply_row("r401"))]);
    let (client, _paths) = daemon(vec![head + &journal(&rows), late]);
    let (tail, at) = tails::fetch(&client, "a", BUDGET, None);
    let tail = tail.unwrap();
    assert!(tail.prompted_before && tail.items.len() == tails::TAIL_ITEMS);
    let (tail, _) = tails::fetch(&client, "a", BUDGET, at);
    let tail = tail.unwrap();
    assert!(tail.prompted_before, "a prompt let go from the held rows still counts");
    assert_eq!(tail.items.last().unwrap().id, "r401");
}

#[test]
fn a_change_reaching_rows_a_held_tail_let_go_reads_the_whole_journal_again() {
    let mut rows = vec![(1, said_row("p", "2026-11-24T09:00:00Z", "the first ask"))];
    rows.extend((2..=400u64).map(|seq| (seq, reply_row(&format!("r{seq}")))));
    let head = String::from_utf8(HEAD.to_vec()).unwrap();
    let edit = head.clone() + &journal(&[(401, said_row("p", "2026-11-24T09:00:00Z", "the first ask, edited"))]);
    let mut full = rows.clone();
    full[0] = (1, said_row("p", "2026-11-24T09:00:00Z", "the first ask, edited"));
    let (client, paths) = daemon(vec![head.clone() + &journal(&rows), edit, head + &journal(&full)]);
    let (_, at) = tails::fetch(&client, "a", BUDGET, None);
    let (tail, at) = tails::fetch(&client, "a", BUDGET, at);
    let asked: Vec<String> = paths.try_iter().collect();
    assert!(asked[1].ends_with("after=400") && asked[2].ends_with("after=0"), "{asked:?}");
    let tail = tail.unwrap();
    assert_eq!(tail.items.len(), TAIL_ITEMS);
    assert!(tail.prompted_before && at.is_some());
}

#[test]
fn removals_that_thin_a_held_tail_below_its_length_read_the_whole_journal_again() {
    let rows: Vec<(u64, Value)> = (1..=400u64).map(|seq| (seq, reply_row(&format!("r{seq}")))).collect();
    let head = String::from_utf8(HEAD.to_vec()).unwrap();
    let mut gone = head.clone();
    for (n, seq) in (200..=400u64).enumerate() {
        gone.push_str(&format!("data: {}\n\n", json!({"seq": 401 + n as u64, "data": {"op": "remove", "itemId": format!("r{seq}")}})));
    }
    gone.push_str(": live\n\n");
    let kept: Vec<(u64, Value)> = rows[..199].to_vec();
    let (client, paths) = daemon(vec![head.clone() + &journal(&rows), gone, head + &journal(&kept)]);
    let (_, at) = tails::fetch(&client, "a", BUDGET, None);
    let (tail, _) = tails::fetch(&client, "a", BUDGET, at);
    let asked: Vec<String> = paths.try_iter().collect();
    assert!(asked[2].ends_with("after=0"), "{asked:?}");
    let tail = tail.unwrap();
    assert_eq!(tail.items.len(), TAIL_ITEMS, "the full read brings back rows the held tail had let go");
    assert_eq!(tail.items.last().unwrap().id, "r199");
}

#[test]
fn a_tail_that_outgrew_the_daemon_journal_starts_over_from_a_full_read() {
    let rows: Vec<(u64, Value)> = (1..=2400u64).map(|seq| (seq, reply_row(&format!("r{seq}")))).collect();
    let head = String::from_utf8(HEAD.to_vec()).unwrap();
    let (client, paths) = daemon(vec![head.clone() + &journal(&rows), head + &journal(&rows)]);
    let (tail, at) = tails::fetch(&client, "a", BUDGET, None);
    assert_eq!(tail.unwrap().items.len(), TAIL_ITEMS);
    assert!(at.is_none(), "more rows let go than the daemon keeps: the next read sees what a fresh one would");
    tails::fetch(&client, "a", BUDGET, at).0.unwrap();
    let asked: Vec<String> = paths.try_iter().collect();
    assert!(asked.iter().all(|p| p.ends_with("after=0")), "{asked:?}");
}

#[test]
fn the_followed_session_is_read_before_busier_recent_ones() {
    let now = parse_time("2026-11-24T12:00:00Z").unwrap();
    let mut sessions: Vec<Session> = (0..10).map(|i| session(&format!("s{i}"), "2026-11-24T11:50:00Z")).collect();
    sessions.push(session("op", "2026-11-24T09:00:00Z"));
    let mut tails = Tails::default();
    tails.follow(Some("op".into()));
    let first = tails.due(&sessions, now, &HashSet::new());
    assert_eq!(first.len(), IN_FLIGHT);
    assert_eq!(first[0].0, "op", "the call window's orchestrator doesn't wait behind other sessions");
}

#[test]
fn a_pane_counts_over_a_finished_transcript_read_only_once_it_is_read_through() {
    let mut ov = overview_with(vec![session("a", "2026-11-24T11:58:00Z")]);
    let due = ov.due_tails(&HashSet::new());
    ov.take_tail("a", due[0].1.clone(), Ok(Tail { seq: 5, ..tail(vec![said("1", "2026-11-24T10:00:00Z", "start"), said("2", "2026-11-24T11:50:00Z", "try again")]) }), None);
    let opening = [said("1", "2026-11-24T10:00:00Z", "start")];
    assert_eq!(hands_on_ids(&ov.world(&[("a", &opening, None)])), ["a"], "a pane still replaying doesn't hide what the finished read found");
    assert_eq!(hands_on_ids(&ov.world(&[("a", &[], None)])), ["a"]);
    assert_eq!(hands_on_ids(&ov.world(&[("a", &opening, Some(4))])), ["a"], "a pane read through but behind the finished read doesn't outrank it");
    assert!(hands_on_ids(&ov.world(&[("a", &opening, Some(5))])).is_empty(), "a pane read through as far as the finished read is the transcript that counts");
    assert!(hands_on_ids(&ov.world(&[("a", &[], Some(6))])).is_empty(), "even when it is empty");
    let w = ov.world(&[("a", &opening, None)]);
    assert!(w.tail_read.contains_key("a"), "the finished read stays the one shown as read while the pane replays");
}
