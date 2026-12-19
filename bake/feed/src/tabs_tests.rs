use super::*;

#[test]
fn reads_the_chats_an_older_version_kept_as_tabs() {
    let older: serde_json::Value = serde_json::from_str(r#"{"tabs":[{"id":"a","kept":false,"alias":"helper","name":"Fix the login page"},{"id":"agenthail.new-session","kept":true},{"id":"b","kept":true}],"active":"b","used":["a","b"]}"#).unwrap();
    let (tabs, active) = read_session_tabs(&older).unwrap();
    assert_eq!(tabs.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    assert_eq!((tabs[0].alias.as_deref(), tabs[0].name.as_deref()), (Some("helper"), Some("Fix the login page")));
    assert_eq!(active, Some(1));
    assert_eq!(read_session_tabs(&serde_json::json!({"tabs": [{"id": "agenthail.new-session", "kept": true}], "active": "agenthail.new-session"})), Some((Vec::new(), None)));
    assert_eq!(read_session_tabs(&serde_json::json!("nope")), None);
}

#[test]
fn titles_follow_the_label() {
    assert_eq!(title(Some("helper"), Some("Fix the login page"), "n", "alias"), "@helper");
    assert_eq!(title(Some("helper"), Some("Fix the login page"), "n", "title"), "Fix the login page");
    assert_eq!(title(Some("helper"), Some("Fix the login page"), "n", "alias-title"), "@helper Fix the login page");
    assert_eq!(title(None, None, "x", "alias"), "Untitled conversation");
    assert_eq!(title(None, Some("x"), "x", "title"), "Untitled conversation");
    assert_eq!(title(None, Some("0b6f3a2e-1c4d-4e5f-8a9b-0c1d2e3f4a5b"), "x", "title"), "Untitled conversation");
    assert_eq!(title(None, Some("https://github.com/acme/site/pull/4"), "x", "title"), "acme / site");
}

#[test]
fn tabs_follow_the_titlebar_setting_and_fit_the_width() {
    let values = |v: serde_json::Value| v.as_object().unwrap().clone();
    assert_eq!(setting(&values(serde_json::json!({}))), Setting { on: true, label: "alias".into() });
    assert_eq!(setting(&values(serde_json::json!({"titlebar.tabs": "off", "titlebar.tabs.label": "title"}))), Setting { on: false, label: "title".into() });
    assert_eq!((capacity(0.0), capacity(380.0), capacity(1440.0)), (1, 2, 8));
}

#[test]
fn a_name_with_line_breaks_reads_as_one_line() {
    assert_eq!(title(None, Some("Fix the\nlogin\n\n page"), "a", "title"), "Fix the login page");
    assert_eq!(title(Some("helper"), Some("Fix the\r\nlogin"), "a", "alias-title"), "@helper Fix the login");
}
