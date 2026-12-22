use super::*;

fn shown(rt: &Runtime<App>, key: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some(key))
}

fn texts(rt: &Runtime<App>) -> Vec<String> {
    rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).collect()
}

fn card_after(reply: &str) -> Runtime<App> {
    let dir = Dir::new("end-turn-wait");
    let waiting = session("a", 0, json!({"turnState": {"state": "waiting_person", "source": "facts"}, "endTurn": {"headline": "Findings ready", "waitingOn": "pick a fix"}}));
    let mut rt = runtime(app(vec![waiting], &dir), (1440.0, 900.0));
    let items: Vec<feed::Item> = serde_json::from_value(json!([
        {"id": "u1", "kind": "message", "role": "user", "text": "What did you find?"},
        {"id": "a1", "kind": "message", "role": "assistant", "text": reply},
        {"id": "d1", "kind": "done", "text": ""},
    ]))
    .unwrap();
    rt.update(|s, _| {
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("a"));
        if let Some(pane) = s.panes.get_mut("a") {
            pane.transcript.prepend(items);
            let mut counter = 0;
            pane.rebuild(&mut counter);
        }
    });
    rt.frame(DT);
    rt.settle_all();
    rt.frame(DT);
    let (x, y) = rt.find("question-line").expect("the chat shows the waiting line");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.settle_all();
    rt.frame(DT);
    rt
}

#[test]
fn a_numbered_list_in_the_reply_is_not_offered_as_answers() {
    if !isolated("end_turn_wait::a_numbered_list_in_the_reply_is_not_offered_as_answers") {
        return;
    }
    let findings = "Three things turned up:\n\n1. The catch site swallows the timeout.\n2. The retry loop never backs off.\n3. The log line drops the request id.\n\nShould I fix the catch site now, or file all three for later?";
    let choices = "Which should the CLI show for notes without a title?\n\n1. **Filename — recommended**, e.g. `shopping.md`.\n2. `(untitled)`, marking the missing title.\n\nI'll wait for your choice.";
    for reply in [findings, choices] {
        let rt = card_after(reply);
        assert!(shown(&rt, "waiting-card"), "an end-turn wait shows the card: {:?}", texts(&rt));
        assert!(!shown(&rt, "choice-0"), "no options come from the reply text: {:?}", texts(&rt));
        assert!(texts(&rt).iter().any(|t| t == "Reply"), "the card offers a plain reply: {:?}", texts(&rt));
        assert!(shown(&rt, "waiting-reply"));
    }
}
