//! Messages are saved before they go. What becomes of them when that fails, or when nobody knows whether it did.
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use super::*;

/// A server that takes every message, and what it's sent.
fn takes_messages() -> (feed::host::Endpoint, Receiver<String>) {
    use std::io::{BufRead, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = feed::host::Endpoint::new(&format!("http://{}", listener.local_addr().unwrap()), feed::host::TokenSource::Given("t".into()));
    let (heard, requests) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let (mut all, mut line, mut length) = (String::new(), String::new(), 0);
            while reader.read_line(&mut line).unwrap_or(0) > 2 {
                if let Some((_, n)) = line.trim_end().split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("content-length")) {
                    length = n.trim().parse().unwrap_or(0);
                }
                all += &line;
                line.clear();
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            all += &String::from_utf8_lossy(&body);
            if all.contains("\"message\"") {
                let _ = heard.send(all);
            }
            let _ = (&stream).write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
        }
    });
    (endpoint, requests)
}

fn opened(dir: &Dir) -> (Runtime<App>, Receiver<String>) {
    let (endpoint, requests) = takes_messages();
    let mut rt = runtime(app(sessions(&["a", "b"]), dir), (1440.0, 900.0));
    rt.update(|s, _| {
        let client = endpoint.client().unwrap();
        s.hosts = feed::host::Hosts::at(endpoint);
        s.hosts.connected(client);
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("b"));
    });
    settle(&mut rt);
    (rt, requests)
}

fn says(s: &mut App, words: &str, tx: &mut rune::Tx) {
    crate::ui::paste::set_composer(s, words);
    crate::send(s, tx);
}

/// Holds the layout's writer: it opens this pipe to write, and stays there until someone reads.
struct HeldWriter(std::path::PathBuf);

impl HeldWriter {
    fn new() -> HeldWriter {
        let folder = std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Application Support/Agenthail");
        std::fs::create_dir_all(&folder).unwrap();
        let pipe = folder.join("layout.json.next");
        let _ = std::fs::remove_file(&pipe);
        assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        HeldWriter(pipe)
    }

    /// Lets go of it, and says what it had to write.
    fn let_go(self) -> String {
        std::fs::read_to_string(&self.0).unwrap()
    }
}

