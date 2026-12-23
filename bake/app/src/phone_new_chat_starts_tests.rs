use std::collections::VecDeque;
use std::io::{BufRead, Read, Write};
use std::sync::{Arc, Mutex};

use agenthail_ui::nav::Route;
use rune::{Key, KeyEvent};

use super::new_chat::{Form, keyboard_up, on, read, tap};
use super::*;
use crate::ui::new_session::{self, Prefill};

const STEP: std::time::Duration = std::time::Duration::from_millis(10);

#[derive(Clone, Debug, PartialEq)]
struct Asked {
    key: String,
    body: serde_json::Value,
    saved: bool,
}

#[derive(Clone, Default)]
struct Computer {
    asked: Arc<Mutex<Vec<Asked>>>,
    replies: Arc<Mutex<VecDeque<(u16, serde_json::Value)>>>,
    reads: Arc<Mutex<Option<Form>>>,
    hosts_lost: Arc<Mutex<bool>>,
}

fn layout_file() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Application Support/Agenthail/layout.json")
}

impl Computer {
    fn new(replies: impl IntoIterator<Item = (u16, serde_json::Value)>) -> Computer {
        Computer { replies: Arc::new(Mutex::new(replies.into_iter().collect())), reads: Arc::new(Mutex::new(Some(Form::Ready))), ..Default::default() }
    }

    fn client(&self) -> feed::catalog::Client {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let computer = self.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let computer = computer.clone();
                std::thread::spawn(move || computer.answer(stream));
            }
        });
        feed::catalog::Client::new(&base, "t")
    }

    fn answer(&self, mut stream: std::net::TcpStream) {
        let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap_or_default();
        let (mut key, mut length) = (String::new(), 0);
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                break;
            }
            match header.split_once(':') {
                Some((name, value)) if name.eq_ignore_ascii_case("idempotency-key") => key = value.trim().into(),
                Some((name, value)) if name.eq_ignore_ascii_case("content-length") => length = value.trim().parse().unwrap(),
                _ => {}
            }
        }
        let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
        let (status, reply) = if path == "/api/v1/actions" {
            let mut raw = vec![0; length];
            reader.read_exact(&mut raw).unwrap();
            let saved = std::fs::read_to_string(layout_file()).is_ok_and(|kept| kept.contains(&key));
            self.asked.lock().unwrap().push(Asked { key, body: serde_json::from_slice(&raw).unwrap(), saved });
            let reply = self.replies.lock().unwrap().pop_front();
            let Some(reply) = reply else {
                std::thread::sleep(std::time::Duration::from_secs(120));
                return;
            };
            reply
        } else {
            let form = self.reads.lock().unwrap().unwrap();
            let lost = path == "/api/v1/hosts" && *self.hosts_lost.lock().unwrap();
            if lost { refused(500, "x") } else { (200, read(form, &path)) }
        };
        let reply = reply.to_string();
        let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
    }

    fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().iter().filter(|a| a.body["action"] == "session-create").cloned().collect()
    }
}

fn started(id: &str) -> (u16, serde_json::Value) {
    (201, json!({"ok": true, "session": {"id": id, "surface": "claude"}}))
}

fn refused(status: u16, code: &str) -> (u16, serde_json::Value) {
    (status, json!({"error": {"code": code, "message": "no"}}))
}

fn halted(id: &str) -> (u16, serde_json::Value) {
    (502, json!({"error": {"code": "initial_turn_failed", "message": "out of usage"}, "session": {"id": id}}))
}

fn until(rt: &mut Runtime<App>, what: &str, done: impl Fn(&Runtime<App>) -> bool) {
    let from = std::time::Instant::now();
    while !done(rt) {
        assert!(from.elapsed() < WAIT, "{what}: {}", words(rt));
        rt.frame(DT);
        std::thread::sleep(STEP);
    }
    frames(rt);
}

fn words(rt: &Runtime<App>) -> String {
    rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text.map(|t| t.to_string())).collect::<Vec<_>>().join("\n")
}

fn says(rt: &Runtime<App>, part: &str) -> bool {
    words(rt).contains(part)
}

fn there(rt: &Runtime<App>, key: &str) -> bool {
    rt.find(key).is_some()
}

fn message(rt: &Runtime<App>) -> String {
    new_session::place_for_test(&rt.state).map(|(_, words, _)| words.to_string()).unwrap_or_default()
}

