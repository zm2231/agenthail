use super::*;

fn walked(places: &[&'static str]) -> History<&'static str> {
    let mut h = History::default();
    let mut from = None;
    for p in places {
        h.visit(from.as_ref(), p);
        from = Some(*p);
    }
    h
}

#[test]
fn back_and_forward_walk_the_places_visited() {
    let mut h = walked(&["now", "a", "project", "item"]);
    assert_eq!(h.back(Some(&"item")), Some("project"));
    assert_eq!(h.back(Some(&"project")), Some("a"));
    assert_eq!(h.back(Some(&"a")), Some("now"));
    assert!(!h.can_back(Some(&"now")), "nothing before the first place");
    assert_eq!(h.back(Some(&"now")), None);
    assert_eq!(h.forward(None), Some("a"));
    assert!(h.can_back(Some(&"a")) && h.can_forward());
}

#[test]
fn a_fresh_navigation_clears_forward() {
    let mut h = walked(&["now", "a", "project", "item"]);
    h.back(Some(&"item"));
    h.back(Some(&"project"));
    h.back(Some(&"a"));
    h.forward(None);
    h.visit(Some(&"a"), &"sessions");
    assert_eq!(h.places(), ["now", "a", "sessions"]);
    assert!(!h.can_forward());
    assert_eq!(h.back(Some(&"sessions")), Some("a"));
}

#[test]
fn the_first_visit_keeps_where_the_person_started() {
    let mut h = History::default();
    assert!(!h.can_back(None) && !h.can_forward(), "an empty history has nowhere to go");
    h.visit(Some(&"now"), &"a");
    assert_eq!(h.places(), ["now", "a"]);
    let mut started_nowhere = History::default();
    started_nowhere.visit(None, &"a");
    assert_eq!(started_nowhere.places(), ["a"]);
    assert!(!started_nowhere.can_back(Some(&"a")));
}

#[test]
fn landing_where_you_already_are_adds_nothing() {
    let mut h = walked(&["now", "a"]);
    h.visit(Some(&"a"), &"a");
    assert_eq!(h.places(), ["now", "a"]);
    h.back(Some(&"a"));
    h.visit(Some(&"now"), &"now");
    assert!(h.can_forward(), "returning to the place shown keeps forward");
}

#[test]
fn back_from_a_place_not_kept_returns_to_where_you_were() {
    let mut h = walked(&["now", "a"]);
    assert!(h.can_back(None), "a new-session page isn't kept, so back leaves it");
    assert_eq!(h.back(None), Some("a"));
    assert_eq!(h.places(), ["now", "a"]);
    assert_eq!(h.back(Some(&"a")), Some("now"));
}

#[test]
fn only_the_newest_places_are_kept() {
    let mut h = History::default();
    let mut from = None;
    for i in 0..KEEP + 20 {
        h.visit(from.as_ref(), &i);
        from = Some(i);
    }
    assert_eq!(h.places().len(), KEEP);
    assert_eq!(h.current(), Some(&(KEEP + 19)));
    assert_eq!(h.places()[0], 20);
}

#[test]
fn moved_places_follow_and_merge() {
    let mut h = walked(&["now", "old", "new", "item"]);
    h.back(Some(&"item"));
    h.map(|p| (*p == "old").then_some("new"));
    assert_eq!(h.places(), ["now", "new", "item"]);
    assert_eq!(h.current(), Some(&"new"));
    assert_eq!(h.back(Some(&"new")), Some("now"));
    assert_eq!(h.forward(None), Some("new"));
    assert_eq!(h.forward(None), Some("item"));
}

#[test]
fn leaving_for_a_place_not_kept_still_keeps_where_you_started() {
    let mut h = History::default();
    h.leave(Some(&"now"));
    assert_eq!(h.places(), ["now"]);
    assert!(h.can_back(None), "a new-session page opened first can go back");
    h.visit(None, &"a");
    assert_eq!(h.places(), ["now", "a"]);
}

#[test]
fn leaving_for_a_place_not_kept_clears_forward() {
    let mut h = walked(&["now", "a", "b"]);
    h.back(Some(&"b"));
    h.leave(Some(&"a"));
    assert!(!h.can_forward(), "opening a new-session page is a fresh move");
    assert_eq!(h.back(None), Some("a"));
    assert!(!h.can_forward(), "and coming back from it doesn't bring forward back");
}

#[test]
fn a_place_that_changed_while_shown_is_kept_as_it_was_left() {
    let mut h = walked(&["now", "board"]);
    h.visit(Some(&"chat"), &"sessions");
    assert_eq!(h.places(), ["now", "chat", "sessions"], "the view shown when leaving is what Back returns to");
    let mut h = walked(&["now", "board"]);
    h.leave(Some(&"chat"));
    assert_eq!(h.back(None), Some("chat"));
    let mut h = walked(&["now", "board", "sessions"]);
    h.back(Some(&"sessions"));
    assert_eq!(h.back(Some(&"chat")), Some("now"));
    assert_eq!(h.forward(Some(&"now")), Some("chat"));
    let mut h = walked(&["now", "a", "b"]);
    h.back(Some(&"b"));
    h.visit(Some(&"now"), &"c");
    assert_eq!(h.places(), ["now", "c"], "a place that came to match its neighbour merges with it");
}
