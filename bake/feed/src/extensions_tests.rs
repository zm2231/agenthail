use serde_json::json;

use super::*;
use crate::mock::{daemon, replies};

const ORIGIN: &str = "http://127.0.0.1:7412";

fn sample() -> List {
    serde_json::from_value(json!({
        "host": "running",
        "extensions": [
            {
                "id": "proxy", "label": "Proxy", "state": "loaded",
                "capabilities": ["read.all"], "actions": [],
                "mounts": [
                    {"name": "console", "label": "Console", "port": 48100, "entry": "/", "upstream": "http://forge:8317", "state": "serving", "app": {"label": "Proxy console", "icon": "server.rack", "order": 2}, "badge": "3"},
                    {"name": "admin", "label": "Admin", "entry": "/admin", "upstream": "http://forge:9000", "state": "pending"}
                ],
                "approvalAsk": {"id": "ask-1", "sessionId": "s-builder"}
            },
            {
                "id": "board", "label": "Board", "description": "Work at a glance", "state": "loaded",
                "page": {"port": 48200, "entry": "index.html"},
                "capabilities": ["read.all"], "pendingCapabilities": ["control.all"], "actions": ["refresh"],
                "jobs": {"sync": {"lastError": "timed out"}}, "toolsNote": "Its tools are over the budget, so sessions don't see them."
            },
            {
                "id": "broken", "label": "Broken", "state": "invalid", "error": "extension.json: missing id",
                "page": {"port": 48300, "entry": "/"}, "capabilities": [], "actions": []
            }
        ]
    }))
    .unwrap()
}

#[test]
fn every_page_and_mount_is_an_entry_in_hub_order() {
    let list = sample();
    let all = entries(&list, "mac", "this Mac", ORIGIN);
    let ids: Vec<String> = all.iter().map(Entry::id).collect();
    assert_eq!(ids, ["mac/board/page", "mac/broken/page", "mac/proxy/mount/admin", "mac/proxy/mount/console"]);

    let board = &all[0];
    assert_eq!(board.url.as_deref(), Some("http://127.0.0.1:48200/index.html"));
    assert_eq!(board.detail.as_deref(), Some("Work at a glance"));
    assert_eq!(board.subtitle(), "Work at a glance");

    let broken = &all[1];
    assert_eq!(broken.url, None);
    assert_eq!(broken.unavailable.as_deref(), Some("It can't load because its files have a mistake. Ask the chat that built it to fix it."));

    let admin = &all[2];
    assert!(admin.awaits_approval);
    assert_eq!(admin.approval_session.as_deref(), Some("s-builder"));
    assert_eq!(admin.unavailable.as_deref(), Some("Waits for your OK to open."));

    let console = &all[3];
    assert_eq!(console.label, "Proxy console");
    assert_eq!(console.icon, "server.rack");
    assert_eq!(console.badge.as_deref(), Some("3"));
    assert!(console.offered);
    assert_eq!(console.url.as_deref(), Some("http://127.0.0.1:48100/"));
    assert_eq!(console.subtitle(), "Web app, part of Proxy");
}

#[test]
fn a_tailnet_origin_opens_only_published_ports() {
    let list = sample();
    let all = entries(&list, "forge", "forge", "https://mac.tailnet.ts.net:7412");
    let board = all.iter().find(|e| e.extension_id == "board").unwrap();
    assert_eq!(board.url, None);
    assert_eq!(board.unavailable.as_deref(), Some("forge doesn't publish this on the tailnet."));
}

#[test]
fn a_page_without_a_port_says_so() {
    assert_eq!(target(0, "/", false, "", ORIGIN, "forge"), (None, Some("forge isn't serving this yet.".into())));
    assert_eq!(target(9, "/", false, "boom", ORIGIN, "forge"), (None, Some("boom".into())));
}

#[test]
fn approval_goes_to_the_asking_session_or_directly() {
    let list = sample();
    let by_id = |id: &str| list.extensions.iter().find(|e| e.id == id).unwrap().clone();
    assert_eq!(approval(&by_id("proxy")), Approval::Ask("s-builder".into()));
    assert_eq!(approval(&by_id("board")), Approval::Direct);
    assert_eq!(approval(&by_id("broken")), Approval::Nothing);
    assert_eq!(waiting(&by_id("proxy")), ["Admin (http://forge:9000)"]);
    let mut asked = by_id("broken");
    asked.approval_ask = Some(ApprovalAsk { id: "ask-9".into(), session_id: "s-other".into() });
    assert_eq!(approval(&asked), Approval::Ask("s-other".into()), "an open ask is always the way in");
}

