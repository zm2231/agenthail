use super::*;

const SPOOL: &str = "3F2504E0-4F89-41D3-9A0C-0305E82C3301";

fn support() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Application Support/Agenthail")
}

fn write_native() -> Vec<u8> {
    let dir = support();
    std::fs::create_dir_all(dir.join("composer-attachments")).unwrap();
    std::fs::write(dir.join("composer-attachments").join(SPOOL), b"line one\n").unwrap();
    let saved = json!({
        "sends": [],
        "attachmentNames": {},
        "drafts": {"a": "typed in the old app"},
        "stashes": {"b": "stashed in the old app"},
        "spooledDrafts": {"a": [{"id": SPOOL, "name": "notes.txt", "mediaType": "text/plain"}]}
    });
    let raw = serde_json::to_vec(&saved).unwrap();
    std::fs::write(dir.join("composer.json"), &raw).unwrap();
    raw
}

fn launch() -> App {
    let mut app = crate::empty(Overview::recorded(recorded(1, Vec::new())), true);
    crate::over::layout::load(&mut app);
    app
}

fn stash_text(s: &App) -> Vec<String> {
    s.complete.keys.texts().map(str::to_string).collect()
}

#[test]
fn drafts_come_over_once_and_pending_files_wait_for_a_connection() {
    if !isolated("draft_import::drafts_come_over_once_and_pending_files_wait_for_a_connection") {
        return;
    }
    let raw = write_native();
    let mut first = launch();
    assert_eq!(first.drafts.get("a"), "typed in the old app");
    assert_eq!(stash_text(&first), ["stashed in the old app"]);
    assert!(first.attach.native_imported);
    assert_eq!(first.attach.importing.len(), 1);
    assert!(crate::ui::attach::has(&first, "a"), "a file still to upload holds the draft");
    assert!(crate::ui::attach::ready(&first, "a").is_err(), "the message waits for its file");
    crate::ui::attach::swap_stash(&mut first, "a");
    assert!(!crate::ui::attach::has(&first, "a") && crate::ui::attach::stashing(&first, "a"), "the file moves with the stash");
    crate::ui::attach::swap_stash(&mut first, "a");
    assert!(crate::ui::attach::has(&first, "a") && !crate::ui::attach::stashing(&first, "a"));
    crate::over::layout::save_now(&first).unwrap();

    let second = launch();
    assert_eq!(second.drafts.get("a"), "typed in the old app", "a second launch doesn't add the draft again");
    assert_eq!(stash_text(&second), ["stashed in the old app"]);
    assert_eq!(second.attach.importing, first.attach.importing, "a file not yet uploaded is still pending after a relaunch");
    assert!(second.attach.tray.chips("a").is_empty(), "no lost chip stands in for a pending file");
    assert_eq!(std::fs::read(support().join("composer.json")).unwrap(), raw, "the old app's file is left as it was");
    assert!(support().join("composer-attachments").join(SPOOL).is_file());
}

#[test]
fn a_corrupt_native_file_is_noted_once_and_not_read_again() {
    if !isolated("draft_import::a_corrupt_native_file_is_noted_once_and_not_read_again") {
        return;
    }
    std::fs::create_dir_all(support()).unwrap();
    std::fs::write(support().join("composer.json"), b"{\"drafts\": ").unwrap();
    let first = launch();
    assert_eq!(first.ov.notice.as_deref(), Some(feed::draft_import::UNREADABLE));
    assert!(first.attach.native_imported);
    let second = launch();
    assert_eq!(second.ov.notice, None);
}

fn pumped(rt: &mut Runtime<App>, done: impl Fn(&App) -> bool) {
    let started = std::time::Instant::now();
    while !done(&rt.state) {
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "never settled: {:?}", rt.state.attach.tray.chips("a").iter().map(|c| (&c.name, &c.state)).collect::<Vec<_>>());
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
    }
}

