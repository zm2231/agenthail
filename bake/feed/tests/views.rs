use feed::blocks::{Kind, Options, build};
use feed::item::Item;

fn items(raw: serde_json::Value) -> Vec<Item> {
    serde_json::from_value(raw).unwrap()
}

fn views(items: &[Item], focus: bool) -> Vec<(String, String, u64, bool)> {
    build(items, &Options { focus, ..Options::default() })
        .into_iter()
        .filter_map(|b| match b.kind {
            Kind::View { view, latest } => Some((b.id, view.name, view.version, latest)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_shown_view_is_its_own_row_and_only_its_newest_showing_is_live() {
    let list = items(serde_json::json!([
        {"id": "u1", "kind": "message", "role": "user", "text": "chart it"},
        {"id": "c1", "kind": "toolCall", "title": "mcp__agenthail__agenthail_view", "callId": "k1", "text": "{\"name\":\"sales\"}"},
        {"id": "r1", "kind": "toolResult", "callId": "k1", "text": "{}", "view": {"name": "sales", "title": "Sales", "height": 300, "version": 1}},
        {"id": "a1", "kind": "message", "role": "assistant", "text": "Here it is."},
        {"id": "u2", "kind": "message", "role": "user", "text": "by week"},
        {"id": "c2", "kind": "toolCall", "title": "mcp__agenthail__agenthail_view", "callId": "k2", "text": "{\"name\":\"sales\"}"},
        {"id": "r2", "kind": "toolResult", "callId": "k2", "text": "{}", "view": {"name": "sales", "title": "Sales by week", "height": 300, "version": 2}},
        {"id": "c3", "kind": "toolCall", "title": "mcp__agenthail__agenthail_view", "callId": "k3", "text": "{\"name\":\"map\"}"},
        {"id": "r3", "kind": "toolResult", "callId": "k3", "text": "{}", "view": {"name": "map", "title": "Map", "version": 1}}
    ]));
    for focus in [false, true] {
        let got = views(&list, focus);
        assert_eq!(
            got,
            vec![
                ("view:r1".to_string(), "sales".to_string(), 1, false),
                ("view:r2".to_string(), "sales".to_string(), 2, true),
                ("view:r3".to_string(), "map".to_string(), 1, true),
            ],
            "focus={focus}"
        );
    }
}

#[test]
fn a_view_marker_with_no_name_is_ignored() {
    let list = items(serde_json::json!([
        {"id": "r1", "kind": "toolResult", "callId": "k1", "text": "{}", "view": {"name": "", "title": "x"}}
    ]));
    assert!(views(&list, false).is_empty());
}
