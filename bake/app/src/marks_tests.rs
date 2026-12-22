use feed::catalog::{Attention, Display, Session};

use super::Mark;

fn shown(kind: &str, label: &str) -> Session {
    Session { id: "s".into(), display: Display { kind: kind.into(), label: label.into(), detail: String::new() }, ..Session::default() }
}

#[test]
fn a_row_shows_whose_move_it_is() {
    let asked = Session { attention: Some(Attention { kind: "question".into(), reason: String::new() }), ..shown("idle", "Idle") };
    assert_eq!(Mark::of(&asked, false), Some(Mark::YourMove), "a question for the person is their move");
    assert_eq!(Mark::of(&shown("waiting", "Waiting on you"), false), Some(Mark::YourMove));
    assert_eq!(Mark::of(&shown("idle", "Waiting on @collab"), false), Some(Mark::OnAgent), "waiting on another agent is not the person's move");
    assert_eq!(Mark::of(&shown("working", "Working"), false), Some(Mark::Working));
    assert_eq!(Mark::of(&shown("idle", "Idle"), true), Some(Mark::Working), "a live turn counts as working");
    assert_eq!(Mark::of(&shown("queued", "Queued"), false), Some(Mark::Queued));
    for kind in ["stopped", "limited", "unavailable"] {
        assert_eq!(Mark::of(&shown(kind, "x"), false), Some(Mark::Failed), "{kind}");
    }
    let offline: Session = serde_json::from_value(serde_json::json!({"id": "s", "surface": "claude", "status": "offline", "display": {"kind": "offline", "label": "Offline"}})).unwrap();
    assert_eq!((Mark::of(&offline, false), offline.display.label.as_str()), (None, "Idle"), "a message resumes it, so it reads as any idle chat");
    assert_eq!(Mark::of(&shown("idle", "Done 4m ago"), false), None, "idle and done rows carry no mark");
    let archived = Session { archived: true, ..shown("waiting", "Waiting on you") };
    assert_eq!(Mark::of(&archived, false), None, "archived rows carry no mark");
}

#[test]
fn a_question_outranks_a_stopped_turn() {
    let asked = Session { attention: Some(Attention { kind: "approval".into(), reason: String::new() }), ..shown("stopped", "Stopped") };
    assert_eq!(Mark::of(&asked, true), Some(Mark::YourMove));
}
