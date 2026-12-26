use super::*;

const FAKE: &str = "fake-value\n  second line";

fn secret_ask(secret: serde_json::Value) -> serde_json::Value {
    json!({"id": "ask-s", "kind": "question", "tool": "request_user_input", "title": "Deploy", "questions": [
        {"question": "What is the token?", "options": [], "secret": secret},
        {"question": "Which region?", "options": [{"id": "east", "label": "East"}, {"id": "west", "label": "West"}], "secret": false},
    ]})
}

fn asked_for_a_secret(dir: &Dir, secret: serde_json::Value, answered: Arc<AtomicBool>, actions: &Actions) -> Runtime<App> {
    asked_as(dir, secret_ask(secret), answered, actions)
}

fn asked_as(dir: &Dir, ask: serde_json::Value, answered: Arc<AtomicBool>, actions: &Actions) -> Runtime<App> {
    let mut rt = asked_unfocused(dir, ask, answered, actions);
    rt.update(|_, tx| tx.focus("other-ask-s|0", true));
    settle(&mut rt);
    rt
}

fn asked_unfocused(dir: &Dir, ask: serde_json::Value, answered: Arc<AtomicBool>, actions: &Actions) -> Runtime<App> {
    let lead = session("lead", 0, json!({"attention": {"kind": "question", "reason": "What is the token?"}}));
    let mut raw = recorded(1, vec![session("other", 1, json!({})), lead]);
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "lead", "sessionId": "lead", "surface": "codex"}])).unwrap();
    let mut app = app(Vec::new(), dir);
    app.ov = crate::over::Over::new(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    let mut rt = runtime(app, (1440.0, 900.0));
    let base = daemon_listing(ask, None, answered, actions.clone());
    rt.update(|s, _| {
        s.hosts.connected(feed::catalog::Client::new(&base, "t"));
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("lead"));
    });
    until(&mut rt, |s| s.requests.get("lead").is_some_and(|r| !r.is_empty()));
    settle(&mut rt);
    open_decisions(&mut rt);
    rt
}

fn held(rt: &Runtime<App>) -> Option<String> {
    rt.state.secrets.held("lead|ask-s|0")
}

fn sent_answers(actions: &Actions) -> Vec<serde_json::Value> {
    actions.lock().unwrap().iter().map(|a| a["decision"]["answers"]["What is the token?"].clone()).collect()
}

fn seen(rt: &Runtime<App>, words: &str) -> bool {
    rt.elements().iter().any(|e| format!("{e:?}").contains(words))
}

#[test]
fn a_secret_answer_is_hidden_kept_nowhere_and_sent_whole() {
    if !isolated("lead_ask::secret_answer::a_secret_answer_is_hidden_kept_nowhere_and_sent_whole") {
        return;
    }
    let dir = Dir::new("secret-answer");
    let actions = Actions::default();
    let mut rt = asked_for_a_secret(&dir, json!(true), Arc::new(AtomicBool::new(false)), &actions);
    rt.paste(FAKE);
    settle(&mut rt);
    assert!(rt.state.typed.is_empty() && rt.state.chat().composer.text.is_empty(), "the words go into neither the ordinary answers nor the message box");
    assert!(!seen(&rt, "fake-value"), "nothing on screen, or read out, shows it");
    assert!(!crate::over::layout::encode(&rt.state).contains("fake-value"), "and the saved layout doesn't hold it");
    let eye = |rt: &Runtime<App>| rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("reveal-ask-s|0")).and_then(|e| e.label.map(|l| l.to_string()));
    assert_eq!(eye(&rt).as_deref(), Some("Show answer"));
    press(&mut rt, "reveal-ask-s|0");
    settle(&mut rt);
    assert_eq!(eye(&rt).as_deref(), Some("Hide answer"), "the button shows it and offers to hide it again");
    press(&mut rt, "reveal-ask-s|0");
    settle(&mut rt);
    assert_eq!(eye(&rt).as_deref(), Some("Show answer"));
    press(&mut rt, "pick-east");
    calm(&mut rt);
    scroll_questions(&mut rt, -800.0);
    press(&mut rt, "pick-submit");
    until(&mut rt, |s| s.answering.is_none() && s.requests.get("lead").is_some_and(|r| r.is_empty()));
    settle(&mut rt);
    let sent = actions.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "one answer goes out: {sent:?}");
    assert_eq!((&sent[0]["decision"]["answers"]["What is the token?"], &sent[0]["decision"]["choices"]), (&json!(FAKE), &json!(["east"])), "with every line as it was pasted");
    assert!(!rt.state.secrets.holds_words(), "and the app forgets it once it is sent");
}

#[derive(Clone, Copy, Debug)]
enum Sent {
    Return,
    RevealedReturn,
    Button,
    KeyboardReturn,
}

fn keyboard_return(rt: &mut Runtime<App>) {
    rt.key(rune::KeyEvent { key: rune::Key::Text("\n".into()), mods: rune::Mods::default() });
}

#[test]
fn return_and_the_send_button_send_a_secret_answer_when_it_is_the_only_question() {
    if !isolated("lead_ask::secret_answer::return_and_the_send_button_send_a_secret_answer_when_it_is_the_only_question") {
        return;
    }
    for how in [Sent::Return, Sent::RevealedReturn, Sent::Button, Sent::KeyboardReturn] {
        let dir = Dir::new("secret-only");
        let actions = Actions::default();
        let mut only = secret_ask(json!(true));
        only["questions"].as_array_mut().unwrap().truncate(1);
        let mut rt = asked_as(&dir, only, Arc::new(AtomicBool::new(false)), &actions);
        press(&mut rt, "answer-send");
        assert!(actions.lock().unwrap().is_empty(), "{how:?}: Send does nothing while the field is empty");
        rt.update(|_, tx| tx.focus("other-ask-s|0", true));
        settle(&mut rt);
        rt.paste("first");
        rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods { shift: true, ..Default::default() } });
        rt.paste("second");
        settle(&mut rt);
        assert!(actions.lock().unwrap().is_empty(), "{how:?}: Shift+Return starts a new line instead of sending");
        match how {
            Sent::Return => rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods::default() }),
            Sent::RevealedReturn => {
                press(&mut rt, "reveal-ask-s|0");
                rt.update(|_, tx| tx.focus("other-ask-s|0", true));
                settle(&mut rt);
                rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods::default() });
            }
            Sent::Button => press(&mut rt, "answer-send"),
            Sent::KeyboardReturn => keyboard_return(&mut rt),
        }
        until(&mut rt, |_| !actions.lock().unwrap().is_empty());
        settle(&mut rt);
        let sent = actions.lock().unwrap().clone();
        assert_eq!(sent.len(), 1, "{how:?}: one answer goes out: {sent:?}");
        assert_eq!(sent[0]["decision"]["answers"]["What is the token?"], json!("first\nsecond"), "{how:?}: {}", sent[0]);
        assert!(!rt.state.secrets.holds_words(), "{how:?}");
    }
}