fn draft(rt: &Runtime<App>, id: &str) -> String {
    crate::shown_text(&rt.state, id)
}

fn write(rt: &mut Runtime<App>, words: &'static str) {
    rt.update(move |s, _| new_session::write_for_test(s, words));
    frames(rt);
}

fn write_in_chat(rt: &mut Runtime<App>, words: &'static str) {
    rt.update(move |s, _| crate::ui::paste::set_composer(s, words));
    frames(rt);
}

fn from_project(rt: &mut Runtime<App>, host: &'static str, folder: &'static str) {
    rt.update(move |s, tx| new_session::open(s, Prefill { host: host.into(), folder: folder.into(), from_project: true }, tx));
    frames(rt);
}

fn phone(test: &str) -> bool {
    if !isolated(&format!("phone_pages::new_chat_starts::{test}")) {
        return false;
    }
    form::follow_width();
    as_phone();
    true
}

fn ready(dir: &Dir, computer: &Computer) -> Runtime<App> {
    let mut rt = opened(dir, Screen::Phone.size(), |rt| Screen::Phone.shape(rt), Data::Busy, true);
    let client = computer.client();
    rt.update(move |s, _| {
        (s.fixtures, s.snapshots) = (None, 3);
        s.ov.persist = true;
        s.hosts.connected(client);
    });
    rt.update(|s, tx| new_session::open(s, Prefill { folder: "/work/agenthail-phone".into(), ..Default::default() }, tx));
    until(&mut rt, "the choices load", |rt| says(rt, "Claude, default model"));
    write(&mut rt, "Fix the build");
    rt
}

fn relaunched(dir: &Dir, computer: &Computer) -> Runtime<App> {
    let mut rt = opened(dir, Screen::Phone.size(), |rt| Screen::Phone.shape(rt), Data::Busy, true);
    rt.update(|s, _| {
        (s.fixtures, s.snapshots) = (None, 3);
        s.ov.persist = true;
        crate::over::layout::load(s);
    });
    rt.update(|s, tx| new_session::open(s, Prefill::default(), tx));
    frames(&mut rt);
    let client = computer.client();
    rt.update(move |s, _| {
        s.hosts.connected(client);
        new_session::connected(s);
    });
    until(&mut rt, "the choices load once the computer answers", |rt| says(rt, "Claude"));
    until(&mut rt, "the hosts load", |rt| says(rt, "Mac mini"));
    rt
}

#[test]
fn the_project_the_message_and_start_stay_in_view_while_typing_on_every_shape() {
    if !phone("the_project_the_message_and_start_stay_in_view_while_typing_on_every_shape") {
        return;
    }
    let dir = Dir::new("new-chat-typing");
    for large in [false, true] {
        crate::look::hold_text_scale(Some(if large { 1.6 } else { 1.0 }));
        for screen in Screen::ALL {
            let mut rt = on(&dir, screen, true, Form::Written);
            let box_of = |rt: &Runtime<App>, key: &str| rt.presented(key).unwrap_or_else(|| panic!("{key} on {}", screen.name())).0;
            let down = box_of(&rt, "new-session-message");
            keyboard_up(&mut rt, screen);
            rt.ime(rune::Ime::Commit("x".into()));
            frames(&mut rt);
            let (wide, tall) = screen.size();
            let floor = tall - screen.keyboard();
            let clear = |key: &str, r: [f32; 4]| {
                let beside_clock = matches!(screen, Screen::Cover | Screen::Sideways) && r[1] < 174.0 && r[0] + r[2] > wide - CLOCK;
                assert!(r[1] >= 0.0 && r[1] + r[3] <= floor + 0.5 && !beside_clock, "{key} on {}, large text {large}: {r:?} above {floor}", screen.name());
            };
            let start = box_of(&rt, "new-session-start");
            clear("Start", start);
            assert!(start[3] >= form::TARGET, "{start:?}");
            let caret = crate::shell::beside::caret_now().expect("the message has the caret");
            clear("the caret", caret);
            assert!(caret[1] + caret[3] <= start[1] + 0.5, "the line being typed is above Start");
            let up = box_of(&rt, "new-session-message");
            assert_eq!((up[0], up[2]), (down[0], down[2]), "the keyboard never changes the page's width");
            if !large {
                clear("the project", box_of(&rt, "new-session-place"));
                clear("the options", box_of(&rt, "new-session-options"));
                clear("the message", up);
            }
        }
    }
}

