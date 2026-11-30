use super::*;

fn ids(t: &Tabs) -> Vec<&str> {
    t.tabs().iter().map(|t| t.id.as_str()).collect()
}

fn opened(list: &[&str]) -> Tabs {
    let mut t = Tabs::default();
    for id in list {
        t.open(id);
    }
    t
}

#[test]
fn opening_adds_beside_the_active_tab_and_switches() {
    let mut t = opened(&["a", "b"]);
    assert_eq!((ids(&t), t.active()), (vec!["a", "b"], Some("b")));
    t.open("a");
    assert_eq!((ids(&t), t.active()), (vec!["a", "b"], Some("a")));
    t.open("c");
    assert_eq!(ids(&t), ["a", "c", "b"]);
}

#[test]
fn fit_closes_least_recently_used_never_active_or_held() {
    let mut t = opened(&["a", "b", "c", "d"]);
    t.activate("a");
    t.activate("d");
    assert_eq!(t.fit(2, |id| id == "b"), ["c"]);
    assert_eq!((ids(&t), t.active()), (vec!["a", "b", "d"], Some("d")), "a was used just before d, so it stays");
    assert!(t.fit(1, |_| true).is_empty());
    assert_eq!(t.fit(2, |_| false), ["b"]);
    assert!(t.fit(5, |_| false).is_empty());
}

#[test]
fn fit_never_closes_the_tab_opened_just_before_even_when_the_rest_are_held() {
    let old = ["p1", "p2", "p3", "p4", "p5", "p6", "p7"];
    let mut t = opened(&old);
    t.open("k1");
    t.open("k2");
    assert!(t.fit(8, |id| id.starts_with('p')).is_empty());
    assert_eq!(ids(&t).len(), 9, "both new tabs stay; the strip holds one over");
    t.open("k3");
    assert_eq!(t.fit(8, |id| id.starts_with('p')), ["k1"]);
    assert_eq!(t.fit(3, |_| false), ["p1", "p2", "p3", "p4", "p5", "p6"]);
    assert_eq!((ids(&t), t.active()), (vec!["p7", "k2", "k3"], Some("k3")));
}

#[test]
fn closing_activates_right_then_left_neighbour() {
    let mut t = opened(&["a", "b"]);
    t.open("a");
    t.open("c");
    t.activate("c");
    t.close("c");
    assert_eq!((ids(&t), t.active()), (vec!["a", "b"], Some("b")));
    t.close("b");
    assert_eq!(t.active(), Some("a"));
    t.close("a");
    assert_eq!((t.tabs().is_empty(), t.active()), (true, None));
}

#[test]
fn stepping_wraps_and_close_others_keeps_one() {
    let mut t = opened(&["a", "b", "c"]);
    t.activate("c");
    assert_eq!((t.neighbour(1), t.neighbour(-1)), (Some("a"), Some("b")));
    t.close_others("b");
    assert_eq!((ids(&t), t.active()), (vec!["b"], Some("b")));
    assert_eq!(Tabs::default().neighbour(1), None);
}

#[test]
fn reconcile_follows_rekeys_drops_gone_and_merges() {
    let mut t = opened(&["a", "b", "c", "d"]);
    t.activate("b");
    let dropped = t.reconcile(|id| if id == "a" { "a2".into() } else { id.into() }, |id| id != "b");
    assert_eq!((ids(&t), dropped), (vec!["a2", "c", "d"], vec!["b".to_string()]));
    assert_eq!(t.active(), Some("c"));
    let mut m = opened(&["a", "b"]);
    m.reconcile(|id| if id == "b" { "a".into() } else { id.into() }, |_| true);
    assert_eq!((ids(&m), m.active()), (vec!["a"], Some("a")));
}

#[test]
fn a_restored_active_tab_with_no_history_stays_when_another_opens() {
    let mut t = Tabs::from_json(&serde_json::json!({"tabs": [{"id": "a", "kept": true}, {"id": "b", "kept": true}, {"id": "c", "kept": true}], "active": "b"})).unwrap();
    t.open("d");
    assert_eq!(t.fit(2, |_| false), ["a", "c"]);
    assert_eq!((ids(&t), t.active()), (vec!["b", "d"], Some("d")));
}