#[test]
fn a_secret_answer_is_forgotten_when_its_question_closes_elsewhere_and_an_ordinary_one_is_shown() {
    if !isolated("lead_ask::secret_answer::a_secret_answer_is_forgotten_when_its_question_closes_elsewhere_and_an_ordinary_one_is_shown") {
        return;
    }
    let dir = Dir::new("secret-closed");
    let answered = Arc::new(AtomicBool::new(false));
    let mut rt = asked_for_a_secret(&dir, json!(true), answered.clone(), &Actions::default());
    rt.paste(FAKE);
    settle(&mut rt);
    assert!(rt.state.secrets.holds_words());
    answered.store(true, Ordering::SeqCst);
    send(&rt, snapshot(2, vec![session("other", 1, json!({})), session("lead", 0, json!({}))], None));
    until(&mut rt, |s| s.requests.get("lead").is_none_or(|r| r.is_empty()));
    settle(&mut rt);
    assert!(!rt.state.secrets.holds_words(), "nothing typed outlives the question");
    for ordinary in [json!(false), json!(null)] {
        let dir = Dir::new("secret-not");
        let mut rt = asked_for_a_secret(&dir, ordinary, Arc::new(AtomicBool::new(false)), &Actions::default());
        rt.paste("eu-1");
        settle(&mut rt);
        assert_eq!(rt.state.typed.get("lead|ask-s|0").map(|t| t.text.as_str()), Some("eu-1"), "an answer nobody marked secret is an ordinary one");
        assert!(rt.find("reveal-ask-s|0").is_none());
    }
}

#[test]
fn a_secret_answer_outlasts_a_question_list_read_without_the_agent() {
    if !isolated("lead_ask::secret_answer::a_secret_answer_outlasts_a_question_list_read_without_the_agent") {
        return;
    }
    let dir = Dir::new("secret-partial");
    let mut rt = asked_for_a_secret(&dir, json!(true), Arc::new(AtomicBool::new(false)), &Actions::default());
    rt.paste(FAKE);
    settle(&mut rt);
    rt.update(|s, _| s.hosts.connected(feed::catalog::Client::new("http://127.0.0.1:1", "t")));
    let later = |secs| std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let open: feed::catalog::OpenRequest = serde_json::from_value(secret_ask(json!(true))).unwrap();
    send(&rt, Bg::RequestsInPart("lead".into(), Vec::new(), later(1)));
    settle(&mut rt);
    assert!(shown(&rt, "other-ask-s|0"), "the agent couldn't be read, so the question may still be open and stays");
    assert_eq!(held(&rt).as_deref(), Some(FAKE));
    send(&rt, Bg::Requests("lead".into(), vec![open], later(2)));
    settle(&mut rt);
    open_decisions(&mut rt);
    assert!(shown(&rt, "other-ask-s|0"));
    assert_eq!(held(&rt).as_deref(), Some(FAKE), "it is back with what was typed");
    send(&rt, Bg::RequestsInPart("lead".into(), Vec::new(), later(3)));
    settle(&mut rt);
    send(&rt, Bg::Requests("lead".into(), Vec::new(), later(1)));
    settle(&mut rt);
    assert_eq!(held(&rt).as_deref(), Some(FAKE), "an older list says nothing");
    send(&rt, Bg::Requests("lead".into(), Vec::new(), later(4)));
    settle(&mut rt);
    assert!(!rt.state.secrets.holds_words(), "a whole list without it means it is closed");
}

#[test]
fn a_secret_answer_follows_its_chat_to_a_new_id() {
    if !isolated("lead_ask::secret_answer::a_secret_answer_follows_its_chat_to_a_new_id") {
        return;
    }
    let dir = Dir::new("secret-rekeyed");
    let answered = Arc::new(AtomicBool::new(false));
    let mut rt = asked_for_a_secret(&dir, json!(true), answered.clone(), &Actions::default());
    rt.paste(FAKE);
    settle(&mut rt);
    let held = |rt: &Runtime<App>| rt.state.secrets.held("lead-2|ask-s|0");
    let later = |secs| std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let open: feed::catalog::OpenRequest = serde_json::from_value(secret_ask(json!(true))).unwrap();
    let reads = rt.state.request_reads.wanted();
    rt.update(|s, _| {
        crate::follow_rekeys(s, [("lead".into(), "lead-2".into())]);
    });
    send(&rt, Bg::Requests("lead-2".into(), vec![open], later(5)));
    send(&rt, Bg::Requests("lead".into(), Vec::new(), later(4)));
    settle(&mut rt);
    assert_eq!(held(&rt).as_deref(), Some(FAKE), "an older list under the old id says nothing");
    assert_eq!(rt.state.request_reads.wanted(), reads);
    answered.store(true, Ordering::SeqCst);
    send(&rt, Bg::RequestsInPart("lead-2".into(), Vec::new(), later(6)));
    settle(&mut rt);
    assert_eq!(held(&rt).as_deref(), Some(FAKE), "a list that's only a part closes nothing");
    send(&rt, Bg::Requests("lead-2".into(), Vec::new(), later(7)));
    settle(&mut rt);
    assert!(!rt.state.secrets.holds_words());
}

