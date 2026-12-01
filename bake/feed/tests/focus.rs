use feed::blocks::{build, Kind, Options};
use feed::focus;
use feed::item::{AgentMessage, Item};
use feed::summary;

fn item(id: &str, kind: &str, title: &str, role: Option<&str>, call: Option<&str>, agent: Option<AgentMessage>) -> Item {
    Item {
        id: id.into(),
        kind: kind.into(),
        role: role.map(Into::into),
        title: title.into(),
        text: id.into(),
        call_id: call.map(Into::into),
        agent,
        ..Default::default()
    }
}

fn ids(items: &[Item]) -> Vec<&str> {
    items.iter().map(|i| i.id.as_str()).collect()
}

fn peer() -> AgentMessage {
    AgentMessage { direction: "in".into(), kind: "peer".into(), peer: Some("builder".into()), summary: "Ready".into(), ..Default::default() }
}

#[test]
fn focus_keeps_asks_in_place_and_moves_work_before_reply() {
    let send = AgentMessage { direction: "out".into(), kind: "send".into(), peer: Some("builder".into()), summary: "Go".into(), ..Default::default() };
    let items = vec![
        item("ask-person", "message", "", Some("user"), None, None),
        item("reasoning", "reasoning", "", None, None, None),
        item("bash", "toolCall", "Bash", None, Some("b"), None),
        item("bash-out", "toolResult", "Bash", None, Some("b"), None),
        item("question", "toolCall", "AskUserQuestion", None, Some("q"), None),
        item("answer", "toolResult", "AskUserQuestion", None, Some("q"), None),
        item("mcp-ask", "toolCall", "mcp__agenthail__agenthail_ask", None, Some("m"), None),
        item("codex-ask", "toolCall", "request_user_input", None, Some("c"), None),
        item("compacted", "event", "Context compacted", None, None, None),
        item("notice", "notice", "Notice", None, None, None),
        item("peer", "message", "builder", Some("peer"), None, Some(peer())),
        item("send", "toolCall", "agenthail_send", None, Some("s"), Some(send)),
        item("sent", "toolResult", "agenthail_send", None, Some("s"), None),
        item("streamed", "text", "", Some("assistant"), None, None),
        item("file", "file", "", Some("assistant"), None, None),
        item("image", "attachment", "", Some("assistant"), None, None),
        item("reply", "message", "", Some("assistant"), None, None),
        item("duration", "event", "Turn duration", None, None, None),
        item("done", "done", "", None, None, None),
        item("goal", "goal", "", None, None, None),
    ];
    let focused = focus::focused(&items);
    assert_eq!(
        ids(&focused),
        ["ask-person", "question", "answer", "mcp-ask", "codex-ask", "reasoning", "bash", "bash-out", "peer", "send", "sent", "streamed", "file", "image", "reply", "duration", "done", "goal"]
    );
    let blocks = build(&items, &Options { focus: true, fold_agents: false, turn_open: false });
    let runs: Vec<Vec<&str>> = blocks
        .iter()
        .filter_map(|b| if let Kind::Work(w) = &b.kind { Some(ids(&w.items)) } else { None })
        .collect();
    assert_eq!(runs, vec![vec!["question", "answer", "mcp-ask", "codex-ask"], vec!["reasoning", "bash", "bash-out"]]);
    let reply = blocks.iter().find(|b| b.id == "item:reply").unwrap();
    assert_eq!(reply.finished.as_deref(), Some("duration"));
    assert!(!blocks.iter().any(|b| matches!(b.kind, Kind::Notice(_))));
}