#[test]
fn every_option_is_reachable_for_every_kind_of_agent() {
    if !phone("every_option_is_reachable_for_every_kind_of_agent") {
        return;
    }
    let dir = Dir::new("new-chat-options");
    let everyone = ["surface", "model", "alias"];
    let kinds: [(&str, &'static str, &[&str]); 3] = [
        ("Claude", "new-session-surface-0", &["launcher", "effort", "account", "permission", "agent", "copy", "branch", "base"]),
        ("Codex", "new-session-surface-1", &["launcher", "effort", "permission", "mode", "tier", "schema", "copy", "branch", "base"]),
        ("Devin", "new-session-surface-2", &["agent-mode", "copy", "branch", "base"]),
    ];
    for screen in Screen::ALL {
        for (name, choice, own) in kinds {
            let mut rt = on(&dir, screen, true, Form::Written);
            tap(&mut rt, "new-session-options");
            assert_eq!(rt.presented_focus_key().filter(|key| *key != "new-session-options-list"), None, "opening Options doesn't raise the keyboard");
            tap(&mut rt, "new-session-surface");
            tap(&mut rt, choice);
            tap(&mut rt, "new-session-copy");
            for option in everyone.iter().chain(own) {
                let key = format!("new-session-{option}");
                rt.update({
                    let key = key.clone();
                    move |_, tx| tx.scroll_into_view(key)
                });
                frames(&mut rt);
                let r = rt.presented(&key).unwrap_or_else(|| panic!("{name} offers {option}")).0;
                assert!(r[3] >= form::TARGET - 0.5 && r[1] >= 0.0 && r[1] + r[3] <= screen.size().1 + 0.5, "{name} {option} on {}: {r:?}", screen.name());
            }
            tap(&mut rt, "new-session-options-sheet-close");
            assert!(says(&rt, &format!("{name}, separate copy")), "{}", words(&rt));
        }
    }
    let mut rt = on(&dir, Screen::Cover, true, Form::Written);
    tap(&mut rt, "new-session-options");
    tap(&mut rt, "new-session-copy");
    tap(&mut rt, "new-session-launcher");
    tap(&mut rt, "new-session-launcher-1");
    assert!(says(&rt, "tmux doesn't take effort, permissions, a Claude agent or a separate copy, so those are off."), "{}", words(&rt));
    assert!(!there(&rt, "new-session-copy") && !there(&rt, "new-session-permission"));
    assert!(says(&rt, "Claude, in tmux"), "{}", words(&rt));
}

#[test]
fn a_folder_can_be_picked_from_the_list_or_typed() {
    if !phone("a_folder_can_be_picked_from_the_list_or_typed") {
        return;
    }
    let dir = Dir::new("new-chat-folder");
    let mut rt = on(&dir, Screen::Cover, true, Form::Written);
    tap(&mut rt, "new-session-place");
    assert!(says(&rt, "Projects") && says(&rt, "Recent folders"));
    tap(&mut rt, "new-session-another-folder");
    assert_eq!(rt.presented_focus_key(), Some("new-session-folder"));
    rt.paste("/more");
    tap(&mut rt, "new-session-folder-done");
    assert_eq!(new_session::payload_for_test(&rt.state)["cwd"], "/work/agenthail-phone/more");
    let mut rt = on(&dir, Screen::Phone, true, Form::NoProjects);
    assert!(says(&rt, "Choose a folder"));
    tap(&mut rt, "new-session-place");
    assert!(there(&rt, "new-session-folder"), "with nothing to list, Project goes straight to typing");
}

#[test]
fn return_adds_a_line_and_never_starts_a_chat() {
    if !phone("return_adds_a_line_and_never_starts_a_chat") {
        return;
    }
    let (dir, computer) = (Dir::new("new-chat-return"), Computer::new([started("s-new")]));
    let mut rt = ready(&dir, &computer);
    tap(&mut rt, "new-session-message");
    rt.key(KeyEvent { key: Key::Enter, mods: Default::default() });
    frames(&mut rt);
    assert_eq!(message(&rt).lines().collect::<String>(), "Fix the build");
    assert!(message(&rt).contains('\n'), "{:?}", message(&rt));
    assert!(computer.asked().is_empty());
}

#[test]
fn the_request_is_saved_before_it_leaves_and_checking_again_repeats_it_exactly() {
    if !phone("the_request_is_saved_before_it_leaves_and_checking_again_repeats_it_exactly") {
        return;
    }
    let (dir, computer) = (Dir::new("new-chat-again"), Computer::new([refused(504, "host_outcome_unknown"), started("s-new")]));
    let mut rt = ready(&dir, &computer);
    tap(&mut rt, "new-session-start");
    until(&mut rt, "it can't tell", |rt| says(rt, "Check again to find out."));
    assert!(!there(&rt, "new-session-again") && !there(&rt, "new-session-start"));
    assert!(rt.find("new-session-check").unwrap().0 > rt.find("new-session-chats").unwrap().0, "checking again is where the main button goes");
    tap(&mut rt, "new-session-check");
    until(&mut rt, "the first chat opens", |rt| rt.state.selected() == Some("s-new"));
    let asked = computer.asked();
    assert_eq!(asked.len(), 2);
    assert!(asked[0].saved && !asked[0].key.is_empty(), "the key is on disk before the request leaves");
    assert_eq!((&asked[0].key, &asked[0].body), (&asked[1].key, &asked[1].body));
    assert!(rt.state.new_session.is_none(), "a chat that started takes the draft with it");
}

#[test]
fn a_start_that_could_make_a_second_chat_always_asks_first() {
    if !phone("a_start_that_could_make_a_second_chat_always_asks_first") {
        return;
    }
    let dir = Dir::new("new-chat-second");
    for (edited, first) in [(true, refused(504, "host_outcome_unknown")), (false, refused(502, "create_unknown"))] {
        let computer = Computer::new([first, started("s-new")]);
        let mut rt = ready(&dir, &computer);
        tap(&mut rt, "new-session-start");
        until(&mut rt, "it can't tell", |rt| says(rt, "can't tell whether this chat started"));
        if edited {
            write(&mut rt, "Fix the build and the tests");
        }
        assert!(!there(&rt, "new-session-check"), "asking again would not find the first one");
        tap(&mut rt, "new-session-again");
        assert!(says(&rt, "If the first one started, you'll have two."));
        assert_eq!(computer.asked().len(), 1, "one tap never starts a second");
        tap(&mut rt, "new-session-again-ask-keep");
        assert_eq!(computer.asked().len(), 1);
        tap(&mut rt, "new-session-again");
        tap(&mut rt, "new-session-again-ask-act");
        until(&mut rt, "the second opens", |rt| rt.state.selected() == Some("s-new"));
        let asked = computer.asked();
        assert!(asked.len() == 2 && asked[0].key != asked[1].key);
    }
}

#[test]
fn closing_the_app_while_a_chat_starts_comes_back_as_not_known_and_never_as_ready() {
    if !phone("closing_the_app_while_a_chat_starts_comes_back_as_not_known_and_never_as_ready") {
        return;
    }
    let (dir, computer) = (Dir::new("new-chat-closed"), Computer::new([]));
    let mut rt = ready(&dir, &computer);
    tap(&mut rt, "new-session-start");
    until(&mut rt, "it is asked", |_| computer.asked().len() == 1);
    assert!(says(&rt, "Starting…") && !there(&rt, "new-session-more"), "nothing pretends to cancel it");
    drop(rt);
    computer.replies.lock().unwrap().push_back(started("s-new"));
    let mut rt = relaunched(&dir, &computer);
    assert_eq!(message(&rt), "Fix the build");
    assert!(!there(&rt, "new-session-start") && says(&rt, "Check again to find out."), "{}", words(&rt));
    tap(&mut rt, "new-session-check");
    until(&mut rt, "the first chat opens", |rt| rt.state.selected() == Some("s-new"));
    let asked = computer.asked();
    assert_eq!((&asked[0].key, &asked[0].body), (&asked[1].key, &asked[1].body));
}

#[test]
fn a_draft_and_its_options_survive_a_relaunch() {
    if !phone("a_draft_and_its_options_survive_a_relaunch") {
        return;
    }
    let (dir, computer) = (Dir::new("new-chat-kept"), Computer::new([]));
    let mut rt = ready(&dir, &computer);
    tap(&mut rt, "new-session-options");
    tap(&mut rt, "new-session-permission");
    tap(&mut rt, "new-session-permission-1");
    tap(&mut rt, "new-session-copy");
    tap(&mut rt, "new-session-options-sheet-close");
    let wrote = new_session::payload_for_test(&rt.state);
    assert_eq!((&wrote["permissionMode"], &wrote["isolation"]), (&json!("plan"), &json!("worktree")));
    rt.update(|s, _| crate::over::layout::save_now(s).unwrap());
    drop(rt);
    let mut rt = relaunched(&dir, &computer);
    assert_eq!(new_session::payload_for_test(&rt.state), wrote);
    assert!(says(&rt, "Claude, plan mode, separate copy"), "{}", words(&rt));
    tap(&mut rt, "new-session-more");
    tap(&mut rt, "new-session-discard");
    tap(&mut rt, "new-session-discard-ask-act");
    rt.update(|s, _| crate::over::layout::save_now(s).unwrap());
    assert_eq!(serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(layout_file()).unwrap()).unwrap()["newChat"], serde_json::Value::Null);
}

