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
    (rt.state.tabs.tabs.tabs().iter().map(|t| t.id.clone()).collect(), rt.state.tabs.closed.as_ref().map(|(id, _, _)| id.clone()))
}

fn deliver(rt: &mut Runtime<App>, steps: Vec<Bg>) {
    for step in steps {
        send(rt, step);
        rt.frame(DT);
    }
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
    deliver(&mut rt, vec![removed(), snapshot(2, sessions(&["b"]), Some(&["a", "c"]))]);
    assert_eq!(strip(&rt), followed(), "kept while the new id isn't listed yet");
    deliver(&mut rt, vec![rekey(), snapshot(3, sessions(&["a", "b", "c"]), None)]);
    assert_eq!(strip(&rt), followed(), "a list from before the move, still listing the old ids, doesn't settle it");
    deliver(&mut rt, vec![Bg::SendSettings(String::new(), HashMap::new(), Vec::new()), snapshot(4, sessions(&["b"]), None)]);
    assert_eq!(strip(&rt), followed(), "a full list that doesn't know the move doesn't settle it");
    rt.update(|s, _| crate::over::search::pin_read(s, sessions(&["a"]).remove(0)));
    assert!(crate::session(&rt.state, "a").is_some(), "the old row is still known from a pin");
    deliver(&mut rt, vec![rekey(), Bg::Snapshot(at(4), EPOCH.into(), 5, sessions(&["b"]), None)]);
    assert_eq!(strip(&rt), (vec!["b".into(), NEW_SESSION.into()], None), "the same list again, now knowing the move, closes the tab and the note");
    rt.update(|s, _| crate::ui::tabs::close(s, NEW_SESSION));
    assert_eq!(strip(&rt).0, ["b"]);
}

#[test]
fn a_just_started_tab_and_an_archived_notice_follow_a_move() {
    if !isolated("tab_move::a_just_started_tab_and_an_archived_notice_follow_a_move") {
        return;
    }
    let dir = Dir::new("tab-move-started");
    let mut rt = unframed(app(sessions(&["a", "b"]), &dir));
    rt.update(|s, _| {
        crate::over::open_session(s, "b");
        crate::over::open_session(s, "a");
        crate::ui::tabs::add(s, "n");
    });
    let mut archived = sessions(&["a", "b"]);
    archived[1].archived = true;
    deliver(&mut rt, vec![snapshot(2, archived, None)]);
    assert_eq!(rt.state.tabs.archived.as_ref().map(|a| a.id.as_str()), Some("b"));
    let moved = HashMap::from([("n".to_string(), "n2".to_string()), ("b".to_string(), "b2".to_string())]);
    let mut listed = sessions(&["a", "b2"]);
    listed[1].archived = true;
    deliver(&mut rt, vec![Bg::SendSettings(String::new(), moved.clone(), Vec::new()), snapshot(3, listed.clone(), Some(&["b2"])), Bg::SendSettings(String::new(), moved, Vec::new()), snapshot(4, listed, None)]);
    assert_eq!(strip(&rt).0, ["a", "n2"], "a just-started session not listed yet keeps its tab under its new id");
    assert_eq!(rt.state.tabs.archived.as_ref().map(|a| a.id.as_str()), Some("b2"), "Reopen on the notice reopens the session under its new id");
}

#[test]
fn a_session_moved_away_and_home_keeps_its_tab_whatever_the_tab_count() {
    if !isolated("tab_move::a_session_moved_away_and_home_keeps_its_tab_whatever_the_tab_count") {
        return;
    }
    let hop = |from: &str, to: &str| Bg::Removed(vec![Removal { id: from.into(), unlisted: false, rekeyed_to: Some(to.into()) }]);
    for others in [&[][..], &["b", "c"][..]] {
        let dir = Dir::new("tab-move-home");
        let mut start = others.to_vec();
        start.push("a");
        let mut rt = unframed(app(sessions(&start), &dir));
        rt.update(|s, _| {
            for id in &start {
                crate::over::open_session(s, id);
            }
        });
        for (i, (from, to)) in [("a", "hb::a"), ("hb::a", "hc::a"), ("hc::a", "a")].into_iter().enumerate() {
            let mut listed = others.to_vec();
            listed.push(to);
            deliver(&mut rt, vec![hop(from, to), snapshot(i as u64 + 2, sessions(&listed), None)]);
            let mut want: Vec<String> = others.iter().map(|x| x.to_string()).collect();
            want.push(to.into());
            assert_eq!(strip(&rt).0, want, "{} other tabs, after the move to {to}", others.len());
            assert_eq!(rt.state.selected.as_deref(), Some(to), "{} other tabs: the screen is on {to}", others.len());
        }
        assert_eq!(feed::composer::current(&rt.state.rekeyed, "hb::a"), "a", "{:?}", rt.state.rekeyed);
    }
}
