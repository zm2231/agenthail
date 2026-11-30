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