#[test]
fn a_file_that_fails_to_upload_stays_pending_and_one_that_cannot_be_read_stays_visible() {
    if !isolated("draft_import::a_file_that_fails_to_upload_stays_pending_and_one_that_cannot_be_read_stays_visible") {
        return;
    }
    let dir = Dir::new("draft-import-upload");
    let good = support().join("imported-attachments/one/notes.txt");
    std::fs::create_dir_all(good.parent().unwrap()).unwrap();
    std::fs::write(&good, b"line one").unwrap();
    let gone = support().join("imported-attachments/two/gone.txt");
    let a = session("a", 0, json!({"capabilities": {"send": true, "attach": true}}));
    let mut app = app(vec![a], &dir);
    app.ov.persist = true;
    app.attach.native_imported = true;
    app.attach.importing = vec![
        feed::draft_import::File { session: "a".into(), stashed: false, path: good.clone() },
        feed::draft_import::File { session: "a".into(), stashed: false, path: gone.clone() },
    ];
    let mut rt = runtime(app, (1440.0, 900.0));
    pumped(&mut rt, |s| s.attach.tray.chips("a").len() == 2 && s.attach.tray.chips("a").iter().all(|c| matches!(c.state, feed::attach::State::Failed(_))));
    let chips: Vec<String> = rt.state.attach.tray.chips("a").iter().map(|c| c.name.clone()).collect();
    assert_eq!(chips, ["notes.txt", "gone.txt"]);
    assert_eq!(rt.state.attach.importing.iter().map(|f| &f.path).collect::<Vec<_>>(), [&good], "only the file that failed to upload stays pending");
    assert!(crate::ui::attach::ready(&rt.state, "a").is_err(), "a failed file holds the message");
    crate::over::layout::save_now(&rt.state).unwrap();

    let relaunched = launch();
    assert_eq!(relaunched.attach.importing.iter().map(|f| f.path.clone()).collect::<Vec<_>>(), [good], "the upload is tried again after a relaunch");
    let kept: Vec<String> = relaunched.attach.tray.chips("a").iter().map(|c| c.name.clone()).collect();
    assert_eq!(kept, ["gone.txt"], "the unreadable file is still shown, and the pending one has no stand-in");
}

#[test]
fn an_unconfirmed_send_fills_the_message_box_only_when_nothing_else_is_on_it() {
    if !isolated("draft_import::an_unconfirmed_send_fills_the_message_box_only_when_nothing_else_is_on_it") {
        return;
    }
    let send = |session: &str, n: u8| json!({"id": format!("0B6E1F7A-1111-4000-8000-00000000002{n}"), "sessionID": session, "message": "run the tests", "idempotencyKey": format!("k{n}"), "uploaded": [], "hadAttachments": false, "sentAt": 786_300_000.0});
    let saved = json!({
        "drafts": {},
        "stashes": {},
        "attachmentNames": {"lost": ["old.png"]},
        "uploadedAttachments": {"files": [{"id": "up-1", "name": "diagram.png", "mediaType": "image/png", "bytes": 10}]},
        "sends": [send("files", 1), send("lost", 2)]
    });
    std::fs::create_dir_all(support()).unwrap();
    std::fs::write(support().join("composer.json"), saved.to_string()).unwrap();
    let app = launch();
    assert_eq!(app.drafts.get("files"), "", "a draft's own file isn't sent with the unconfirmed text by mistake");
    assert_eq!(app.unsent.list("files").len(), 1);
    assert_eq!(app.drafts.get("lost"), "run the tests", "a lost file can't be sent, so the text comes back");
    assert!(crate::ui::attach::ready(&app, "lost").is_err());
}

#[test]
fn an_unconfirmed_send_stays_out_of_a_message_box_whose_file_is_still_pending() {
    if !isolated("draft_import::an_unconfirmed_send_stays_out_of_a_message_box_whose_file_is_still_pending") {
        return;
    }
    let dir = support();
    std::fs::create_dir_all(dir.join("composer-attachments")).unwrap();
    std::fs::write(dir.join("composer-attachments").join(SPOOL), b"line one\n").unwrap();
    let saved = json!({
        "drafts": {},
        "stashes": {},
        "attachmentNames": {},
        "spooledDrafts": {"a": [{"id": SPOOL, "name": "notes.txt", "mediaType": "text/plain"}]},
        "sends": [{"id": "0B6E1F7A-1111-4000-8000-000000000031", "sessionID": "a", "message": "run the tests", "idempotencyKey": "k", "uploaded": [], "hadAttachments": false, "sentAt": 786_300_000.0}]
    });
    std::fs::write(dir.join("composer.json"), saved.to_string()).unwrap();
    for launch_number in 1..=2 {
        let app = launch();
        assert_eq!(app.drafts.get("a"), "", "launch {launch_number}");
        assert_eq!(app.unsent.list("a").len(), 1, "launch {launch_number}");
        assert_eq!(app.attach.importing.len(), 1, "launch {launch_number}");
        crate::over::layout::save_now(&app).unwrap();
    }
}