fn computers() {
    let computer = |id: &str| serde_json::from_value(json!({"hostID": id, "hostName": id, "endpoint": "http://127.0.0.1:1", "token": "made-up"})).unwrap();
    feed::computers::open(vec![computer("desk"), computer("attic")], Some("desk"));
}

fn switched(rt: &mut Runtime<App>) {
    rt.update(|s, _| {
        s.pair.at = Some("desk".into());
        crate::pairing::switch::to(s, "attic");
    });
}

#[test]
fn a_secret_answer_stays_behind_when_switching_computers() {
    if !isolated("lead_ask::secret_answer::a_secret_answer_stays_behind_when_switching_computers") {
        return;
    }
    computers();
    let dir = Dir::new("secret-switch");
    let mut rt = asked_for_a_secret(&dir, json!(true), Arc::new(AtomicBool::new(false)), &Actions::default());
    rt.paste(FAKE);
    settle(&mut rt);
    assert_eq!(held(&rt).as_deref(), Some(FAKE));
    switched(&mut rt);
    assert!(rt.state.typed.is_empty() && !rt.state.secrets.holds_words(), "nothing typed for a secret question goes along to another computer");
    assert!(rt.state.chat().composer.text.is_empty() && !crate::over::layout::encode(&rt.state).contains("fake-value"));
}

#[test]
fn half_typed_ordinary_answers_and_notes_go_along_to_another_computer() {
    if !isolated("lead_ask::secret_answer::half_typed_ordinary_answers_and_notes_go_along_to_another_computer") {
        return;
    }
    computers();
    let mut claude = lone(json!(null));
    claude["tool"] = json!("AskUserQuestion");
    claude["questions"][0].as_object_mut().unwrap().remove("secret");
    let cases = [("a Codex question marked ordinary", lone(json!(false)), true), ("a Claude question, which can't be secret", claude, true), ("a Codex question with no mark", lone(json!(null)), false)];
    for (name, ask, carried) in cases {
        let dir = Dir::new("typed-switch");
        let mut rt = asked_as(&dir, ask, Arc::new(AtomicBool::new(false)), &Actions::default());
        rt.paste("half an answer");
        rt.update(|s, _| {
            s.typed.insert("lead|ask-s|note".into(), rune::TextEdit::new("a note"));
        });
        settle(&mut rt);
        assert!(rt.state.typed.contains_key("lead|ask-s|0"), "{name}: typed as an ordinary answer");
        switched(&mut rt);
        let typed = |key: &str| rt.state.typed.get(key).map(|t| t.text.clone());
        if carried {
            assert_eq!((typed("desk::lead|ask-s|0").as_deref(), typed("desk::lead|ask-s|note").as_deref()), (Some("half an answer"), Some("a note")), "{name}: kept under the new computer's name for the chat");
        } else {
            assert!(rt.state.typed.is_empty(), "{name}: it might have asked for a secret, so it stays behind");
        }
    }
    let dir = Dir::new("typed-switch-later");
    let mut rt = asked_as(&dir, lone(json!(false)), Arc::new(AtomicBool::new(false)), &Actions::default());
    rt.paste("half an answer");
    settle(&mut rt);
    let now_secret: feed::catalog::OpenRequest = serde_json::from_value(lone(json!(true))).unwrap();
    send(&rt, Bg::Requests("lead".into(), vec![now_secret], std::time::Instant::now() + std::time::Duration::from_secs(5)));
    settle(&mut rt);
    switched(&mut rt);
    assert!(rt.state.typed.is_empty(), "a question read as secret later leaves what was typed for it behind");
}

#[test]
fn what_was_typed_and_picked_comes_back_when_switching_computers_and_back() {
    if !isolated("lead_ask::secret_answer::what_was_typed_and_picked_comes_back_when_switching_computers_and_back") {
        return;
    }
    computers();
    let dir = Dir::new("typed-switch-back");
    let mut rt = asked_as(&dir, lone(json!(false)), Arc::new(AtomicBool::new(false)), &Actions::default());
    let ask = |secret| serde_json::from_value::<feed::catalog::OpenRequest>(lone(secret)).unwrap();
    // The other computer's own chat, which is called by its computer here and has a question with the same id.
    send(&rt, Bg::Requests("attic::far".into(), vec![ask(json!(false))], std::time::Instant::now()));
    rt.paste("half an answer");
    let pin = |chat: &str| feed::basis::ViewPin { session_id: chat.into(), name: "plan".into(), version: 1 };
    let fill = |s: &mut App| {
        s.typed.insert("attic::far|ask-s|0".into(), rune::TextEdit::new("for the far one"));
        s.typed.insert("lead|new|0".into(), rune::TextEdit::new("nobody knows if it's secret"));
        s.asks.quotes.insert("lead|ask-s".into(), "a part".into());
        s.asks.comment_views.insert("lead|ask-s".into(), pin("lead"));
        s.asks.turn_to("lead|ask-s", 1);
        s.picks.insert("lead|ask-s".into(), vec!["east".into()]);
    };
    rt.update(|s, _| fill(s));
    settle(&mut rt);
    let there = |s: &App, chat: &str, far: &str| {
        let request = ask(json!(false));
        let words = |chat: &str| crate::ui::secret::words(s, &crate::ui::answers::key(s, chat, "ask-s"), &request, 0, &request.questions.as_ref().unwrap()[0]);
        assert_eq!((words(chat).as_deref(), words(far).as_deref()), (Some("half an answer"), Some("for the far one")));
        assert_eq!(s.typed.len(), 2, "what may be for a secret stays behind");
        let asked = format!("{chat}|ask-s");
        assert_eq!((s.asks.quotes.get(&asked).map(String::as_str), s.asks.comment_views.get(&asked), s.picks.get(&asked)), (Some("a part"), Some(&pin(chat)), Some(&vec!["east".to_string()])));
        assert_eq!(s.asks.step_of(&asked), Some(1));
    };
    switched(&mut rt);
    there(&rt.state, "desk::lead", "far");
    for listed in [false, true] {
        // The chat is called by its computer there, and its question is called the same: see internal/hosts/ref.go.
        if listed {
            send(&rt, Bg::Requests("desk::lead".into(), vec![ask(json!(false))], std::time::Instant::now()));
        }
        settle(&mut rt);
        rt.update(|s, _| {
            s.pair.at = Some("attic".into());
            crate::pairing::switch::to(s, "desk");
        });
        there(&rt.state, "lead", "attic::far");
        switched(&mut rt);
        there(&rt.state, "desk::lead", "far");
    }
}

