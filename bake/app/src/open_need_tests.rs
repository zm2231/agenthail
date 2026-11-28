use super::rows_memo_lines::{people, settle};
use super::*;

fn asking(dir: &Dir) -> Runtime<App> {
    let mut sessions = people();
    sessions[2] = session("c", 2, json!({"name": "Charlie three", "attention": {"kind": "ask", "reason": "Which branch should this land on?"}, "ask": {"askedAt": "2026-11-27T08:57:00Z"}}));
    let mut raw: Recorded = serde_json::from_value(json!({"updatedAt": "2026-11-27T10:00:00Z", "hostEpoch": EPOCH, "catalogSeq": 1, "projects": [{"id": "p1", "displayName": "Alpha", "lastActive": "2026-11-27T10:00:00Z"}]})).unwrap();
    raw.sessions = sessions;
    let mut app = crate::empty(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    app.now = app.ov.d.now;
    app.fixtures = Some(Fixtures { dir: dir.path(), streams: HashMap::new(), speed: 1.0 });
    app.status = "fixtures".into();
    runtime(app, (1440.0, 900.0))
}

fn press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn says(rt: &Runtime<App>, words: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(words)))
}

#[test]
fn a_needs_row_for_the_open_session_shows_what_it_wants() {
    if !isolated("open_need::a_needs_row_for_the_open_session_shows_what_it_wants") {
        return;
    }
    let dir = Dir::new("open-need");
    let mut rt = asking(&dir);
    assert_eq!(rt.state.ov.needs.iter().map(|n| n.target.clone()).collect::<Vec<_>>(), [crate::over::Target::Session("c".into())]);
    rt.update(|s, _| {
        crate::over::open_session(s, "c");
        s.tab = crate::Tab::Changes;
        s.composer.focused = false;
    });
    settle(&mut rt);
    assert!(!says(&rt, "is already open"));
    press(&mut rt, "need-s:c");
    assert!(rt.state.screen == Screen::Session && rt.state.selected.as_deref() == Some("c"), "it stays on the session");
    assert!(rt.state.tab == crate::Tab::Conversation, "the conversation shows");
    assert!(rt.state.composer.focused, "the reply box takes the keyboard");
    assert!(says(&rt, "Charlie three is already open. Wants your answer: Which branch should this land on?"), "it says what the session wants");
}

#[test]
fn a_needs_row_for_another_session_opens_it() {
    if !isolated("open_need::a_needs_row_for_another_session_opens_it") {
        return;
    }
    let dir = Dir::new("open-other-need");
    let mut rt = asking(&dir);
    rt.update(|s, _| crate::over::open_session(s, "a"));
    settle(&mut rt);
    press(&mut rt, "need-s:c");
    assert_eq!(rt.state.selected.as_deref(), Some("c"));
    assert!(!says(&rt, "is already open"));
}
