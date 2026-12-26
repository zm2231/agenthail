use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use feed::source::Message;
use serde_json::Value;

use super::redraw::{live_pane, said};
use super::*;
use crate::history::Loading;

#[derive(Default)]
struct Bodies {
    texts: HashMap<String, (String, u64)>,
    piece: usize,
    script: HashMap<String, VecDeque<(u16, Value)>>,
    held: HashMap<String, std::sync::mpsc::Receiver<()>>,
    asked: Vec<String>,
    more: std::collections::HashSet<String>,
    started: Vec<(String, std::time::Instant)>,
}

impl Bodies {
    fn answer(this: &Mutex<Bodies>, path: &str) -> (u16, Value) {
        let Some(query) = path.strip_prefix("/api/v1/session-stream-body?") else { return (200, json!({})) };
        let q: HashMap<String, String> = query.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), v.replace("%2F", "/"))).collect();
        let r = q["ref"].clone();
        let gate = {
            let mut b = this.lock().unwrap();
            b.asked.push(path.to_string());
            if q["start"] == "0" || !b.more.contains(&r) {
                b.started.push((r.clone(), std::time::Instant::now()));
            }
            if let Some(reply) = b.script.get_mut(&r).and_then(VecDeque::pop_front) {
                b.more.remove(&r);
                return reply;
            }
            b.held.remove(&r)
        };
        let answered = |b: &mut Bodies| {
            let (text, version) = b.texts[&r].clone();
            let start: usize = q["start"].parse().unwrap();
            if q.get("version").is_some_and(|v| *v != version.to_string()) {
                b.more.remove(&r);
                return (409, json!({"error": {"code": "body_rewritten", "message": "rewritten"}, "version": version, "total": text.len()}));
            }
            if start > text.len() {
                b.more.remove(&r);
                return (400, json!({"error": {"code": "invalid_range", "message": "The body range is invalid."}}));
            }
            let end = (start + b.piece).min(text.len());
            if end < text.len() {
                b.more.insert(r.clone());
            } else {
                b.more.remove(&r);
            }
            (200, json!({"sessionId": "a", "bodyRef": r, "version": version, "start": start, "end": end, "total": text.len(), "body": &text[start..end], "truncated": end < text.len()}))
        };
        let early = answered(&mut this.lock().unwrap());
        match gate {
            Some(gate) => {
                let _ = gate.recv();
                early
            }
            None => early,
        }
    }

    fn asked_for(this: &Mutex<Bodies>, r: &str) -> Vec<String> {
        let enc = r.replace('/', "%2F");
        this.lock().unwrap().asked.iter().filter(|p| p.contains(&format!("ref={enc}&"))).cloned().collect()
    }
}

fn serving(bodies: Arc<Mutex<Bodies>>) -> feed::catalog::Client {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let bodies = bodies.clone();
            std::thread::spawn(move || {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap_or_default();
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                        break;
                    }
                }
                let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
                let (code, reply) = Bodies::answer(&bodies, &path);
                let reply = reply.to_string();
                let mut stream = stream;
                let _ = write!(stream, "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
            });
        }
    });
    feed::catalog::Client::new(&base, "t")
}

fn full(id: &str, n: usize) -> String {
    let mut text = format!("{id}: ");
    while text.len() < n {
        text.push_str("0123456789abcdef");
    }
    text.truncate(n);
    text
}

fn call(n: usize, result: Value) -> Value {
    json!([{"id": format!("c{n}"), "kind": "toolCall", "title": "Bash", "text": format!("run {n}"), "callId": format!("k{n}")}, result])
}

fn cut(n: usize, text: &str, version: u64) -> Value {
    json!({"id": format!("r{n}"), "kind": "toolResult", "text": &text[..1024], "truncated": true, "bodyRef": format!("ref/{n}"), "version": version, "callId": format!("k{n}")})
}