#[test]
fn a_secret_no_list_has_any_more_is_hidden_at_once_and_kept_ten_minutes() {
    if !isolated("lead_ask::secret_answer::a_secret_no_list_has_any_more_is_hidden_at_once_and_kept_ten_minutes") {
        return;
    }
    let ask = || serde_json::from_value::<feed::catalog::OpenRequest>(secret_ask(json!(true))).unwrap();
    let row = || serde_json::from_value::<feed::decisions::Decision>(json!({"key": "state:lead", "kind": "question", "group": "answer", "sessionId": "lead", "projectId": "p1", "reason": "What is the token?", "since": "2026-11-27T08:58:00Z", "requests": [secret_ask(json!(true))]})).unwrap();
    let later = |secs| std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let revealed = |name: &str| {
        let dir = Dir::new(name);
        let mut rt = asked_for_a_secret(&dir, json!(true), Arc::new(AtomicBool::new(false)), &Actions::default());
        rt.paste(FAKE);
        settle(&mut rt);
        rt.update(|s, _| s.hosts.connected(feed::catalog::Client::new("http://127.0.0.1:1", "t")));
        press(&mut rt, "reveal-ask-s|0");
        settle(&mut rt);
        assert!(rt.state.secrets.showing());
        (dir, rt)
    };
    let everyones = |rt: &mut Runtime<App>, at, rows: Vec<feed::decisions::Decision>| rt.update(|s, _| crate::over::inbox::read_for_test(s, at, rows));
    let in_part = |rt: &Runtime<App>, at, asks| send(rt, Bg::RequestsInPart("lead".into(), asks, at));
    // Frames go by a clock of their own, so this only looks.
    let holds_after = |rt: &mut Runtime<App>, since: f64, secs: f64| {
        rt.state.clock = since + secs;
        crate::ui::secret::follow(&mut rt.state);
        rt.state.secrets.holds_words()
    };

    // Everyone's list leaves it out, or its chat's does. The app shows it all the same.
    for own in [true, false] {
        let (_dir, mut rt) = revealed("secret-unlisted");
        everyones(&mut rt, later(1), vec![row()]);
        settle(&mut rt);
        assert!(rt.state.secrets.showing(), "it was just listed");
        let since = rt.state.clock;
        if own { in_part(&rt, later(2), Vec::new()) } else { everyones(&mut rt, later(2), Vec::new()) }
        settle(&mut rt);
        assert!(shown(&rt, "other-ask-s|0") && !rt.state.secrets.showing(), "own {own}: hidden at once");
        assert!(holds_after(&mut rt, since, 500.0), "own {own}");
        // Another without it doesn't start the time again.
        in_part(&rt, later(3), Vec::new());
        everyones(&mut rt, later(3), Vec::new());
        settle(&mut rt);
        assert!(holds_after(&mut rt, since, 599.0) && !holds_after(&mut rt, since, 601.0), "own {own}: gone after ten minutes");
    }

    // A newer part has it, and an older whole one that doesn't comes late.
    let (_dir, mut rt) = revealed("secret-late-whole");
    in_part(&rt, later(3), vec![ask()]);
    settle(&mut rt);
    send(&rt, Bg::Requests("lead".into(), Vec::new(), later(2)));
    settle(&mut rt);
    let since = rt.state.clock;
    holds_after(&mut rt, since, 1.0);
    assert!(holds_after(&mut rt, since, 1000.0) && rt.state.secrets.showing(), "the newest list has it");

    // Everyone's list never had it, only another of the chat's, so it says nothing by leaving it out.
    let mut other = row();
    other.requests[0].id = "ask-o".into();
    everyones(&mut rt, later(4), vec![other]);
    settle(&mut rt);
    assert!(rt.state.secrets.showing());

    send(&rt, Bg::Requests("lead".into(), Vec::new(), later(5)));
    settle(&mut rt);
    assert!(!rt.state.secrets.holds_words(), "closed for sure, so it goes at once");
}

#[test]
fn a_secret_question_the_daemon_never_delivered_is_open_again_with_an_empty_field() {
    if !isolated("lead_ask::secret_answer::a_secret_question_the_daemon_never_delivered_is_open_again_with_an_empty_field") {
        return;
    }
    let dir = Dir::new("secret-undelivered");
    let actions = Actions::default();
    let mut rt = asked_for_a_secret(&dir, json!(true), Arc::new(AtomicBool::new(false)), &actions);
    rt.paste(FAKE);
    settle(&mut rt);
    press(&mut rt, "pick-east");
    calm(&mut rt);
    scroll_questions(&mut rt, -800.0);
    press(&mut rt, "pick-submit");
    until(&mut rt, |s| s.answering.is_none() && s.settled.get("lead|ask-s").is_some_and(Option::is_some));
    settle(&mut rt);
    assert!(!rt.state.secrets.holds_words(), "the words are gone once the daemon takes them");
    let again: feed::catalog::OpenRequest = serde_json::from_value(secret_ask(json!(true))).unwrap();
    let later = |secs| std::time::Instant::now() + std::time::Duration::from_secs(secs);
    send(&rt, Bg::Requests("lead".into(), vec![again.clone()], later(1)));
    settle(&mut rt);
    assert!(!shown(&rt, "other-ask-s|0"), "a list read just after the answer may still hold the question");
    send(&rt, Bg::Requests("lead".into(), vec![again], later(20)));
    settle(&mut rt);
    open_decisions(&mut rt);
    assert!(shown(&rt, "other-ask-s|0"), "but one that is still there later was never answered");
    assert!(!shown(&rt, "answer-sent") && rt.state.status_line.get("lead").is_none() && !says(&rt, "Sending"), "so nothing says it was sent: {:?}", rt.state.status_line);
    assert!(!seen(&rt, "fake-value"));
    assert!(!rt.state.secrets.holds_words(), "and its field starts empty");
    rt.update(|_, tx| tx.focus("other-ask-s|0", true));
    rt.paste("again");
    settle(&mut rt);
    press(&mut rt, "pick-east");
    calm(&mut rt);
    scroll_questions(&mut rt, -800.0);
    press(&mut rt, "pick-submit");
    until(&mut rt, |_| actions.lock().unwrap().len() == 2);
    assert_eq!(actions.lock().unwrap()[1]["decision"]["answers"]["What is the token?"], json!("again"), "and it takes a new answer");
}