#[test]
fn nothing_is_sent_when_it_could_not_be_saved_first() {
    if !phone("nothing_is_sent_when_it_could_not_be_saved_first") {
        return;
    }
    let (dir, computer) = (Dir::new("new-chat-full"), Computer::new([started("s-new")]));
    let mut rt = ready(&dir, &computer);
    let folder = layout_file().parent().unwrap().to_path_buf();
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
    std::fs::write(&folder, "in the way").unwrap();
    tap(&mut rt, "new-session-start");
    until(&mut rt, "it says so", |rt| says(rt, "so nothing was sent."));
    assert!(computer.asked().is_empty());
    assert_eq!(message(&rt), "Fix the build");
    std::fs::remove_file(&folder).unwrap();
    tap(&mut rt, "new-session-start");
    until(&mut rt, "it starts once it can be saved", |rt| rt.state.selected() == Some("s-new"));
    assert_eq!(computer.asked().len(), 1);
}

#[test]
fn a_first_message_that_failed_waits_in_the_started_chats_box() {
    if !phone("a_first_message_that_failed_waits_in_the_started_chats_box") {
        return;
    }
    let dir = Dir::new("new-chat-halted");
    for (button, opens) in [("new-session-open", true), ("new-session-another", false)] {
        for already in ["", "And update the notes"] {
            let computer = Computer::new([halted("b")]);
            let mut rt = ready(&dir, &computer);
            rt.update(move |s, _| s.drafts.set("b", already));
            tap(&mut rt, "new-session-start");
            until(&mut rt, "it says what failed", |rt| says(rt, "its first message failed"));
            tap(&mut rt, button);
            let kept = draft(&rt, "b");
            assert!(kept.contains("Fix the build") && kept.contains(already), "{button}: {kept:?}");
            if opens {
                assert_eq!(rt.state.selected(), Some("b"));
            } else {
                assert!(message(&rt).is_empty() && rt.state.new_session.is_some());
            }
        }
    }
}