#[test]
fn turns_end_at_next_prompt_or_helper() {
    let turns = vec![
        item("p1", "message", "", Some("user"), None, None),
        item("say1", "message", "", Some("assistant"), None, None),
        item("t1", "toolCall", "Bash", None, Some("1"), None),
        item("say2", "message", "", Some("assistant"), None, None),
        item("t2", "toolCall", "Read", None, Some("2"), None),
        item("helper", "message", "", Some("peer"), None, Some(peer())),
        item("t3", "toolCall", "Bash", None, Some("3"), None),
        item("p2", "message", "", Some("user"), None, None),
        item("t4", "toolCall", "Bash", None, Some("4"), None),
    ];
    assert_eq!(ids(&focus::focused(&turns)), ["p1", "say1", "t1", "t2", "say2", "helper", "t3", "p2", "t4"]);
    let mut timed: Vec<Item> = turns.iter().filter(|i| i.kind == "toolCall").cloned().collect();
    timed[0].timestamp = Some("2026-11-17T10:00:00Z".into());
    timed[1].timestamp = Some("2026-11-17T10:06:00Z".into());
    assert_eq!(summary::focus_line(&timed[..2]), "6m of work · 2 steps");
    assert_eq!(summary::focus_line(&timed[2..3]), "1 step");
}

#[test]
fn work_after_reply_moves_above_it() {
    let after = vec![
        item("ask", "message", "", Some("user"), None, None),
        item("answer", "message", "", Some("assistant"), None, None),
        item("late", "toolCall", "Bash", None, Some("l"), None),
        item("late-out", "toolResult", "Bash", None, Some("l"), None),
        item("took", "event", "Turn duration", None, None, None),
    ];
    assert_eq!(ids(&focus::focused(&after)), ["ask", "late", "late-out", "answer", "took"]);
}

#[test]
fn end_turn_calls_are_hidden() {
    let ended = vec![
        item("bash", "toolCall", "Bash", None, Some("b"), None),
        item("end", "toolCall", "mcp__agenthail__agenthail_end_turn", None, Some("e"), None),
        item("end-ok", "toolResult", "Tool result", None, Some("e"), None),
        item("codex-end", "toolCall", "agenthail_end_turn", None, Some("ce"), None),
        item("codex-end-ok", "toolResult", "Tool result", None, Some("ce"), None),
        item("bash-out", "toolResult", "Tool result", None, Some("b"), None),
        item("lookalike", "toolCall", "mcp__other__agenthail_end_turn_later", None, Some("l"), None),
        item("reply", "message", "", Some("assistant"), None, None),
    ];
    assert_eq!(ids(&focus::shown(&ended)), ["bash", "bash-out", "lookalike", "reply"]);
}

#[test]
fn labels_count_categories() {
    let calls: Vec<Item> = ["Bash", "Bash", "Read", "mcp__agenthail__agenthail_send", "Weird"]
        .iter()
        .enumerate()
        .map(|(i, t)| item(&i.to_string(), "toolCall", t, None, None, None))
        .collect();
    assert_eq!(summary::label(&calls), "Ran 2 commands and read 1 file +2 other");
}

#[test]
fn recorded_session_replays_into_blocks() {
    let path = std::env::var("FEED_FIXTURE").unwrap_or_else(|_| "/Volumes/4/caches/agenthail-v2-fixtures/self.stream.tsv".into());
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let mut sse = feed::wire::Sse::default();
    let mut rebuild = feed::wire::Rebuild::default();
    let mut transcript = feed::Transcript::default();
    for line in text.lines() {
        let Some((_, rest)) = line.split_once('\t') else { continue };
        let Some(json) = sse.line(rest) else { continue };
        let Ok(wire) = serde_json::from_str::<feed::wire::Wire>(&json) else { continue };
        if let feed::wire::Outcome::Events(seq, events) = rebuild.apply(wire) {
            transcript.apply(seq, events);
        }
    }
    let blocks = transcript.blocks(true);
    assert!(transcript.items().len() > 50, "items {}", transcript.items().len());
    assert!(blocks.iter().any(|b| matches!(b.kind, Kind::Work(_))));
    assert!(blocks.iter().any(|b| matches!(b.kind, Kind::User(_))));
}