#[test]
fn a_secret_answer_in_the_decisions_list_that_never_arrived_can_be_given_again() {
    if !isolated("lead_ask::secret_answer::a_secret_answer_in_the_decisions_list_that_never_arrived_can_be_given_again") {
        return;
    }
    let dir = Dir::new("secret-decision");
    let mut rt = asked_for_a_secret(&dir, json!(true), Arc::new(AtomicBool::new(false)), &Actions::default());
    rt.paste(FAKE);
    settle(&mut rt);
    let listed = |request: serde_json::Value| -> feed::decisions::Decision {
        let id = request["id"].as_str().unwrap().to_string();
        serde_json::from_value(json!({"key": format!("request:lead:{id}"), "group": "waiting", "sessionId": "lead", "projectId": "p1", "kind": "question", "reason": "?", "since": "2026-11-27T08:40:00Z", "answerable": true, "requests": [request]})).unwrap()
    };
    let (secret, ordinary) = (listed(secret_ask(json!(true))), listed(ask()));
    let both = vec![secret.clone(), ordinary.clone()];
    let later = |secs| std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let read = |rt: &mut Runtime<App>, at| {
        let both = both.clone();
        rt.update(move |s, _| crate::over::inbox::read_for_test(s, at, both));
        settle(rt);
    };
    read(&mut rt, later(0));
    rt.update({
        let (secret, ordinary) = (secret.clone(), ordinary.clone());
        move |s, _| {
            crate::over::inbox::unsure_for_test(s, &secret, "ask-s");
            crate::over::inbox::unsure_for_test(s, &ordinary, "ask-1");
        }
    });
    settle(&mut rt);
    let held = |rt: &Runtime<App>| (crate::over::inbox::held(&rt.state, &secret, "ask-s"), crate::over::inbox::held(&rt.state, &ordinary, "ask-1"));
    assert!(!rt.state.secrets.holds_words(), "the words are gone once they may have been sent");
    assert_eq!(held(&rt), (true, true));
    read(&mut rt, later(2));
    assert_eq!(held(&rt), (true, true), "a list read just after may not know of the answer yet");
    read(&mut rt, later(20));
    assert_eq!(held(&rt), (false, false), "one still listed later never got its answer, so it can be given again");
    assert!(rt.state.ov.inbox.notes.is_empty(), "and nothing says it was sent");
}

fn lone(secret: serde_json::Value) -> serde_json::Value {
    let mut only = secret_ask(secret);
    only["questions"].as_array_mut().unwrap().truncate(1);
    only
}

fn eye(rt: &Runtime<App>) -> Option<String> {
    rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("reveal-ask-s|0")).and_then(|e| e.label.map(|l| l.to_string()))
}

fn focused(rt: &mut Runtime<App>) -> Option<String> {
    let mut at = None;
    rt.update(|_, tx| at = tx.focused().map(str::to_string));
    at
}

fn keys_of(rt: &Runtime<App>) -> Vec<String> {
    rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.key.map(|k| k.to_string())).filter(|k| k.contains("ask-s")).collect()
}

fn go_to(rt: &mut Runtime<App>, chat: &'static str) {
    rt.update(move |s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session(chat)));
    settle(rt);
}

#[test]
fn a_revealed_secret_answer_is_hidden_again_on_coming_back_and_still_sends_whole() {
    if !isolated("lead_ask::secret_answer::a_revealed_secret_answer_is_hidden_again_on_coming_back_and_still_sends_whole") {
        return;
    }
    let leave: [(&str, fn(&mut Runtime<App>)); 3] = [
        ("another chat", |rt| {
            go_to(rt, "other");
            go_to(rt, "lead");
            open_decisions(rt);
        }),
        ("another panel tab", |rt| {
            rt.update(|s, _| crate::ui::panel::select(s, crate::ui::panel::OVERVIEW));
            settle(rt);
            open_decisions(rt);
        }),
        ("a closed panel", |rt| {
            rt.update(|s, _| s.ov.inspector.set_open(false));
            settle(rt);
            open_decisions(rt);
        }),
    ];
    for (how, back) in leave {
        let dir = Dir::new("secret-back");
        let actions = Actions::default();
        let mut rt = asked_as(&dir, lone(json!(true)), Arc::new(AtomicBool::new(false)), &actions);
        rt.paste(FAKE);
        settle(&mut rt);
        press(&mut rt, "reveal-ask-s|0");
        settle(&mut rt);
        assert_eq!(eye(&rt).as_deref(), Some("Hide answer"), "{how}");
        back(&mut rt);
        assert!(shown(&rt, "other-ask-s|0"), "{how}: the question is back on screen");
        assert_eq!(eye(&rt).as_deref(), Some("Show answer"), "{how}: coming back shows it hidden");
        assert!(!seen(&rt, "fake-value"), "{how}");
        assert_eq!(held(&rt).as_deref(), Some(FAKE), "{how}: and still holds exactly what was typed");
        press(&mut rt, "answer-send");
        until(&mut rt, |_| !actions.lock().unwrap().is_empty());
        assert_eq!(sent_answers(&actions), vec![json!(FAKE)], "{how}: Send gives the agent what was typed, not the dots");
    }
}

