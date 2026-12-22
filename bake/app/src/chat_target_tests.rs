use std::sync::{Arc, Mutex};

use agenthail_ui::nav::{Event, Route};

use super::*;

pub(super) type Sent = Arc<Mutex<Vec<serde_json::Value>>>;

pub(super) fn daemon() -> (feed::catalog::Client, Sent) {
    use std::io::{BufRead, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let sent: Sent = Arc::new(Mutex::new(Vec::new()));
    let log = sent.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let log = log.clone();
            std::thread::spawn(move || {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                let _ = reader.read_line(&mut first);
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        length = value.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0; length];
                let _ = reader.read_exact(&mut body);
                let reply = if first.starts_with("GET /api/v1/session-settings") {
                    json!({"surface": "claude", "runtimeKind": "claude-host", "model": {"value": "opus"}, "effort": {"value": "high"}, "permission": {"mode": "default"}})
                } else if first.starts_with("GET /api/v1/models") {
                    json!({"models": [{"id": "opus", "displayName": "Opus"}, {"id": "sonnet", "displayName": "Sonnet"}]})
                } else if first.starts_with("POST ") {
                    if let Ok(body) = serde_json::from_slice::<serde_json::Value>(&body) {
                        log.lock().unwrap().push(body);
                    }
                    json!({"ok": true, "result": {"evidence": "transport_accepted"}})
                } else {
                    json!({"items": []})
                }
                .to_string();
                let mut stream = stream;
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
            });
        }
    });
    (feed::catalog::Client::new(&base, "t"), sent)
}

