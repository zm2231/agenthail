use super::*;

fn summary() -> String {
    let mut lines = vec!["This session is being continued from a previous conversation.".to_string(), "<system-reminder>".to_string()];
    lines.extend((0..300).map(|n| format!("{n}. The earlier part of the conversation covered the redesign of the chat page, the tab strip, the crew line above the message box and the Overview sections for leads, all checked at several widths.")));
    lines.push("</system-reminder>".to_string());
    lines.join("\n")
}

fn with_events(dir: &Dir) -> Runtime<App> {
    let mut rt = super::text_scale::laid_out_in(1.0, "session", dir, (1100.0, 800.0), None);
    let long_line = "A notice that runs long: ".to_string() + &"the agent restarted its host and kept every queued message in order ".repeat(2);
    rt.update(move |s, _| {
        let far: Session = serde_json::from_value(json!({"id": "far", "name": "far", "surface": "claude", "host": {"id": "h9far", "name": "far", "displayName": "the studio computer in the back office that everyone calls by its very long name, which goes on past the whole width of the transcript column", "state": "connected"}})).unwrap();
        std::sync::Arc::make_mut(&mut s.sessions).push(far);
        crate::transcript::set_focus(s, false);
        s.ov.inspector.set_open(true);
        let items: Vec<feed::Item> = serde_json::from_value(json!([
            {"id": "u1", "kind": "message", "role": "user", "text": "Carry on."},
            {"id": "a0", "kind": "message", "role": "assistant", "text": "Done with the first part."},
            {"id": "d1", "kind": "event", "title": "Turn duration", "text": "4m 12s, of which most was spent waiting on a tool that reported its progress in a single very long line that keeps going well past the width of the column it sits in"},
            {"id": "x1", "kind": "a-future-item-kind-whose-name-is-far-wider-than-the-transcript-column-could-ever-hold-on-one-line", "title": "Something new", "text": "body"},
            {"id": "e1", "kind": "event", "title": "Compaction summary", "text": summary()},
            {"id": "e2", "kind": "event", "title": "Host restarted", "text": long_line.trim()},
            {"id": "e3", "kind": "event", "title": "A hook reported back after the session moved to another computer and picked up its queued messages again", "text": "line one\nline two"},
            {"id": "c1", "kind": "toolCall", "title": "mcp__a-server-whose-name-runs-on-and-on-past-any-reasonable-length-for-a-tool__read_every_record_there_is", "callId": "k1", "text": "{}"},
            {"id": "r1", "kind": "toolResult", "callId": "k1", "text": "done"},
            {"id": "p1", "kind": "message", "role": "user", "text": "First.", "agent": {"direction": "in", "kind": "peer", "peer": "forge-agents::@a-peer-with-a-name-long-enough-to-run-past-the-whole-transcript-column-on-its-own", "summary": "First."}},
            {"id": "p2", "kind": "message", "role": "user", "text": "Second.", "agent": {"direction": "in", "kind": "peer", "peer": "h9far::@a-peer-with-a-name-long-enough-to-run-past-the-whole-transcript-column-on-its-own", "summary": "Second."}},
            {"id": "a1", "kind": "message", "role": "assistant", "text": "Picking up where we left off."},
        ]))
        .unwrap();
        if let Some(pane) = s.panes.get_mut("a") {
            pane.transcript.prepend(items);
            let mut counter = 0;
            pane.rebuild(&mut counter);
        }
    });
    for _ in 0..60 {
        rt.frame(DT);
    }
    rt
}

fn rect(rt: &Runtime<App>, key: &str) -> Option<[f32; 4]> {
    rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).map(|e| e.rect)
}

fn within_column(rt: &Runtime<App>, what: &str) {
    let panel = rect(rt, "panel").expect("the side panel is open");
    let column = rect(rt, "rows-a").expect("the transcript rows");
    for e in rt.elements().into_iter().filter(|e| !e.exiting && e.text.is_some() && e.path.contains("/rows-a/")) {
        assert!(e.rect[0] + e.rect[2] <= column[0] + column[2] + 0.5 && e.rect[0] + e.rect[2] <= panel[0] + 0.5, "{what}: {:?} {:?} runs past the column {column:?}", e.text.as_deref().map(|t| t.chars().take(60).collect::<String>()), e.rect);
    }
}

#[test]
fn a_long_event_folds_to_its_title_and_every_event_row_wraps_to_the_column() {
    if !isolated("event_rows::a_long_event_folds_to_its_title_and_every_event_row_wraps_to_the_column") {
        return;
    }
    let dir = Dir::new("event-rows");
    let mut rt = with_events(&dir);
    assert!(rect(&rt, "event-item:e1").is_some(), "the summary shows as one line");
    assert!(rect(&rt, "event-body-item:e1").is_none(), "its text waits behind the line");
    assert!(!rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains("system-reminder"))), "nothing of the summary is laid out while folded");
    within_column(&rt, "folded");
    assert!(rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.starts_with("Took 4m"))), "the turn's duration shows under the reply");
    let header = rect(&rt, "event-item:e3").expect("a long-titled event folds too");
    let column = rect(&rt, "rows-a").unwrap();
    assert!(header[0] + header[2] <= column[0] + column[2] + 0.5 && header[0] + header[2] <= rect(&rt, "panel").unwrap()[0] + 0.5, "a long title stays on its line inside the column: {header:?}");
    for prefix in ["work-", "fold-"] {
        let head = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with(prefix))).unwrap_or_else(|| panic!("a {prefix} header is laid out")).rect;
        assert!(head[0] + head[2] <= column[0] + column[2] + 0.5 && head[0] + head[2] <= rect(&rt, "panel").unwrap()[0] + 0.5, "a long {prefix} header stays inside the column: {head:?}");
    }
    let label = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("event-item:e3")).and_then(|e| e.label);
    assert!(label.is_some_and(|l| l.ends_with("picked up its queued messages again")), "the full title stays in its label");

    let (x, y) = rt.find("event-item:e1").unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..40 {
        rt.frame(DT);
    }
    assert!(rect(&rt, "event-body-item:e1").is_some(), "a click opens the summary");
    within_column(&rt, "open");

    let fold = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("fold-"))).and_then(|e| e.key).unwrap();
    let (x, y) = rt.find(&fold).unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..40 {
        rt.frame(DT);
    }
    assert!(rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.starts_with("From @a-peer"))), "the folded messages open");
    assert!(rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.starts_with("on the studio computer"))), "the far computer is named");
    within_column(&rt, "agents open");
}
