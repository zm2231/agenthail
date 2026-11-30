use std::path::PathBuf;

use serde_json::{Value, json};

use super::*;
use crate::composer::{Busy, FAST};

const KEPT: &str = "6F1A2B3C-0000-4000-8000-0000000000A1";
const MISSING: &str = "6F1A2B3C-0000-4000-8000-0000000000A2";
const SEND_SPOOL: &str = "6F1A2B3C-0000-4000-8000-0000000000A3";
const STASH_SPOOL: &str = "6F1A2B3C-0000-4000-8000-0000000000A4";

fn uploaded(id: &str, name: &str) -> Value {
    json!({"id": id, "name": name, "mediaType": "image/png", "bytes": 2048})
}

fn native() -> Value {
    json!({
        "drafts": {"ses-a": "half typed\nsecond line", "ses-empty": "   "},
        "stashes": {"ses-b": "stashed idea"},
        "sends": [
            {
                "id": "0B6E1F7A-1111-4000-8000-000000000001",
                "sessionID": "ses-c",
                "message": "please run the tests",
                "idempotencyKey": "mac-send-1",
                "uploaded": ["up-9"],
                "wire": {"body": "eyJhY3Rpb24iOiJzZW5kIiwicGlkIjo0MjQyLCJwaWRTdGFydGVkQXQiOjE3NjQzMDAwMDAsInNlc3Npb25JZCI6InNlcy1jIn0=", "key": "9A1C3E52-7B10-5D4E-8F00-112233445566"},
                "hadAttachments": true,
                "sentAt": 786_000_000.5,
                "busyDelivery": "queue",
                "files": [uploaded("up-9", "shot.png")],
                "turnOptions": {"serviceTier": "fast"}
            },
            {
                "id": "0B6E1F7A-1111-4000-8000-000000000002",
                "sessionID": "ses-d",
                "message": "with a file not yet uploaded",
                "idempotencyKey": "mac-send-2",
                "hadAttachments": true,
                "attachments": [{"id": SEND_SPOOL, "name": "notes.txt", "mediaType": "text/plain"}]
            },
            {
                "id": "0B6E1F7A-1111-4000-8000-000000000003",
                "sessionID": "ses-e",
                "message": "yes, go ahead",
                "idempotencyKey": "mac-send-3",
                "uploaded": [],
                "hadAttachments": false,
                "sentAt": 786_000_100.0,
                "askID": "ask-1"
            }
        ],
        "refused": [
            {
                "id": "0B6E1F7A-1111-4000-8000-000000000004",
                "sessionID": "ses-a",
                "message": "refused text",
                "idempotencyKey": "mac-send-4",
                "uploaded": [],
                "hadAttachments": false,
                "failure": "This session is read-only."
            }
        ],
        "attachmentNames": {"ses-a": ["gone.pdf"]},
        "uploadedAttachments": {"ses-a": [uploaded("up-1", "diagram.png")]},
        "stashedUploads": {"ses-b": [uploaded("up-2", "stash.png")]},
        "spooledDrafts": {"ses-a": [
            {"id": KEPT, "name": "report.csv", "mediaType": "text/csv"},
            {"id": MISSING, "name": "lost.txt", "mediaType": "text/plain"},
            {"id": "6F1A2B3C-0000-4000-8000-0000000000A5", "name": "done.png", "mediaType": "image/png", "uploaded": uploaded("up-3", "done.png")}
        ]},
        "spooledStashes": {"ses-b": [{"id": STASH_SPOOL, "name": "later.md", "mediaType": "text/markdown"}]}
    })
}

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("feed-draft-import-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn text<'a>(list: &'a [(String, String)], id: &str) -> Option<&'a str> {
    list.iter().find(|(s, _)| s == id).map(|(_, t)| t.as_str())
}

