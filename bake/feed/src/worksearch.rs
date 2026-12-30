use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use crate::catalog::{Client, enc};
use crate::derive::text::{plain, short_id};
use crate::derive::world::{ProjectRecord, Work, WorkKey, World};
use crate::search::{failure, one_line};

pub const LIMIT: usize = 20;
const TIMEOUT: Duration = Duration::from_secs(10);

pub fn work_query(text: &str) -> Option<String> {
    let q = text.trim();
    (q.chars().count() >= 2).then(|| q.to_string())
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    #[serde(default)]
    pub project_key: String,
    #[serde(default)]
    pub project_name: String,
    #[serde(default)]
    pub host: Option<String>,
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub assignee_alias: String,
    #[serde(default)]
    pub snippet: Option<String>,
}

impl Found {
    pub fn key(&self) -> WorkKey {
        WorkKey::new(&self.project_key, &self.id)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Search {
    pub items: Vec<Found>,
    pub truncated: bool,
}

pub fn retire(retired: &mut HashMap<String, String>, moved: &HashMap<String, String>) {
    for (old, now) in moved {
        retired.remove(now);
        for current in retired.values_mut().filter(|c| *c == old) {
            current.clone_from(now);
        }
        retired.insert(old.clone(), now.clone());
    }
}

impl Search {
    pub fn rekey(&mut self, moved: &HashMap<String, String>) {
        for f in &mut self.items {
            if let Some(now) = moved.get(&f.project_key) {
                f.project_key = now.clone();
            }
        }
    }

    pub fn note(&self) -> Option<String> {
        self.truncated.then(|| format!("Showing the first {} work matches across every project. Type more to narrow them.", self.items.len()))
    }
}

pub fn read(value: &Value) -> Result<Search, String> {
    let rows = match &value["items"] {
        Value::Null if value.get("items").is_some() => &[][..],
        v => v.as_array().ok_or("Work search returned no items list")?.as_slice(),
    };
    let items = rows.iter().map(|r| crate::reply::parse(r.clone()).map_err(|e| format!("Work search returned an item Agenthail can't read: {e}"))).collect::<Result<_, _>>()?;
    Ok(Search { items, truncated: value["truncated"].as_bool().unwrap_or(false) })
}

#[derive(Clone, Debug, PartialEq)]
pub enum Unread {
    Gone(String),
    Failed(String),
}

impl Unread {
    pub fn said(&self) -> &str {
        match self {
            Unread::Gone(said) | Unread::Failed(said) => said,
        }
    }
}

impl Client {
    pub fn search_work(&self, query: &str) -> Result<Search, String> {
        let path = format!("/api/v1/ledger/search?q={}&limit={LIMIT}", enc(query));
        match self.timed(TIMEOUT).get_reply(&path) {
            Ok(value) => read(&value),
            Err((code, body)) => Err(failure("work search", code, &body)),
        }
    }

    pub fn found_work(&self, ledger: &str, id: &str) -> Result<Work, Unread> {
        let path = format!("/api/v1/ledger?projectKey={}&view=item&id={}", enc(ledger), enc(id));
        match self.timed(TIMEOUT).get_reply(&path) {
            Ok(value) => crate::reply::parse::<Work>(value["item"]["item"].clone()).map(|w| Work { steps: crate::derive::phase::Steps::from_reply(&value), ..w }).map_err(|e| Unread::Failed(format!("This work item came back in a form Agenthail can't read: {e}"))),
            Err((code, body)) => {
                let said = failure("this work item", code, &body);
                let gone = code == 404 && serde_json::from_str::<Value>(&body).is_ok_and(|b| b["error"]["code"] == "not_found");
                Err(if gone { Unread::Gone(said) } else { Unread::Failed(said) })
            }
        }
    }
}

pub struct Row {
    pub title: String,
    pub status: String,
    pub badge: String,
    pub avatar: String,
    pub key: WorkKey,
}

impl World {
    pub fn found_extra(&self, f: &Found) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(h) = f.host.as_deref().filter(|h| !h.is_empty()) {
            let name = self.hosts.iter().find(|x| x.id == h).map(|x| x.name.as_str()).filter(|n| !n.is_empty()).unwrap_or(h);
            out.push(format!("on {name}"));
        }
        if let Some(s) = f.snippet.as_deref().map(one_line).filter(|s| !s.is_empty()) {
            out.push(s);
        }
        out
    }

    pub fn found_rows(&self, search: &Search, listed: impl Fn(&Found) -> bool) -> Vec<Row> {
        search
            .items
            .iter()
            .filter(|f| !listed(f))
            .map(|f| {
                let mut status = vec![crate::derive::phase::step_word(&f.phase, &f.state, &f.labels, &self.steps_of(&f.key().ledger))];
                let alias = f.assignee_alias.trim().trim_start_matches('@');
                if !alias.is_empty() {
                    status.push(format!("@{alias}"));
                }
                if !f.project_name.is_empty() {
                    status.push(f.project_name.clone());
                }
                status.extend(self.found_extra(f));
                Row { title: plain(&f.title), status: status.join(" · "), badge: short_id(&f.id), avatar: f.project_name.clone(), key: f.key() }
            })
            .collect()
    }

    pub fn project_of_ledger(&self, ledger: &str) -> Option<&str> {
        self.records.iter().find(|p| p.ledger_key == ledger || p.id == ledger).map(|p| p.id.as_str())
    }

    pub fn place(&self, mut work: Work, ledger: &str) -> Work {
        work.project = self.project_of_ledger(ledger).unwrap_or(ledger).to_string();
        work.ledger_key = ledger.to_string();
        work
    }

    pub fn places(&self) -> HashMap<String, HashSet<String>> {
        let mut seen: HashMap<String, HashSet<String>> = HashMap::new();
        for p in &self.records {
            let checkouts = p.checkouts.iter().filter(|c| !c.archived && !c.host.id.is_empty()).flat_map(|c| {
                [(!c.project_id.is_empty()).then(|| format!("checkout:{}:{}", c.host.id, c.project_id)), (!c.root_path.is_empty()).then(|| format!("folder:{}:{}", c.host.id, c.root_path))]
            });
            for identity in std::iter::once(Some(format!("id:{}", p.id))).chain(checkouts).flatten() {
                seen.entry(identity).or_default().insert(ledger_of(p).to_string());
            }
        }
        seen
    }

    pub fn moved_ledgers(&self, before: &HashMap<String, HashSet<String>>) -> HashMap<String, String> {
        let live: HashSet<&str> = self.records.iter().map(ledger_of).collect();
        let now = self.places();
        let mut support: HashMap<&str, HashSet<&str>> = HashMap::new();
        let mut against: HashMap<&str, HashSet<&str>> = HashMap::new();
        for (identity, was) in before {
            let to: Vec<&str> = now.get(identity).into_iter().flatten().map(String::as_str).collect();
            let seen = if was.len() == 1 { &mut support } else { &mut against };
            for was in was.iter().filter(|was| !live.contains(was.as_str())) {
                seen.entry(was.as_str()).or_default().extend(to.iter().copied());
            }
        }
        support
            .into_iter()
            .filter(|(was, to)| to.len() == 1 && against.get(was).is_none_or(|other| other.is_subset(to)))
            .filter_map(|(was, to)| Some((was.to_string(), to.into_iter().next()?.to_string())))
            .collect()
    }
}

fn ledger_of(p: &ProjectRecord) -> &str {
    if p.ledger_key.is_empty() { &p.id } else { &p.ledger_key }
}

pub fn work_slot<'a>(groups: impl IntoIterator<Item = &'a str>, commands_lead: bool) -> usize {
    let mut n = 0;
    for g in groups {
        if g == "Sessions" || g == "Codex history" || (g == "Commands" && !commands_lead) {
            return n;
        }
        n += 1;
    }
    n
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::mock::{daemon, replies};

    #[test]
    fn a_null_items_list_reads_as_no_matches_and_a_missing_one_is_refused() {
        assert!(read(&json!({"items": null, "truncated": false})).is_ok_and(|s| s.items.is_empty()));
        assert!(read(&json!({"truncated": false})).is_err());
    }

    fn world() -> World {
        let v = json!({
            "updatedAt": "2026-11-27T12:00:00Z",
            "projects": [{"id": "p-1", "displayName": "Atlas", "ledgerKey": "project:p-1"}, {"id": "repo:x/y", "displayName": "Y", "ledgerKey": "repo:x/y"}],
            "hosts": [{"id": "", "name": "this-mac"}, {"id": "h2", "name": "build-box"}]
        });
        World::from_json(&v.to_string()).unwrap()
    }

    #[test]
    fn work_search_waits_for_two_characters() {
        assert_eq!(work_query(" a "), None);
        assert_eq!(work_query(" W6 ").as_deref(), Some("W6"));
        assert_eq!(work_query("é"), None);
    }

    #[test]
    fn the_search_reads_the_daemon_shape_and_says_why_it_failed() {
        let (client, seen) = daemon(replies(&[
            (200, r#"{"items":[{"projectKey":"repo:x/y","projectName":"Y","host":"h2","id":"y-W3","title":"Fix the\nexport","state":"done","type":"bug","priority":"P2","updatedAt":"2026-10-01T00:00:00Z","matched":"description","snippet":"…the export\n drops rows…"}],"truncated":true}"#),
            (400, r#"{"error":{"code":"invalid_request","message":"search for at least 2 characters, or an exact item id"}}"#),
            (404, r#"{"error":{"code":"unknown_route","message":"no"}}"#),
            (200, r#"{"results":[]}"#),
        ]));
        let found = client.search_work("export rows").unwrap();
        assert_eq!(seen.recv().unwrap().0, "/api/v1/ledger/search?q=export+rows&limit=20");
        assert_eq!((found.items[0].id.as_str(), found.items[0].host.as_deref(), found.truncated), ("y-W3", Some("h2"), true));
        assert_eq!(found.note().unwrap(), "Showing the first 1 work matches across every project. Type more to narrow them.");
        assert_eq!(client.search_work("x").unwrap_err(), "search for at least 2 characters, or an exact item id");
        assert_eq!(client.search_work("xy").unwrap_err(), "This Agenthail has no work search; it runs an older version.");
        assert_eq!(client.search_work("xy").unwrap_err(), "Work search returned no items list");
        assert!(Client::new("http://127.0.0.1:1", "t").search_work("xy").unwrap_err().starts_with("Couldn't reach Agenthail for work search"));
    }

    #[test]
    fn rows_show_state_project_host_and_snippet_and_skip_listed_work() {
        let w = world();
        let item = |id: &str, host: Option<&str>, snippet: Option<&str>| Found { project_key: "repo:x/y".into(), project_name: "Y".into(), host: host.map(String::from), id: id.into(), title: format!("{id} export"), state: "parked".into(), snippet: snippet.map(String::from), ..Found::default() };
        let search = Search { items: vec![item("y-W1", None, None), item("y-W2", Some("h2"), Some("…drops\n rows…")), item("y-W3", Some("h9"), None), item("y-W4", None, None)], truncated: false };
        let rows = w.found_rows(&search, |f| f.id == "y-W4");
        assert_eq!(w.found_extra(&search.items[1]), ["on build-box", "…drops rows…"]);
        assert!(w.found_extra(&search.items[0]).is_empty());
        let seen: Vec<(&str, &str, &str)> = rows.iter().map(|r| (r.key.id.as_str(), r.status.as_str(), r.key.ledger.as_str())).collect();
        assert_eq!(seen, [("y-W1", "Parked · Y", "repo:x/y"), ("y-W2", "Parked · Y · on build-box · …drops rows…", "repo:x/y"), ("y-W3", "Parked · Y · on h9", "repo:x/y")]);
        assert_eq!((rows[0].badge.as_str(), rows[0].avatar.as_str()), (short_id("y-W1").as_str(), "Y"));
    }

    #[test]
    fn rows_show_the_step_and_the_assignee_and_fall_back_to_the_state() {
        let w = world();
        let item = |id: &str, state: &str, phase: &str, alias: &str| Found { project_key: "repo:x/y".into(), project_name: "Y".into(), id: id.into(), state: state.into(), phase: phase.into(), assignee_alias: alias.into(), ..Found::default() };
        let search = Search { items: vec![item("y-W1", "in_progress", "review", "builder"), item("y-W2", "in_progress", "build", ""), item("y-W3", "in_review", "", "@checker"), item("y-W4", "open", "triage_later", ""), item("y-W5", "parked", "scope", "")], truncated: false };
        let rows: Vec<String> = w.found_rows(&search, |_| false).into_iter().map(|r| r.status).collect();
        assert_eq!(rows, ["Review · @builder · Y", "Build · Y", "In review · @checker · Y", "Triage later · Y", "Parked · Y"]);
    }

    #[test]
    fn the_search_reads_phase_and_assignee_alias() {
        let found = read(&json!({"items": [{"projectKey": "p", "id": "p-W1", "title": "t", "state": "in_progress", "phase": "verify", "assignee": "s-1", "assigneeAlias": "builder"}, {"projectKey": "p", "id": "p-W2", "state": "open"}]})).unwrap();
        assert_eq!((found.items[0].phase.as_str(), found.items[0].assignee_alias.as_str()), ("verify", "builder"));
        assert_eq!((found.items[1].phase.as_str(), found.items[1].assignee_alias.as_str()), ("", ""));
    }

    #[test]
    fn a_rekeyed_project_moves_its_ledger_and_its_search_results() {
        let before = world().places();
        assert_eq!(world().moved_ledgers(&before), HashMap::new());
        let moved = World::from_json(&json!({"projects": [{"id": "p-1", "ledgerKey": "shared:p-1"}, {"id": "repo:x/y", "ledgerKey": "repo:x/y"}, {"id": "p-2"}]}).to_string()).unwrap().moved_ledgers(&before);
        assert_eq!(moved, HashMap::from([("project:p-1".to_string(), "shared:p-1".to_string())]), "only a project whose key changed moves; a new project doesn't");
        let checkout = |id: &str, key: &str| json!({"id": id, "ledgerKey": key, "checkouts": [{"host": {"id": "h1"}, "projectId": "p-9", "rootPath": "/w/alpha"}]});
        let named = World::from_json(&json!({"projects": [checkout("repo:github.com/o/alpha", "repo:github.com/o/alpha")]}).to_string()).unwrap().places();
        let renamed = World::from_json(&json!({"projects": [checkout("repo:github.com/o/alpha-renamed", "repo:github.com/o/alpha-renamed")]}).to_string()).unwrap();
        assert_eq!(renamed.moved_ledgers(&named), HashMap::from([("repo:github.com/o/alpha".to_string(), "repo:github.com/o/alpha-renamed".to_string())]), "a renamed remote changes the project's id too; its checkout ties the two");
        let worlds = |projects: serde_json::Value| World::from_json(&json!({ "projects": projects }).to_string()).unwrap();
        let place = |project: &str, root: &str, archived: bool| json!({"host": {"id": "h1"}, "projectId": project, "rootPath": root, "archived": archived});
        let two = worlds(json!([{"id": "a", "ledgerKey": "repo:a", "checkouts": [place("p-a", "/w/a", false), place("p-w", "/w/a-tree", false)]}, {"id": "b", "ledgerKey": "repo:b", "checkouts": []}])).places();
        let split = worlds(json!([{"id": "a", "ledgerKey": "repo:a", "checkouts": [place("p-a", "/w/a", false)]}, {"id": "b", "ledgerKey": "repo:b", "checkouts": [place("p-w", "/w/a-tree", false)]}]));
        assert_eq!(split.moved_ledgers(&two), HashMap::new(), "a checkout moving to another project leaves a project that is still there");
        let shared = worlds(json!([{"id": "a", "ledgerKey": "repo:a", "checkouts": [place("p-s", "/w/s", false)]}, {"id": "b", "ledgerKey": "repo:b", "checkouts": [place("p-s", "/w/s", false)]}])).places();
        assert_eq!((shared["checkout:h1:p-s"].len(), shared["folder:h1:/w/s"].len()), (2, 2), "a place two projects share names both");
        let forked = worlds(json!([{"id": "c", "ledgerKey": "repo:c", "checkouts": [place("p-c", "/w/c", false)]}, {"id": "d", "ledgerKey": "repo:d", "checkouts": [place("p-d", "/w/d", false)]}]));
        let before_fork = worlds(json!([{"id": "o", "ledgerKey": "repo:o", "checkouts": [place("p-c", "/w/c", false), place("p-d", "/w/d", false)]}])).places();
        assert_eq!(forked.moved_ledgers(&before_fork), HashMap::new(), "a ledger whose places went two ways doesn't follow either");
        let blurred = worlds(json!([{"id": "a", "ledgerKey": "repo:a", "checkouts": [place("p-x", "/w/x", false), place("p-y", "/w/y", false)]}, {"id": "b", "ledgerKey": "repo:b", "checkouts": [place("p-x", "/w/x", false)]}]));
        let before_blur = worlds(json!([{"id": "o", "ledgerKey": "repo:o", "checkouts": [place("p-x", "/w/x", false), place("p-y", "/w/y", false)]}])).places();
        assert_eq!(blurred.moved_ledgers(&before_blur), HashMap::new(), "a place now shared by two projects still counts against following one of them");
        let before_pair = worlds(json!([{"id": "a", "ledgerKey": "repo:a", "checkouts": [place("p-s", "/w/s", false)]}, {"id": "b", "ledgerKey": "repo:b", "checkouts": [place("p-s", "/w/s", false)]}])).places();
        let one_left = worlds(json!([{"id": "c", "ledgerKey": "repo:c", "checkouts": [place("p-s", "/w/s", false)]}]));
        assert_eq!(one_left.moved_ledgers(&before_pair), HashMap::new(), "a place two old projects shared supports neither");
        let hostless = |id: &str, key: &str| json!({"id": id, "ledgerKey": key, "checkouts": [{"host": {}, "projectId": "p-1", "rootPath": "/w/x"}]});
        let before_hostless = worlds(json!([hostless("f", "repo:f")])).places();
        assert_eq!(worlds(json!([hostless("g", "repo:g")])).moved_ledgers(&before_hostless), HashMap::new(), "a checkout without a host names no place");
        let parked = worlds(json!([{"id": "e", "ledgerKey": "repo:e", "checkouts": [place("p-old", "/w/old", true)]}])).places();
        assert!(!parked.contains_key("checkout:h1:p-old"), "an archived checkout is no evidence");
        let elsewhere = |host: &str, id: &str, key: &str, project: &str| json!({"id": id, "ledgerKey": key, "checkouts": [{"host": {"id": host}, "projectId": project, "rootPath": format!("/w/{id}")}]});
        let before_hosts = worlds(json!([elsewhere("h1", "f", "repo:f", "p-1")])).places();
        assert_eq!(worlds(json!([elsewhere("h2", "g", "repo:g", "p-1")])).moved_ledgers(&before_hosts), HashMap::new(), "the same checkout id on another host is another checkout");
        let before_shared = worlds(json!([{"id": "a", "ledgerKey": "repo:a", "checkouts": [place("p-a", "/w/s", false)]}, {"id": "b", "ledgerKey": "repo:b", "checkouts": [place("p-b", "/w/s", false)]}])).places();
        let after_shared = worlds(json!([{"id": "a", "ledgerKey": "repo:c", "checkouts": []}, {"id": "d", "ledgerKey": "repo:d", "checkouts": [place("p-d", "/w/s", false)]}]));
        assert_eq!(after_shared.moved_ledgers(&before_shared).get("repo:a"), None, "a place shared before the change still counts against where one of them went");
        let bare = World::from_json(&json!({"projects": [{"id": "p-1"}]}).to_string()).unwrap();
        assert_eq!(bare.moved_ledgers(&before).get("project:p-1").map(String::as_str), Some("p-1"), "a project with no ledger key reads its own id");
        let mut retired = HashMap::new();
        retire(&mut retired, &moved);
        retire(&mut retired, &HashMap::from([("shared:p-1".to_string(), "team:p-1".to_string())]));
        assert_eq!(retired, HashMap::from([("project:p-1".to_string(), "team:p-1".to_string()), ("shared:p-1".to_string(), "team:p-1".to_string())]), "every earlier key reaches the current one");
        retire(&mut retired, &HashMap::from([("team:p-1".to_string(), "project:p-1".to_string())]));
        assert_eq!(retired, HashMap::from([("shared:p-1".to_string(), "project:p-1".to_string()), ("team:p-1".to_string(), "project:p-1".to_string())]), "a key in use again is no longer retired");
        let item = |key: &str, id: &str| Found { project_key: key.into(), id: id.into(), ..Found::default() };
        let mut search = Search { items: vec![item("project:p-1", "p-1-W9"), item("repo:x/y", "y-W1")], truncated: false };
        search.rekey(&moved);
        assert_eq!(search.items.iter().map(Found::key).collect::<Vec<_>>(), [WorkKey::new("shared:p-1", "p-1-W9"), WorkKey::new("repo:x/y", "y-W1")]);
    }

    #[test]
    fn an_item_read_by_its_ledger_key_lands_in_its_project() {
        let (client, seen) = daemon(replies(&[
            (200, r#"{"item":{"item":{"id":"p-1-W9","text":"Old export","state":"done","timeline":[{"at":"2026-09-01T00:00:00Z","actor":"a","kind":"created"}]}}}"#),
            (200, r#"{"item":{"item":{"id":"z-W1","text":"Elsewhere","state":"parked"}}}"#),
            (404, r#"{"error":{"code":"not_found","message":"no work item z-W2"}}"#),
            (404, r#"{"error":{"code":"unknown_route","message":"no such route"}}"#),
            (503, r#"{"error":{"code":"busy","message":"the ledger store is busy"}}"#),
        ]));
        let w = world();
        let got = w.place(client.found_work("project:p-1", "p-1-W9").unwrap(), "project:p-1");
        assert_eq!(seen.recv().unwrap().0, "/api/v1/ledger?projectKey=project%3Ap-1&view=item&id=p-1-W9");
        assert_eq!((got.project.as_str(), got.ledger_key(), got.state.as_str(), got.timeline.len()), ("p-1", "project:p-1", "done", 1));
        let mut w = w;
        let other = w.place(client.found_work("shared:z", "z-W1").unwrap(), "shared:z");
        assert_eq!((other.project.as_str(), other.ledger_key()), ("shared:z", "shared:z"));
        assert_eq!(w.project_name("shared:z"), "");
        w.found_names.insert("shared:z".into(), "Zed".into());
        assert_eq!(w.project_name("shared:z"), "Zed", "a project known only from search keeps its name");
        assert_eq!(w.project_name("p-1"), "Atlas", "a project with no sessions or archived keeps its record's name");
        assert_eq!(client.found_work("shared:z", "z-W2").unwrap_err(), Unread::Gone("no work item z-W2".into()));
        assert!(matches!(client.found_work("shared:z", "z-W2").unwrap_err(), Unread::Failed(_)), "an older Agenthail without the route says nothing about the item");
        assert_eq!(client.found_work("shared:z", "z-W2").unwrap_err(), Unread::Failed("the ledger store is busy".into()));
    }

    #[test]
    fn work_matches_go_after_the_loaded_work_and_before_sessions() {
        assert_eq!(work_slot(["Projects", "Work", "Work", "Sessions", "Commands"], false), 3);
        assert_eq!(work_slot(["Projects", "Commands"], false), 1);
        assert_eq!(work_slot(["Commands", "Projects", "Sessions"], true), 2);
        assert_eq!(work_slot(["Commands", "Commands"], true), 2);
        assert_eq!(work_slot(["Commands"], false), 0);
        assert_eq!(work_slot(["Projects", "Work", "Codex history"], false), 2);
    }
}