/// Runs the app until this holds. Each frame has to come back at once, with what's typed in it.
fn runs(rt: &mut Runtime<App>, what: &str, secs: u64, mut done: impl FnMut(&mut App) -> bool) {
    let started = Instant::now();
    let mut typed = 0;
    loop {
        let frame = Instant::now();
        let mut is_done = false;
        rt.update(|s, _| {
            // Tried again sooner than a person would wait.
            s.clock += 0.05;
            typed += 1;
            crate::ui::paste::set_composer(s, &format!("typing {typed}"));
            is_done = done(s);
        });
        rt.frame(DT);
        assert_eq!(crate::ui::paste::draft(&rt.state), format!("typing {typed}"));
        assert!(frame.elapsed() < Duration::from_secs(1), "the app stood still for {:?} before {what}", frame.elapsed());
        if is_done {
            return;
        }
        assert!(started.elapsed().as_secs() < secs, "never came to {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn messages_a_slow_disk_holds_up_go_by_themselves_once_each_and_in_order_and_the_app_never_waits_for_them() {
    if !isolated("slow_disk::messages_a_slow_disk_holds_up_go_by_themselves_once_each_and_in_order_and_the_app_never_waits_for_them") {
        return;
    }
    let dir = Dir::new("slow-disk");
    let (mut rt, requests) = opened(&dir);
    let writer = HeldWriter::new();
    let mut keys = Vec::new();
    rt.update(|s, tx| {
        s.ov.persist = true;
        says(s, "first", tx);
        assert_eq!(crate::ui::paste::draft(s), "", "it's on its way, not back in the box");
        says(s, "second", tx);
        assert_eq!(crate::ui::paste::draft(s), "");
        keys = s.unsent.list("b").iter().map(|u| (u.text.clone(), u.key.clone())).collect();
    });
    assert_eq!(keys.iter().map(|(text, _)| text.as_str()).collect::<Vec<_>>(), ["first", "second"]);
    for again in 1..=2 {
        runs(&mut rt, &format!("try {again}"), 30, |s| crate::sending(s, "b"));
        assert_eq!(rt.state.in_flight["b"].iter().map(|u| u.key.as_str()).collect::<Vec<_>>(), [keys[0].1.as_str()], "the first one's tried first, as itself");
        runs(&mut rt, &format!("the end of try {again}"), 30, |s| !crate::sending(s, "b"));
        assert_eq!(rt.state.unsent.list("b").iter().map(|u| u.key.clone()).collect::<Vec<_>>(), keys.iter().map(|(_, key)| key.clone()).collect::<Vec<_>>(), "both keep their place");
    }
    assert!(requests.try_recv().is_err(), "nothing goes before it's saved");
    assert!(writer.let_go().contains(&keys[0].1));
    let mut got = Vec::new();
    runs(&mut rt, "both going", 60, |_| {
        got.extend(requests.try_iter());
        got.len() >= 2
    });
    runs(&mut rt, "nothing left to go", 30, |s| s.unsent.list("b").is_empty() && s.in_flight.values().all(|waiting| waiting.is_empty()));
    std::thread::sleep(Duration::from_millis(300));
    rt.frame(DT);
    got.extend(requests.try_iter());
    assert_eq!(got.len(), 2, "each goes once: {got:?}");
    for ((text, key), request) in keys.iter().zip(&got) {
        assert!(request.contains(&format!("\"{text}\"")) && request.contains(key.as_str()), "{text} goes in its turn, as itself: {request}");
    }
}

#[test]
fn a_message_that_surely_wasnt_saved_goes_back_in_the_box() {
    if !isolated("slow_disk::a_message_that_surely_wasnt_saved_goes_back_in_the_box") {
        return;
    }
    let dir = Dir::new("full-disk");
    let (mut rt, requests) = opened(&dir);
    // A folder where the writer's file goes, so nothing can be written there.
    let folder = std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Application Support/Agenthail/layout.json.next");
    std::fs::create_dir_all(folder).unwrap();
    rt.update(|s, tx| {
        s.ov.persist = true;
        says(s, "first", tx);
        assert_eq!(crate::ui::paste::draft(s), "first");
        assert!(s.unsent.list("b").iter().all(|u| !u.maybe_delivered && u.error.contains("couldn't be saved first")));
    });
    for _ in 0..100 {
        rt.update(|s, _| s.clock += 0.05);
        rt.frame(DT);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(requests.try_recv().is_err(), "it doesn't go by itself");
}

#[test]
fn messages_sent_together_wait_out_a_slow_disk_and_go_to_the_id_their_chat_has_then() {
    if !isolated("slow_disk::messages_sent_together_wait_out_a_slow_disk_and_go_to_the_id_their_chat_has_then") {
        return;
    }
    let dir = Dir::new("slow-disk-together");
    let (mut rt, requests) = opened(&dir);
    let writer = HeldWriter::new();
    let mut keys = Vec::new();
    rt.update(|s, tx| {
        s.ov.persist = true;
        // As a plugin sends them.
        let both = vec![("b".to_string(), "first".to_string()), ("b".to_string(), "second".to_string())];
        assert_eq!(crate::send_together(s, both, tx), Ok(vec![true, true]));
        assert!(s.redeliver_due_for_test("b").is_some_and(|due| due - s.clock <= 1.0), "one slow save counts once");
        keys = s.unsent.list("b").iter().map(|u| (u.text.clone(), u.key.clone())).collect();
    });
    assert_eq!(keys.iter().map(|(text, _)| text.as_str()).collect::<Vec<_>>(), ["first", "second"]);
    let mut chat = "b";
    for (again, new) in [(1, "b2"), (2, "b3")] {
        runs(&mut rt, &format!("try {again}"), 30, |s| crate::sending(s, chat));
        // The chat gets a new id while the save is waited for.
        rt.update(|s, _| {
            crate::follow_rekeys(s, [(chat.to_string(), new.to_string())]);
        });
        chat = new;
        assert_eq!(rt.state.in_flight[chat].iter().map(|u| u.key.as_str()).collect::<Vec<_>>(), [keys[0].1.as_str()], "the first one's tried first, as itself");
        if again == 1 {
            runs(&mut rt, "the end of try 1", 30, |s| !crate::sending(s, chat));
            assert_eq!(rt.state.unsent.list(chat).iter().map(|u| u.key.clone()).collect::<Vec<_>>(), keys.iter().map(|(_, key)| key.clone()).collect::<Vec<_>>(), "both keep their place");
        }
    }
    assert!(requests.try_recv().is_err(), "nothing goes before it's saved");
    let saved = writer.let_go();
    assert!(keys.iter().all(|(_, key)| saved.contains(key)));
    let mut got = Vec::new();
    runs(&mut rt, "both going", 60, |_| {
        got.extend(requests.try_iter());
        got.len() >= 2
    });
    std::thread::sleep(Duration::from_millis(300));
    rt.frame(DT);
    got.extend(requests.try_iter());
    assert_eq!(got.len(), 2, "each goes once: {got:?}");
    for ((text, key), request) in keys.iter().zip(&got) {
        assert!(request.contains("\"b3\"") && !request.contains("\"b2\"") && !request.contains("\"b\""), "it goes to the chat's id now: {request}");
        assert!(request.contains(&format!("\"{text}\"")) && request.contains(key.as_str()), "{text} goes in its turn, as itself: {request}");
    }
}