#[test]
fn drafts_stashes_and_attachments_land_on_their_sessions() {
    let copied = |id: &str, name: &str| (id != MISSING).then(|| PathBuf::from(format!("/copies/{id}/{name}")));
    let got = convert(&native(), copied);
    assert_eq!(text(&got.drafts, "ses-a"), Some("half typed\nsecond line"));
    assert_eq!(text(&got.drafts, "ses-empty"), None);
    assert_eq!(text(&got.drafts, "ses-d"), Some("with a file not yet uploaded"));
    assert_eq!(text(&got.drafts, "ses-e"), None);
    assert_eq!(text(&got.stashes, "ses-b"), Some("stashed idea"));

    let a = got.attachments["ses-a"].as_array().unwrap();
    let ids: Vec<&str> = a.iter().filter_map(|u| u["id"].as_str()).collect();
    assert_eq!(ids, ["up-1", "up-3"]);
    let lost: Vec<&str> = a.iter().filter_map(|u| u["lost"]["name"].as_str()).collect();
    assert_eq!(lost, ["lost.txt", "gone.pdf"]);
    assert_eq!(got.stashed_attachments["ses-b"][0]["id"], "up-2");

    assert_eq!(
        got.files,
        vec![
            File { session: "ses-a".into(), stashed: false, path: format!("/copies/{KEPT}/report.csv").into() },
            File { session: "ses-b".into(), stashed: true, path: format!("/copies/{STASH_SPOOL}/later.md").into() },
            File { session: "ses-d".into(), stashed: false, path: format!("/copies/{SEND_SPOOL}/notes.txt").into() },
        ]
    );
    assert_eq!(got.note, None);
}

#[test]
fn an_unconfirmed_send_keeps_its_key_and_says_the_outcome_is_unknown() {
    let got = convert(&native(), |_, _| None);
    assert_eq!(got.unsent.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["ses-c", "ses-e", "ses-a"]);
    let (id, u) = &got.unsent[0];
    assert_eq!(id, "ses-c");
    assert_eq!(u.text, "please run the tests");
    assert_eq!(u.key, "9A1C3E52-7B10-5D4E-8F00-112233445566", "the key the old app sent with, pin included");
    assert_eq!(u.pin, Some(crate::holders::Pin { pid: 4242, started_at: Some(1_764_300_000) }));
    assert_eq!(u.busy, Busy::parse("queue"));
    assert!(u.maybe_delivered && u.outcome_unknown && !u.unanswered);
    assert!(u.offers_new_send());
    assert_eq!(u.attachments.iter().map(|a| (a.id.as_str(), a.name.as_str())).collect::<Vec<_>>(), [("up-9", "shot.png")]);
    assert_eq!(u.turn.as_ref().map(|t| t.service_tier.as_str()), Some(FAST));
    assert_eq!(u.order, 1_764_307_200_500);
    assert!(u.note().contains("outcome is unknown"), "{}", u.note());
    let back = crate::composer::Unsent::from_json(id, &u.to_json()).unwrap();
    assert_eq!(&back, u);
}

#[test]
fn a_refused_send_comes_back_as_its_own_message_that_was_not_sent() {
    let got = convert(&native(), |_, _| None);
    let (_, refused) = got.unsent.iter().find(|(id, _)| id == "ses-a").unwrap();
    assert_eq!(refused.text, "refused text");
    assert!(!refused.maybe_delivered && !refused.outcome_unknown);
    assert_eq!(refused.note(), "Not sent: This session is read-only.");
    assert_eq!(refused.key, "0B6E1F7A-1111-4000-8000-000000000004");
    let (_, answer) = got.unsent.iter().find(|(id, _)| id == "ses-e").unwrap();
    assert!(answer.maybe_delivered && answer.outcome_unknown, "an answer the old app sent may have arrived");
}

#[test]
fn a_refused_send_the_daemon_kept_as_an_ask_is_left_to_that_ask() {
    let kept = json!({"id": "0B6E1F7A-1111-4000-8000-000000000041", "sessionID": "s", "message": "kept", "idempotencyKey": "k", "uploaded": [], "hadAttachments": false, "failure": "The terminal closed.", "askID": "ask-9"});
    let saved = json!({"drafts": {}, "stashes": {}, "attachmentNames": {}, "sends": [], "refused": [kept], "refusals": {"t": {"reason": "r", "message": "kept too", "askID": "ask-10"}}});
    assert!(well_formed(&saved));
    let got = convert(&saved, |_, _| None);
    assert!(got.unsent.is_empty() && got.drafts.is_empty());
}

#[test]
fn two_refused_sends_in_one_session_stay_separate() {
    let send = |n: u8, text: &str| json!({"id": format!("0B6E1F7A-1111-4000-8000-00000000001{n}"), "sessionID": "s", "message": text, "idempotencyKey": format!("k{n}"), "uploaded": [], "hadAttachments": false, "failure": "Refused."});
    let saved = json!({"drafts": {"s": "a draft"}, "stashes": {}, "attachmentNames": {}, "sends": [], "refused": [send(1, "first"), send(2, "second")]});
    assert!(well_formed(&saved));
    let got = convert(&saved, |_, _| None);
    assert_eq!(text(&got.drafts, "s"), Some("a draft"));
    assert_eq!(got.unsent.iter().map(|(_, u)| u.text.as_str()).collect::<Vec<_>>(), ["first", "second"]);
}

