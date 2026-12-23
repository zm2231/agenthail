use std::sync::atomic::Ordering;

use super::state::{begin, goto, read, times, written};
use super::*;

const MESSAGES: usize = 4;

fn computer(path: &str) -> Option<serde_json::Value> {
    let queued = |id: i64, to: &str, status: &str, ask: &str| json!({"id": id, "sessionId": format!("s{id}"), "target": to, "message": format!("message {id}"), "status": status, "queuedAt": "2026-01-02T03:04:05Z", "author": "person", "askId": ask, "heldBy": if status == "pending" { "busy" } else { "" }, "evidence": if status == "dead" { "failed" } else { "" }, "lastError": if status == "dead" { "target is active and queuing is disabled" } else { "" }});
    let mut reply = reply(path);
    match path {
        "/api/v1/snapshot" => {
            reply["queue"] = json!([queued(1, "@first", "pending", ""), queued(2, "@asked", "pending", "q1"), queued(3, "@stuck", "dead", "")]);
            reply["relays"][1]["state"] = json!("failed");
            reply["relays"][1]["lastError"] = json!("destination is read-only: run agenthail launch codex");
            Some(reply)
        }
        "/api/v1/history" => Some(json!({"items": (1..=7).map(|i| json!({"id": i, "createdAt": "2026-01-02T03:04:05Z", "kind": "delivered", "sessionId": "s1", "target": format!("@to{i}"), "source": "agenthail-person", "message": "hello", "evidence": if i == 1 { "unknown" } else { "delivered" }})).collect::<Vec<_>>()})),
        _ => None,
    }
}

fn messages(size: (f32, f32)) -> Runtime<Prefs> {
    answer_with(computer);
    VIEW_ONLY.store(true, Ordering::Relaxed);
    let mut rt = begin(size);
    read(&mut rt);
    goto(&mut rt, MESSAGES);
    rt
}

fn reach(rt: &mut Runtime<Prefs>, key: &'static str) {
    rt.update(move |_, tx| tx.scroll_into_view(key));
    settle(rt);
    press(rt, key);
}

fn top(rt: &Runtime<Prefs>, words: &str) -> f32 {
    rt.elements().iter().find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(words))).unwrap_or_else(|| panic!("{words} is on screen")).rect[1]
}

fn enter(rt: &mut Runtime<Prefs>) {
    rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods::default() });
    settle(rt);
}

#[test]
fn messages_put_what_needs_the_person_first_and_keep_every_action() {
    if !isolated("settings_touch::messages::messages_put_what_needs_the_person_first_and_keep_every_action") {
        return;
    }
    let mut rt = messages((PHONE.0, 4000.0));
    assert!(top(&rt, "@stuck") < top(&rt, "@asked") && top(&rt, "@asked") < top(&rt, "@first"));
    assert_eq!((times(&rt, "Needs a decision"), times(&rt, "Waiting to go out")), (1, 1));
    assert!(!rt.elements().iter().any(|e| !e.exiting && e.text.as_deref() == Some("Waiting")), "a waiting row says its state once");
    assert_eq!(times(&rt, "The chat was working, and messages to it aren't set to wait."), 1, "the whole reason shows");
    for key in ["settings-queue-take-1", "settings-queue-cancel-1", "settings-queue-take-2", "settings-queue-cancel-2", "settings-queue-open-2", "settings-queue-chat-3"] {
        assert!(shown(&rt, key), "{key}");
    }
    assert_eq!((times(&rt, "To @to5"), times(&rt, "To @to6"), times(&rt, "Never confirmed")), (1, 0, 1));
    press(&mut rt, "settings-recent-all");
    assert_eq!(times(&rt, "To @to7"), 1);
    assert_eq!(times(&rt, "The chat it hands off to is read-only"), 1, "a rule's own problem is on its row");
}

#[test]
fn deleting_a_handoff_or_a_channel_asks_first() {
    if !isolated("settings_touch::messages::deleting_a_handoff_or_a_channel_asks_first") {
        return;
    }
    let mut rt = messages((PHONE.0, 4000.0));
    for (open, words) in [("settings-relay-more-1", "Delete this handoff?"), ("settings-channel-more", "Delete #launch?")] {
        if open == "settings-channel-more" {
            press(&mut rt, "settings-channel-launch");
        }
        press(&mut rt, open);
        press(&mut rt, "settings-messages-delete");
        assert!(says(&rt, words) && written().is_empty());
        press(&mut rt, "settings-delete-cancel");
        assert!(!says(&rt, words) && written().is_empty());
        press(&mut rt, open);
        press(&mut rt, "settings-messages-delete");
        press(&mut rt, "settings-delete-confirm");
        until(&mut rt, "the deletion", |_| written().len() == 1);
        until(&mut rt, "the answers", |rt| crate::settings::quiet(&rt.state));
        WRITTEN.lock().unwrap().clear();
    }
}

fn launch(path: &str, chats: &[&str]) -> Option<serde_json::Value> {
    let mut reply = reply(path);
    (path == "/api/v1/snapshot").then(|| {
        reply["channels"] = json!([{"name": "launch", "members": chats, "memberDetails": chats.iter().map(|id| json!({"id": id, "display": format!("@{id}")})).collect::<Vec<_>>()}]);
        reply
    })
}