fn wait(rt: &mut Runtime<App>, what: &str, done: impl Fn(&App) -> bool) {
    let started = std::time::Instant::now();
    while !done(&rt.state) {
        assert!(started.elapsed() < WAIT, "{what}");
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    for _ in 0..4 {
        rt.frame(DT);
    }
}

fn press(rt: &mut Runtime<App>, key: &str) {
    rt.frame(DT);
    rt.settle_all();
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_move(x, y);
    rt.frame(DT);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
}

fn open_row(rt: &mut Runtime<App>, n: usize) {
    let (block, entry) = rt.state.panes["a"]
        .blocks
        .iter()
        .find_map(|b| match &b.kind {
            feed::blocks::Kind::Work(w) => w.entries.iter().find(|e| e.id() == format!("c{n}")).map(|e| (b.id.clone(), e.id().to_string())),
            _ => None,
        })
        .unwrap_or_else(|| panic!("call {n} is in a work row"));
    if !rt.state.open.contains(&block) {
        rt.update(|s, _| {
            s.open.insert(block.clone());
            let mut counter = s.counter;
            for pane in s.panes.values_mut() {
                pane.bump(&block, &mut counter);
            }
            s.counter = counter;
        });
    }
    press(rt, &format!("entry-{entry}"));
}

fn item(rt: &Runtime<App>, n: usize) -> feed::Item {
    rt.state.panes["a"].transcript.item(&format!("r{n}")).cloned().unwrap()
}

fn copied(rt: &Runtime<App>) -> Option<String> {
    rt.copy_request.as_ref().map(|c| c.content().text().to_string())
}

fn note(rt: &Runtime<App>, n: usize) -> Option<(String, bool)> {
    match rt.state.panes["a"].expanding.get(&format!("r{n}")) {
        Some(Loading::Missed(m)) => Some((m.note.clone(), m.retry)),
        _ => None,
    }
}

fn chat(dir: &Dir, bodies: &Arc<Mutex<Bodies>>) -> (Runtime<App>, feed::wake::Sender<Message>) {
    let client = serving(bodies.clone());
    let mut app = app(sessions(&["a", "b"]), dir);
    app.fixtures = None;
    let mut rt = runtime(app, (1440.0, 2400.0));
    rt.update(|s, _| {
        s.hosts.connected(client);
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("a"));
    });
    let a = live_pane(&mut rt, "a");
    a.send(Message::CaughtUp).unwrap();
    (rt, a)
}

fn reads(bodies: &Mutex<Bodies>, r: &str) -> Vec<std::time::Instant> {
    bodies.lock().unwrap().started.iter().filter(|(x, _)| x == r).map(|(_, at)| *at).collect()
}