#[test]
fn the_tab_shown_when_another_opens_counts_as_just_used() {
    let mut t = opened(&["a", "b", "c", "d"]);
    t.activate("b");
    t.close("b");
    assert_eq!(t.active(), Some("c"));
    t.open("e");
    assert_eq!(t.fit(2, |_| false), ["a", "d"]);
    assert_eq!((ids(&t), t.active()), (vec!["c", "e"], Some("e")));
    let mut r = opened(&["a", "b", "c", "d"]);
    r.activate("b");
    r.reconcile(|id| id.into(), |id| id != "b");
    assert_eq!(r.active(), Some("c"));
    r.open("e");
    assert_eq!(r.fit(2, |_| false), ["a", "d"]);
}

#[test]
fn a_rekeyed_tab_keeps_its_place_in_the_used_order() {
    let mut t = opened(&["a", "b", "c", "d"]);
    t.activate("a");
    t.reconcile(|id| if id == "a" { "a2".into() } else { id.into() }, |_| true);
    t.activate("d");
    assert_eq!(t.fit(3, |_| false), ["b"]);
    assert_eq!(ids(&t), ["a2", "c", "d"]);
}

#[test]
fn a_started_session_replaces_the_new_session_tab_in_place() {
    let mut t = opened(&["a", NEW_SESSION, "b"]);
    t.replace(NEW_SESSION, "c");
    assert_eq!((ids(&t), t.active()), (vec!["a", "c", "b"], Some("b")), "a tab replaced in the background isn't visited");
    assert_eq!(t.fit(2, |_| false), ["a"], "it keeps the form's place in the order of use");
    t.activate("c");
    t.open(NEW_SESSION);
    t.replace(NEW_SESSION, "d");
    assert_eq!(t.active(), Some("d"));
    t.replace(NEW_SESSION, "a");
    assert_eq!((ids(&t), t.active()), (vec!["c", "d", "a", "b"], Some("a")));
}