#[test]
fn problems_name_what_failed_and_what_waits() {
    let list = sample();
    let board = list.extensions.iter().find(|e| e.id == "board").unwrap();
    let texts: Vec<(String, bool)> = problems(board).into_iter().map(|p| (p.text, p.failed)).collect();
    assert_eq!(texts, [("Waits for your approval: Send to any chat".to_string(), false), ("Chats don't get its tools right now.".to_string(), false), ("Its last background run failed.".to_string(), true)]);
    assert_eq!(status(board), Some(("Has a problem".to_string(), Tone::Failed)));
    let broken = list.extensions.iter().find(|e| e.id == "broken").unwrap();
    assert_eq!(status(broken), Some(("Can't load".to_string(), Tone::Failed)));
    assert_eq!(problems(broken).into_iter().map(|p| p.text).collect::<Vec<_>>(), ["It can't load because its files have a mistake. Ask the chat that built it to fix it."]);
}

#[test]
fn an_entry_waiting_with_no_ask_names_the_command() {
    let mut list = sample();
    list.extensions[0].approval_ask = None;
    let admin = entries(&list, "mac", "this Mac", ORIGIN).into_iter().find(|e| e.label == "Admin").unwrap();
    assert_eq!(admin.closed_reason(), "It needs your OK to open, and nothing has asked for it yet. On this Mac, approve it with agenthail extensions approve proxy.");
}

#[test]
fn a_stopped_host_is_reported() {
    let off: List = serde_json::from_value(json!({"host": "off", "extensions": []})).unwrap();
    assert_eq!(off.host_problem("forge").as_deref(), Some("Extensions are off on forge."));
    let down: List = serde_json::from_value(json!({"host": "unavailable", "hostError": "node exited", "extensions": []})).unwrap();
    assert_eq!(down.host_problem("forge").as_deref(), Some("Extensions aren't running on forge right now."));
    assert_eq!(sample().host_problem("forge"), None);
}

#[test]
fn navigation_keeps_the_page_on_its_own_port() {
    let page = "http://127.0.0.1:48200/index.html";
    assert_eq!(navigation("http://127.0.0.1:48200/other", page), Navigation::Allow);
    assert_eq!(navigation("about:blank", page), Navigation::Allow);
    assert_eq!(navigation("http://127.0.0.1:7412/api/v1/snapshot", page), Navigation::Refuse);
    assert_eq!(navigation("https://example.com/", page), Navigation::Elsewhere);
    assert_eq!(navigation("file:///etc/passwd", page), Navigation::Refuse);
    assert_eq!(navigation("not a url", page), Navigation::Refuse);
    assert!(same_origin("http://127.0.0.1:48200/report?x=1", page));
    assert!(!same_origin("http://127.0.0.1:48300/", page));
    assert!(!same_origin("https://example.com/", page));
    assert!(!same_origin("about:blank", page));
    assert_eq!(page_host(page).as_deref(), Some("127.0.0.1"));
    assert_eq!(page_host("https://mac.tailnet.ts.net:48100/").as_deref(), Some("mac.tailnet.ts.net"));
    assert_eq!(page_host("http://[::1]:48100/").as_deref(), Some("::1"));
    assert_eq!(page_host("nope"), None);
}

