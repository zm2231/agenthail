use serde_json::json;

use super::*;

fn meter(v: serde_json::Value) -> Meter {
    serde_json::from_value(v).unwrap()
}

fn now() -> OffsetDateTime {
    parse_time("2026-12-01T20:00:00Z").unwrap()
}

#[test]
fn a_model_week_reads_as_a_week_not_five_hours() {
    let fable = meter(json!({"provider": "claude", "kind": "weekly_scoped", "label": "Claude week, Fable", "scope": "Fable", "percent": 3, "resetsAt": "2026-12-05T01:00:00Z", "name": "default"}));
    let week = meter(json!({"provider": "claude", "kind": "weekly_all", "label": "Claude week", "percent": 53, "resetsAt": "2026-12-05T01:00:00Z", "name": "default"}));
    let shown = shown(&[week, fable], now());
    assert_eq!(shown.iter().map(|m| (m.who.as_str(), m.until.as_str())).collect::<Vec<_>>(), [("Claude wk", "3d 5h"), ("Claude Fable wk", "3d 5h")]);
}

#[test]
fn a_five_hour_window_shows_its_own_reset_or_that_it_has_not_started() {
    let running = meter(json!({"provider": "claude", "kind": "session", "label": "Claude", "percent": 12, "resetsAt": "2026-12-01T22:30:00Z", "name": "gentle-claude"}));
    let idle = meter(json!({"provider": "claude", "kind": "session", "label": "Claude", "percent": 0, "until": "2026-12-02T00:57:30Z", "name": "gentle-claude"}));
    assert_eq!(running.shown(now()), Shown { who: "gentle-claude 5h".into(), percent: 12.0, until: "2h 30m".into() });
    assert_eq!(idle.shown(now()), Shown { who: "gentle-claude 5h".into(), percent: 0.0, until: "not started".into() });
}

#[test]
fn an_old_reading_says_when_it_was_read_and_an_expired_one_is_left_out() {
    let aged = meter(json!({"provider": "codex", "kind": "weekly", "label": "Codex week", "percent": 10, "resetsAt": "2026-12-07T20:00:00Z", "aged": true, "asOf": "2026-12-01T17:00:00Z"}));
    let gone = meter(json!({"provider": "codex", "kind": "session", "label": "Codex", "percent": 40, "until": "2026-12-01T19:00:00Z"}));
    assert_eq!(shown(&[aged, gone], now()), [Shown { who: "Codex wk".into(), percent: 10.0, until: "read 3h ago".into() }]);
}

#[test]
fn a_window_measured_in_minutes_or_hours_keeps_its_own_length() {
    let short = meter(json!({"provider": "codex", "kind": "90m", "label": "Codex", "percent": 30, "resetsAt": "2026-12-01T20:45:00Z"}));
    assert_eq!(short.shown(now()), Shown { who: "Codex 90m".into(), percent: 30.0, until: "45m".into() });
    assert_eq!(meter(json!({"provider": "codex", "kind": "5h", "percent": 1})).window(), "5h");
    assert_eq!(meter(json!({"provider": "codex", "kind": "weekly", "percent": 1})).window(), "wk");
}

#[test]
fn a_reading_without_a_kind_falls_back_to_its_label() {
    let week = meter(json!({"provider": "claude", "label": "Claude week, Fable", "percent": 3}));
    let five = meter(json!({"provider": "claude", "label": "Claude", "percent": 5}));
    assert_eq!((week.window(), five.window()), ("wk".to_string(), "5h".to_string()));
}