fn run_for(rt: &mut Runtime<App>, ms: u64, mut each: impl FnMut(&Runtime<App>)) {
    let until = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    while std::time::Instant::now() < until {
        rt.frame(DT);
        each(rt);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn an_open_result_that_keeps_growing_never_shrinks_and_reads_at_most_once_a_second() {
    if !isolated("cut_results::an_open_result_that_keeps_growing_never_shrinks_and_reads_at_most_once_a_second") {
        return;
    }
    let bodies = Arc::new(Mutex::new(Bodies { piece: 256 << 10, ..Default::default() }));
    let dir = Dir::new("cut-growing");
    let (mut rt, a) = chat(&dir, &bodies);
    let first = full("r1", 8 << 10);
    bodies.lock().unwrap().texts.insert("ref/1".into(), (first.clone(), 1));
    a.send(said(1, call(1, cut(1, &first, 2)))).unwrap();
    wait(&mut rt, "the result arrives", |s| s.panes["a"].transcript.item("r1").is_some());
    open_row(&mut rt, 1);
    wait(&mut rt, "it loads whole", |s| s.panes["a"].transcript.item("r1").is_some_and(|i| !i.truncated));
    run_for(&mut rt, 300, |_| {});
    let mut shown = item(&rt, 1).text.len();
    let mut last = first;
    let mut pressed = String::new();
    for step in 0..20u64 {
        last = full("r1", (8 << 10) + (step as usize + 1) * (2 << 10));
        bodies.lock().unwrap().texts.insert("ref/1".into(), (last.clone(), 1));
        a.send(said(2 + step, json!([cut(1, &last, 3 + step)]))).unwrap();
        run_for(&mut rt, 100, |rt| {
            let now = item(rt, 1).text.len();
            assert!(now >= shown, "the open output never falls back to its start: {now} after {shown}");
            shown = now;
        });
        if step == 9 {
            pressed = last.clone();
            press(&mut rt, "copy-r1");
        }
    }
    wait(&mut rt, "the finished output loads whole", |s| s.panes["a"].transcript.item("r1").is_some_and(|i| i.text == last));
    run_for(&mut rt, 1500, |_| {});
    let started = reads(&bodies, "ref/1");
    let gaps: Vec<std::time::Duration> = started.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(started.len() >= 3, "a read when opened, more while it grew, and one after: {gaps:?}");
    assert!(gaps.iter().all(|g| *g >= std::time::Duration::from_secs(1)), "each read starts a second or more after the last one: {gaps:?}");
    assert_eq!(item(&rt, 1).text, last);
    let starts: Vec<usize> = Bodies::asked_for(&bodies, "ref/1").iter().map(|p| p.split("start=").nth(1).and_then(|v| v.split('&').next()).unwrap().parse().unwrap()).collect();
    assert!(starts[0] == 0 && starts[1..].iter().all(|s| *s >= 8 << 10), "only the first read takes it from the start; later ones ask for what it grew by: {starts:?}");
    let copy = copied(&rt).unwrap_or_default();
    assert!(copy.len() >= pressed.len() && last.starts_with(&copy), "Copy gives at least all the output there was when pressed: {} of {}", copy.len(), pressed.len());
}

struct Growing {
    n: usize,
    seq: u64,
    version: u64,
    size: usize,
}

impl Growing {
    fn step(&mut self, a: &feed::wake::Sender<Message>, bodies: &Mutex<Bodies>) -> String {
        self.size += 2 << 10;
        let text = full(&format!("r{}", self.n), self.size);
        bodies.lock().unwrap().texts.insert(format!("ref/{}", self.n), (text.clone(), 1));
        a.send(said(self.seq, json!([cut(self.n, &text, self.version)]))).unwrap();
        self.seq += 1;
        self.version += 1;
        text
    }
}

fn window_turn(s: &mut App, win: &mut Runtime<App>, key: &str) {
    std::mem::swap(s, &mut win.state);
    crate::ui::window::on_enter(&mut win.state, Some(key));
    win.frame(DT);
    crate::ui::window::on_leave(&mut win.state, Some(key));
    std::mem::swap(s, &mut win.state);
}

fn work_block(rt: &Runtime<App>, n: usize) -> String {
    rt.state.panes["a"].blocks.iter().find(|b| matches!(&b.kind, feed::blocks::Kind::Work(w) if w.entries.iter().any(|e| e.id() == format!("c{n}")))).map(|b| b.id.clone()).unwrap()
}

fn set_open(rt: &mut Runtime<App>, key: &str, open: bool) {
    let key = key.to_string();
    rt.update(move |s, _| {
        if open {
            s.open.insert(key.clone());
        } else {
            s.open.remove(&key);
        }
        let mut counter = s.counter;
        for pane in s.panes.values_mut() {
            pane.bump(&key, &mut counter);
        }
        s.counter = counter;
    });
}

#[test]
fn a_growing_result_reads_only_while_its_row_is_on_screen() {
    if !isolated("cut_results::a_growing_result_reads_only_while_its_row_is_on_screen") {
        return;
    }
    let bodies = Arc::new(Mutex::new(Bodies { piece: 256 << 10, ..Default::default() }));
    let dir = Dir::new("cut-hidden");
    let (mut rt, a) = chat(&dir, &bodies);
    let first = full("r1", 8 << 10);
    bodies.lock().unwrap().texts.insert("ref/1".into(), (first.clone(), 1));
    let mut calls = call(1, cut(1, &first, 2)).as_array().unwrap().clone();
    for n in [20, 21] {
        calls.extend(call(n, json!({"id": format!("r{n}"), "kind": "toolResult", "text": "done", "callId": format!("k{n}")})).as_array().unwrap().clone());
    }
    a.send(said(1, Value::Array(calls))).unwrap();
    wait(&mut rt, "the result arrives", |s| s.panes["a"].transcript.item("r1").is_some());
    open_row(&mut rt, 1);
    wait(&mut rt, "it loads whole", |s| s.panes["a"].transcript.item("r1").is_some_and(|i| !i.truncated));
    run_for(&mut rt, 300, |_| {});
    let mut growing = Growing { n: 1, seq: 2, version: 3, size: 8 << 10 };
    let mut last = String::new();
    let whole = |last: &str| {
        let last = last.to_string();
        move |s: &App| s.panes["a"].transcript.item("r1").is_some_and(|i| i.text == last)
    };

    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("b")));
    run_for(&mut rt, 300, |_| {});
    let before = reads(&bodies, "ref/1").len();
    for _ in 0..8 {
        last = growing.step(&a, &bodies);
        run_for(&mut rt, 150, |_| {});
    }
    run_for(&mut rt, 1200, |_| {});
    assert_eq!(reads(&bodies, "ref/1").len(), before, "a chat switched away reads nothing while its output grows");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("a")));
    wait(&mut rt, "coming back brings it up to date", whole(&last));
    run_for(&mut rt, 1500, |_| {});
    assert_eq!(reads(&bodies, "ref/1").len(), before + 1, "once");

    let block = work_block(&rt, 1);
    assert!(rt.state.panes["a"].blocks.iter().any(|b| b.id == block && matches!(&b.kind, feed::blocks::Kind::Work(w) if w.folds)), "the work row folds");
    set_open(&mut rt, &block, false);
    run_for(&mut rt, 300, |_| {});
    let before = reads(&bodies, "ref/1").len();
    for _ in 0..8 {
        last = growing.step(&a, &bodies);
        run_for(&mut rt, 150, |_| {});
    }
    run_for(&mut rt, 1200, |_| {});
    assert_eq!(reads(&bodies, "ref/1").len(), before, "a collapsed work row reads nothing while its output grows");
    set_open(&mut rt, &block, true);
    wait(&mut rt, "opening the row brings it up to date", whole(&last));
    run_for(&mut rt, 1500, |_| {});
    assert_eq!(reads(&bodies, "ref/1").len(), before + 1, "once");

    last = growing.step(&a, &bodies);
    wait(&mut rt, "an update on screen reads at once", whole(&last));
    let started = std::time::Instant::now();
    let (left, before) = loop {
        assert!(started.elapsed() < WAIT, "the chat was never left before its next read came due");
        let before = reads(&bodies, "ref/1").len();
        last = growing.step(&a, &bodies);
        wait(&mut rt, "the next read waits its turn", |s| matches!(s.panes["a"].expanding.get("r1"), Some(Loading::Pending(..))));
        rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("b")));
        let left = std::time::Instant::now();
        if reads(&bodies, "ref/1").len() == before {
            break (left, before);
        }
        rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("a")));
        wait(&mut rt, "back on screen it catches up", whole(&last));
    };
    run_for(&mut rt, 1500, |_| {});
    assert!(reads(&bodies, "ref/1").iter().all(|at| *at < left), "a read still waiting its turn when the chat is left doesn't happen");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("a")));
    wait(&mut rt, "coming back brings it up to date", whole(&last));
    run_for(&mut rt, 1500, |_| {});
    assert_eq!(reads(&bodies, "ref/1").len(), before + 1, "once");

    let w = crate::ui::window::open(&mut rt.state, "a");
    let key = crate::ui::window::key(w);
    let spec = rune::AppSpec::<App> { poll: Some(crate::ui::window::poll), on_key: Some(crate::on_key), ..rune::AppSpec::new("Session", (900.0, 2400.0), crate::placeholder, crate::ui::session_window) };
    let mut win = rune::App::new(spec).init(crate::placeholder).headless_runtime((900.0, 2400.0), rune::Env { system_dark: true, scale: 1.0 });
    let mut both = |rt: &mut Runtime<App>, ms: u64| {
        let until = std::time::Instant::now() + std::time::Duration::from_millis(ms);
        while std::time::Instant::now() < until {
            rt.frame(DT);
            window_turn(&mut rt.state, &mut win, &key);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("b")));
    both(&mut rt, 500);
    let before = reads(&bodies, "ref/1").len();
    for _ in 0..8 {
        last = growing.step(&a, &bodies);
        both(&mut rt, 150);
    }
    let started = std::time::Instant::now();
    while !whole(&last)(&rt.state) {
        assert!(started.elapsed() < WAIT, "the chat open in another window keeps up");
        both(&mut rt, 20);
    }
    assert!(reads(&bodies, "ref/1").len() > before, "the other window still shows it, so it keeps reading");

    assert!(rt.state.panes["a"].rows.keys().any(|(at, _)| *at == w));
    crate::ui::window::close(&mut rt.state, w);
    assert!(rt.state.panes.values().all(|p| !p.rows.keys().any(|(at, _)| *at == w)), "a closed window's rows are forgotten");
    run_for(&mut rt, 300, |_| {});
    let before = reads(&bodies, "ref/1").len();
    for _ in 0..8 {
        growing.step(&a, &bodies);
        run_for(&mut rt, 150, |_| {});
    }
    run_for(&mut rt, 1200, |_| {});
    assert_eq!(reads(&bodies, "ref/1").len(), before, "closing the last window showing it stops the reads");

    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("a")));
    last = full("r1", growing.size);
    wait(&mut rt, "coming back brings it up to date", whole(&last));
    let filler: Vec<Value> = (0..80).map(|n| json!({"id": format!("m{n}"), "kind": "message", "role": "assistant", "text": format!("line {n}\n{}", "words ".repeat(40))})).collect();
    a.send(said(growing.seq, Value::Array(filler))).unwrap();
    growing.seq += 1;
    rt.update(|_, tx| tx.scroll_to_bottom("transcript-a".to_string()));
    run_for(&mut rt, 600, |_| {});
    assert!(!crate::transcript::on_screen(&rt.state, "a", "r1"), "the row is out of view");
    let before = reads(&bodies, "ref/1").len();
    for _ in 0..8 {
        last = growing.step(&a, &bodies);
        run_for(&mut rt, 150, |_| {});
    }
    run_for(&mut rt, 1200, |_| {});
    assert_eq!(reads(&bodies, "ref/1").len(), before, "a row scrolled out of view reads nothing while its output grows");
    let row = block.clone();
    rt.update(move |_, tx| tx.scroll_into_view_in("transcript-a".to_string(), row.clone()));
    wait(&mut rt, "scrolling back brings it up to date", whole(&last));
    run_for(&mut rt, 1500, |_| {});
    assert_eq!(reads(&bodies, "ref/1").len(), before + 1, "once");
}

