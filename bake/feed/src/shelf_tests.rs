use serde_json::json;
use time::Month;

use super::*;

fn at<'a>(list: &'a [(&'a str, &'a str)]) -> Vec<Shelved<'a>> {
    list.iter().map(|(key, last_active)| Shelved { key, last_active }).collect()
}

fn day(d: u8) -> Date {
    Date::from_calendar_date(2026, Month::December, d).unwrap()
}

fn pins(keys: &[&str]) -> BTreeSet<String> {
    keys.iter().map(|k| k.to_string()).collect()
}

#[test]
fn pinned_projects_come_first_in_the_persons_order_however_stale() {
    let listed = at(&[("old", "2026-11-01T00:00:00Z"), ("older", "2026-10-01T00:00:00Z"), ("busy", "2026-12-02T10:00:00Z")]);
    let mut recent = Recent::default();
    recent.keep_up(day(2), &listed, true);
    let got = shelf(&listed, &pins(&["older", "old"]), &recent, |_| false);
    assert_eq!(got.pinned, ["old", "older"], "the Projects page order, not activity");
    assert_eq!(got.recent, ["busy"]);
    assert!(got.more.is_empty());
}

#[test]
fn recent_order_holds_all_day_and_resorts_the_next() {
    let morning = at(&[("a", "2026-12-02T09:00:00Z"), ("b", "2026-12-02T08:00:00Z")]);
    let mut recent = Recent::default();
    recent.keep_up(day(2), &morning, true);
    let afternoon = at(&[("a", "2026-12-02T09:00:00Z"), ("b", "2026-12-02T15:00:00Z"), ("c", "2026-12-02T16:00:00Z")]);
    recent.keep_up(day(2), &afternoon, true);
    let none = BTreeSet::new();
    assert_eq!(shelf(&afternoon, &none, &recent, |_| false).recent, ["a", "b", "c"], "b's new activity doesn't move it while looking; c, new today, goes last");
    recent.keep_up(day(3), &afternoon, true);
    assert_eq!(shelf(&afternoon, &none, &recent, |_| false).recent, ["a", "b", "c"], "past midnight it holds while the window has focus");
    recent.keep_up(day(3), &afternoon, false);
    assert_eq!(shelf(&afternoon, &none, &recent, |_| false).recent, ["c", "b", "a"], "and re-sorts once it doesn't");
}

#[test]
fn a_stale_project_drops_to_more_and_more_is_newest_first() {
    let mut list: Vec<(String, String)> = (0..10).map(|i| (format!("p{i}"), format!("2026-12-02T{:02}:00:00Z", 20 - i))).collect();
    list.push(("stale".into(), "2026-11-01T00:00:00Z".into()));
    let pairs: Vec<(&str, &str)> = list.iter().map(|(k, t)| (k.as_str(), t.as_str())).collect();
    let listed = at(&pairs);
    let mut recent = Recent::default();
    recent.keep_up(day(2), &listed, true);
    let got = shelf(&listed, &BTreeSet::new(), &recent, |_| false);
    assert_eq!(got.recent.len(), RECENT);
    assert_eq!(got.recent[0], "p0");
    assert_eq!(got.more, ["p8", "p9", "stale"]);
}

#[test]
fn a_waiting_project_is_always_shown() {
    let mut list: Vec<(String, String)> = (0..9).map(|i| (format!("p{i}"), format!("2026-12-02T{:02}:00:00Z", 20 - i))).collect();
    list.push(("asks".into(), "2026-10-01T00:00:00Z".into()));
    let pairs: Vec<(&str, &str)> = list.iter().map(|(k, t)| (k.as_str(), t.as_str())).collect();
    let listed = at(&pairs);
    let mut recent = Recent::default();
    recent.keep_up(day(2), &listed, true);
    let got = shelf(&listed, &BTreeSet::new(), &recent, |k| k == "asks");
    assert_eq!(got.recent.last().map(String::as_str), Some("asks"));
    assert_eq!(got.more, ["p8"]);
}

#[test]
fn shortcuts_are_set_by_hand_on_free_slots_only() {
    let all = |_: &str| true;
    let mut keys = Keys::default();
    assert_eq!(keys.of("a"), None, "no shortcut until one is set");
    assert!(keys.set("a", 3, all));
    assert!(!keys.set("b", 3, all), "a taken slot isn't offered");
    assert!(!keys.set("b", 0, all) && !keys.set("b", 10, all));
    assert!(keys.set("a", 1, all), "a project moves to another free slot");
    assert_eq!(keys.project(1), Some("a"));
    assert_eq!(keys.project(3), None);
    assert_eq!(keys.free(all), [2, 3, 4, 5, 6, 7, 8, 9]);
    let without_a = |p: &str| p != "a";
    assert_eq!(keys.free(without_a), [1, 2, 3, 4, 5, 6, 7, 8, 9], "an archived or removed project's key is free again");
    assert!(keys.set("b", 1, without_a));
    assert_eq!((keys.project(1), keys.of("a")), (Some("b"), None), "and taking it drops the old project's claim");
    let back = Keys::from_json(&keys.to_json());
    assert_eq!(back, keys);
    assert!(back.clone().remove("b"));
    assert_eq!(Keys::from_json(&json!({"x": 2, "y": 2, "z": 12})).to_json(), json!({"x": 2}));
}
