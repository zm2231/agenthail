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
}

impl Bodies {
    fn answer(this: &Mutex<Bodies>, path: &str) -> (u16, Value) {
        let Some(query) = path.strip_prefix("/api/v1/session-stream-body?") else { return (200, json!({})) };
        let q: HashMap<String, String> = query.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), v.replace("%2F", "/"))).collect();
        let r = q["ref"].clone();
        let gate = {
            let mut b = this.lock().unwrap();
            b.asked.push(path.to_string());
            if let Some(reply) = b.script.get_mut(&r).and_then(VecDeque::pop_front) {
                return reply;
            }
            b.held.remove(&r)
        };
        let answered = |b: &Bodies| {
            let (text, version) = b.texts[&r].clone();
            let start: usize = q["start"].parse().unwrap();
            let end = (start + b.piece).min(text.len());
            (200, json!({"sessionId": "a", "bodyRef": r, "version": version, "start": start, "end": end, "total": text.len(), "body": &text[start..end], "truncated": end < text.len()}))
        };
        let early = answered(&this.lock().unwrap());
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

#[test]
fn a_shortened_result_loads_in_full_when_opened_copies_whole_and_says_why_when_it_cannot() {
    if !isolated("cut_results::a_shortened_result_loads_in_full_when_opened_copies_whole_and_says_why_when_it_cannot") {
        return;
    }
    let bodies = Arc::new(Mutex::new(Bodies { piece: 256 << 10, ..Default::default() }));
    let client = serving(bodies.clone());
    let dir = Dir::new("cut-results");
    let mut app = app(sessions(&["a"]), &dir);
    app.fixtures = None;
    let mut rt = runtime(app, (1440.0, 2400.0));
    rt.update(|s, _| {
        s.hosts.connected(client);
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("a"));
    });
    let a = live_pane(&mut rt, "a");
    a.send(Message::CaughtUp).unwrap();

    let big = full("r1", 300 << 10);
    bodies.lock().unwrap().texts.insert("ref/1".into(), (big.clone(), 77));
    a.send(said(1, call(1, cut(1, &big, 5)))).unwrap();
    wait(&mut rt, "the first result arrives", |s| s.panes["a"].transcript.item("r1").is_some());
    open_row(&mut rt, 1);
    assert!(matches!(rt.state.panes["a"].expanding.get("r1"), Some(Loading::Pending(_))) , "opening the row starts loading at once");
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
    release.send(()).unwrap();
    wait(&mut rt, "the result that grew loads whole", |s| s.panes["a"].transcript.item("r5").is_some_and(|i| !i.truncated));
    assert_eq!(item(&rt, 5).text, grown, "it ends with all of the longer result");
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
}
