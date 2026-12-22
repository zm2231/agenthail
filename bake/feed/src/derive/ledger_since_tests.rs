use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use time::OffsetDateTime;

use super::ledger_since::{Since, compare_ids, read};
use crate::catalog::Client;

#[derive(Default)]
struct Model {
    boot: u64,
    rev: u64,
    items: BTreeMap<String, (u64, Value)>,
    gone: Vec<(u64, String)>,
    labels: Value,
    old: bool,
    fail_page: Option<usize>,
    drop_partial_after_first: bool,
    between_pages: Option<(String, String)>,
    paths: Vec<String>,
}

impl Model {
    fn put(&mut self, id: &str, state: &str, at: &str, text: &str) {
        self.rev += 1;
        let row = json!({"id": id, "text": text, "state": state, "timeline": [{"at": at, "actor": "a", "kind": "add"}]});
        self.items.insert(id.to_string(), (self.rev, row));
    }

    fn put_unreadable(&mut self, id: &str, state: &str) {
        self.rev += 1;
        let row = json!({"id": id, "text": "unreadable", "state": state, "timeline": "not a list"});
        self.items.insert(id.to_string(), (self.rev, row));
    }

    fn remove(&mut self, id: &str) {
        self.rev += 1;
        self.items.remove(id);
        self.gone.push((self.rev, id.to_string()));
    }

    fn version(&self) -> String {
        format!("b{}.{}", self.boot, self.rev)
    }

    fn known(&self, since: &str) -> Option<u64> {
        let (boot, rev) = since.strip_prefix('b')?.split_once('.')?;
        (boot.parse::<u64>().ok()? == self.boot).then(|| rev.parse().ok()).flatten()
    }

    fn answer(&mut self, path: &str) -> (u16, Value) {
        self.paths.push(path.to_string());
        let query: BTreeMap<String, String> = url::form_urlencoded::parse(path.split_once('?').map_or("", |(_, q)| q).as_bytes()).into_owned().collect();
        let page = query.get("cursor").map_or(0, |c| c.parse::<usize>().unwrap());
        if self.fail_page == Some(page) {
            self.fail_page = None;
            return (500, json!({"error": {"code": "internal", "message": "down"}}));
        }
        let after = if self.old { None } else { query.get("since").and_then(|s| self.known(s)) };
        let mut ids: Vec<&String> = self.items.iter().filter(|(_, (rev, _))| after.is_none_or(|a| *rev > a)).map(|(id, _)| id).collect();
        ids.sort_by(|a, b| compare_ids(a, b));
        let rows: Vec<Value> = ids.iter().skip(page * 100).take(100).map(|id| self.items[*id].1.clone()).collect();
        let more = ids.len() > (page + 1) * 100;
        let mut out = json!({"work": rows, "phaseLabels": self.labels});
        if !self.old {
            out["version"] = json!(self.version());
            if query.contains_key("since") && !(self.drop_partial_after_first && page > 0) {
                out["partial"] = json!(after.is_some());
            }
            if let Some(a) = after.filter(|_| page == 0) {
                let removed: Vec<&String> = self.gone.iter().filter(|(rev, _)| *rev > a).map(|(_, id)| id).collect();
                if !removed.is_empty() {
                    out["removed"] = json!(removed);
                }
            }
        }
        if more {
            out["nextCursor"] = json!((page + 1).to_string());
        }
        if page == 0 {
            if let Some((id, text)) = self.between_pages.take() {
                self.put(&id, "open", "2026-12-20T10:00:00Z", &text);
            }
        }
        (200, out)
    }
}

