use serde_json::Value;

use super::*;

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn run(list: &[&str]) -> Option<Result<Command, Usage>> {
    command(&args(list))
}

fn error(code: &str, status: u16, message: &str) -> RespondError {
    RespondError { message: message.into(), code: code.into(), maybe_delivered: false, reply: Value::Null, answered: true, status }
}

#[test]
fn reads_the_daemons_send_with_every_flag() {
    let got = run(&["send", "--title", "Build", "--message", "Needs you: Ship it?", "--identifier", "ask-1", "--session", "s1", "--request", "r1", "--actions", r#"[{"id":"allow","title":"Allow"},{"id":"deny","title":"Deny"}]"#]);
    let want = Send {
        title: "Build".into(),
        message: "Needs you: Ship it?".into(),
        identifier: Some("ask-1".into()),
        session: Some("s1".into()),
        request: Some("r1".into()),
        actions: vec![Action { id: "allow".into(), title: "Allow".into() }, Action { id: "deny".into(), title: "Deny".into() }],
    };
    assert_eq!(got, Some(Ok(Command::Send(want))));
}

#[test]
fn a_send_needs_a_title_and_a_message() {
    assert_eq!(run(&["send", "--title", "x"]), Some(Err(Usage("send requires --title and --message".into()))));
    assert_eq!(run(&["send", "--message", "x"]), Some(Err(Usage("send requires --title and --message".into()))));
    let Some(Ok(Command::Send(send))) = run(&["send", "--title", "", "--message", ""]) else { panic!("empty text still sends") };
    assert_eq!((send.identifier, send.session, send.request, send.actions), (None, None, None, Vec::new()));
}

#[test]
fn unreadable_actions_and_empty_ids_count_as_absent() {
    let Some(Ok(Command::Send(send))) = run(&["send", "--title", "t", "--message", "m", "--session", "", "--request", "", "--actions", "not json"]) else { panic!() };
    assert_eq!((send.session, send.request, send.actions), (None, None, Vec::new()));
}

#[test]
fn flags_pair_up_two_at_a_time_like_the_menu_bar_app() {
    let Some(Ok(Command::Send(send))) = run(&["send", "stray", "--title", "--message", "m", "--title", "t"]) else { panic!() };
    assert_eq!((send.title.as_str(), send.message.as_str()), ("t", "m"));
    assert_eq!(run(&["send", "--title", "t", "--message"]), Some(Err(Usage("send requires --title and --message".into()))));
}

#[test]
fn withdraw_needs_an_identifier() {
    assert_eq!(run(&["withdraw", "--identifier", "ask-1"]), Some(Ok(Command::Withdraw("ask-1".into()))));
    assert_eq!(run(&["withdraw", "--identifier", ""]), Some(Err(Usage("withdraw requires --identifier".into()))));
    assert_eq!(run(&["withdraw"]), Some(Err(Usage("withdraw requires --identifier".into()))));
}

#[test]
fn status_request_and_settings_take_no_flags() {
    assert_eq!(run(&["status"]), Some(Ok(Command::Status)));
    assert_eq!(run(&["request"]), Some(Ok(Command::Request)));
    assert_eq!(run(&["settings"]), Some(Ok(Command::Settings)));
}

#[test]
fn service_is_refused_without_opening_the_app() {
    assert!(matches!(run(&["service", "enable"]), Some(Err(_))));
}

#[test]
fn anything_else_opens_the_app() {
    assert_eq!(run(&[]), None);
    assert_eq!(run(&["--voice"]), None);
    assert_eq!(run(&["--link-scheme"]), None);
    assert_eq!(run(&["-psn_0_12345"]), None);
}

#[test]
fn the_base_categories_match_the_menu_bar_apps() {
    let base = base_categories();
    let ids: Vec<(&str, Vec<&str>)> = base.iter().map(|c| (c.id.as_str(), c.buttons.iter().map(|b| b.id.as_str()).collect())).collect();
    assert_eq!(ids, vec![("AGENTHAIL_COMPLETION", vec!["OPEN_DASHBOARD"]), ("AGENTHAIL_SESSION", vec!["REPLY", "OPEN_DASHBOARD"])]);
    assert!(base[1].buttons[0].text_input);
    assert!(base.iter().flat_map(|c| &c.buttons).all(|b| !b.authenticated && !b.destructive));
}

#[test]
fn a_request_gets_its_own_category_and_buttons() {
    let actions = vec![Action { id: "allow".into(), title: "Allow".into() }, Action { id: "stop".into(), title: "Deny and stop".into() }, Action { id: "reply".into(), title: "Reply".into() }];
    let c = request_category("r-9", &actions);
    assert_eq!(c.id, "AGENTHAIL_REQ_r-9");
    assert_eq!(request_of_category(&c.id), Some("r-9"));
    assert_eq!(request_of_category("AGENTHAIL_SESSION"), None);
    let shape: Vec<(&str, bool, bool, bool)> = c.buttons.iter().map(|b| (b.id.as_str(), b.text_input, b.destructive, b.authenticated)).collect();
    assert_eq!(shape, vec![("allow", false, false, true), ("stop", false, true, true), ("reply", true, false, true)]);
}

#[test]
fn a_post_without_a_session_is_a_completion() {
    let send = Send { title: "t".into(), message: "m".into(), ..Default::default() };
    let p = post(&send, || "generated".into());
    assert_eq!((p.identifier.as_str(), p.category.as_deref(), p.info.len(), p.thread, p.adding), ("generated", Some(COMPLETION), 0, None, None));
    assert!(p.sound);
}

#[test]
fn a_post_for_a_session_threads_under_it_and_offers_reply() {
    let send = Send { title: "t".into(), message: "m".into(), identifier: Some("done-1".into()), session: Some("s1".into()), request: Some("r1".into()), ..Default::default() };
    let p = post(&send, || unreachable!());
    assert_eq!((p.identifier.as_str(), p.category.as_deref(), p.thread.as_deref()), ("done-1", Some(SESSION), Some("s1")));
    assert_eq!(p.info, vec![("sessionId".to_string(), "s1".to_string())]);
    assert_eq!(p.adding, None);
}

#[test]
fn an_answerable_request_posts_with_its_buttons() {
    let actions = vec![Action { id: "allow".into(), title: "Allow".into() }];
    let send = Send { title: "t".into(), message: "m".into(), identifier: Some("ask".into()), session: Some("s1".into()), request: Some("r1".into()), actions: actions.clone() };
    let p = post(&send, || unreachable!());
    assert_eq!(p.category.as_deref(), Some("AGENTHAIL_REQ_r1"));
    assert_eq!(p.info, vec![("sessionId".to_string(), "s1".to_string()), ("requestId".to_string(), "r1".to_string())]);
    assert_eq!(p.adding, Some(request_category("r1", &actions)));
    let no_session = Send { session: None, ..send };
    assert_eq!(post(&no_session, || "x".into()).adding, None);
}

#[test]
fn categories_keep_other_apps_ones_and_requests_still_shown() {
    let existing: Vec<String> = ["AGENTHAIL_COMPLETION", "AGENTHAIL_SESSION", "rune.abc", "AGENTHAIL_REQ_shown", "AGENTHAIL_REQ_gone", "AGENTHAIL_REQ_new"].iter().map(|s| s.to_string()).collect();
    let shown = vec!["shown".to_string(), "shown".to_string()];
    assert_eq!(kept_categories(&existing, Some("new"), &[], &shown), vec!["rune.abc".to_string(), "AGENTHAIL_REQ_shown".to_string()]);
    assert_eq!(kept_categories(&existing, None, &[], &[]), vec!["rune.abc".to_string()]);
}

#[test]
fn only_the_newest_shown_requests_keep_their_buttons() {
    let shown: Vec<String> = (0..40).map(|i| format!("r{i}")).collect();
    let existing: Vec<String> = shown.iter().map(|r| request_category_id(r)).collect();
    let kept = kept_categories(&existing, Some("adding"), &[], &shown);
    assert_eq!(kept.len(), RETAINED_REQUESTS - 1);
    assert_eq!(kept.first().map(String::as_str), Some("AGENTHAIL_REQ_r0"));
    assert_eq!(kept.last().map(String::as_str), Some("AGENTHAIL_REQ_r30"));
}

#[test]
fn a_button_on_a_request_answers_it() {
    assert_eq!(route(Some("s1"), Some("r1"), Some("allow"), None), Route::Answer { session: "s1".into(), request: "r1".into(), choice: "allow".into(), text: None });
    assert_eq!(route(Some("s1"), Some("r1"), Some("reply"), Some("use main")), Route::Answer { session: "s1".into(), request: "r1".into(), choice: "reply".into(), text: Some("use main".into()) });
}

#[test]
fn reply_on_a_session_sends_the_words() {
    assert_eq!(route(Some("s1"), None, Some("REPLY"), Some("keep going")), Route::Reply { session: "s1".into(), text: "keep going".into() });
    assert_eq!(route(Some("s1"), None, Some("REPLY"), Some("  ")), Route::Nothing);
    assert_eq!(route(None, None, Some("REPLY"), Some("hi")), Route::Nothing);
}

#[test]
fn a_click_or_open_opens_the_session() {
    assert_eq!(route(Some("s1"), None, None, None), Route::Open(Some("s1".into())));
    assert_eq!(route(Some("s1"), Some("r1"), None, None), Route::Open(Some("s1".into())));
    assert_eq!(route(Some("s1"), None, Some("OPEN_DASHBOARD"), None), Route::Open(Some("s1".into())));
    assert_eq!(route(None, None, None, None), Route::Open(None));
    assert_eq!(route(Some(""), None, Some("com.apple.UNNotificationDefaultActionIdentifier"), None), Route::Open(None));
}

#[test]
fn an_unknown_button_without_a_request_does_nothing() {
    assert_eq!(route(Some("s1"), None, Some("allow"), None), Route::Nothing);
}

#[test]
fn a_failed_answer_says_why_and_keeps_the_words() {
    assert_eq!(answer_failure(&error("stale", 409, "gone"), None), STALE);
    assert_eq!(answer_failure(&error("bad_gateway", 502, "The answer may have reached the session"), Some("hi")), format!("{MAYBE_DELIVERED} You wrote: hi"));
    assert_eq!(answer_failure(&error("submitted", 0, "x"), None), MAYBE_DELIVERED);
    let lost = RespondError { maybe_delivered: true, ..error("", 504, "timed out") };
    assert_eq!(answer_failure(&lost, Some("ok")), format!("{MAYBE_DELIVERED} You wrote: ok"));
    assert_eq!(reply_uncertain("go on"), format!("{MAYBE_REPLIED} You wrote: go on"));
    assert_eq!(answer_failure(&error("", 500, "boom."), Some("")), "Agenthail could not send your answer: boom. Open the session to answer it.");
    let p = failure_post("s1", "r1", "body".into());
    assert_eq!((p.identifier.as_str(), p.title.as_str(), p.category, p.thread.as_deref(), p.sound), ("answer-r1", "Agenthail", None, Some("s1"), false));
}

#[test]
fn status_prints_what_the_daemon_reads() {
    let allowed = State::from_settings(2, 2, 1);
    assert_eq!(allowed.line(), r#"{"available":true,"authorization":"authorized","authorized":true,"alerts":true,"sounds":false}"#);
    let names: Vec<(String, bool)> = (0..6).map(|s| State::from_settings(s, 0, 0)).map(|x| (x.authorization, x.authorized)).collect();
    let want = [("notDetermined", false), ("denied", false), ("authorized", true), ("provisional", true), ("ephemeral", false), ("unknown", false)];
    assert_eq!(names, want.map(|(a, b)| (a.to_string(), b)).to_vec());
    assert_eq!(State::failed(false, "not in an app bundle").line(), r#"{"available":false,"authorization":"unavailable","authorized":false,"alerts":false,"sounds":false,"error":"not in an app bundle"}"#);
    assert_eq!(State::failed(true, "timed out").authorization, "unknown");
}

#[test]
fn requests_posted_lately_keep_their_buttons_until_shown() {
    let text = "100\told\n950\tb\n990\ta\nbad line\n980\tb\n";
    assert_eq!(recent_requests(text, 1000), vec!["a".to_string(), "b".to_string()]);
    let noted = note_recent(text, "c", 1000);
    assert_eq!(recent_requests(&noted, 1000), vec!["c".to_string(), "a".to_string(), "b".to_string()]);
    assert_eq!(recent_requests(&noted, 1000 + RECENT_SECONDS), Vec::<String>::new());
    let many = (0..40).fold(String::new(), |acc, i| note_recent(&acc, &format!("r{i}"), 1000 + i));
    let kept = recent_requests(&many, 1040);
    assert_eq!((kept.len(), kept[0].as_str(), kept[RETAINED_REQUESTS - 1].as_str()), (RETAINED_REQUESTS, "r39", "r8"));
}

#[test]
fn a_request_posted_lately_keeps_its_buttons_when_the_shown_list_is_full() {
    let shown: Vec<String> = (0..31).map(|i| format!("r{i}")).collect();
    let mut existing: Vec<String> = shown.iter().map(|r| request_category_id(r)).collect();
    existing.push(request_category_id("a"));
    let kept = kept_categories(&existing, Some("b"), &["a".to_string()], &shown);
    assert!(kept.contains(&request_category_id("a")));
    assert_eq!(kept.len(), RETAINED_REQUESTS - 1);
}

#[test]
fn a_notification_reply_is_sent_under_the_key_its_unsent_row_keeps() {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let (mut length, mut key) = (0usize, String::new());
        loop {
            let mut h = String::new();
            reader.read_line(&mut h).unwrap();
            let h = h.trim().to_string();
            if h.is_empty() {
                break;
            }
            if let Some((name, value)) = h.split_once(':') {
                match name.to_ascii_lowercase().as_str() {
                    "content-length" => length = value.trim().parse().unwrap(),
                    "idempotency-key" => key = value.trim().into(),
                    _ => {}
                }
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let reply = r#"{"ok":true}"#;
        let mut stream = stream;
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
        (key, serde_json::from_slice::<Value>(&body).unwrap())
    });
    crate::catalog::Client::new(&base, "t").send_keyed("s-notify", "keep going", "k-notify-1").unwrap();
    let (key, body) = server.join().unwrap();
    assert_eq!(key, "k-notify-1");
    assert_eq!((body["action"].as_str(), body["message"].as_str(), body["author"].as_str()), (Some("send"), Some("keep going"), Some("person")));
}