#[test]
fn the_client_reads_lists_mints_a_web_session_and_posts_actions() {
    let list = serde_json::to_string(&json!({"host": "running", "extensions": [{"id": "board", "state": "loaded"}]})).unwrap();
    let (client, rx) = daemon(replies(&[
        (200, &list),
        (200, r#"{"name":"agenthail_web","value":"v1","path":"/","expiresAt":"2026-11-27T00:00:00Z","scopes":["read","control"]}"#),
        (200, &list),
        (200, &list),
        (403, r#"{"error":{"code":"forbidden","message":"This token does not hold the settings scope."}}"#),
    ]));
    assert_eq!(client.extensions(Some("forge box")).unwrap().extensions[0].id, "board");
    assert_eq!(rx.recv().unwrap().0, "/api/v1/extensions?host=forge+box");
    let web = client.web_session().unwrap();
    assert_eq!((web.name.as_str(), web.value.as_str(), web.path.as_str()), ("agenthail_web", "v1", "/"));
    assert_eq!(rx.recv().unwrap().0, "/api/v1/web-session");
    client.approve_extension("board").unwrap();
    assert_eq!(rx.recv().unwrap(), ("/api/v1/extensions".to_string(), json!({"action": "approve", "id": "board"})));
    client.reload_extensions().unwrap();
    assert_eq!(rx.recv().unwrap(), ("/api/v1/extensions".to_string(), json!({"action": "reload"})));
    let refused = client.reload_extensions().unwrap_err();
    assert_eq!(refused.status, 403);
    assert_eq!(refused.message, "This token does not hold the settings scope.");
    assert!(!refused.maybe_delivered);
}

#[test]
fn a_question_list_that_cant_be_read_is_an_error_and_never_an_empty_list() {
    let (client, _rx) = daemon(replies(&[(200, r#"{"requests":"garbled"}"#), (200, r#"{"requests":null}"#), (200, r#"{"requests":[]}"#), (200, r#"{"requests":[],"providerError":"not running"}"#)]));
    assert!(client.requests("s").is_err(), "so the questions already shown stay, with what was typed for them");
    for whole in [true, true, false] {
        let read = client.requests("s").unwrap();
        assert!(read.open.is_empty());
        assert_eq!(read.whole, whole, "a list read without the agent doesn't say its questions are closed");
    }
}

#[test]
fn an_extension_grant_ask_is_answered_with_its_option_id() {
    let requests = r#"{"requests":[{"id":"ask-7","kind":"ask","tool":"","title":"Approve board","optionsOnly":true,
        "questions":[{"question":"Approve Board? It asks to send to any session.","header":"","multiSelect":false,
        "options":[{"id":"approve","label":"Approve","description":"Grant what board/extension.json declares now"},{"id":"decline","label":"Decline","description":""}],
        "suggested":1}],"createdAt":"2026-11-26T10:00:00Z"}]}"#;
    let (client, rx) = daemon(replies(&[(200, requests), (200, r#"{"ok":true,"result":{"requestId":"ask-7","outcome":"approved"}}"#)]));
    let open = client.requests("s-builder").unwrap().open;
    let q = &open[0].questions.as_ref().unwrap()[0];
    assert_eq!(q.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["approve", "decline"]);
    assert!(crate::catalog::suggests(q.suggested, 1, &q.options[1].label));
    assert!(!crate::catalog::suggests(q.suggested, 0, &q.options[0].label));
    assert!(!open[0].is_compound());
    rx.recv().unwrap();
    client.respond("s-builder", "ask-7", vec!["approve".into()], Default::default()).unwrap();
    let (path, body) = rx.recv().unwrap();
    assert_eq!(path, "/api/v1/actions");
    assert_eq!(body, json!({"action": "respond", "sessionId": "s-builder", "requestId": "ask-7", "decision": {"choices": ["approve"], "answers": {}}}));
}

#[test]
fn a_web_session_is_known_unless_the_page_port_turns_its_cookie_down() {
    let session = WebSession { name: "agenthail_web".into(), value: "v1".into(), path: "/".into(), expires_at: String::new(), scopes: vec![] };
    let (client, rx) = daemon(replies(&[(401, r#"{"error":{"code":"unauthorized","message":"no"}}"#), (404, "{}"), (200, "{}"), (503, "{}")]));
    let page = format!("{}/index.html?x=1", client.origin());
    assert_eq!(session_known(&page, &session), Ok(false));
    assert_eq!(rx.recv().unwrap().0, "/_agenthail/signin.js");
    assert_eq!(session_known(&page, &session), Ok(true));
    assert_eq!(session_known(&page, &session), Ok(true));
    assert_eq!(session_known(&page, &session), Err("the page's port answered 503".into()), "an answer before the cookie is read proves nothing");
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let gone = format!("http://{}/", closed.local_addr().unwrap());
    drop(closed);
    assert!(session_known(&gone, &session).is_err());
}

#[test]
fn a_list_says_how_old_it_is() {
    assert_eq!(age(2, false), "Updated just now");
    assert_eq!(age(42, false), "Updated 42s ago");
    assert_eq!(age(125, true), "Refreshing… last read 2m ago");
    assert_eq!(age(7300, false), "Updated 2h ago");
}

#[test]
fn pinned_entries_follow_the_offered_order_then_label() {
    let list = sample();
    let all = entries(&list, "mac", "this Mac", ORIGIN);
    let pins: std::collections::BTreeSet<String> = ["mac/proxy/mount/console", "mac/board/page", "mac/proxy/mount/admin", "mac/gone/page"].into_iter().map(String::from).collect();
    let shown: Vec<String> = pinned(all, &pins).iter().map(Entry::id).collect();
    assert_eq!(shown, ["mac/proxy/mount/admin", "mac/board/page", "mac/proxy/mount/console"]);
    assert!(pins_host(&pins, "mac"));
    assert!(!pins_host(&pins, "ma"));
}

#[test]
fn an_offered_entry_asks_to_be_pinned() {
    let all = entries(&sample(), "mac", "this Mac", ORIGIN);
    let console = all.iter().find(|e| e.id() == "mac/proxy/mount/console").unwrap();
    assert!(console.offered);
    assert_eq!(console.order, 2);
    assert_eq!(pin_help(false, console.offered), "This extension asks for a sidebar entry. Pin it.");
    assert_eq!(pin_help(false, false), "Pin to the sidebar");
    assert_eq!(pin_help(true, true), "Unpin from the sidebar");
}

#[test]
fn a_read_age_wakes_the_page_when_its_label_next_changes() {
    for secs in [0, 3, 4, 5, 30, 59, 60, 61, 119, 3599, 3600, 7300] {
        let next = age_moves_at(secs);
        assert!(next > secs);
        assert_eq!(age(next - 1, false), age(secs, false), "{secs}s reads the same until {next}s");
        assert_ne!(age(next, false), age(secs, false), "{secs}s changes at {next}s");
    }
}

#[test]
fn a_page_cookie_is_marked_secure_only_for_an_https_page() {
    let session = WebSession { name: "agenthail_web".into(), value: "ahw_v".into(), path: String::new(), expires_at: "2026-11-27T22:00:00Z".into(), scopes: vec![] };
    let plain = page_cookie(&session, "http://mac.local:48200/report").unwrap();
    assert_eq!((plain.name(), plain.value(), plain.domain(), plain.path()), ("agenthail_web", "ahw_v", Some("mac.local"), Some("/")));
    assert_eq!(plain.secure(), None, "a Secure attribute of any value keeps the cookie off http pages");
    assert_eq!(plain.http_only(), Some(true));
    assert_eq!(plain.same_site(), Some(cookie::SameSite::Strict));
    assert_eq!(plain.expires_datetime().map(|at| at.unix_timestamp()), Some(1_795_816_800));
    let tls = page_cookie(&session, "https://mac.tailnet.ts.net:48100/").unwrap();
    assert_eq!((tls.domain(), tls.secure()), (Some("mac.tailnet.ts.net"), Some(true)));
    let undated = page_cookie(&WebSession { expires_at: "soon".into(), ..session.clone() }, "http://[::1]:48100/").unwrap();
    assert_eq!((undated.domain(), undated.expires()), (Some("::1"), None));
    assert!(page_cookie(&session, "nope").is_none());
}

#[test]
fn a_card_speaks_of_what_an_extension_may_do_not_its_keys() {
    assert_eq!(capability_words("read.all"), "Read every chat and its events");
    assert_eq!(capability_words("tools"), "Offer tools to agents");
    assert_eq!(capability_words("tools.extra"), "Tools extra");
    let list = sample();
    let mut running = list.extensions.iter().find(|e| e.id == "broken").unwrap().clone();
    running.state = "loaded".into();
    running.error.clear();
    running.page = None;
    running.mounts.clear();
    running.jobs.clear();
    running.pending_capabilities.clear();
    running.last_event_error.clear();
    assert_eq!(status(&running), None, "a running extension needs no status word");
    running.state = "not loaded".into();
    assert_eq!(status(&running), Some(("Not running".to_string(), Tone::Quiet)));
}

#[test]
fn an_extension_without_a_label_is_named_in_words() {
    let mut ext = sample().extensions.into_iter().find(|e| e.id == "broken").unwrap();
    ext.id = "build-watch".into();
    ext.label = "build-watch".into();
    assert_eq!(ext.name(), "Build watch");
    ext.label = "Forge".into();
    assert_eq!(ext.name(), "Forge");
}

fn page_on(host_id: &str, host_name: &str, id: &str, label: &str) -> Entry {
    Entry { host_id: host_id.into(), host_name: host_name.into(), extension_id: id.into(), extension_label: label.into(), kind: Kind::Page, label: label.into(), detail: None, icon: String::new(), order: 0, offered: false, badge: None, url: None, unavailable: None, awaits_approval: false, approval_session: None }
}

#[test]
fn apps_that_share_a_name_say_which_computer_they_are_on() {
    let here = page_on("h1", "forge-agents", "disk", "Disk");
    let there = page_on("h2", "zains-mac-mini", "disk", "Disk");
    let board = page_on("h1", "forge-agents", "board", "Board");
    let shown = names([&here, &there, &board]);
    assert_eq!(shown[&here.id()], "Disk · forge-agents");
    assert_eq!(shown[&there.id()], "Disk · zains-mac-mini");
    assert_eq!(shown[&board.id()], "Board", "a name no other app shares stays as it is");
    assert_eq!(names([&here, &board])[&here.id()], "Disk", "one Disk needs no computer");
}
