use super::*;
use crate::over::NeedKind;
use agenthail_ui::nav::Route;

fn asked(id: &str, kind: &str, question: &str, secret: bool) -> serde_json::Value {
    let options = if secret { json!([]) } else { json!([{"id": "o0", "label": "Blue"}, {"id": "o1", "label": "Green"}]) };
    json!({"id": id, "kind": kind, "title": question, "questions": [{"question": question, "options": options, "secret": secret}]})
}

fn listing(requests: serde_json::Value) -> serde_json::Value {
    json!({"group": "waiting", "key": "request:lead", "sessionId": "lead", "projectId": "p1", "kind": "request", "reason": "Which colour?", "since": "2026-11-27T08:57:00Z", "answerable": true, "requests": requests})
}

fn list(rt: &mut Runtime<App>, decisions: Vec<serde_json::Value>) {
    let decisions: Vec<feed::decisions::Decision> = decisions.into_iter().map(|d| serde_json::from_value(d).unwrap()).collect();
    rt.update(move |s, _| {
        s.ov.inbox.inbox.as_mut().unwrap().decisions = decisions;
        decided(s);
        crate::over::inbox::decided_moved(s);
    });
    settle(rt);
}

fn go(rt: &mut Runtime<App>, to: Route) {
    rt.update(move |s, _| crate::over::nav::go(s, to));
    settle(rt);
}

fn read_chat(rt: &mut Runtime<App>, session: &str, requests: &[serde_json::Value]) {
    let requests = requests.iter().map(|r| serde_json::from_value(r.clone()).unwrap()).collect();
    send(rt, Bg::Requests(session.into(), requests, std::time::Instant::now()));
    settle(rt);
}

fn colour() -> Vec<(NeedKind, String)> {
    vec![(NeedKind::Question, "Which colour?".to_string())]
}

fn there_and_back(kind: &str, secret: bool) {
    let dir = Dir::new(&format!("question-stays-{kind}-{secret}"));
    let answered = Arc::new(AtomicBool::new(false));
    let question = asked("q-1", kind, "Which colour?", secret);
    let mut rt = counting_with(&dir, Some(answered.clone()), question.clone());
    go(&mut rt, Route::home());
    list(&mut rt, vec![listing(json!([question]))]);
    let field = |rt: &Runtime<App>| shown(rt, "reveal-q-1|0");
    for at in [Route::home(), Route::project("p1")] {
        go(&mut rt, at.clone());
        assert_eq!(lead_needs(&rt.state), colour(), "{kind}: listed before its chat is opened");
        assert!(says(&rt, "Which colour?"), "{kind}: on {at:?} before");
        assert_eq!(field(&rt), secret, "{kind}: hidden field on {at:?} before");
        rt.update(|s, _| {
            s.requests.clear();
            s.requests_at.clear();
        });
        go(&mut rt, Route::session("lead"));
        until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| !r.is_empty()));
        settle(&mut rt);
        go(&mut rt, at.clone());
        assert!(crate::over::request_led(&rt.state, "lead"), "the chat's read is the newer one");
        assert_eq!(lead_needs(&rt.state), colour(), "{kind}: still unanswered, so still listed");
        assert_eq!(crate::over::needs_count(&rt.state), Some(1));
        assert!(says(&rt, "Which colour?"), "{kind}: on {at:?} after");
        assert_eq!(field(&rt), secret, "{kind}: hidden field on {at:?} after");
        if secret {
            rt.update(|_, tx| tx.focus("other-q-1|0", true));
            settle(&mut rt);
            rt.paste("fake-value");
            settle(&mut rt);
            assert!(rt.state.secrets.holds_words(), "typed on {at:?}");
            assert!(!format!("{:?}{:?}", rt.elements(), rt.state.ov.needs).contains("fake-value"), "and shown nowhere");
        }
    }

    answered.store(true, Ordering::SeqCst);
    rt.update(|s, _| crate::fetch_requests(s, "lead"));
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| r.is_empty()));
    settle(&mut rt);
    assert!(lead_needs(&rt.state).is_empty(), "{kind}: answered, so gone, though the older list still has it");
    list(&mut rt, Vec::new());
    read_chat(&mut rt, "lead", &[]);
    assert!(lead_needs(&rt.state).is_empty() && !says(&rt, "Which colour?"), "{kind}: and it stays away");
}

#[test]
fn an_unanswered_question_stays_listed_after_its_chat_is_opened() {
    if !isolated("lead_ask::question_stays::an_unanswered_question_stays_listed_after_its_chat_is_opened") {
        return;
    }
    for kind in ["question", "ask", "input", "dialog"] {
        there_and_back(kind, false);
    }
}

#[test]
fn a_secret_question_keeps_its_hidden_field_after_its_chat_is_opened() {
    if !isolated("lead_ask::question_stays::a_secret_question_keeps_its_hidden_field_after_its_chat_is_opened") {
        return;
    }
    there_and_back("question", true);
}

