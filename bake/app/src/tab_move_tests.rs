use std::collections::HashMap;

use feed::tabs::NEW_SESSION;
use feed::watch::Removal;

use super::*;

fn moves() -> HashMap<String, String> {
    HashMap::from([("a".to_string(), "a2".to_string()), ("c".to_string(), "c2".to_string())])
}

fn rekey() -> Bg {
    Bg::SendSettings(String::new(), moves(), Vec::new())
}

fn listed(seq: u64, ids: &[&str]) -> Bg {
    let mut fetched = fetched(recorded(seq, sessions(ids)));
    fetched.recorded.rekeyed = moves();
    Bg::Overview(Box::new(fetched))
}

fn removed() -> Bg {
    let removal = |id: &str, to: &str| Removal { id: id.into(), unlisted: false, rekeyed_to: Some(to.into()) };
    Bg::Removed(vec![removal("a", "a2"), removal("c", "c2")])
}

fn opened(dir: &Dir) -> Runtime<App> {
    let mut rt = unframed(app(sessions(&["a", "b", "c"]), dir));
    rt.update(|s, _| {
        for id in ["a", "b", "c"] {
            crate::over::open_session(s, id);
        }
        s.tabs.capacity = 3;
        crate::ui::new_session::show(s);
    });
    rt
}

fn strip(rt: &Runtime<App>) -> (Vec<String>, Option<String>) {
    let now = |id: &str| feed::composer::current(&rt.state.rekeyed, id).to_string();
    (rt.state.tabs.tabs.tabs().iter().map(|t| now(&t.id)).collect(), rt.state.tabs.closed.as_ref().map(|(id, _, _)| now(id)))
}

fn followed() -> (Vec<String>, Option<String>) {
    (vec!["b".into(), "c2".into(), NEW_SESSION.into()], Some("a2".into()))
}

#[test]
fn a_moved_sessions_tab_reopen_note_and_waiting_tab_follow_it_whichever_arrives_first() {
    if !isolated("tab_move::a_moved_sessions_tab_reopen_note_and_waiting_tab_follow_it_whichever_arrives_first") {
        return;
    }
    let orders: [(&str, Vec<Bg>); 4] = [
        ("overview, then rekey", vec![listed(2, &["a2", "b", "c2"]), rekey()]),
        ("rekey, then overview", vec![rekey(), listed(2, &["a2", "b", "c2"])]),
        ("removal before the new id is listed, then rekey, then the full list", vec![removed(), snapshot(2, sessions(&["b"]), Some(&["a", "c"])), rekey(), snapshot(3, sessions(&["a2", "b", "c2"]), None)]),
        ("rekey while the old list is current, then the new list", vec![rekey(), snapshot(2, sessions(&["a", "b", "c"]), Some(&["b"])), listed(3, &["a2", "b", "c2"])]),
    ];
    for (order, steps) in orders {
        let dir = Dir::new("tab-move");
        let mut rt = opened(&dir);
        assert_eq!(strip(&rt), (vec!["b".into(), "c".into(), NEW_SESSION.into()], Some("a".into())), "New Session made room by closing a");
        for (i, step) in steps.into_iter().enumerate() {
            send(&rt, step);
            rt.frame(DT);
            assert_eq!(strip(&rt), followed(), "{order}, after step {}", i + 1);
        }
        rt.update(|s, _| crate::ui::tabs::close(s, NEW_SESSION));
        assert_eq!(strip(&rt).0, ["a2", "b", "c2"], "{order}: the tab New Session made room for comes back under its new id");
    }
}

#[test]
fn a_moved_session_missing_from_the_full_list_closes_its_tab() {
    if !isolated("tab_move::a_moved_session_missing_from_the_full_list_closes_its_tab") {
        return;
    }
    let dir = Dir::new("tab-move-gone");
    let mut rt = opened(&dir);
    for step in [removed(), snapshot(2, sessions(&["b"]), Some(&["a", "c"])), rekey()] {
        send(&rt, step);
        rt.frame(DT);
    }
    assert_eq!(strip(&rt), followed(), "kept while the new id isn't listed yet");
    send(&rt, rekey());
    send(&rt, snapshot(3, sessions(&["b"]), None));
    rt.frame(DT);
    assert_eq!(strip(&rt), (vec!["b".into(), NEW_SESSION.into()], None), "a full list without them closes the tab and the note");
    rt.update(|s, _| crate::ui::tabs::close(s, NEW_SESSION));
    assert_eq!(strip(&rt).0, ["b"]);
}