#[test]
fn a_read_never_hangs_offline_and_never_copies_a_removed_result() {
    if !isolated("cut_results::a_read_never_hangs_offline_and_never_copies_a_removed_result") {
        return;
    }
    let bodies = Arc::new(Mutex::new(Bodies { piece: 256 << 10, ..Default::default() }));
    let dir = Dir::new("cut-edges");
    let (mut rt, a) = chat(&dir, &bodies);
    let first = full("r1", 8 << 10);
    bodies.lock().unwrap().texts.insert("ref/1".into(), (first.clone(), 1));
    a.send(said(1, call(1, cut(1, &first, 2)))).unwrap();
    wait(&mut rt, "the result arrives", |s| s.panes["a"].transcript.item("r1").is_some());

    let hosts = std::mem::replace(&mut rt.state.hosts, feed::host::Hosts::local());
    open_row(&mut rt, 1);
    press(&mut rt, "copy-r1");
    run_for(&mut rt, 300, |_| {});
    assert!(!rt.state.panes["a"].expanding.contains_key("r1"), "with no connection nothing is left loading");
    assert_eq!(copied(&rt), None, "and nothing is copied");
    assert!(rt.find("full-r1").is_some(), "Show all is there to try again");
    rt.state.hosts = hosts;
    press(&mut rt, "full-r1");
    wait(&mut rt, "once connected, Show all loads it", |s| s.panes["a"].transcript.item("r1").is_some_and(|i| !i.truncated));
    assert_eq!(reads(&bodies, "ref/1").len(), 1);

    let mut growing = Growing { n: 1, seq: 2, version: 3, size: 8 << 10 };
    let (release, gate) = std::sync::mpsc::channel();
    bodies.lock().unwrap().held.insert("ref/1".into(), gate);
    growing.step(&a, &bodies);
    wait(&mut rt, "the next read waits its turn", |s| matches!(s.panes["a"].expanding.get("r1"), Some(Loading::Pending(..))));
    press(&mut rt, "copy-r1");
    a.send(Message::Batch(feed::source::Batch { seq: growing.seq, events: vec![feed::wire::Event::Remove("r1".into())] })).unwrap();
    wait(&mut rt, "the result is removed", |s| s.panes["a"].transcript.item("r1").is_none());
    let removed = std::time::Instant::now();
    drop(release);
    run_for(&mut rt, 1500, |_| {});
    assert_eq!(copied(&rt), None, "a copy waiting on a result that was removed copies nothing, even when a read under way lands after");
    assert!(!rt.state.panes["a"].expanding.contains_key("r1"));
    assert!(reads(&bodies, "ref/1").iter().all(|at| *at < removed), "and nothing is read once it is gone");

    let third = full("r3", 8 << 10);
    bodies.lock().unwrap().texts.insert("ref/3".into(), (third.clone(), 1));
    a.send(said(growing.seq + 1, call(3, cut(3, &third, 2)))).unwrap();
    wait(&mut rt, "the third result arrives", |s| s.panes["a"].transcript.item("r3").is_some());
    open_row(&mut rt, 3);
    wait(&mut rt, "opening it on screen loads it", |s| s.panes["a"].transcript.item("r3").is_some_and(|i| !i.truncated));
    let mut growing = Growing { n: 3, seq: growing.seq + 2, version: 3, size: 8 << 10 };
    let (release, gate) = std::sync::mpsc::channel();
    bodies.lock().unwrap().held.insert("ref/3".into(), gate);
    growing.step(&a, &bodies);
    wait(&mut rt, "its next read is under way", |_| reads(&bodies, "ref/3").len() == 2);
    press(&mut rt, "copy-r3");
    a.send(Message::Batch(feed::source::Batch { seq: growing.seq, events: vec![feed::wire::Event::Remove("r3".into())] })).unwrap();
    wait(&mut rt, "the third result is removed", |s| s.panes["a"].transcript.item("r3").is_none());
    drop(release);
    wait(&mut rt, "the read that was under way lands", |s| !s.panes["a"].expanding.contains_key("r3"));
    run_for(&mut rt, 300, |_| {});
    assert_eq!(copied(&rt), None, "a read that lands after its result was removed copies nothing");
}