#[test]
fn a_message_that_may_not_have_arrived_waits_in_the_open_chat_with_a_warning() {
    if !phone("a_message_that_may_not_have_arrived_waits_in_the_open_chat_with_a_warning") {
        return;
    }
    let in_doubt = (409, json!({"error": {"code": "action_outcome_unknown", "message": "no"}, "sessionId": "b"}));
    let (dir, computer) = (Dir::new("new-chat-in-doubt"), Computer::new([in_doubt]));
    let mut rt = ready(&dir, &computer);
    tap(&mut rt, "new-session-start");
    until(&mut rt, "the chat opens", |rt| rt.state.selected() == Some("b"));
    assert_eq!(draft(&rt, "b"), "Fix the build");
    assert!(says(&rt, "This chat started, but your message may not have arrived. It's in the box below; check the chat before sending it again."), "{}", words(&rt));
    assert!(!says(&rt, "can't tell whether this chat started"));
    assert_eq!(computer.asked().len(), 1, "nothing is sent twice by itself");
    assert!(rt.state.ov.notice.is_none(), "nothing covers the box");
    rt.update(|s, tx| crate::send(s, tx));
    frames(&mut rt);
    assert!(draft(&rt, "b").is_empty(), "the message went");
    write_in_chat(&mut rt, "And the tests");
    assert!(!there(&rt, "message-in-doubt"), "the warning was about the message that went");
}