#[test]
fn an_unconfirmed_send_is_the_latest_beside_a_refused_one() {
    let unconfirmed = json!({"id": "0B6E1F7A-1111-4000-8000-000000000051", "sessionID": "s", "message": "older", "idempotencyKey": "k1", "uploaded": [], "hadAttachments": false, "sentAt": 786_000_000.0});
    let refused = json!({"id": "0B6E1F7A-1111-4000-8000-000000000052", "sessionID": "s", "message": "newer", "idempotencyKey": "k2", "uploaded": [], "hadAttachments": false, "sentAt": 786_000_500.0, "failure": "Refused."});
    let saved = json!({"drafts": {}, "stashes": {}, "attachmentNames": {}, "sends": [unconfirmed], "refused": [refused]});
    let mut all = crate::composer::Unconfirmed::default();
    for (id, u) in convert(&saved, |_, _| None).unsent {
        all.add(&id, u);
    }
    assert_eq!(all.latest("s").map(|u| u.text.as_str()), Some("older"), "the message shown is the one Send as new acts on");
}

#[test]
fn run_copies_spooled_bytes_and_leaves_the_native_files_as_they_were() {
    let dir = scratch("run");
    let (native_dir, copies) = (dir.join("native"), dir.join("copies"));
    std::fs::create_dir_all(native_dir.join(SPOOL)).unwrap();
    let raw = serde_json::to_vec(&native()).unwrap();
    std::fs::write(native_dir.join(FILE), &raw).unwrap();
    for (id, bytes) in [(KEPT, b"a,b\n1,2\n".as_slice()), (SEND_SPOOL, b"notes"), (STASH_SPOOL, b"# later")] {
        std::fs::write(native_dir.join(SPOOL).join(id), bytes).unwrap();
    }
    let Outcome::Done(got) = run(&native_dir, &copies) else { panic!("expected an import") };
    assert_eq!(got.files.len(), 3);
    assert_eq!(std::fs::read(copies.join(KEPT).join("report.csv")).unwrap(), b"a,b\n1,2\n");
    assert_eq!(std::fs::read(copies.join(STASH_SPOOL).join("later.md")).unwrap(), b"# later");
    assert!(got.files.iter().all(|f| f.path.starts_with(&copies) && f.path.is_file()));
    assert_eq!(std::fs::read(native_dir.join(FILE)).unwrap(), raw);
    assert!(native_dir.join(SPOOL).join(KEPT).is_file());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_missing_file_imports_nothing_and_a_corrupt_one_says_so() {
    let dir = scratch("missing");
    assert_eq!(run(&dir, &dir.join("copies")), Outcome::Done(Imported::default()));
    std::fs::write(dir.join(FILE), b"{\"drafts\": {\"ses-a\": \"cut off").unwrap();
    let Outcome::Done(got) = run(&dir, &dir.join("copies")) else { panic!("a corrupt file still finishes the import") };
    assert_eq!(got.note.as_deref(), Some(UNREADABLE));
    assert!(got.drafts.is_empty() && got.files.is_empty());
    std::fs::write(dir.join(FILE), b"[]").unwrap();
    let Outcome::Done(got) = run(&dir, &dir.join("copies")) else { panic!() };
    assert_eq!(got.note.as_deref(), Some(UNREADABLE));
    assert!(!dir.join("copies").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn valid_json_in_the_wrong_shape_is_unreadable() {
    assert!(well_formed(&native()));
    for broken in [
        json!({"drafts": [], "stashes": {}, "sends": [], "attachmentNames": {}}),
        json!({"drafts": {"a": 1}, "stashes": {}, "sends": [], "attachmentNames": {}}),
        json!({"drafts": {}, "stashes": {}, "attachmentNames": {}}),
        json!({"drafts": {}, "stashes": {}, "sends": [{"sessionID": "a", "message": "m"}], "attachmentNames": {}}),
        json!({"drafts": {}, "stashes": {}, "sends": [], "attachmentNames": {}, "spooledDrafts": {"a": {"id": "x"}}}),
        json!({"drafts": {}, "stashes": {}, "sends": [], "attachmentNames": {}, "uploadedAttachments": {"a": [{"id": "up-1", "name": "n", "mediaType": "text/plain", "bytes": "bad"}]}}),
        json!({"drafts": {}, "stashes": {}, "attachmentNames": {}, "sends": [{"id": "x", "sessionID": "a", "message": "m", "idempotencyKey": "k", "hadAttachments": false}]}),
        json!({"drafts": {}, "stashes": {}, "attachmentNames": {}, "sends": [{"id": "0B6E1F7A-1111-4000-8000-000000000063", "sessionID": "a", "message": "m", "idempotencyKey": "k", "hadAttachments": false, "wire": {"body": "not base64!", "key": "k"}}]}),
        json!({"drafts": {}, "stashes": {}, "attachmentNames": {}, "sends": [{"id": "0B6E1F7A-1111-4000-8000-000000000061", "sessionID": "a", "message": "m", "idempotencyKey": "k", "hadAttachments": true, "attachments": [{"id": "y", "name": "n", "mediaType": "text/plain"}]}]}),
        json!({"drafts": {}, "stashes": {}, "attachmentNames": {}, "sends": [{"id": "0B6E1F7A-1111-4000-8000-000000000062", "sessionID": "a", "message": "m", "idempotencyKey": "k", "hadAttachments": false, "turnOptions": {"serviceTier": 42}}]}),
    ] {
        assert!(!well_formed(&broken), "{broken}");
        let dir = scratch("shape");
        std::fs::write(dir.join(FILE), broken.to_string()).unwrap();
        let Outcome::Done(got) = run(&dir, &dir.join("copies")) else { panic!() };
        assert_eq!(got.note.as_deref(), Some(UNREADABLE));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[test]
fn a_copy_that_fails_waits_for_the_next_launch_and_then_succeeds() {
    let dir = scratch("copyfail");
    std::fs::create_dir_all(dir.join(SPOOL)).unwrap();
    std::fs::write(dir.join(FILE), serde_json::to_vec(&native()).unwrap()).unwrap();
    std::fs::write(dir.join(SPOOL).join(KEPT), b"bytes").unwrap();
    let blocked = dir.join("copies");
    std::fs::write(&blocked, b"a file where the folder should be").unwrap();
    assert!(matches!(run(&dir, &blocked), Outcome::Later(_)));
    std::fs::remove_file(&blocked).unwrap();
    let Outcome::Done(got) = run(&dir, &blocked) else { panic!("the next launch imports") };
    assert_eq!(std::fs::read(blocked.join(KEPT).join("report.csv")).unwrap(), b"bytes");
    assert_eq!(got.files.len(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_unreadable_file_waits_for_the_next_launch() {
    let dir = scratch("unreadable");
    std::fs::create_dir_all(dir.join(FILE)).unwrap();
    assert!(matches!(run(&dir, &dir.join("copies")), Outcome::Later(_)));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_spool_id_never_reaches_outside_the_spool_folder() {
    let saved = json!({"spooledDrafts": {"ses-a": [{"id": "../../etc", "name": "x"}]}});
    let got = convert(&saved, |_, _| None);
    assert_eq!(got.attachments["ses-a"][0]["lost"]["name"], "x");
    let dir = scratch("escape");
    assert_eq!(copy(&dir, &dir.join("copies"), "../../etc", "x").unwrap(), None);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn merging_keeps_what_rune_already_had() {
    assert_eq!(merged("", "native"), "native");
    assert_eq!(merged("rune", ""), "rune");
    assert_eq!(merged("rune", "rune"), "rune");
    assert_eq!(merged("review the tests", "tests"), "review the tests\n\ntests");
    assert_eq!(merged("rune", "native"), "rune\n\nnative");
}

#[test]
fn a_send_whose_attachments_were_never_kept_says_they_are_missing() {
    let saved = json!({"drafts": {}, "stashes": {}, "attachmentNames": {}, "sends": [{"id": "0B6E1F7A-1111-4000-8000-000000000009", "sessionID": "ses-f", "message": "see attached", "idempotencyKey": "k", "hadAttachments": true}]});
    assert!(well_formed(&saved));
    let got = convert(&saved, |_, _| None);
    assert!(got.unsent.is_empty());
    assert_eq!(text(&got.drafts, "ses-f"), Some("see attached"));
    assert_eq!(got.attachments["ses-f"][0]["lost"]["name"], UNKEPT);
}

#[test]
fn pending_files_round_trip() {
    let files = vec![File { session: "ses-a".into(), stashed: true, path: "/x/y.txt".into() }];
    assert_eq!(File::list_from_json(&File::list_json(&files)), files);
    assert!(File::list_from_json(&json!([{"session": "", "path": "/x"}, {"session": "s"}])).is_empty());
}