#[test]
fn send_as_new_acts_on_the_message_shown() {
    if !isolated("draft_import::send_as_new_acts_on_the_message_shown") {
        return;
    }
    std::fs::create_dir_all(support()).unwrap();
    let refused = json!({"session": "a", "text": "newer refused", "key": "rune-1", "maybeDelivered": false, "error": "Refused.", "order": 4_000_000_000_000i64});
    std::fs::write(support().join("layout.json"), json!({"unsent": {"a": [refused]}}).to_string()).unwrap();
    let older = json!({"id": "0B6E1F7A-1111-4000-8000-000000000071", "sessionID": "a", "message": "older from the old app", "idempotencyKey": "native-1", "uploaded": [], "hadAttachments": false, "sentAt": 786_000_000.0});
    std::fs::write(support().join("composer.json"), json!({"drafts": {}, "stashes": {}, "attachmentNames": {}, "sends": [older]}).to_string()).unwrap();
    let mut app = launch();
    assert_eq!(app.unsent.latest("a").map(|u| u.text.as_str()), Some("newer refused"));
    assert_eq!(app.drafts.get("a"), "older from the old app", "the older message comes back into the box");
    assert!(crate::offers_new_send(&app, "a"), "Send as new sends what the box shows");
    crate::over::nav::go(&mut app, agenthail_ui::nav::Route::session("a"));
    crate::switch_composer(&mut app);
    let mut sent = feed::complete::History::default();
    sent.replace(vec!["something else".into()]);
    crate::ui::paste::recall(&mut app, sent.look().unwrap());
    assert!(!crate::offers_new_send(&app, "a"), "while the box shows another prompt, the older message isn't sent from here");
    crate::ui::paste::end_recall(&mut app);
    assert!(crate::offers_new_send(&app, "a"));
    app.chats = Default::default();
    app.confirming.insert("a".into(), (crate::Confirm::SendNew, "native-1".into()));
    assert_eq!(crate::confirm_question(&app, "a").as_deref(), Some("The message in the box may already have arrived. Send it again?"));
    app.confirming.clear();
    app.attach.tray.restore("a", &[feed::attach::Upload { id: "up-extra".into(), name: "extra.txt".into(), ..Default::default() }]);
    assert!(!crate::offers_new_send(&app, "a"), "an extra file makes it a different message");
    crate::ui::attach::clear(&mut app, "a");
    app.drafts.set("a", "");
    assert!(!crate::offers_new_send(&app, "a"), "the row shows a refused message, which Retry sends; the older one isn't sent from here");
    app.unsent.remove("a", "rune-1");
    assert!(crate::offers_new_send(&app, "a"));
    app.confirming.insert("a".into(), (crate::Confirm::SendNew, "native-1".into()));
    assert_eq!(crate::confirm_question(&app, "a").as_deref(), Some("It may already have arrived. Send again?"));
}

#[test]
fn an_imported_file_waits_for_room_on_a_full_message() {
    if !isolated("draft_import::an_imported_file_waits_for_room_on_a_full_message") {
        return;
    }
    let dir = Dir::new("draft-import-full");
    let file = support().join("imported-attachments/one/notes.txt");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"line one").unwrap();
    let a = session("a", 0, json!({"capabilities": {"send": true, "attach": true}}));
    let mut app = app(vec![a], &dir);
    app.ov.persist = true;
    app.attach.native_imported = true;
    let full: Vec<feed::attach::Upload> = (0..feed::attach::MAX_COUNT).map(|n| feed::attach::Upload { id: format!("up-{n}"), name: format!("f{n}.txt"), ..Default::default() }).collect();
    app.attach.tray.restore("a", &full);
    app.attach.importing = vec![feed::draft_import::File { session: "a".into(), stashed: false, path: file.clone() }];
    let mut rt = runtime(app, (1440.0, 900.0));
    for _ in 0..20 {
        rt.frame(DT);
    }
    assert_eq!(rt.state.attach.tray.chips("a").len(), feed::attach::MAX_COUNT);
    assert_eq!(rt.state.attach.importing.len(), 1, "the file waits rather than being dropped");
    assert_eq!(crate::ui::attach::ready(&rt.state, "a"), Err(feed::attach::Hold::TooMany.note()));
    let first = rt.state.attach.tray.chips("a")[0].local;
    rt.update(|s, _| crate::ui::attach::remove(s, first));
    pumped(&mut rt, |s| s.attach.tray.chips("a").iter().any(|c| c.name == "notes.txt"));
    assert_eq!(rt.state.attach.tray.chips("a").len(), feed::attach::MAX_COUNT);
    crate::over::layout::save_now(&rt.state).unwrap();
    assert_eq!(launch().attach.importing.len(), 1, "until it uploads, it is tried again after a relaunch");
}