#[test]
fn return_on_the_show_answer_button_shows_it_and_sends_nothing() {
    if !isolated("lead_ask::secret_answer::return_on_the_show_answer_button_shows_it_and_sends_nothing") {
        return;
    }
    let dir = Dir::new("secret-eye-return");
    let actions = Actions::default();
    let mut rt = asked_as(&dir, lone(json!(true)), Arc::new(AtomicBool::new(false)), &actions);
    rt.paste("fake-token");
    settle(&mut rt);
    rt.update(|_, tx| tx.focus("reveal-ask-s|0", true));
    settle(&mut rt);
    rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods::default() });
    for _ in 0..30 {
        rt.frame(DT);
    }
    assert!(actions.lock().unwrap().is_empty(), "Return on the eye doesn't send: {:?}", actions.lock().unwrap());
    assert_eq!(eye(&rt).as_deref(), Some("Hide answer"), "it shows the answer");
    assert_eq!(held(&rt).as_deref(), Some("fake-token"));
}

#[test]
fn a_paste_ending_in_a_line_break_does_not_send_a_secret_answer() {
    if !isolated("lead_ask::secret_answer::a_paste_ending_in_a_line_break_does_not_send_a_secret_answer") {
        return;
    }
    let mut ordinary = lone(json!(false));
    ordinary["questions"][0]["options"] = json!([{"id": "saved", "label": "Use the saved one"}]);
    for (name, ask, kept) in [("secret", lone(json!(true)), "fake-token\n\n"), ("ordinary", ordinary, "fake-token")] {
        let dir = Dir::new("secret-paste-break");
        let actions = Actions::default();
        let mut rt = asked_as(&dir, ask, Arc::new(AtomicBool::new(false)), &actions);
        rt.paste("fake-token\n");
        rt.paste("\n");
        for _ in 0..30 {
            rt.frame(DT);
        }
        assert!(actions.lock().unwrap().is_empty(), "{name}: pasting, even a lone line break, doesn't send it");
        rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods::default() });
        until(&mut rt, |_| actions.lock().unwrap().len() == 1);
        assert_eq!(sent_answers(&actions), vec![json!(kept)], "{name}: Return sends what was pasted");
    }
}

#[test]
fn a_secret_question_never_offers_a_plain_field() {
    if !isolated("lead_ask::secret_answer::a_secret_question_never_offers_a_plain_field") {
        return;
    }
    let mut with_options = lone(json!(true));
    with_options["questions"][0]["options"] = json!([{"id": "saved", "label": "Use the saved one"}]);
    let mut agents_ask = secret_ask(json!(true));
    agents_ask["kind"] = json!("ask");
    for (name, ask, field) in [("lone", lone(json!(true)), 0), ("options", with_options, 0), ("several", secret_ask(json!(true)), 0), ("ask", agents_ask, 0)] {
        let dir = Dir::new("secret-no-plain");
        let mut rt = asked_unfocused(&dir, ask, Arc::new(AtomicBool::new(false)), &Actions::default());
        let plain: Vec<String> = keys_of(&rt).into_iter().filter(|k| k.ends_with("|reply") || k.ends_with("|note")).collect();
        assert!(plain.is_empty(), "{name}: no reply box or note beside a secret question: {plain:?}");
        assert!(keys_of(&rt).iter().all(|k| k != "choice-0" && k != "choice-1") || name == "options", "{name}: no Allow or Deny");
        if rt.find("waiting-reply").is_some() {
            press(&mut rt, "waiting-reply");
            settle(&mut rt);
            assert_eq!(focused(&mut rt), Some(format!("other-ask-s|{field}")), "{name}: Something else goes to the hidden field");
        } else {
            rt.update(|_, tx| tx.focus(format!("other-ask-s|{field}"), true));
            settle(&mut rt);
        }
        rt.paste("fake-token");
        settle(&mut rt);
        assert!(rt.state.typed.is_empty() && rt.state.chat().composer.text.is_empty(), "{name}: nothing goes to an ordinary field");
        assert_eq!(rt.state.secrets.held(&format!("lead|ask-s|{field}")).as_deref(), Some("fake-token"), "{name}: what's typed is held as a secret");
        assert!(!seen(&rt, "fake-token"), "{name}: and shown nowhere");
    }
}

#[test]
fn a_paste_with_nothing_focused_goes_to_the_open_secret_question_never_the_message_box() {
    if !isolated("lead_ask::secret_answer::a_paste_with_nothing_focused_goes_to_the_open_secret_question_never_the_message_box") {
        return;
    }
    for ask in [lone(json!(true)), secret_ask(json!(true))] {
        let dir = Dir::new("secret-unfocused");
        let actions = Actions::default();
        let mut rt = asked_unfocused(&dir, ask, Arc::new(AtomicBool::new(false)), &actions);
        assert_ne!(focused(&mut rt).as_deref(), Some("composer"), "opening the question leaves nothing in the message box's way");
        rt.paste("fake-token");
        settle(&mut rt);
        assert!(rt.state.chat().composer.text.is_empty(), "a paste with nothing focused stays out of the message box");
        assert!(rt.state.typed.is_empty());
        assert_eq!(held(&rt).as_deref(), Some("fake-token"), "it goes into the hidden field");
        assert_eq!(focused(&mut rt).as_deref(), Some("other-ask-s|0"), "which takes the focus");
        rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods::default() });
        for _ in 0..30 {
            rt.frame(DT);
        }
        assert!(actions.lock().unwrap().iter().all(|a| a["action"] != json!("send")), "and nothing goes out as a chat message: {:?}", actions.lock().unwrap());
    }
    let dir = Dir::new("secret-unfocused-plain");
    let mut rt = asked_unfocused(&dir, lone(json!(false)), Arc::new(AtomicBool::new(false)), &Actions::default());
    rt.paste("hello");
    settle(&mut rt);
    assert_eq!(rt.state.chat().composer.text, "hello", "with no secret question open, a paste still goes to the message box");
}