#[test]
fn an_open_growing_result_still_catches_up_after_older_history_arrives() {
    if !isolated("cut_results::an_open_growing_result_still_catches_up_after_older_history_arrives") {
        return;
    }
    let bodies = Arc::new(Mutex::new(Bodies { piece: 256 << 10, ..Default::default() }));
    let dir = Dir::new("cut-older");
    let (mut rt, a) = chat(&dir, &bodies);
    let second = full("r2", 8 << 10);
    bodies.lock().unwrap().texts.insert("ref/2".into(), (second.clone(), 1));
    a.send(said(20, call(2, cut(2, &second, 2)))).unwrap();
    wait(&mut rt, "the second result arrives", |s| s.panes["a"].transcript.item("r2").is_some());
    open_row(&mut rt, 2);
    wait(&mut rt, "it loads whole", |s| s.panes["a"].transcript.item("r2").is_some_and(|i| !i.truncated));
    run_for(&mut rt, 1200, |_| {});
    let older: Vec<feed::Item> = (0..80).map(|n| serde_json::from_value(json!({"id": format!("o{n}"), "kind": "message", "role": "assistant", "text": format!("earlier {n}")})).unwrap()).collect();
    let mut growing = Growing { n: 2, seq: 21, version: 3, size: 8 << 10 };
    rt.update(move |s, _| {
        let generation = s.panes["a"].generation;
        crate::history::take_older(s, "a".into(), generation, Ok(feed::history::Older { items: older.clone(), next: 5, anchored: true }));
    });
    let last = growing.step(&a, &bodies);
    wait(&mut rt, "an open result still on screen after older history arrives catches up", |s| s.panes["a"].transcript.item("r2").is_some_and(|i| i.text == last));
}