#[test]
fn a_channel_replaced_by_another_of_the_same_name_is_not_deleted() {
    if !isolated("settings_touch::messages::a_channel_replaced_by_another_of_the_same_name_is_not_deleted") {
        return;
    }
    for asked in [false, true] {
        let mut rt = messages((PHONE.0, 4000.0));
        answer_with(|path| launch(path, &["s1", "s2"]));
        read(&mut rt);
        press(&mut rt, "settings-channel-launch");
        press(&mut rt, "settings-channel-more");
        if asked {
            press(&mut rt, "settings-messages-delete");
        }
        answer_with(|path| launch(path, &["s2", "s1"]));
        read(&mut rt);
        assert_eq!((shown(&rt, "settings-messages-delete"), says(&rt, "Delete #launch?")), (!asked, asked), "the same channel read again changes nothing");
        answer_with(|path| launch(path, &[]));
        read(&mut rt);
        assert!(!shown(&rt, "settings-messages-delete") && !shown(&rt, "settings-delete-confirm"), "asked: {asked}");
        assert!(written().is_empty());
        press(&mut rt, "settings-channel-more");
        press(&mut rt, "settings-messages-delete");
        assert!(says(&rt, "Delete #launch?"), "the new one can still be deleted");
    }
}

#[test]
fn a_half_filled_form_survives_back_folding_and_a_computer_that_goes_away() {
    if !isolated("settings_touch::messages::a_half_filled_form_survives_back_folding_and_a_computer_that_goes_away") {
        return;
    }
    let mut rt = messages(PHONE);
    reach(&mut rt, "settings-channel-new");
    press(&mut rt, "settings-channel-name");
    rt.ime(rune::Ime::Commit("plans".into()));
    settle(&mut rt);
    let kept = |rt: &Runtime<Prefs>, when: &str| {
        assert!(shown(rt, "settings-channel-name"), "the form is open {when}");
        assert_eq!(rt.state.handoffs.channel_name.text, "plans", "{when}");
    };
    enter(&mut rt);
    kept(&rt, "after Return");
    assert!(written().is_empty(), "Return sends nothing");
    for size in [COVER, UPRIGHT, SIDEWAYS, PHONE] {
        rt.set_viewport(size, 1.0);
        settle(&mut rt);
        kept(&rt, "after a fold or a turn");
    }
    TROUBLE.store(GONE, Ordering::Relaxed);
    read(&mut rt);
    kept(&rt, "while the computer is away");
    assert!(rt.elements().iter().any(|e| !e.exiting && e.path.contains("settings-form/") && e.text.as_deref().is_some_and(|t| t.contains("Can't reach studio."))));
    press(&mut rt, "settings-channel-create");
    assert!(written().is_empty());
    TROUBLE.store(0, Ordering::Relaxed);
    rt.update(|s, _| crate::settings::retry_now(s));
    until(&mut rt, "the computer again", |rt| !says(rt, "Can't reach studio.") && crate::settings::quiet(&rt.state));
    kept(&rt, "when it comes back");
    let was = rt.scroll_offset_f64("settings-scroll").unwrap().1;
    assert!(was > 100.0);
    press(&mut rt, "settings-form-back");
    assert!(!shown(&rt, "settings-channel-name") && shown(&rt, "settings-front") && rt.state.tab == MESSAGES);
    assert!((rt.scroll_offset_f64("settings-scroll").unwrap().1 - was).abs() < 1.0, "Messages is where it was");
    reach(&mut rt, "settings-channel-new");
    kept(&rt, "after going back");
    let mut clock = 0.0;
    let mut touch = |rt: &mut Runtime<Prefs>, phase, x: f32, dt: f64| {
        clock += dt;
        rt.touch(7, phase, x, 500.0, clock);
        rt.frame(DT);
    };
    touch(&mut rt, rune::TouchPhase::Started, 4.0, 1.0);
    for i in 1..=10 {
        touch(&mut rt, rune::TouchPhase::Moved, 4.0 + 30.0 * i as f32, 0.03);
    }
    touch(&mut rt, rune::TouchPhase::Ended, 304.0, 0.01);
    std::thread::sleep(std::time::Duration::from_millis(350));
    settle(&mut rt);
    assert!(!shown(&rt, "settings-channel-name") && shown(&rt, "settings-front"), "a swipe goes where Back goes");
    assert_eq!(rt.state.handoffs.channel_name.text, "plans");
}

#[test]
fn a_form_and_its_button_stay_above_the_keyboard() {
    if !isolated("settings_touch::messages::a_form_and_its_button_stay_above_the_keyboard") {
        return;
    }
    let mut rt = messages(PHONE);
    let mut hidden = Vec::new();
    for scale in [1.0, 1.6] {
        crate::look::hold_text_scale(Some(scale));
        for (size, keyboard) in [(PHONE, 335.0), (COVER, 300.0), (UPRIGHT, 335.0), (SIDEWAYS, 335.0)] {
            for (open, field, button) in [("settings-relay-new", "settings-relay-to", "settings-relay-add"), ("settings-channel-new", "settings-channel-name", "settings-channel-create"), ("settings-channel-launch", "settings-channel-member", "settings-channel-add")] {
                rt.set_keyboard_inset(0.0);
                rt.set_viewport(size, 1.0);
                goto(&mut rt, MESSAGES);
                reach(&mut rt, open);
                reach(&mut rt, field);
                rt.set_keyboard_inset(keyboard);
                settle(&mut rt);
                for key in [field, button] {
                    let r = rt.presented(key).unwrap_or_else(|| panic!("{key}")).0;
                    let foot = rt.presented("settings-form-foot").expect("the form's own row").0;
                    let edge = if key == field || key == "settings-channel-add" { foot[1] } else { size.1 - keyboard };
                    if r[1] + r[3] > edge + 0.5 {
                        hidden.push(format!("{key} at {scale} on {}: ends at {}, room to {edge}", size.0, r[1] + r[3]));
                    }
                }
            }
        }
    }
    assert!(hidden.is_empty(), "{}", hidden.join("\n"));
}