fn daemon(model: Arc<Mutex<Model>>) -> Client {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            let _ = reader.read_line(&mut first);
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let path = first.split_whitespace().nth(1).unwrap_or_default().to_string();
            let (code, body) = model.lock().unwrap().answer(&path);
            let body = body.to_string();
            let mut stream = stream;
            let _ = write!(stream, "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    Client::new(&base, "t")
}

fn now() -> OffsetDateTime {
    crate::catalog::parse_time("2026-12-22T12:00:00Z").unwrap()
}

fn seeded(n: usize) -> Model {
    let mut m = Model { boot: 1, labels: json!({"build": "Make"}), ..Model::default() };
    for i in 0..n {
        let (state, at) = match i % 5 {
            0 => ("done", "2026-11-01T10:00:00Z"),
            1 => ("done", "2026-12-21T10:00:00Z"),
            _ => ("open", "2026-12-01T10:00:00Z"),
        };
        m.put(&format!("W{i}"), state, at, &format!("item {i}"));
    }
    m
}

struct Partial {
    client: Client,
    since: Option<Since>,
}

impl Partial {
    fn step(&mut self) -> Result<(Vec<super::world::Work>, super::phase::Steps), String> {
        let got = read(&self.client, "p", self.since.as_ref(), now())?;
        self.since = got.since;
        Ok((got.rows, got.steps))
    }
}

fn full(client: &Client) -> (Vec<super::world::Work>, super::phase::Steps) {
    let got = read(client, "p", None, now()).unwrap();
    (got.rows, got.steps)
}

fn paths_since(model: &Arc<Mutex<Model>>, from: usize) -> Vec<String> {
    model.lock().unwrap().paths[from..].to_vec()
}

#[test]
fn reading_only_what_changed_ends_with_the_rows_a_full_read_gives() {
    let model = Arc::new(Mutex::new(seeded(250)));
    let client = daemon(model.clone());
    let mut partial = Partial { client: client.clone(), since: None };
    let check = |partial: &mut Partial, what: &str| {
        let mark = model.lock().unwrap().paths.len();
        let got = partial.step().unwrap();
        let asked = paths_since(&model, mark);
        assert_eq!(got, full(&client), "{what}: the partial client's rows equal a fresh full read");
        asked
    };
    check(&mut partial, "the first read");

    {
        let mut m = model.lock().unwrap();
        m.put("W7", "in_review", "2026-12-22T09:00:00Z", "edited");
        m.put("W250", "open", "2026-12-22T09:00:00Z", "new");
        m.put("W3", "deleted", "2026-12-22T09:00:00Z", "deleted");
        m.remove("W12");
        m.labels = json!({"build": "Build it"});
    }
    let asked = check(&mut partial, "edits, a new item, a deletion, a removal and new phase labels");
    assert_eq!(asked.len(), 1, "one request for a few changes: {asked:?}");
    assert!(asked[0].contains("since="), "it reads only what changed");

    let mark = model.lock().unwrap().paths.len();
    let before = partial.step().unwrap();
    assert_eq!(paths_since(&model, mark).len(), 1);
    assert_eq!(before, full(&client), "nothing changed: the same rows");

    {
        let mut m = model.lock().unwrap();
        for i in 20..170 {
            m.put(&format!("W{i}"), "open", "2026-12-22T09:30:00Z", "bulk");
        }
        m.between_pages = Some(("W1".into(), "changed between pages".into()));
    }
    let mark = model.lock().unwrap().paths.len();
    partial.step().unwrap();
    assert_eq!(paths_since(&model, mark).len(), 2, "two pages of changes, with a change made between them");
    check(&mut partial, "the change between pages comes with the next read");

    model.lock().unwrap().boot = 2;
    model.lock().unwrap().put("W5", "open", "2026-12-22T10:00:00Z", "after a restart");
    check(&mut partial, "a daemon that restarted answers in full");

    {
        let mut m = model.lock().unwrap();
        for i in 20..170 {
            m.put(&format!("W{i}"), "open", "2026-12-22T10:30:00Z", "again");
        }
        m.fail_page = Some(1);
    }
    let held = partial.since.clone();
    assert!(partial.step().is_err(), "a read that fails on page 2 fails");
    assert_eq!(format!("{:?}", partial.since.as_ref().map(|s| s.version())), format!("{:?}", held.as_ref().map(|s| s.version())));
    partial.since = held;
    check(&mut partial, "the read after a failure on page 2");

    {
        let mut m = model.lock().unwrap();
        for i in 20..170 {
            m.put(&format!("W{i}"), "open", "2026-12-22T11:00:00Z", "once more");
        }
        m.drop_partial_after_first = true;
    }
    let asked = check(&mut partial, "a later page that isn't partial");
    assert!(asked.iter().skip(2).all(|p| !p.contains("since=")) && asked.len() > 2, "it drops that read and reads everything once: {asked:?}");
    model.lock().unwrap().drop_partial_after_first = false;
}

#[test]
fn an_older_daemon_is_read_in_full_every_time() {
    let model = Arc::new(Mutex::new(Model { old: true, ..seeded(30) }));
    let client = daemon(model.clone());
    let mut partial = Partial { client: client.clone(), since: None };
    partial.step().unwrap();
    assert!(partial.since.is_none(), "no version to send back");
    model.lock().unwrap().put("W2", "in_review", "2026-12-22T09:00:00Z", "edited");
    let mark = model.lock().unwrap().paths.len();
    assert_eq!(partial.step().unwrap(), full(&client));
    assert!(paths_since(&model, mark).iter().all(|p| !p.contains("since=")));
}

#[test]
fn a_read_cut_off_at_twenty_pages_keeps_no_version() {
    let model = Arc::new(Mutex::new(seeded(2050)));
    let client = daemon(model);
    let got = read(&client, "p", None, now()).unwrap();
    assert!(got.since.is_none(), "a read that stopped with pages left isn't complete");
}

#[test]
fn a_finished_row_that_does_not_parse_is_left_out_and_open_work_that_does_not_parse_fails() {
    let model = Arc::new(Mutex::new(seeded(30)));
    model.lock().unwrap().put_unreadable("W0", "done");
    let client = daemon(model.clone());
    let got = read(&client, "p", None, now()).unwrap();
    assert!(got.rows.iter().all(|w| w.id != "W0") && got.rows.iter().any(|w| w.id == "W2"), "an unreadable done row is left out of a full read");
    assert!(got.since.is_some(), "and the read still keeps its version");

    model.lock().unwrap().put("W1", "done", "2026-12-21T10:00:00Z", "readable");
    let mut partial = Partial { client: client.clone(), since: None };
    let (held, _) = partial.step().unwrap();
    assert!(held.iter().any(|w| w.id == "W1"), "the readable copy is held");
    model.lock().unwrap().put_unreadable("W1", "deleted");
    let mark = model.lock().unwrap().paths.len();
    assert_eq!(partial.step().unwrap(), full(&client), "an unreadable row over a held copy ends like a full read");
    assert!(paths_since(&model, mark)[0].contains("since="));

    model.lock().unwrap().put_unreadable("W2", "open");
    let held = partial.since.clone();
    assert!(partial.step().is_err(), "unreadable open work fails the partial read");
    assert_eq!(partial.since.as_ref().map(Since::version), held.as_ref().map(Since::version), "and keeps the version it held");
    assert!(read(&client, "p", None, now()).is_err(), "and fails a full read");

    model.lock().unwrap().put("W2", "open", "2026-12-22T11:00:00Z", "readable again");
    let mark = model.lock().unwrap().paths.len();
    let got = partial.step().unwrap();
    let asked = paths_since(&model, mark);
    assert!(asked.len() == 1 && asked[0].contains("since="), "the next read sends the version held through the failure: {asked:?}");
    assert_eq!(got, full(&client), "and its held rows merge to a full read");
}

#[test]
fn rows_merged_from_a_partial_read_sort_the_way_the_daemon_pages_them() {
    let mut ids = vec!["X1", "W10", "W2a", "W9", "W", "W02", "W99999999999999999999"];
    ids.sort_by(|a, b| compare_ids(a, b));
    assert_eq!(ids, ["W", "W99999999999999999999", "W02", "W9", "W10", "W2a", "X1"], "head first, then the number (one too big to read counts as 0), then the whole id");
}