#[test]
fn the_warning_about_a_message_in_doubt_can_be_hidden() {
    if !phone("the_warning_about_a_message_in_doubt_can_be_hidden") {
        return;
    }
    let mut rt = opened(&Dir::new("new-chat-hide-doubt"), Screen::Cover.size(), |rt| Screen::Cover.shape(rt), Data::Busy, true);
    rt.update(|s, tx| new_session::open(s, Prefill { folder: "/work/agenthail-phone".into(), ..Default::default() }, tx));
    write(&mut rt, "Fix the build");
    rt.update(|s, _| new_session::outcome_for_test(s, feed::create::Outcome::MessageUnknown("a".into())));
    frames(&mut rt);
    tap(&mut rt, "message-in-doubt-close");
    assert!(!there(&rt, "message-in-doubt"));
    assert_eq!(draft(&rt, "a"), "Fix the build");
}

#[test]
fn see_chats_and_back_keep_an_unconfirmed_draft() {
    if !phone("see_chats_and_back_keep_an_unconfirmed_draft") {
        return;
    }
    let (dir, computer) = (Dir::new("new-chat-leave"), Computer::new([refused(504, "host_outcome_unknown")]));
    let mut rt = ready(&dir, &computer);
    tap(&mut rt, "new-session-start");
    until(&mut rt, "it can't tell", |rt| there(rt, "new-session-chats"));
    tap(&mut rt, "new-session-chats");
    assert!(matches!(rt.state.route(), Some(Route::Sessions { .. })));
    from_project(&mut rt, "", "/work/customer-portal");
    assert_eq!(message(&rt), "Fix the build");
    assert!(there(&rt, "new-session-check"), "what happened to the first one is shown before anything else");
    assert_eq!(new_session::payload_for_test(&rt.state)["cwd"], "/work/agenthail-phone");
    tap(&mut rt, "page-back");
    assert!(rt.state.new_session.is_some());
    assert_eq!(message(&rt), "Fix the build");
}

#[test]
fn the_project_new_chat_was_pressed_in_wins_and_the_words_stay() {
    if !phone("the_project_new_chat_was_pressed_in_wins_and_the_words_stay") {
        return;
    }
    let (dir, computer) = (Dir::new("new-chat-project"), Computer::new([]));
    let mut rt = ready(&dir, &computer);
    rt.update(|s, tx| new_session::open(s, Prefill { folder: "/work/marketing-site".into(), ..Default::default() }, tx));
    assert_eq!(new_session::payload_for_test(&rt.state)["cwd"], "/work/agenthail-phone", "Home and search leave a draft where it was");
    from_project(&mut rt, "", "/work/customer-portal");
    assert!(says(&rt, "Customer portal"), "{}", words(&rt));
    assert_eq!(new_session::payload_for_test(&rt.state)["cwd"], "/work/customer-portal");
    tap(&mut rt, "new-session-options");
    tap(&mut rt, "new-session-model");
    tap(&mut rt, "new-session-model-1");
    tap(&mut rt, "new-session-options-sheet-close");
    assert!(says(&rt, "Claude, Opus"));
    from_project(&mut rt, "h2", "/work/on-the-server");
    until(&mut rt, "the other computer's choices load", |rt| says(rt, "Claude, default model"));
    let now = new_session::payload_for_test(&rt.state);
    assert_eq!((&now["host"], &now["cwd"], &now["message"], now.get("model")), (&json!("h2"), &json!("/work/on-the-server"), &json!("Fix the build"), None));
    assert!(says(&rt, "Build server"));
    from_project(&mut rt, "h3", "/work/elsewhere");
    until(&mut rt, "it says the project's computer is away", |rt| says(rt, "MacBook Pro isn't connected."));
    assert_eq!(new_session::payload_for_test(&rt.state)["host"], "h3", "it never moves to another computer by itself");
}

#[test]
fn discarding_asks_before_words_are_lost() {
    if !phone("discarding_asks_before_words_are_lost") {
        return;
    }
    let (dir, computer) = (Dir::new("new-chat-discard"), Computer::new([]));
    let mut rt = ready(&dir, &computer);
    tap(&mut rt, "new-session-more");
    tap(&mut rt, "new-session-discard");
    tap(&mut rt, "new-session-discard-ask-keep");
    assert_eq!(message(&rt), "Fix the build");
    tap(&mut rt, "new-session-more");
    tap(&mut rt, "new-session-discard");
    tap(&mut rt, "new-session-discard-ask-act");
    assert!(rt.state.new_session.is_none() && !matches!(rt.state.route(), Some(Route::NewSession { .. })));
}