#[test]
fn a_refused_secret_answer_is_hidden_kept_for_another_try_and_never_turned_into_a_message() {
    if !isolated("lead_ask::secret_answer::a_refused_secret_answer_is_hidden_kept_for_another_try_and_never_turned_into_a_message") {
        return;
    }
    let dir = Dir::new("secret-refused");
    let actions = Actions::default();
    let mut ask = lone(json!(true));
    ask["refusesAnswers"] = json!(true);
    let mut rt = asked_as(&dir, ask, Arc::new(AtomicBool::new(false)), &actions);
    rt.paste("fake-token");
    settle(&mut rt);
    press(&mut rt, "reveal-ask-s|0");
    rt.update(|_, tx| tx.focus("other-ask-s|0", true));
    settle(&mut rt);
    rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods::default() });
    until(&mut rt, |s| !actions.lock().unwrap().is_empty() && s.answering.is_none());
    settle(&mut rt);
    assert_eq!(actions.lock().unwrap().len(), 1, "one answer, refused");
    assert_eq!(eye(&rt).as_deref(), Some("Show answer"), "a refused answer is hidden again");
    assert_eq!(held(&rt).as_deref(), Some("fake-token"), "and kept exactly, in memory, to try again");
    assert!(rt.state.chat().composer.text.is_empty() && rt.state.typed.is_empty(), "never put back into the message box or an ordinary field");
    assert!(!seen(&rt, "fake-token") && !crate::over::layout::encode(&rt.state).contains("fake-token"), "and shown or saved nowhere");
    assert!(rt.state.status_line.values().chain(rt.state.answer_status.values()).all(|l| !l.contains("fake-token")));
    press(&mut rt, "answer-send");
    until(&mut rt, |s| actions.lock().unwrap().len() == 2 && s.answering.is_none());
    assert_eq!(sent_answers(&actions), vec![json!("fake-token"), json!("fake-token")], "trying again sends what was typed, not the dots");
}

#[test]
fn what_was_typed_for_an_ordinary_question_outlasts_it() {
    if !isolated("lead_ask::secret_answer::what_was_typed_for_an_ordinary_question_outlasts_it") {
        return;
    }
    let dir = Dir::new("typed-closed");
    let answered = Arc::new(AtomicBool::new(false));
    let mut rt = asked_as(&dir, lone(json!(false)), answered.clone(), &Actions::default());
    rt.paste("eu-1");
    settle(&mut rt);
    assert!(rt.state.typed.contains_key("lead|ask-s|0"));
    answered.store(true, Ordering::SeqCst);
    send(&rt, snapshot(2, vec![session("other", 1, json!({})), session("lead", 0, json!({}))], None));
    until(&mut rt, |s| s.requests.get("lead").is_none_or(|r| r.is_empty()));
    settle(&mut rt);
    assert_eq!(rt.state.typed.get("lead|ask-s|0").map(|t| t.text.as_str()), Some("eu-1"), "a person's words stay theirs");
}

#[test]
fn nothing_saved_for_after_a_quit_holds_a_secret_answer() {
    if !isolated("lead_ask::secret_answer::nothing_saved_for_after_a_quit_holds_a_secret_answer") {
        return;
    }
    let dir = Dir::new("secret-quit");
    let mut rt = asked_for_a_secret(&dir, json!(true), Arc::new(AtomicBool::new(false)), &Actions::default());
    rt.paste(FAKE);
    rt.update(|s, _| {
        let id = s.chat().composer_for.clone().unwrap_or_default();
        let draft = crate::ui::paste::draft(s);
        s.drafts.set(&id, &draft);
    });
    settle(&mut rt);
    rt.update(|s, _| {
        s.ov.persist = true;
        crate::over::layout::save_now(s).unwrap();
        crate::kept::save_now(s);
    });
    let mut files = vec![std::path::PathBuf::from(std::env::var_os("HOME").unwrap())];
    let mut read = 0;
    while let Some(at) = files.pop() {
        for entry in std::fs::read_dir(&at).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                files.push(path);
            } else if let Ok(bytes) = std::fs::read(&path) {
                read += 1;
                assert!(!String::from_utf8_lossy(&bytes).contains("fake-value"), "{} holds the secret answer", path.display());
            }
        }
    }
    assert!(read > 0, "the layout was written to look in");
    assert!(rt.state.typed.is_empty(), "and it is in nothing kept with ordinary answers");
}

#[test]
fn a_secret_answer_cannot_be_copied_out_of_its_field() {
    if !isolated("lead_ask::secret_answer::a_secret_answer_cannot_be_copied_out_of_its_field") {
        return;
    }
    let dir = Dir::new("secret-copy");
    let mut rt = asked_as(&dir, lone(json!(true)), Arc::new(AtomicBool::new(false)), &Actions::default());
    rt.paste("fake-token");
    settle(&mut rt);
    for shown in [false, true] {
        if shown {
            press(&mut rt, "reveal-ask-s|0");
            rt.update(|_, tx| tx.focus("other-ask-s|0", true));
            settle(&mut rt);
        }
        let primary = rune::Mods { cmd: cfg!(target_os = "macos"), ctrl: !cfg!(target_os = "macos"), ..rune::Mods::default() };
        rt.key(rune::KeyEvent { key: rune::Key::Command('a'), mods: primary });
        rt.key(rune::KeyEvent { key: rune::Key::Command('c'), mods: primary });
        settle(&mut rt);
        assert!(rt.copy_request.as_ref().is_none_or(|c| !c.content().text().contains("fake-token")), "shown {shown}: nothing copies it");
    }
}