#[test]
fn open_results_past_the_chats_cap_stay_quiet_once_loaded() {
    if !isolated("cut_results::open_results_past_the_chats_cap_stay_quiet_once_loaded") {
        return;
    }
    let bodies = Arc::new(Mutex::new(Bodies { piece: 8 << 20, ..Default::default() }));
    let dir = Dir::new("cut-cap");
    let (mut rt, a) = chat(&dir, &bodies);
    for n in 1..=3 {
        let text = full(&format!("r{n}"), 7 << 20);
        bodies.lock().unwrap().texts.insert(format!("ref/{n}"), (text.clone(), 1));
        a.send(said(n as u64, call(n, cut(n, &text, 2)))).unwrap();
        wait(&mut rt, "the result arrives", |s| s.panes["a"].transcript.item(&format!("r{n}")).is_some());
        open_row(&mut rt, n);
        wait(&mut rt, "it loads whole", |s| s.panes["a"].transcript.item(&format!("r{n}")).is_some_and(|i| !i.truncated));
    }
    assert!(item(&rt, 1).truncated, "the oldest folds back to its start");
    let asked = bodies.lock().unwrap().asked.len();
    run_for(&mut rt, 1000, |_| {});
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("b")));
    run_for(&mut rt, 300, |_| {});
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("a")));
    run_for(&mut rt, 1000, |_| {});
    assert_eq!(bodies.lock().unwrap().asked.len(), asked, "nothing reads again by itself");
    assert!(item(&rt, 1).truncated && !item(&rt, 2).truncated && !item(&rt, 3).truncated);
}

