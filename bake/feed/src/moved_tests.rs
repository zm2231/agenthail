use serde_json::{Value, json};

use super::*;

const OUT: Move = Move { from: "h-a", to: "h-b" };
const BACK: Move = Move { from: "h-b", to: "h-a" };

#[test]
fn an_id_names_the_same_chat_or_project_on_the_other_computer() {
    let table = [
        ("a chat of the computer left", "s1", "h-a::s1"),
        ("a chat of the computer reached", "h-b::s2", "s2"),
        ("the same id on both computers stays two chats", "h-b::s1", "s1"),
        ("a chat of a third computer", "h-c::s3", "h-c::s3"),
        ("a shared repository", "repo:github.com/x/y", "repo:github.com/x/y"),
        ("a repository whose key has the separator", "repo:local::h-b::/work", "repo:local::h-b::/work"),
        ("a shared project", "shared:notes", "shared:notes"),
        ("a project folder of the computer left", "/Users/me/work", "h-a::/Users/me/work"),
        ("a bare prefix is an id", "repo:", "h-a::repo:"),
        ("a host written in capitals", "H-B::s2", "s2"),
        ("nothing", "", ""),
        ("no host before the separator", "::s4", "::s4"),
    ];
    for (what, given, want) in table {
        assert_eq!(OUT.id(given), want, "{what}");
    }
    for (what, given, _) in table.iter().filter(|t| t.1 != "H-B::s2") {
        assert_eq!(BACK.id(&OUT.id(given)), *given, "{what}, there and back");
    }
}

fn kept() -> Value {
    json!({
        "transcriptFocus": true,
        "sidebarGroups": {"": true, "repo:github.com/x/y": false, "/work": true},
        "looked": {"now": "2026-01-01T00:00:00Z", "projects": {"/work": "2026-01-01T00:00:00Z"}},
        "drafts": {"s1": "for the first computer", "h-b::s1": "for the second", "h-c::s3": "for the third"},
        "pasted": {"[Pasted #1]": "text"},
        "attachments": {"s1": [{"id": "u1"}]},
        "stashes": {"h-b::s2": "set aside"},
        "stashedAttachments": {"h-b::s2": [{"id": "u2"}]},
        "unsent": {
            "s1": [
                {"session": "s1", "text": "in flight", "key": "k1", "unanswered": true, "maybeDelivered": true, "outcomeUnknown": false, "error": ""},
                {"session": "s1", "text": "lost", "key": "k2", "unanswered": false, "maybeDelivered": true, "outcomeUnknown": false, "error": "Agenthail timed out"},
            ],
            "h-b::s2": [{"session": "h-b::s2", "text": "refused", "key": "k3", "unanswered": false, "maybeDelivered": false, "outcomeUnknown": false, "error": "Busy"}],
        },
        "queueTaking": [{"session": "s1", "host": "", "id": 4}, {"session": "h-b::s2", "host": "h-b", "id": 5}, {"session": "h-c::s3", "host": "h-c", "id": 6}],
        "backgroundDock": {"dismissed": [["s1", "v1"]], "open": [["h-b::s2", "open"]]},
        "turnNotice": {"hidden": false, "dismissed": ["s1", "h-c::s3"]},
        "extensionPins": ["local/disk/page", "h-b/links/mount/web", "h-c/notes/page"],
        "panelExtensions": ["h-b/links/page"],
        "chatPanels": {"s1": {"selected": "diff"}},
        "projectTiles": {"order": ["repo:github.com/x/y", "/work"], "pinned": ["h-b::/lab"], "revision": 3, "unsent": true},
        "projectKeys": {"/work": 1, "repo:github.com/x/y": 2},
        "navTabs": {"active": 1, "tabs": [
            {"url": "agenthail://", "title": "Home"},
            {"url": "agenthail://session/s1", "title": "Same name"},
            {"url": "agenthail://session/h-b%3A%3As1", "title": "Same name"},
            {"url": "agenthail://changes/s1", "title": "Its changes"},
            {"url": "agenthail://view/h-b%3A%3As1/sales", "title": "Sales"},
            {"url": "agenthail://project/%2Fwork/decisions", "title": "Work"},
            {"url": "agenthail://project/repo%3Agithub.com%2Fx%2Fy/page/local/disk/page", "title": "Disk"},
            {"url": "agenthail://work/h-b%3A%3A%2Fmy%20lab/W1", "title": "Item"},
            {"url": "agenthail://new?project=%2Fwork", "title": "New"},
            {"url": "agenthail://page/h-b/links/page", "title": "Links"},
            {"url": "agenthail://apps", "title": "Apps"},
            {"sessions": true, "title": "Chats"},
        ]},
        "windows": [{"session": "s1"}],
        "nativeDraftsImported": true,
        "importingFiles": [{"session": "h-b::s2", "stashed": false, "path": "/f"}],
        "leadDrafts": {"/work": "to the lead"},
    })
}