#[test]
fn incremental_tail_matches_full_rebuild() {
    let path = std::env::var("FEED_SYNTH").unwrap_or_else(|_| "/Volumes/4/caches/agenthail-v2-fixtures/synth60.tsv".into());
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let mut sse = feed::wire::Sse::default();
    let mut rebuild = feed::wire::Rebuild::default();
    let mut transcript = feed::Transcript::default();
    let mut shown: Vec<feed::Block> = Vec::new();
    let mut checks = 0;
    for line in text.lines() {
        let Some((_, rest)) = line.split_once('\t') else { continue };
        let Some(json) = sse.line(rest) else { continue };
        let Ok(wire) = serde_json::from_str::<feed::wire::Wire>(&json) else { continue };
        if let feed::wire::Outcome::Events(seq, events) = rebuild.apply(wire) {
            transcript.apply(seq, events);
            if let Some((start, tail)) = transcript.tail(true) {
                shown.truncate(start);
                shown.extend(tail);
            }
            assert_eq!(shown, transcript.blocks(true), "diverged after seq {seq}");
            checks += 1;
        }
    }
    assert!(checks > 100, "checks {checks}");
}

#[test]
fn snapshot_fixture_parses_and_classifies() {
    let Ok(text) = std::fs::read_to_string("/Volumes/4/caches/agenthail-v2-fixtures/snapshot.json") else { return };
    let snap: feed::catalog::Snapshot = serde_json::from_str(&text).unwrap();
    let now = feed::catalog::parse_time("2026-11-23T23:30:00Z").unwrap();
    let mut counts = std::collections::HashMap::new();
    for s in snap.sessions.iter().filter(|s| s.visible(now)) {
        *counts.entry(s.state(now)).or_insert(0) += 1;
    }
    println!("{counts:?} of {}", snap.sessions.len());
    assert!(snap.sessions.len() > 10);
}

#[test]
fn numbered_options_come_from_the_question_list() {
    let body = "For notes without a `# Title`, which should the CLI show?\n\n1. **Filename — recommended**, e.g. `shopping.md`, so each note is identifiable.\n2. `(untitled)`, explicitly marking the missing title.\n\nI'll wait for your choice.";
    let options = feed::catalog::numbered_options(body);
    assert_eq!(options.len(), 2);
    assert!(options[0].starts_with("Filename — recommended"));
    assert!(options[1].starts_with("(untitled)"));
    assert!(feed::catalog::numbered_options("Just prose, no list.").is_empty());
}

