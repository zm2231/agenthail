use super::*;

fn texts(rt: &Runtime<App>) -> Vec<String> {
    rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).collect()
}

#[test]
fn a_prompt_nobody_can_reach_shows_its_card_with_no_other_sign_of_waiting() {
    if !isolated("unreached::a_prompt_nobody_can_reach_shows_its_card_with_no_other_sign_of_waiting") {
        return;
    }
    let dir = Dir::new("unreached");
    let waiting = |kind: &str, lifecycle: serde_json::Value| json!({"runtimeKind": "claude-bg", "status": "busy", "waitingOn": {"kind": kind, "id": "w1", "answerable": false}, "capabilities": {"lifecycle": lifecycle}});
    let stuck = session("stuck", 0, waiting("approval", json!({"stop": true, "resume": true})));
    let dialog = session("dialog", 1, waiting("dialog", json!({})));
    let mut rt = runtime(app(vec![stuck, dialog], &dir), (1440.0, 900.0));
    for (id, heading, restart) in [("stuck", "stuck is waiting on a prompt Agenthail can't reach", true), ("dialog", "dialog has a dialog open in its terminal", false)] {
        rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session(id)));
        rt.frame(DT);
        rt.settle_all();
        rt.frame(DT);
        assert!(texts(&rt).iter().any(|t| t == heading), "{id}: {:?}", texts(&rt));
        assert_eq!(rt.find("waiting-restart").is_some(), restart, "{id}");
    }
}