#[test]
fn everything_kept_follows_its_chat_to_the_other_computer() {
    let moved = OUT.layout(kept());
    let mut want = kept();
    want["sidebarGroups"] = json!({"": true, "repo:github.com/x/y": false, "h-a::/work": true});
    want["looked"]["projects"] = json!({"h-a::/work": "2026-01-01T00:00:00Z"});
    want["drafts"] = json!({"h-a::s1": "for the first computer", "s1": "for the second", "h-c::s3": "for the third"});
    want["attachments"] = json!({"h-a::s1": [{"id": "u1"}]});
    want["stashes"] = json!({"s2": "set aside"});
    want["stashedAttachments"] = json!({"s2": [{"id": "u2"}]});
    want["unsent"] = json!({
        "h-a::s1": [
            {"session": "h-a::s1", "text": "in flight", "key": "k1", "unanswered": false, "maybeDelivered": true, "outcomeUnknown": true, "error": UNCONFIRMED},
            {"session": "h-a::s1", "text": "lost", "key": "k2", "unanswered": false, "maybeDelivered": true, "outcomeUnknown": true, "error": UNCONFIRMED},
        ],
        "s2": [{"session": "s2", "text": "refused", "key": "k3", "unanswered": false, "maybeDelivered": false, "outcomeUnknown": false, "error": "Busy"}],
    });
    want["queueTaking"] = json!([{"session": "h-a::s1", "host": "h-a", "id": 4}, {"session": "s2", "host": "", "id": 5}, {"session": "h-c::s3", "host": "h-c", "id": 6}]);
    want["backgroundDock"] = json!({"dismissed": [["h-a::s1", "v1"]], "open": [["s2", "open"]]});
    want["turnNotice"]["dismissed"] = json!(["h-a::s1", "h-c::s3"]);
    want["extensionPins"] = json!(["h-a/disk/page", "local/links/mount/web", "h-c/notes/page"]);
    want["panelExtensions"] = json!(["local/links/page"]);
    want["chatPanels"] = json!({"h-a::s1": {"selected": "diff"}});
    want["projectTiles"]["order"] = json!(["repo:github.com/x/y", "h-a::/work"]);
    want["projectTiles"]["pinned"] = json!(["/lab"]);
    want["projectKeys"] = json!({"h-a::/work": 1, "repo:github.com/x/y": 2});
    let urls = [
        "agenthail://",
        "agenthail://session/h-a%3A%3As1",
        "agenthail://session/s1",
        "agenthail://changes/h-a%3A%3As1",
        "agenthail://view/s1/sales",
        "agenthail://project/h-a%3A%3A%2Fwork/decisions",
        "agenthail://project/repo%3Agithub.com%2Fx%2Fy/page/h-a/disk/page",
        "agenthail://work/%2Fmy%20lab/W1",
        "agenthail://new?project=h-a%3A%3A%2Fwork",
        "agenthail://page/local/links/page",
        "agenthail://apps",
    ];
    for (i, url) in urls.iter().enumerate() {
        want["navTabs"]["tabs"][i]["url"] = json!(url);
    }
    want["windows"] = json!([{"session": "h-a::s1"}]);
    want["importingFiles"] = json!([{"session": "s2", "stashed": false, "path": "/f"}]);
    want["leadDrafts"] = json!({"h-a::/work": "to the lead"});
    for (key, value) in want.as_object().unwrap() {
        assert_eq!(&moved[key], value, "{key}");
    }
}

#[test]
fn going_back_to_the_first_computer_puts_everything_where_it_was() {
    let mut back = BACK.layout(OUT.layout(kept()));
    let mut want = kept();
    assert_eq!(back["unsent"]["s1"][0]["outcomeUnknown"], true, "a send that may have arrived stays unconfirmed");
    assert_eq!(back["unsent"]["s1"][0]["unanswered"], false, "and never goes out again by itself");
    back["unsent"] = Value::Null;
    want["unsent"] = Value::Null;
    assert_eq!(back, want);
}

#[test]
fn a_draft_is_never_lost_when_two_ids_become_one() {
    let moved = OUT.layout(json!({"drafts": {"s1": "one", "h-a::s1": "two"}}));
    let text = moved["drafts"]["h-a::s1"].as_str().unwrap();
    assert!(text.contains("one") && text.contains("two"), "{text}");
}

#[test]
fn a_new_chat_draft_keeps_its_computer_and_stops_trusting_a_receipt_the_other_computer_holds() {
    let draft = |host: &str, existing: &str| json!({"newChat": {"launch": {"host": host, "message": "Fix it"}, "filled": {"launch": {"host": host}, "folder": "/w"}, "place": {"host": host}, "existing": existing, "attempt": {"key": "k1", "receipt": true}}});
    let moved = OUT.layout(draft("", "s1"));
    assert_eq!((&moved["newChat"]["launch"]["host"], &moved["newChat"]["filled"]["launch"]["host"], &moved["newChat"]["place"]["host"]), (&json!("h-a"), &json!("h-a"), &json!("h-a")));
    assert_eq!((&moved["newChat"]["existing"], &moved["newChat"]["attempt"]["receipt"], &moved["newChat"]["launch"]["message"]), (&json!("h-a::s1"), &json!(false), &json!("Fix it")));
    assert_eq!(OUT.layout(draft("h-b", ""))["newChat"]["launch"]["host"], "");
    assert_eq!(OUT.layout(json!({"newChat": null})), json!({"newChat": null}));
}

#[test]
fn a_chats_pages_follow_it_to_the_other_computer() {
    for page in ["session", "changes", "overview", "decisions"] {
        let mut want = json!({"navTabs": {"active": 0, "tabs": [{"url": format!("agenthail://{page}/s1"), "title": "It"}]}});
        let moved = OUT.layout(want.clone());
        want["navTabs"]["tabs"][0]["url"] = json!(format!("agenthail://{page}/h-a%3A%3As1"));
        assert_eq!(moved["navTabs"]["tabs"], want["navTabs"]["tabs"], "{page}");
    }
}