#[test]
fn edits_come_from_edit_and_patch_calls() {
    use feed::item::Item;
    let mk = |id: &str, title: &str, text: &str| Item { id: id.into(), kind: "toolCall".into(), title: title.into(), text: text.into(), ..Default::default() };
    let items = vec![
        mk("a", "Edit", r#"{"file_path":"/r/a.rs","old_string":"x = 1","new_string":"x = 2"}"#),
        mk("b", "Write", r#"{"file_path":"/r/new.md","content":"hello\n"}"#),
        mk("c", "apply_patch", "*** Begin Patch\n*** Update File: src/b.go\n@@\n keep\n-old line\n+new line\n*** End Patch"),
        mk("d", "Bash", r#"{"command":"ls"}"#),
    ];
    let e = feed::edits::edits(&items);
    assert_eq!(e.len(), 3, "{e:?}");
    assert_eq!(e[0].new, "x = 2");
    assert!(e[1].created);
    assert_eq!(e[2].path, "src/b.go");
    assert_eq!(e[2].old, "keep\nold line\n");
    assert_eq!(e[2].new, "keep\nnew line\n");
}

#[test]
fn a_running_turn_folds_its_tools_like_a_finished_one() {
    let items = vec![
        item("prompt", "message", "", Some("user"), None, None),
        item("bash", "toolCall", "Bash", None, Some("b"), None),
        item("read", "toolCall", "mcp__agenthail__agenthail_read", None, Some("r"), None),
    ];
    let live = build(&items, &Options { turn_open: true, ..Options::default() });
    let Some(Kind::Work(work)) = live.last().map(|b| &b.kind) else { panic!("{live:?}") };
    assert!(work.live && work.folds, "the running turn stays under its summary until opened");
    assert_eq!(work.label, "Ran 1 command and used 1 agenthail tool");
    let finished = build(&items, &Options::default());
    let Some(Kind::Work(done)) = finished.last().map(|b| &b.kind) else { panic!() };
    assert!(!done.live && done.folds);
}

#[test]
fn a_running_turn_folds_with_focus_off_too() {
    let calls = |n: usize| (0..n).map(|i| item(&format!("c{i}"), "toolCall", "Bash", None, Some(&format!("c{i}")), None)).collect::<Vec<_>>();
    for n in [1, 2, 3] {
        let Some(Kind::Work(w)) = build(&calls(n), &Options { focus: false, turn_open: true, ..Options::default() }).pop().map(|b| b.kind) else { panic!() };
        assert!(w.live && w.folds, "{n} running calls start folded");
    }
}

#[test]
fn a_running_turn_folds_past_an_answered_question_with_focus_off() {
    let live = |items: Vec<feed::item::Item>| match build(&items, &Options { focus: false, turn_open: true, ..Options::default() }).pop().map(|b| b.kind) {
        Some(Kind::Work(w)) => (w.folds, w.waiting),
        other => panic!("{other:?}"),
    };
    let ask = || item("q", "toolCall", "AskUserQuestion", None, Some("q"), None);
    let bash = || item("b", "toolCall", "Bash", None, Some("b"), None);
    assert_eq!(live(vec![ask(), item("a", "toolResult", "", None, Some("q"), None), bash()]), (true, vec![]), "answered: the running rows fold");
    assert_eq!(live(vec![bash(), ask()]), (true, vec!["q".to_string()]), "unanswered: the rows fold and the question stays in view");
}

#[test]
fn every_part_of_a_running_turn_folds_with_focus_off() {
    let send = AgentMessage { direction: "out".into(), kind: "send".into(), peer: Some("@collab".into()), summary: "Go".into(), body: Some("Go".into()), ..Default::default() };
    let items = vec![
        item("old", "toolCall", "Bash", None, Some("o"), None),
        item("prompt", "message", "", Some("user"), None, None),
        item("b1", "toolCall", "Bash", None, Some("b1"), None),
        item("s", "toolCall", "mcp__agenthail__agenthail_send", None, Some("s"), Some(send)),
        item("b2", "toolCall", "Bash", None, Some("b2"), None),
    ];
    let works = |turn_open| build(&items, &Options { focus: false, turn_open, ..Options::default() }).into_iter().filter_map(|b| if let Kind::Work(w) = b.kind { Some((w.items[0].id.clone(), w.live, w.folds)) } else { None }).collect::<Vec<_>>();
    assert_eq!(works(true), [("old".to_string(), false, false), ("b1".to_string(), true, true), ("b2".to_string(), true, true)], "only the open turn folds, and every part of it reads Working");
    assert!(works(false).iter().all(|(_, live, folds)| !live && !folds), "a finished turn keeps the focus-off rule");
    let woken = vec![item("old", "toolCall", "Bash", None, Some("o"), None), item("from", "message", "", None, None, Some(peer())), item("b", "toolCall", "Bash", None, Some("b"), None)];
    let folds: Vec<bool> = build(&woken, &Options { focus: false, turn_open: true, ..Options::default() }).into_iter().filter_map(|b| if let Kind::Work(w) = b.kind { Some(w.folds) } else { None }).collect();
    assert_eq!(folds, [false, true], "a turn an agent's message started begins after that message");
}

#[test]
fn a_cut_short_shell_send_still_shows_as_a_card() {
    let mut call = item("b", "toolCall", "Bash", None, Some("b"), None);
    call.truncated = true;
    let card = |call: &Item| match build(std::slice::from_ref(call), &Options::default()).first().map(|b| b.kind.clone()) {
        Some(Kind::Agent(entry)) => Some((entry.agent.chip(), entry.full_text())),
        _ => None,
    };
    call.text = "{\n  \"command\": \"cd /w && agenthail send --mode queue @collab 'Long report\\nwith more th".into();
    assert_eq!(card(&call), Some(("@collab".to_string(), "Long report\nwith more th".to_string())));
    call.text = "{\"command\":[\"bash\",\"-lc\",\"agenthail send @collab 'it costs $5' 2>&1 && echo".into();
    assert_eq!(card(&call), None, "a second command after the send");
    call.text = "{\"command\":[\"bash\",\"-lc\",\"agenthail send @collab 'it costs $5, and the rest".into();
    assert_eq!(card(&call), Some(("@collab".to_string(), "it costs $5, and the rest".to_string())));
    for other in [
        "{\"command\":\"echo agenthail send @x hi",
        "{\"command\":\"agenthail sendx @x hi",
        "{\"command\":\"agenthail send @collab \\\"$RESULT",
        "{\"command\":\"agenthail send @collab $(cat notes",
        "{\"command\":\"agenthail send @a one && agenthail send @b tw",
        "{\"command\":\"agenthail send @a one; rm -rf bu",
        "{\"command\":\"agenthail send @a - < notes.m",
        "{\"command\":\"agenthail send @collab --unknown ok and mo",
        "{\"command\":\"agenthail send --json --json @collab ok and mo",
        "{\"command\":\"agenthail send @collab [ab] and mo",
    ] {
        call.text = other.into();
        assert_eq!(card(&call), None, "{other}");
    }
    call.text = r#"{"command":"agenthail send @collab \"whole\""}"#.into();
    call.truncated = false;
    assert_eq!(card(&call), None, "a whole input is the daemon's to mark");
}

#[test]
fn a_loaded_shell_send_keeps_its_card() {
    use feed::wire::Event;
    let mut call = item("b", "toolCall", "Bash", None, Some("b"), None);
    call.text = "{\"command\":\"agenthail send @collab 'Long rep".into();
    call.truncated = true;
    call.body_ref = Some("r".into());
    call.version = 4;
    let mut t = feed::Transcript::default();
    t.apply(1, vec![Event::Upsert(call.clone())]);
    assert!(t.expand("b", 4, r#"{"command":"agenthail send @collab 'Long report, all of it' >/dev/null"}"#.into()));
    let card = |t: &feed::Transcript| match t.blocks(true).first().map(|b| b.kind.clone()) {
        Some(Kind::Agent(entry)) => Some(entry.full_text()),
        other => panic!("{other:?}"),
    };
    assert_eq!(card(&t), Some("Long report, all of it".to_string()));
    t.apply(2, vec![Event::Upsert(call)]);
    assert_eq!(card(&t), Some("Long report, all of it".to_string()), "the stream resending the head keeps the loaded card");
}

#[test]
fn a_peer_message_inside_a_running_turn_does_not_split_its_fold() {
    let with_turn = |mut i: Item, turn: &str| {
        i.turn_id = Some(turn.into());
        i
    };
    let items = vec![
        with_turn(item("p", "message", "", Some("user"), None, None), "t1"),
        with_turn(item("b1", "toolCall", "Bash", None, Some("b1"), None), "t1"),
        with_turn(item("peer", "message", "", None, None, Some(peer())), "t1"),
        with_turn(item("b2", "toolCall", "Bash", None, Some("b2"), None), "t1"),
    ];
    let folds: Vec<(bool, bool)> = build(&items, &Options { focus: false, turn_open: true, ..Options::default() }).into_iter().filter_map(|b| if let Kind::Work(w) = b.kind { Some((w.live, w.folds)) } else { None }).collect();
    assert_eq!(folds, [(true, true), (true, true)]);
}

#[test]
fn a_question_answered_after_a_card_is_not_waiting() {
    let send = AgentMessage { direction: "out".into(), kind: "send".into(), peer: Some("@collab".into()), summary: "Go".into(), body: Some("Go".into()), ..Default::default() };
    let items = vec![
        item("q", "toolCall", "AskUserQuestion", None, Some("q"), None),
        item("s", "toolCall", "mcp__agenthail__agenthail_send", None, Some("s"), Some(send)),
        item("a", "toolResult", "", None, Some("q"), None),
    ];
    let waiting: Vec<Vec<String>> = build(&items, &Options { focus: false, turn_open: true, ..Options::default() }).into_iter().filter_map(|b| if let Kind::Work(w) = b.kind { Some(w.waiting) } else { None }).collect();
    assert!(waiting.iter().all(|w| w.is_empty()), "{waiting:?}");
    let open = build(&items[..2], &Options { focus: false, turn_open: true, ..Options::default() });
    let Some(Kind::Work(w)) = open.first().map(|b| &b.kind) else { panic!() };
    assert_eq!(w.waiting, ["q"]);
}

#[test]
fn a_failed_send_shows_failed() {
    let send = AgentMessage { direction: "out".into(), kind: "send".into(), peer: Some("@collab".into()), summary: "Go".into(), body: Some("Go".into()), ..Default::default() };
    let mut result = item("r", "toolResult", "", None, Some("s"), None);
    result.status = Some("failed".into());
    let blocks = build(&[item("s", "toolCall", "mcp__agenthail__agenthail_send", None, Some("s"), Some(send)), result], &Options::default());
    let Some(Kind::Agent(entry)) = blocks.first().map(|b| &b.kind) else { panic!("{blocks:?}") };
    assert!(entry.failed());
}

#[test]
fn a_question_in_a_running_turn_stays_open_while_its_work_folds() {
    let items = vec![item("b1", "toolCall", "Bash", None, Some("b"), None), item("q", "toolCall", "AskUserQuestion", None, Some("q"), None), item("b2", "toolCall", "Bash", None, Some("c"), None)];
    let live = build(&items, &Options { turn_open: true, ..Options::default() });
    let works: Vec<(bool, bool, usize)> = live.iter().filter_map(|b| if let Kind::Work(w) = &b.kind { Some((w.items.iter().any(focus::is_ask), w.folds, w.waiting.len())) } else { None }).collect();
    assert!(works.contains(&(true, true, 1)), "the question shows under its fold: {works:?}");
    assert_eq!(works.last(), Some(&(false, true, 0)), "the running work folds: {works:?}");
}

#[test]
fn agent_cards_expand_to_their_whole_text() {
    let long = "Audit done. ".repeat(40);
    let send = AgentMessage { direction: "out".into(), kind: "send".into(), peer: Some("@collab".into()), summary: format!("{}...", &long[..200]), body: Some(long.clone()), ..Default::default() };
    let blocks = build(&[item("s", "toolCall", "mcp__agenthail__agenthail_send", None, Some("s"), Some(send))], &Options::default());
    let Some(Kind::Agent(entry)) = blocks.first().map(|b| &b.kind) else { panic!("{blocks:?}") };
    assert_eq!(entry.full_text(), long);
    assert!(entry.opens() && entry.long());
    let short = AgentMessage { direction: "out".into(), kind: "send".into(), peer: Some("@collab".into()), summary: "Done".into(), body: Some("Done".into()), ..Default::default() };
    let blocks = build(&[item("t", "toolCall", "mcp__agenthail__agenthail_send", None, Some("t"), Some(short))], &Options::default());
    let Some(Kind::Agent(entry)) = blocks.first().map(|b| &b.kind) else { panic!() };
    assert!(entry.opens() && !entry.long(), "a short message still opens, without a Show more");
    let mut incoming = item("in", "message", "", None, None, Some(peer()));
    incoming.text = "Ready\nwith details".into();
    let blocks = build(&[incoming], &Options::default());
    let Some(Kind::Agent(entry)) = blocks.first().map(|b| &b.kind) else { panic!() };
    assert_eq!(entry.full_text(), "Ready\nwith details");
    assert!(entry.long());
}

#[test]
fn a_fold_holds_its_members_for_a_body_load() {
    let mut first = item("p1", "message", "", None, None, Some(peer()));
    first.truncated = true;
    let blocks = build(&[first, item("p2", "message", "", None, None, Some(peer()))], &Options::default());
    assert!(matches!(blocks[0].kind, Kind::AgentFold { .. }));
    assert!(blocks[0].holds("p1") && blocks[0].holds("p2") && !blocks[0].holds("p3"));
}

fn loaded(mut call: Item, full: &str) -> feed::blocks::AgentEntry {
    use feed::wire::Event;
    call.truncated = true;
    call.body_ref = Some("r".into());
    call.version = 1;
    let mut t = feed::Transcript::default();
    t.apply(1, vec![Event::Upsert(call.clone())]);
    assert!(t.expand(&call.id, 1, full.into()), "the full input loads");
    match t.blocks(true).into_iter().next().map(|b| b.kind) {
        Some(Kind::Agent(entry)) => entry,
        other => panic!("once loaded it stays a card: {other:?}"),
    }
}

#[test]
fn a_shortened_send_with_no_card_details_still_shows_as_a_card() {
    let mut call = item("s", "toolCall", "mcp__agenthail__agenthail_send", None, Some("s"), None);
    call.text = "{\n  \"target\": \"@collab\",\n  \"message\": \"First line\\nand the rest was cu".into();
    call.truncated = true;
    let blocks = build(std::slice::from_ref(&call), &Options::default());
    let Some(Kind::Agent(entry)) = blocks.first().map(|b| &b.kind) else { panic!("{blocks:?}") };
    assert_eq!((entry.agent.chip(), entry.agent.summary.as_str(), entry.full_text()), ("@collab".to_string(), "First line", "First line\nand the rest was cu".to_string()));
    assert!(entry.long());
    let entry = loaded(call, r#"{
  "target": "@collab",
  "message": "First line\nand the rest was cut short before"}"#);
    assert_eq!(entry.full_text(), "First line\nand the rest was cut short before");
    let mut asked = item("m", "toolCall", "SendMessage", None, Some("m"), None);
    asked.text = "{\"to\": \"builder\", \"summary\": \"Short\", \"message\": \"Lo".into();
    asked.truncated = true;
    let blocks = build(&[asked], &Options::default());
    let Some(Kind::Agent(entry)) = blocks.first().map(|b| &b.kind) else { panic!("{blocks:?}") };
    assert_eq!((entry.agent.chip(), entry.agent.summary.as_str()), ("builder".to_string(), "Short"));
}

#[test]
fn a_send_cut_before_its_target_is_still_a_card_in_its_place() {
    let mut call = item("s", "toolCall", "mcp__agenthail__agenthail_send", None, Some("s"), None);
    call.text = "{\n  \"message\": \"A very long report that was cut".into();
    call.truncated = true;
    let later = item("later", "message", "", None, None, Some(peer()));
    let blocks = build(&[item("b", "toolCall", "Bash", None, Some("b"), None), call.clone(), later], &Options::default());
    let cards: Vec<String> = blocks.iter().filter_map(|b| if let Kind::Agent(e) = &b.kind { Some(e.agent.chip()) } else { None }).collect();
    assert_eq!(cards, ["another agent", "builder"], "the cut send comes before the later message: {blocks:?}");
    let entry = loaded(call, "{\n  \"message\": \"A very long report that was cut short\",\"target\":\"@collab\"}");
    assert_eq!((entry.agent.chip(), entry.full_text()), ("@collab".to_string(), "A very long report that was cut short".to_string()));
}

#[test]
fn a_shortened_send_reads_its_loaded_input() {
    let send = AgentMessage { direction: "out".into(), kind: "send".into(), peer: Some("@collab".into()), summary: "Start...".into(), body: Some("Start of it".into()), ..Default::default() };
    let mut call = item("s", "toolCall", "mcp__agenthail__agenthail_send", None, Some("s"), Some(send));
    call.text = r#"{"target":"@collab","message":"Start of"#.into();
    call.truncated = true;
    let entry = |call: &Item| match build(std::slice::from_ref(call), &Options::default()).remove(0).kind {
        Kind::Agent(entry) => entry,
        other => panic!("{other:?}"),
    };
    let shortened = entry(&call);
    assert_eq!(shortened.full_text(), "Start of it");
    assert!(shortened.opens() && shortened.long());
    call.text = r#"{"target":"@collab","message":"Start of it, and the whole rest"}"#.into();
    call.truncated = false;
    assert_eq!(entry(&call).full_text(), "Start of it, and the whole rest");
}