#[test]
fn a_question_beside_a_permission_shows_once_the_permission_has_gone() {
    if !isolated("lead_ask::question_stays::a_question_beside_a_permission_shows_once_the_permission_has_gone") {
        return;
    }
    let dir = Dir::new("question-beside-permission");
    let mut rt = counting(&dir, None);
    let question = asked("q-1", "question", "Which colour?", false);
    let mut both = listing(json!([question, permission()]));
    both["reason"] = json!("Run git push");
    list(&mut rt, vec![both]);
    let approval = vec![(NeedKind::Approval, "Run git push".to_string())];
    assert_eq!(lead_needs(&rt.state), approval);
    read_chat(&mut rt, "lead", &[question.clone(), permission()]);
    assert_eq!(lead_needs(&rt.state), approval, "both are open, so the approval stays its one row");
    read_chat(&mut rt, "lead", std::slice::from_ref(&question));
    assert_eq!(lead_needs(&rt.state), colour(), "an open question doesn't keep an approval that has gone");
    read_chat(&mut rt, "lead", &[permission()]);
    assert_eq!(lead_needs(&rt.state), approval, "the approval is still open, the question isn't");
    read_chat(&mut rt, "lead", &[]);
    assert!(lead_needs(&rt.state).is_empty());

    list(&mut rt, vec![listing(json!([question]))]);
    read_chat(&mut rt, "lead", &[question.clone(), permission()]);
    assert_eq!(lead_needs(&rt.state), colour(), "a permission the computer hasn't listed changes nothing");
    read_chat(&mut rt, "lead", &[permission()]);
    assert!(lead_needs(&rt.state).is_empty(), "and doesn't stand in for the answered question");
}

#[test]
fn one_of_two_questions_answered_leaves_the_other() {
    if !isolated("lead_ask::question_stays::one_of_two_questions_answered_leaves_the_other") {
        return;
    }
    let dir = Dir::new("question-one-of-two");
    let mut rt = counting(&dir, None);
    let (first, second) = (asked("q-1", "question", "Which colour?", false), asked("q-2", "question", "Which size?", false));
    list(&mut rt, vec![listing(json!([first, second]))]);
    read_chat(&mut rt, "lead", &[first, second.clone()]);
    assert_eq!(rt.state.ov.needs.iter().map(crate::over::Need::wanted).collect::<Vec<_>>(), ["Answer 2 questions"]);
    read_chat(&mut rt, "lead", &[second]);
    assert_eq!(lead_needs(&rt.state), [(NeedKind::Question, "Which size?".to_string())]);
}

#[test]
fn a_listed_question_beside_an_ask_stays_as_listed() {
    if !isolated("lead_ask::question_stays::a_listed_question_beside_an_ask_stays_as_listed") {
        return;
    }
    let dir = Dir::new("question-beside-ask");
    let mut rt = counting(&dir, None);
    let question = asked("q-1", "question", "Which colour?", false);
    let shown = |rt: &Runtime<App>| rt.state.ov.needs.iter().map(|n| (n.title.clone(), n.wanted())).collect::<Vec<_>>();
    list(&mut rt, vec![listing(json!([question, ask()]))]);
    let listed = shown(&rt);
    assert_eq!(listed, [("Which colour?".to_string(), "Answer 2 questions".to_string())]);
    read_chat(&mut rt, "lead", &[question.clone(), ask()]);
    assert_eq!(shown(&rt), listed, "nothing was answered, so the row doesn't change");
    read_chat(&mut rt, "lead", &[ask()]);
    assert_eq!(lead_needs(&rt.state), [(NeedKind::Question, "Rubio first?".to_string())], "the question was answered, the ask wasn't");

    list(&mut rt, vec![listing(json!([question]))]);
    read_chat(&mut rt, "lead", &[question, ask()]);
    assert_eq!(shown(&rt), [("Which colour?".to_string(), "Answer 2 questions".to_string())], "an ask the list hasn't caught up with counts too");
    for from in [Route::home(), Route::project("p1")] {
        go(&mut rt, from);
        rt.update(|s, tx| crate::over::open_need(s, &crate::over::Target::Session("lead".into()), tx));
        settle(&mut rt);
        assert_eq!(rt.state.route(), Some(&Route::session("lead")));
        let card = crate::session(&rt.state, "lead").and_then(|x| crate::ui::waiting::open_request(&rt.state, x)).map(|r| r.id.clone());
        assert_eq!(card.as_deref(), Some("q-1"), "the row opens the question it names");
    }
}

#[test]
fn a_workers_question_its_lead_holds_stays_off_needs_you() {
    if !isolated("lead_ask::question_stays::a_workers_question_its_lead_holds_stays_off_needs_you") {
        return;
    }
    for kind in ["question", "approval"] {
        let dir = Dir::new(&format!("lead-holds-{kind}"));
        let waiting = json!({"startedBy": "lead", "attention": {"kind": "request", "reason": "Which colour?"}, "waitingOn": {"kind": kind, "id": "q-1"}});
        let mut rt = counting_beside(&dir, None, serde_json::Value::Null, waiting);
        rt.update(|s, _| {
            let held = feed::decisions::LeadHandled { session_id: "w".into(), held_by: "lead".into(), reason: "Which colour?".into(), ..Default::default() };
            s.ov.inbox.inbox.as_mut().unwrap().lead_handling = vec![held];
            decided(s);
            crate::over::inbox::decided_moved(s);
        });
        settle(&mut rt);
        assert!(rt.state.ov.needs.is_empty(), "{kind}: the computer left it to the lead");
        read_chat(&mut rt, "w", &[asked("q-1", kind, "Which colour?", false)]);
        assert!(crate::over::request_led(&rt.state, "w"));
        assert!(rt.state.ov.needs.is_empty(), "{kind}: opening the worker's chat doesn't list it: {:?}", rt.state.ov.needs);
    }
}