#[test]
fn start_is_off_with_its_reason_while_the_computer_cannot_be_reached() {
    if !phone("start_is_off_with_its_reason_while_the_computer_cannot_be_reached") {
        return;
    }
    let dir = Dir::new("new-chat-unreached");
    for screen in Screen::ALL {
        let mut rt = on(&dir, screen, true, Form::Unreachable);
        keyboard_up(&mut rt, screen);
        let reason = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains("can't be reached right now"))).unwrap_or_else(|| panic!("{}: {}", screen.name(), words(&rt)));
        let start = rt.presented("new-session-start").unwrap().0;
        assert!(reason.rect[1] >= 0.0 && reason.rect[1] + reason.rect[3] <= start[1] + 0.5, "{}", screen.name());
        assert!(start[1] + start[3] <= screen.size().1 - screen.keyboard() + 0.5);
        assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("new-session-start") && e.disabled), "{}", screen.name());
    }
}

#[test]
fn choices_that_did_not_load_can_be_tried_again_and_the_words_stay() {
    if !phone("choices_that_did_not_load_can_be_tried_again_and_the_words_stay") {
        return;
    }
    let (dir, computer) = (Dir::new("new-chat-retry"), Computer::new([]));
    *computer.reads.lock().unwrap() = Some(Form::LoadFailed);
    let mut rt = opened(&dir, COVER, |rt| Screen::Cover.shape(rt), Data::Busy, true);
    let client = computer.client();
    rt.update(move |s, _| {
        (s.fixtures, s.snapshots) = (None, 3);
        s.hosts.connected(client);
    });
    rt.update(|s, tx| new_session::open(s, Prefill::default(), tx));
    until(&mut rt, "it says so plainly", |rt| says(rt, "Couldn't load what Mac mini can start."));
    assert!(!says(&rt, "invalid type") && !says(&rt, "expected"), "{}", words(&rt));
    write(&mut rt, "Fix the build");
    *computer.reads.lock().unwrap() = Some(Form::Ready);
    tap(&mut rt, "new-session-retry");
    until(&mut rt, "the choices load", |rt| says(rt, "Claude, default model"));
    assert_eq!(message(&rt), "Fix the build");
}

#[test]
fn a_project_on_another_computer_can_be_tried_again_when_the_computers_did_not_load() {
    if !phone("a_project_on_another_computer_can_be_tried_again_when_the_computers_did_not_load") {
        return;
    }
    let (dir, computer) = (Dir::new("new-chat-hosts"), Computer::new([]));
    *computer.hosts_lost.lock().unwrap() = true;
    let mut rt = opened(&dir, COVER, |rt| Screen::Cover.shape(rt), Data::Busy, true);
    let client = computer.client();
    rt.update(move |s, _| {
        (s.fixtures, s.snapshots) = (None, 3);
        s.hosts.connected(client);
    });
    from_project(&mut rt, "h2", "/work/on-the-server");
    until(&mut rt, "it offers to try again", |rt| there(rt, "new-session-retry"));
    write(&mut rt, "Fix the build");
    *computer.hosts_lost.lock().unwrap() = false;
    tap(&mut rt, "new-session-retry");
    until(&mut rt, "it can start there", |rt| new_session::place_for_test(&rt.state) == Some(("h2", "Fix the build", true)));
}

#[test]
fn folding_and_turning_keep_the_draft_its_place_and_what_was_open() {
    if !phone("folding_and_turning_keep_the_draft_its_place_and_what_was_open") {
        return;
    }
    let dir = Dir::new("new-chat-fold");
    for arrives in [Arrives::SizeFirst, Arrives::SizeLast] {
        for (from, to) in [(Screen::Upright, Screen::Cover), (Screen::Cover, Screen::Upright), (Screen::Upright, Screen::Sideways)] {
            let mut rt = on(&dir, from, true, Form::Written);
            let before = new_session::payload_for_test(&rt.state);
            tap(&mut rt, "new-session-options");
            reshape_as(&mut rt, to, arrives);
            assert!(there(&rt, "new-session-surface"), "Options stays open");
            tap(&mut rt, "new-session-options-sheet-close");
            assert_eq!(new_session::payload_for_test(&rt.state), before);
            for key in ["new-session-place", "new-session-message", "new-session-start"] {
                let r = rt.presented(key).unwrap_or_else(|| panic!("{key} after {}", to.name())).0;
                assert!(r[1] >= 0.0 && r[0] >= 0.0 && r[0] + r[2] <= to.size().0 && r[1] + r[3] <= to.size().1, "{key} {} to {}: {r:?}", from.name(), to.name());
            }
        }
    }
}