pub(super) fn frames(rt: &mut Runtime<App>, n: usize) {
    for _ in 0..n {
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

pub(super) fn until(rt: &mut Runtime<App>, what: &str, done: impl Fn(&Runtime<App>) -> bool) {
    let started = std::time::Instant::now();
    while !done(rt) {
        assert!(started.elapsed() < WAIT, "{what}");
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(rt, 30);
}

fn press_in(rt: &mut Runtime<App>, menu: &str, words: &str) {
    let inside = format!("/{menu}/");
    let e = rt.elements().into_iter().find(|e| !e.exiting && e.path.contains(&inside) && e.text.as_deref() == Some(words)).unwrap_or_else(|| panic!("{words} is in {menu}"));
    let (x, y) = (e.rect[0] + e.rect[2] / 2.0, e.rect[1] + e.rect[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(rt, 30);
}

fn showing(rt: &Runtime<App>, key: &str) -> bool {
    let inside = format!("/{key}/");
    rt.elements().iter().any(|e| !e.exiting && (e.key.as_deref() == Some(key) || e.path.contains(&inside)))
}

fn on_chat_a(dir: &Dir) -> (Runtime<App>, Sent) {
    let mut rt = super::text_scale::laid_out(1.0, "session", dir);
    let (client, sent) = daemon();
    rt.update(|s, _| {
        s.hosts.connected(client);
        s.fixtures = None;
        for x in std::sync::Arc::make_mut(&mut s.sessions).iter_mut().filter(|x| x.id == "a") {
            x.capabilities.model = true;
        }
        crate::over::nav::go(s, Route::session("b"));
    });
    frames(&mut rt, 10);
    rt.update(|s, _| crate::over::nav::go(s, Route::session("a")));
    until(&mut rt, "chat a's settings arrive", |rt| crate::ui::session_menu::chips_for(&rt.state, "a").iter().any(|c| c.key == "mode" && c.changeable));
    frames(&mut rt, 20);
    (rt, sent)
}

#[derive(Clone, Copy, Debug)]
enum Opened {
    ChatMenu,
    ModelPicker,
    Confirm,
}

fn open(rt: &mut Runtime<App>, what: Opened) {
    match what {
        Opened::ChatMenu => press(rt, "session-menu-trigger"),
        Opened::ModelPicker => {
            rt.update(|s, _| s.menus.chip = Some(("a".into(), "model")));
            frames(rt, 20);
        }
        Opened::Confirm => {
            rt.update(|s, _| {
                let chip = crate::ui::session_menu::chips_for(s, "a").into_iter().find(|c| c.key == "mode").unwrap();
                let bypass = chip.choices.iter().find(|c| c.id == "bypassPermissions").unwrap().clone();
                crate::ui::session_menu::choose(s, "a", &chip, &bypass);
            });
            frames(rt, 20);
        }
    }
    let key = match what {
        Opened::ChatMenu => "session-menu-menu",
        Opened::ModelPicker => "chip-model-menu",
        Opened::Confirm => "confirm-switch",
    };
    assert!(showing(rt, key), "{what:?} opens on chat a");
}

#[test]
fn a_chat_menu_picker_or_confirm_closes_when_the_person_leaves_its_chat() {
    if !isolated("chat_target::a_chat_menu_picker_or_confirm_closes_when_the_person_leaves_its_chat") {
        return;
    }
    for what in [Opened::ChatMenu, Opened::ModelPicker, Opened::Confirm] {
        for leave in [Event::NewTab(Route::session("b")), Event::Back] {
            let dir = Dir::new("chat-target-leave");
            let (mut rt, sent) = on_chat_a(&dir);
            open(&mut rt, what);
            rt.update(|s, _| crate::over::nav::send(s, leave.clone()));
            frames(&mut rt, 30);
            assert_eq!(rt.state.route(), Some(&Route::session("b")), "{what:?}, {leave:?}: chat b is shown");
            let m = &rt.state.menus;
            assert!(m.open.is_none() && m.chip.is_none() && m.confirm.is_none(), "{what:?}, {leave:?}: what was open for chat a closes");
            for key in ["session-menu-menu", "chip-model-menu", "confirm-switch"] {
                assert!(!showing(&rt, key), "{what:?}, {leave:?}: {key} is gone from chat b's screen");
            }
            frames(&mut rt, 20);
            assert!(sent.lock().unwrap().is_empty(), "{what:?}, {leave:?}: nothing was sent: {:?}", sent.lock().unwrap());
        }
    }
}

fn moved(rt: &mut Runtime<App>) {
    rt.update(|s, _| {
        let rename = |all: &mut std::sync::Arc<Vec<feed::catalog::Session>>| {
            for x in std::sync::Arc::make_mut(all).iter_mut().filter(|x| x.id == "a") {
                x.id = "a2".into();
            }
        };
        rename(&mut s.sessions);
        rename(&mut s.ov.d.sessions);
        crate::follow_rekeys(s, [("a".to_string(), "a2".to_string())]);
    });
    frames(rt, 30);
}

fn acted_on(sent: &Sent) -> Vec<String> {
    sent.lock().unwrap().iter().filter_map(|b| b["sessionId"].as_str().map(String::from)).collect()
}

#[test]
fn a_chat_menu_open_while_its_chat_moves_acts_on_the_moved_chat() {
    if !isolated("chat_target::a_chat_menu_open_while_its_chat_moves_acts_on_the_moved_chat") {
        return;
    }
    let dir = Dir::new("chat-target-menu-moves");
    let (mut rt, sent) = on_chat_a(&dir);
    open(&mut rt, Opened::ChatMenu);
    moved(&mut rt);
    if showing(&rt, "session-menu-menu") {
        press_in(&mut rt, "session-menu-menu", "Pin");
        until(&mut rt, "the pin is sent", |_| !sent.lock().unwrap().is_empty());
        assert_eq!(acted_on(&sent), ["a2"], "the pin goes to the chat under its new id");
    } else {
        assert!(rt.state.menus.open.is_none(), "or the menu closes");
    }
}

#[test]
fn a_permission_confirm_open_while_its_chat_moves_switches_the_moved_chat() {
    if !isolated("chat_target::a_permission_confirm_open_while_its_chat_moves_switches_the_moved_chat") {
        return;
    }
    let dir = Dir::new("chat-target-confirm-moves");
    let (mut rt, sent) = on_chat_a(&dir);
    open(&mut rt, Opened::Confirm);
    moved(&mut rt);
    if showing(&rt, "confirm-switch") {
        press(&mut rt, "confirm-switch");
        until(&mut rt, "the switch is sent", |_| !sent.lock().unwrap().is_empty());
        assert_eq!(acted_on(&sent), ["a2"], "the switch goes to the chat under its new id");
    } else {
        assert!(rt.state.menus.confirm.is_none(), "or the dialog closes");
    }
}

#[test]
fn a_model_picker_open_while_its_chat_moves_sets_the_moved_chat() {
    if !isolated("chat_target::a_model_picker_open_while_its_chat_moves_sets_the_moved_chat") {
        return;
    }
    let dir = Dir::new("chat-target-picker-moves");
    let (mut rt, sent) = on_chat_a(&dir);
    open(&mut rt, Opened::ModelPicker);
    moved(&mut rt);
    if showing(&rt, "chip-model-menu") {
        press_in(&mut rt, "chip-model-menu", "Sonnet");
        until(&mut rt, "the model is sent", |_| !sent.lock().unwrap().is_empty());
        assert_eq!(acted_on(&sent), ["a2"], "the model goes to the chat under its new id");
    } else {
        assert!(rt.state.menus.chip.is_none(), "or the picker closes");
    }
}

fn composer(rt: &Runtime<App>) -> String {
    rt.state.composer.text.clone()
}

fn typed(rt: &mut Runtime<App>, words: &str) {
    let words = words.to_string();
    rt.update(move |s, _| crate::ui::paste::set_composer(s, &words));
    frames(rt, 5);
}

fn to(rt: &mut Runtime<App>, ev: Event) {
    rt.update(move |s, _| crate::over::nav::send(s, ev.clone()));
    frames(rt, 30);
}

fn messages(sent: &Sent) -> Vec<(String, String)> {
    sent.lock().unwrap().iter().filter(|b| b["action"] == "send").map(|b| (b["sessionId"].as_str().unwrap_or_default().to_string(), b["message"].as_str().unwrap_or_default().to_string())).collect()
}

#[test]
fn the_lead_box_and_another_chat_keep_their_own_drafts_and_send_only_to_their_own_chat() {
    if !isolated("chat_target::the_lead_box_and_another_chat_keep_their_own_drafts_and_send_only_to_their_own_chat") {
        return;
    }
    let dir = Dir::new("chat-target-drafts");
    let mut rt = super::lead_chat::lead_chat(&dir, json!({}), false, (1440.0, 900.0));
    let (client, sent) = daemon();
    rt.update(|s, _| {
        s.hosts.connected(client);
        s.fixtures = None;
        for x in std::sync::Arc::make_mut(&mut s.sessions).iter_mut().filter(|x| x.id == "w3") {
            x.capabilities.send = true;
        }
    });
    to(&mut rt, Event::Go(Route::project("p1")));
    assert!(rt.find("composer-box").is_some(), "the project's Overview has the lead's box");
    typed(&mut rt, "for the lead");

    to(&mut rt, Event::Go(Route::session("w3")));
    assert_eq!(composer(&rt), "", "another chat starts with its own empty box");
    typed(&mut rt, "for w3");

    to(&mut rt, Event::Go(Route::session("lead")));
    assert_eq!(composer(&rt), "for the lead", "the lead's own chat holds what was typed to it from the project");

    to(&mut rt, Event::Back);
    assert_eq!(composer(&rt), "for w3", "back on w3, its draft is kept");
    to(&mut rt, Event::Back);
    assert_eq!(rt.state.route(), Some(&Route::project("p1")));
    assert_eq!(composer(&rt), "for the lead", "back on the project, the lead box draft is kept");

    press(&mut rt, "send");
    until(&mut rt, "the lead box sends", |_| messages(&sent).len() == 1);
    to(&mut rt, Event::Go(Route::session("w3")));
    assert_eq!(composer(&rt), "for w3", "sending the lead box leaves w3's draft alone");
    press(&mut rt, "send");
    until(&mut rt, "w3 sends", |_| messages(&sent).len() == 2);
    frames(&mut rt, 30);
    assert_eq!(messages(&sent), [("lead".to_string(), "for the lead".to_string()), ("w3".to_string(), "for w3".to_string())], "each draft went only to its own chat");
}