#[test]
fn a_shortened_result_loads_in_full_when_opened_copies_whole_and_says_why_when_it_cannot() {
    if !isolated("cut_results::a_shortened_result_loads_in_full_when_opened_copies_whole_and_says_why_when_it_cannot") {
        return;
    }
    let bodies = Arc::new(Mutex::new(Bodies { piece: 256 << 10, ..Default::default() }));
    let dir = Dir::new("cut-results");
    let (mut rt, a) = chat(&dir, &bodies);

    let big = full("r1", 300 << 10);
    bodies.lock().unwrap().texts.insert("ref/1".into(), (big.clone(), 77));
    a.send(said(1, call(1, cut(1, &big, 5)))).unwrap();
    wait(&mut rt, "the first result arrives", |s| s.panes["a"].transcript.item("r1").is_some());
    open_row(&mut rt, 1);
    assert!(matches!(rt.state.panes["a"].expanding.get("r1"), Some(Loading::Pending(..))) , "opening the row starts loading at once");
    wait(&mut rt, "the whole result loads", |s| s.panes["a"].transcript.item("r1").is_some_and(|i| !i.truncated));
    assert_eq!(item(&rt, 1).text, big);
    let asked = Bodies::asked_for(&bodies, "ref/1");
    assert_eq!(asked.len(), 2, "256 KB pieces: {asked:?}");
    assert!(!asked[0].contains("version=") && asked[1].contains("version=77"), "the first piece pins the body's own version: {asked:?}");
    open_row(&mut rt, 1);
    open_row(&mut rt, 1);
    wait(&mut rt, "it settles", |_| true);
    assert_eq!(Bodies::asked_for(&bodies, "ref/1").len(), 2, "closing and opening again doesn't read it again");
    open_row(&mut rt, 1);

    let second = full("r2", 40 << 10);
    {
        let mut b = bodies.lock().unwrap();
        b.piece = 16 << 10;
        b.texts.insert("ref/2".into(), (second.clone(), 3));
    }
    a.send(said(2, call(2, cut(2, &second, 9)))).unwrap();
    wait(&mut rt, "the second result arrives", |s| s.panes["a"].transcript.item("r2").is_some());
    open_row(&mut rt, 2);
    press(&mut rt, "copy-r2");
    wait(&mut rt, "the copy waits for the whole text", |s| s.panes["a"].transcript.item("r2").is_some_and(|i| !i.truncated));
    assert_eq!(copied(&rt).as_deref(), Some(second.as_str()), "Copy gives the whole result, never its start");
    assert_eq!(Bodies::asked_for(&bodies, "ref/2").len(), 3, "16 KB pieces, read once for both the row and the copy");
    open_row(&mut rt, 2);

    let third = full("r3", 4 << 10);
    {
        let mut b = bodies.lock().unwrap();
        b.texts.insert("ref/3".into(), (third.clone(), 1));
        b.script.insert("ref/3".into(), VecDeque::from([(503, json!({"error": {"code": "body_unreadable", "message": "History could not be read."}}))]));
    }
    a.send(said(3, call(3, cut(3, &third, 2)))).unwrap();
    wait(&mut rt, "the third result arrives", |s| s.panes["a"].transcript.item("r3").is_some());
    open_row(&mut rt, 3);
    wait(&mut rt, "the failure shows", |s| matches!(s.panes["a"].expanding.get("r3"), Some(Loading::Missed(_))));
    assert_eq!(note(&rt, 3), Some(("Couldn't load the full output.".into(), true)));
    assert!(item(&rt, 3).truncated, "the short text stays");
    for _ in 0..20 {
        rt.frame(DT);
    }
    assert_eq!(Bodies::asked_for(&bodies, "ref/3").len(), 1, "no reading again by itself");
    let before = copied(&rt);
    press(&mut rt, "full-r3");
    wait(&mut rt, "Try again loads it", |s| s.panes["a"].transcript.item("r3").is_some_and(|i| !i.truncated));
    assert_eq!((item(&rt, 3).text, copied(&rt)), (third.clone(), before.clone()));
    open_row(&mut rt, 3);

    let fourth = full("r4", 4 << 10);
    {
        let mut b = bodies.lock().unwrap();
        b.texts.insert("ref/4".into(), (fourth.clone(), 1));
        b.script.insert("ref/4".into(), VecDeque::from([(404, json!({"error": {"code": "body_unavailable", "message": "gone"}}))]));
    }
    a.send(said(4, call(4, cut(4, &fourth, 2)))).unwrap();
    wait(&mut rt, "the fourth result arrives", |s| s.panes["a"].transcript.item("r4").is_some());
    open_row(&mut rt, 4);
    wait(&mut rt, "the loss shows", |s| matches!(s.panes["a"].expanding.get("r4"), Some(Loading::Missed(_))));
    assert_eq!(note(&rt, 4), Some(("This output is no longer kept.".into(), false)));
    rt.frame(DT);
    assert!(rt.find("full-r4").is_none(), "nothing to try again");
    press(&mut rt, "copy-r4");
    wait(&mut rt, "it settles", |_| true);
    assert_eq!(copied(&rt), before, "a copy that can't get the whole text copies nothing");
    assert_eq!(note(&rt, 4).map(|n| n.0).as_deref(), Some("This output is no longer kept."), "and the row says why");
    assert_eq!(Bodies::asked_for(&bodies, "ref/4").len(), 1);
    open_row(&mut rt, 4);

    let fifth = full("r5", 4 << 10);
    let grown = full("r5", 6 << 10);
    let (release, gate) = std::sync::mpsc::channel();
    {
        let mut b = bodies.lock().unwrap();
        b.texts.insert("ref/5".into(), (fifth.clone(), 1));
        b.held.insert("ref/5".into(), gate);
    }
    a.send(said(5, call(5, cut(5, &fifth, 2)))).unwrap();
    wait(&mut rt, "the fifth result arrives", |s| s.panes["a"].transcript.item("r5").is_some());
    open_row(&mut rt, 5);
    wait(&mut rt, "the read is under way", |_| !Bodies::asked_for(&bodies, "ref/5").is_empty());
    a.send(said(6, json!([cut(5, &grown, 3)]))).unwrap();
    wait(&mut rt, "the longer result arrives", |s| s.panes["a"].transcript.item("r5").is_some_and(|i| i.version == 3));
    bodies.lock().unwrap().texts.insert("ref/5".into(), (grown.clone(), 1));
    press(&mut rt, "copy-r5");
    release.send(()).unwrap();
    wait(&mut rt, "the result that grew loads whole", |s| s.panes["a"].transcript.item("r5").is_some_and(|i| i.text == grown));
    assert_eq!(copied(&rt).as_deref(), Some(grown.as_str()), "a copy pressed while an older read was under way waits for the newer text");
    open_row(&mut rt, 5);

    let whole = full("r6", 3 << 10);
    a.send(said(7, call(6, json!({"id": "r6", "kind": "toolResult", "text": whole, "callId": "k6"})))).unwrap();
    wait(&mut rt, "a full result from an older computer arrives", |s| s.panes["a"].transcript.item("r6").is_some());
    open_row(&mut rt, 6);
    press(&mut rt, "copy-r6");
    rt.frame(DT);
    assert_eq!(copied(&rt).as_deref(), Some(whole.as_str()), "a result sent whole copies at once");
    assert!(Bodies::asked_for(&bodies, "ref/6").is_empty());
    open_row(&mut rt, 6);

    let seventh = full("r7", 4 << 10);
    bodies.lock().unwrap().texts.insert("ref/7".into(), (seventh.clone(), 1));
    rt.update(|s, _| {
        s.open.insert("entry:c7".into());
    });
    a.send(said(8, call(7, cut(7, &seventh, 2)))).unwrap();
    wait(&mut rt, "a row already open loads once it is on screen", |s| s.panes["a"].transcript.item("r7").is_some_and(|i| !i.truncated));
    assert_eq!((item(&rt, 7).text, Bodies::asked_for(&bodies, "ref/7").len()), (seventh, 1));
    rt.update(|s, _| {
        s.open.remove("entry:c7");
    });

    let long = full("r8", 8 << 10);
    bodies.lock().unwrap().texts.insert("ref/8".into(), (long.clone(), 1));
    a.send(said(9, call(8, cut(8, &long, 2)))).unwrap();
    wait(&mut rt, "the eighth result arrives", |s| s.panes["a"].transcript.item("r8").is_some());
    open_row(&mut rt, 8);
    wait(&mut rt, "it loads whole", |s| s.panes["a"].transcript.item("r8").is_some_and(|i| !i.truncated));
    run_for(&mut rt, 300, |_| {});
    let shorter = full("r8", 4 << 10);
    let (release, gate) = std::sync::mpsc::channel();
    {
        let mut b = bodies.lock().unwrap();
        b.texts.insert("ref/8".into(), (shorter.clone(), 2));
        b.held.insert("ref/8".into(), gate);
    }
    a.send(said(10, json!([cut(8, &shorter, 3)]))).unwrap();
    wait(&mut rt, "the rewrite arrives", |s| s.panes["a"].transcript.item("r8").is_some_and(|i| i.version == 3));
    press(&mut rt, "copy-r8");
    wait(&mut rt, "the newer read is under way", |_| reads(&bodies, "ref/8").len() == 2);
    release.send(()).unwrap();
    wait(&mut rt, "the shorter rewrite replaces the longer text", |s| s.panes["a"].transcript.item("r8").is_some_and(|i| i.text == shorter));
    assert_eq!(copied(&rt).as_deref(), Some(shorter.as_str()), "a copy during the read gets the rewritten text");
    open_row(&mut rt, 8);

    let ninth = full("r9", 4 << 10);
    let (release, gate) = std::sync::mpsc::channel();
    {
        let mut b = bodies.lock().unwrap();
        b.texts.insert("ref/9".into(), (ninth.clone(), 1));
        b.held.insert("ref/9".into(), gate);
    }
    a.send(said(11, call(9, cut(9, &ninth, 2)))).unwrap();
    wait(&mut rt, "the ninth result arrives", |s| s.panes["a"].transcript.item("r9").is_some());
    open_row(&mut rt, 9);
    wait(&mut rt, "its read is under way", |_| reads(&bodies, "ref/9").len() == 1);
    open_row(&mut rt, 9);
    let rewritten = full("R9", 4 << 10);
    bodies.lock().unwrap().texts.insert("ref/9".into(), (rewritten.clone(), 2));
    a.send(said(12, json!([{"id": "r9", "kind": "toolResult", "text": &rewritten[..1024], "truncated": true, "bodyRef": "ref/9", "version": 3, "callId": "k9"}]))).unwrap();
    wait(&mut rt, "the rewrite arrives", |s| s.panes["a"].transcript.item("r9").is_some_and(|i| i.version == 3));
    release.send(()).unwrap();
    run_for(&mut rt, 1500, |_| {});
    assert_eq!(reads(&bodies, "ref/9").len(), 1, "a closed row whose read came back out of date doesn't read again");
    assert!(item(&rt, 9).truncated);

    let tenth = full("r10", 4 << 10);
    let (release, gate) = std::sync::mpsc::channel();
    {
        let mut b = bodies.lock().unwrap();
        b.texts.insert("ref/10".into(), (tenth.clone(), 1));
        b.held.insert("ref/10".into(), gate);
    }
    a.send(said(13, call(10, cut(10, &tenth, 2)))).unwrap();
    wait(&mut rt, "the tenth result arrives", |s| s.panes["a"].transcript.item("r10").is_some());
    open_row(&mut rt, 10);
    wait(&mut rt, "its read is under way", |_| reads(&bodies, "ref/10").len() == 1);
    press(&mut rt, "copy-r10");
    let whole = "r10: the whole of it, short enough to send in full";
    a.send(said(14, json!([{"id": "r10", "kind": "toolResult", "text": whole, "version": 3, "callId": "k10"}]))).unwrap();
    wait(&mut rt, "the whole version arrives", |s| s.panes["a"].transcript.item("r10").is_some_and(|i| i.version == 3));
    release.send(()).unwrap();
    wait(&mut rt, "the copy settles", |s| !s.panes["a"].expanding.contains_key("r10"));
    assert_eq!(copied(&rt).as_deref(), Some(whole), "a copy waiting on a read gets the result that arrived whole meanwhile");
    assert_eq!(item(&rt, 10).text, whole);
}