#[test]
fn round_trips_and_reads_what_the_mac_app_saved() {
    let mut t = opened(&["a", "b"]);
    t.name("a", Some("helper"), Some("Fix the login page"));
    assert_eq!(Tabs::from_json(&t.to_json()), Some(t.clone()));
    let older: serde_json::Value = serde_json::from_str(r#"{"tabs":[{"id":"a","kept":false},{"id":"b","kept":true}],"active":"b"}"#).unwrap();
    let back = Tabs::from_json(&older).unwrap();
    assert_eq!((ids(&back), back.active()), (vec!["a", "b"], Some("b")));
}

#[test]
fn names_survive_an_unknown_session_and_titles_follow_the_label() {
    let mut t = opened(&["n"]);
    t.name("n", Some("helper"), Some("Fix the login page"));
    t.name("n", None, None);
    let tab = &t.tabs()[0];
    assert_eq!(title(tab.alias.as_deref(), tab.name.as_deref(), &tab.id, "alias"), "@helper");
    assert_eq!(title(tab.alias.as_deref(), tab.name.as_deref(), &tab.id, "title"), "Fix the login page");
    assert_eq!(title(tab.alias.as_deref(), tab.name.as_deref(), &tab.id, "alias-title"), "@helper Fix the login page");
    assert_eq!(title(None, None, "x", "alias"), "Untitled conversation");
    assert_eq!(title(None, Some("x"), "x", "title"), "Untitled conversation");
    assert_eq!(title(None, Some("0b6f3a2e-1c4d-4e5f-8a9b-0c1d2e3f4a5b"), "x", "title"), "Untitled conversation");
    assert_eq!(title(None, Some("https://github.com/acme/site/pull/4"), "x", "title"), "acme / site");
    assert_eq!(title(None, None, NEW_SESSION, "alias"), "New Session");
}

#[test]
fn tabs_follow_the_titlebar_setting_and_fit_the_width() {
    let values = |v: serde_json::Value| v.as_object().unwrap().clone();
    assert_eq!(setting(&values(serde_json::json!({}))), Setting { on: true, label: "alias".into() });
    assert_eq!(setting(&values(serde_json::json!({"titlebar.tabs": "off", "titlebar.tabs.label": "title"}))), Setting { on: false, label: "title".into() });
    assert_eq!((capacity(0.0), capacity(380.0), capacity(1440.0)), (1, 2, 8));
}

#[test]
fn closing_new_session_goes_back_to_the_tab_it_opened_from_and_a_session_tab_to_its_neighbour() {
    let mut t = opened(&["a", "b"]);
    t.activate("a");
    t.open(NEW_SESSION);
    assert_eq!(ids(&t), ["a", NEW_SESSION, "b"]);
    t.close(NEW_SESSION);
    assert_eq!((ids(&t), t.active()), (vec!["a", "b"], Some("a")));
    t.close("a");
    assert_eq!(t.active(), Some("b"));
    let mut lone = opened(&[NEW_SESSION]);
    lone.close(NEW_SESSION);
    assert_eq!(lone.active(), None);
}

#[test]
fn restored_tabs_go_back_in_place_and_in_their_order_of_use() {
    let mut t = opened(&["a", "b", "c", "d"]);
    let gone = t.displaced(&["b".into(), "d".into()], NEW_SESSION);
    t.close("b");
    t.close("d");
    t.activate("a");
    t.restore(&gone);
    t.restore(&gone);
    assert_eq!(ids(&t), ["a", "b", "c", "d"]);
    let closed = t.fit(3, |_| false);
    assert_eq!(closed, ["b"], "b was used before c, so it goes first");
}

#[test]
fn a_tab_restored_after_new_session_keeps_its_turn_behind_an_older_held_one() {
    let mut t = opened(&["a", "b", "c", "d"]);
    t.open(NEW_SESSION);
    let snapshot = t.clone();
    let shut = t.fit(4, |id| id == "a");
    assert_eq!(shut, ["b"]);
    let gone = snapshot.displaced(&shut, NEW_SESSION);
    t.close(NEW_SESSION);
    t.restore(&gone);
    assert_eq!(ids(&t), ["a", "b", "c", "d"]);
    assert_eq!(t.fit(3, |_| false), ["a"], "a was used first, so it goes first once it isn't held");
}

#[test]
fn a_tab_added_behind_the_active_one_counts_as_just_used() {
    let mut t = opened(&["a", "b", "c"]);
    t.open(NEW_SESSION);
    t.add_behind("d");
    assert_eq!(ids(&t), ["a", "b", "c", NEW_SESSION, "d"]);
    assert_eq!(t.fit(3, |_| false), ["a", "b"], "the older tabs go, not the one just added");
    assert_eq!(t.active(), Some(NEW_SESSION));
}

#[test]
fn tabs_that_made_room_in_any_order_come_back_in_strip_order() {
    let mut t = opened(&["a", "b", "c", "d"]);
    for id in ["a", "c", "b", "d"] {
        t.activate(id);
    }
    t.open(NEW_SESSION);
    let snapshot = t.clone();
    let shut = t.fit(2, |_| false);
    assert_eq!(shut, ["a", "c", "b"]);
    let gone = snapshot.displaced(&shut, NEW_SESSION);
    t.close(NEW_SESSION);
    t.restore(&gone);
    assert_eq!(ids(&t), ["a", "b", "c", "d"]);
}

#[test]
fn a_restored_tab_goes_behind_tabs_visited_since() {
    let mut t = opened(&["a", "b", "c"]);
    t.open(NEW_SESSION);
    let snapshot = t.clone();
    let shut = t.fit(3, |_| false);
    assert_eq!(shut, ["a"]);
    let gone = snapshot.displaced(&shut, NEW_SESSION);
    for id in ["c", "b", NEW_SESSION] {
        t.activate(id);
    }
    t.close(NEW_SESSION);
    t.restore(&gone);
    t.activate("b");
    assert_eq!(t.fit(2, |_| false), ["a"], "a is older than both");
}

#[test]
fn a_restored_tab_whose_later_tabs_closed_goes_behind_tabs_used_since() {
    let mut t = opened(&["a", "b", "c"]);
    t.open(NEW_SESSION);
    let snapshot = t.clone();
    let shut = t.fit(3, |id| id == "a");
    assert_eq!(shut, ["b"]);
    let gone = snapshot.displaced(&shut, NEW_SESSION);
    t.activate("a");
    t.close("c");
    t.activate(NEW_SESSION);
    t.close(NEW_SESSION);
    t.restore(&gone);
    t.open("d");
    assert_eq!(t.fit(2, |_| false), ["b"], "b was last used before a");
}

#[test]
fn a_name_with_line_breaks_reads_as_one_line() {
    assert_eq!(title(None, Some("Fix the\nlogin\n\n page"), "a", "title"), "Fix the login page");
    assert_eq!(title(Some("helper"), Some("Fix the\r\nlogin"), "a", "alias-title"), "@helper Fix the login");
}