#[test]
fn shot() {
    let Some(out) = std::env::var_os("AGENTHAIL_SHOT_DIR") else { return };
    if !isolated("lead_ask::secret_answer::shot") {
        return;
    }
    let out = std::path::PathBuf::from(out);
    let size = (1440.0, 900.0);
    let gpu = rune::render::Gpu::headless();
    let mut renderer = rune::render::Renderer::new(&gpu.device, rune::render::OFFSCREEN_FORMAT);
    let target = rune::render::Offscreen::new(&gpu.device, size.0 as u32, size.1 as u32);
    let mut snap = |rt: &mut Runtime<App>, name: String| {
        rt.settle_all();
        for _ in 0..3 {
            rt.frame(DT);
            renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, rt);
        }
        rune::render::write_png(&out.join(name), size.0 as u32, size.1 as u32, &target.read(&gpu.device)).unwrap();
    };
    for (look, dark) in [("dark", true), ("light", false)] {
        for (tag, width) in [("wide", None), ("narrow", Some(260.0))] {
            let dir = Dir::new("secret-shot");
            let mut rt = asked_as(&dir, lone(json!(true)), Arc::new(AtomicBool::new(false)), &Actions::default());
            rt.update(|s, _| {
                if let Some(w) = width {
                    s.ov.inspector.set_width(w);
                }
            });
            rt.set_system_dark(dark);
            snap(&mut rt, format!("secret-{look}-{tag}-1-empty.png"));
            rt.paste("fake-token-123");
            snap(&mut rt, format!("secret-{look}-{tag}-2-filled.png"));
            press(&mut rt, "reveal-ask-s|0");
            snap(&mut rt, format!("secret-{look}-{tag}-3-shown.png"));
            let dir = Dir::new("secret-shot-several");
            let mut rt = asked_as(&dir, secret_ask(json!(true)), Arc::new(AtomicBool::new(false)), &Actions::default());
            rt.update(|s, _| {
                if let Some(w) = width {
                    s.ov.inspector.set_width(w);
                }
            });
            rt.set_system_dark(dark);
            snap(&mut rt, format!("secret-{look}-{tag}-4-several-empty.png"));
            rt.paste("fake-token-123");
            snap(&mut rt, format!("secret-{look}-{tag}-5-several-filled.png"));
        }
    }
}

#[test]
fn the_phone_keyboards_return_sends_words_typed_for_a_lone_question() {
    if !isolated("lead_ask::secret_answer::the_phone_keyboards_return_sends_words_typed_for_a_lone_question") {
        return;
    }
    let mut with_options = lone(json!(false));
    with_options["questions"][0]["options"] = json!([{"id": "saved", "label": "Use the saved one"}]);
    for (name, ask) in [("with options", with_options), ("no options", lone(json!(false)))] {
        let dir = Dir::new("keyboard-return");
        let actions = Actions::default();
        let mut rt = asked_as(&dir, ask, Arc::new(AtomicBool::new(false)), &actions);
        rt.paste("my own words");
        settle(&mut rt);
        keyboard_return(&mut rt);
        until(&mut rt, |_| !actions.lock().unwrap().is_empty());
        settle(&mut rt);
        assert_eq!(sent_answers(&actions), vec![json!("my own words")], "{name}: one answer, with no line break added");
    }
    let dir = Dir::new("keyboard-return-several");
    let actions = Actions::default();
    let mut rt = asked_as(&dir, secret_ask(json!(false)), Arc::new(AtomicBool::new(false)), &actions);
    rt.paste("my own words");
    keyboard_return(&mut rt);
    for _ in 0..30 {
        rt.frame(DT);
    }
    assert!(actions.lock().unwrap().is_empty(), "with several questions the keyboard's Return still sends nothing");
}

#[test]
fn a_shown_secret_answer_is_hidden_when_the_phone_app_goes_to_the_background() {
    if !isolated("lead_ask::secret_answer::a_shown_secret_answer_is_hidden_when_the_phone_app_goes_to_the_background") {
        return;
    }
    let dir = Dir::new("secret-away");
    let mut rt = asked_as(&dir, lone(json!(true)), Arc::new(AtomicBool::new(false)), &Actions::default());
    rt.paste(FAKE);
    settle(&mut rt);
    press(&mut rt, "reveal-ask-s|0");
    let away = |rt: &mut Runtime<App>| {
        rt.update(|s, tx| crate::on_focus(s, false, tx));
        settle(rt);
        rt.update(|s, tx| crate::on_focus(s, true, tx));
        settle(rt);
    };
    away(&mut rt);
    assert_eq!(eye(&rt).as_deref(), Some("Hide answer"), "on a computer, switching to another app leaves it shown");
    agenthail_ui::form::follow_width();
    agenthail_ui::wake::MAIN.rearm();
    rt.update(|s, tx| crate::on_focus(s, false, tx));
    assert!(agenthail_ui::wake::MAIN.rung(), "an idle page is woken to draw it hidden");
    away(&mut rt);
    assert_eq!(eye(&rt).as_deref(), Some("Show answer"), "on a phone it is hidden before the app switcher's picture");
    assert_eq!(held(&rt).as_deref(), Some(FAKE), "and the value stays");
}

#[test]
fn a_question_with_no_options_offers_no_picking_hints_and_no_something_else() {
    if !isolated("lead_ask::secret_answer::a_question_with_no_options_offers_no_picking_hints_and_no_something_else") {
        return;
    }
    let mut with_options = lone(json!(false));
    with_options["questions"][0]["options"] = json!([{"id": "saved", "label": "Use the saved one"}]);
    for (name, ask) in [("secret", lone(json!(true))), ("ordinary", lone(json!(false)))] {
        let dir = Dir::new("no-options-card");
        let rt = asked_unfocused(&dir, ask, Arc::new(AtomicBool::new(false)), &Actions::default());
        assert!(!seen(&rt, "Pick one") && !seen(&rt, "Pick any"), "{name}: nothing to pick");
        assert!(!seen(&rt, "1–9") && !seen(&rt, "\"←\""), "{name}: no number or arrow keys");
        assert!(seen(&rt, "↩"), "{name}: Return still sends");
        assert!(rt.find("waiting-reply").is_none(), "{name}: no Something else beside the field");
        assert!(rt.find("waiting-next").is_some(), "{name}: Next waiting stays");
    }
    let dir = Dir::new("options-card");
    let rt = asked_unfocused(&dir, with_options, Arc::new(AtomicBool::new(false)), &Actions::default());
    assert!(seen(&rt, "1–9") && seen(&rt, "\"←\"") && rt.find("waiting-reply").is_some(), "a question with options keeps its keys and Something else");
    let dir = Dir::new("several-card");
    let rt = asked_unfocused(&dir, secret_ask(json!(true)), Arc::new(AtomicBool::new(false)), &Actions::default());
    let picks = rt.elements().iter().filter(|e| e.text.as_deref() == Some("Pick one")).count();
    assert_eq!(picks, 1, "of two questions, only the one with options says Pick one");
    assert!(seen(&rt, "1–9"), "and the card keeps its number keys");
}
