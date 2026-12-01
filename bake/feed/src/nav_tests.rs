use super::*;

fn all<P>(_: &P) -> bool {
    true
}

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
    assert_eq!(h.back(Some(&"item"), all), Some("project"));
    assert_eq!(h.back(Some(&"project"), all), Some("a"));
    assert_eq!(h.back(Some(&"a"), all), Some("now"));
    assert!(!h.can_back(Some(&"now"), all), "nothing before the first place");
    assert_eq!(h.back(Some(&"now"), all), None);
    assert_eq!(h.forward(None, all), Some("a"));
    assert!(h.can_back(Some(&"a"), all) && h.can_forward(all));
}

#[test]
fn a_fresh_navigation_clears_forward() {
    let mut h = walked(&["now", "a", "project", "item"]);
    h.back(Some(&"item"), all);
    h.back(Some(&"project"), all);
    h.back(Some(&"a"), all);
    h.forward(None, all);
    h.visit(Some(&"a"), &"sessions");
    assert_eq!(h.places(), ["now", "a", "sessions"]);
    assert!(!h.can_forward(all));
    assert_eq!(h.back(Some(&"sessions"), all), Some("a"));
}

#[test]
fn the_first_visit_keeps_where_the_person_started() {
    let mut h = History::default();
    assert!(!h.can_back(None, all) && !h.can_forward(all), "an empty history has nowhere to go");
    h.visit(Some(&"now"), &"a");
    assert_eq!(h.places(), ["now", "a"]);
    let mut started_nowhere = History::default();
    started_nowhere.visit(None, &"a");
    assert_eq!(started_nowhere.places(), ["a"]);
    assert!(!started_nowhere.can_back(Some(&"a"), all));
}

#[test]
fn landing_where_you_already_are_adds_nothing() {
    let mut h = walked(&["now", "a"]);
    h.visit(Some(&"a"), &"a");
    assert_eq!(h.places(), ["now", "a"]);
    h.back(Some(&"a"), all);
    h.visit(Some(&"now"), &"now");
    assert!(h.can_forward(all), "returning to the place shown keeps forward");
}

#[test]
fn back_from_a_place_not_kept_returns_to_where_you_were() {
    let mut h = walked(&["now", "a"]);
    assert!(h.can_back(None, all), "a new-session page isn't kept, so back leaves it");
    assert_eq!(h.back(None, all), Some("a"));
    assert_eq!(h.places(), ["now", "a"]);
    assert_eq!(h.back(Some(&"a"), all), Some("now"));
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
    h.back(Some(&"item"), all);
    h.map(|p| (*p == "old").then_some("new"));
    assert_eq!(h.places(), ["now", "new", "item"]);
    assert_eq!(h.current(), Some(&"new"));
    assert_eq!(h.back(Some(&"new"), all), Some("now"));
    assert_eq!(h.forward(None, all), Some("new"));
    assert_eq!(h.forward(None, all), Some("item"));
}

#[test]
fn leaving_for_a_place_not_kept_still_keeps_where_you_started() {
    let mut h = History::default();
    h.leave(Some(&"now"));
    assert_eq!(h.places(), ["now"]);
    assert!(h.can_back(None, all), "a new-session page opened first can go back");
    h.visit(None, &"a");
    assert_eq!(h.places(), ["now", "a"]);
}

#[test]
fn leaving_for_a_place_not_kept_clears_forward() {
    let mut h = walked(&["now", "a", "b"]);
    h.back(Some(&"b"), all);
    h.leave(Some(&"a"));
    assert!(!h.can_forward(all), "opening a new-session page is a fresh move");
    assert_eq!(h.back(None, all), Some("a"));
    assert!(!h.can_forward(all), "and coming back from it doesn't bring forward back");
}

#[test]
fn a_place_that_changed_while_shown_is_kept_as_it_was_left() {
    let mut h = walked(&["now", "board"]);
    h.visit(Some(&"chat"), &"sessions");
    assert_eq!(h.places(), ["now", "chat", "sessions"], "the view shown when leaving is what Back returns to");
    let mut h = walked(&["now", "board"]);
    h.leave(Some(&"chat"));
    assert_eq!(h.back(None, all), Some("chat"));
    let mut h = walked(&["now", "board", "sessions"]);
    h.back(Some(&"sessions"), all);
    assert_eq!(h.back(Some(&"chat"), all), Some("now"));
    assert_eq!(h.forward(Some(&"now"), all), Some("chat"));
    let mut h = walked(&["now", "a", "b"]);
    h.back(Some(&"b"), all);
    h.visit(Some(&"now"), &"c");
    assert_eq!(h.places(), ["now", "c"], "a place that came to match its neighbour merges with it");
}

#[test]
fn places_that_are_gone_are_stepped_over_and_keep_forward() {
    let mut h = walked(&["now", "gone", "item", "sessions"]);
    let open = |p: &&str| *p != "gone";
    assert_eq!(h.back(Some(&"sessions"), open), Some("item"));
    assert_eq!(h.back(Some(&"item"), open), Some("now"), "Back skips a place that no longer exists");
    assert!(!h.can_back(Some(&"now"), open));
    assert_eq!(h.back(Some(&"now"), open), None);
    assert_eq!(h.current(), Some(&"now"));
    assert!(h.can_forward(open));
    assert_eq!(h.forward(Some(&"now"), open), Some("item"), "and Forward skips it too");
    assert_eq!(h.forward(Some(&"item"), open), Some("sessions"));
    let only_gone_ahead = walked(&["now", "gone"]);
    let mut h = only_gone_ahead;
    h.back(Some(&"gone"), all);
    assert!(!h.can_forward(open), "nothing to go forward to when only a gone place is ahead");
}
