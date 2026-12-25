//! Chats for plugins, read from a server.
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};

use agenthail_ui::nav::Route;

use super::*;
use crate::over::listing;
use crate::ui::chat_pane;

/// A server with a list of chats, what it was asked for, and whether it answers.
#[derive(Clone)]
struct Server {
    client: feed::catalog::Client,
    asked: Arc<Mutex<Vec<String>>>,
    down: Arc<AtomicBool>,
    rows: Arc<Mutex<Vec<Session>>>,
}

fn rows() -> Vec<Session> {
    let project = |id: &str, name: &str| json!({"id": id, "name": name});
    let on = |branch: &str| json!({"path": format!("/code/agenthail-{branch}"), "branch": branch, "dirty": branch == "fix/rows"});
    let studio = json!({"id": "h2", "name": "studio", "state": "connected"});
    let mut rows = vec![
        session("lead", 1, json!({"name": "Release lead", "project": project("p1", "agenthail"), "checkout": on("main"), "status": "busy", "display": {"kind": "working", "label": "Working", "detail": "Reading the release notes"}})),
        session("crew", 2, json!({"name": "Fix the importer", "project": project("p1", "agenthail"), "checkout": on("main"), "surface": "codex", "pinnedAt": "2026-11-27T08:00:00Z"})),
        session("asks", 3, json!({"name": "May I push?", "project": project("p1", "agenthail"), "checkout": on("fix/rows"), "display": {"kind": "waiting", "label": "Waiting on you"}, "attention": {"kind": "request", "reason": "Push to main?"}})),
        session("here", 4, json!({"name": "Same words", "project": project("p2", "site"), "gist": "Checked the header"})),
        session("there", 5, json!({"name": "Same words", "project": project("p2", "site"), "host": studio, "readState": {"unread": true}})),
        session("other", 6, json!({"name": "A chat with a name so long that no row of any window could ever hold all of it", "project": project("p3", "site"), "surface": "pi", "snooze": {"until": "2099-01-01T09:00:00Z"}})),
        session("old", 50, json!({"name": "Ended work", "project": project("p2", "site"), "archived": true})),
    ];
    rows.extend((0..60).map(|i| session(&format!("m{i}"), 10 + i % 40, json!({"name": format!("Chat number {i}"), "project": project("p4", "merchantry")}))));
    rows
}

impl Server {
    fn new() -> Server {
        use std::io::{BufRead, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = feed::catalog::Client::new(&format!("http://{}", listener.local_addr().unwrap()), "t");
        let server = Server { client, asked: Arc::default(), down: Arc::default(), rows: Arc::new(Mutex::new(rows())) };
        let theirs = server.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let server = theirs.clone();
                std::thread::spawn(move || {
                    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                    let mut first = String::new();
                    let _ = reader.read_line(&mut first);
                    let mut line = String::new();
                    while reader.read_line(&mut line).unwrap_or(0) > 2 {
                        line.clear();
                    }
                    let path = first.split_whitespace().nth(1).unwrap_or_default().to_string();
                    let list = path.starts_with("/api/v1/snapshot?") && path.contains("members=1");
                    let (code, body) = if list && server.down.load(Ordering::SeqCst) { ("500 Oh", json!({"message": "The list is being mended"})) } else if list { ("200 OK", server.answer(&path)) } else { ("200 OK", json!({})) };
                    if list {
                        server.asked.lock().unwrap().push(path);
                    }
                    let body = body.to_string();
                    let _ = write!(stream, "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                });
            }
        });
        server
    }

    fn answer(&self, path: &str) -> serde_json::Value {
        let asked = |name: &str| path.split(['?', '&']).find_map(|x| x.strip_prefix(&format!("{name}="))).unwrap_or_default().replace("%20", " ");
        let rows = self.rows.lock().unwrap().clone();
        let kind = |x: &Session| if x.display.kind == "waiting" { "waiting" } else if x.status == "busy" { "working" } else { "idle" };
        let scoped = |scope: &str| rows.iter().filter(|x| match scope { "archived" => x.archived, "running" => !x.archived && kind(x) == "working", "current" => !x.archived && !x.id.starts_with("m5"), _ => true }).cloned().collect::<Vec<_>>();
        let (project, surface, status, q) = (asked("projectId"), asked("surface"), asked("status"), asked("q").to_lowercase());
        let found: Vec<Session> = scoped(&asked("scope")).into_iter().filter(|x| (project.is_empty() || x.project_key() == project) && (surface.is_empty() || x.surface == surface) && (status.is_empty() || kind(x) == status) && x.name.to_lowercase().contains(&q)).collect();
        // The crew chat is its lead's.
        let head = |x: &&Session| x.id != "crew" || !found.iter().any(|y| y.id == "lead");
        let families: Vec<&Session> = found.iter().filter(head).collect();
        let (from, most): (usize, usize) = (asked("cursor").trim_start_matches('n').parse().unwrap_or(0), asked("limit").parse().unwrap_or(50));
        let page: Vec<&Session> = families.iter().skip(from).take(most).copied().collect();
        let family = |x: &&Session| {
            let crew = (x.id == "lead" && found.iter().any(|y| y.id == "crew")).then(|| json!({"id": "crew", "depth": 1}));
            json!({"id": x.id, "rootId": x.id, "projectId": x.project_key(), "checkoutId": x.checkout.branch.clone().unwrap_or_default(), "members": std::iter::once(json!({"id": x.id})).chain(crew).collect::<Vec<_>>()})
        };
        let projects: Vec<_> = ["p1", "p2", "p3", "p4"].iter().filter_map(|p| {
            let its: Vec<_> = families.iter().filter(|x| x.project_key() == *p).collect();
            let name = its.first()?.project.as_ref()?.name.clone();
            let chats = found.iter().filter(|x| x.project_key() == *p).count();
            Some(json!({"id": p, "name": name, "counts": {"families": its.len(), "sessions": chats}, "collapsedFamilyIds": its.iter().take(4).map(|x| &x.id).collect::<Vec<_>>()}))
        }).collect();
        let counts: serde_json::Map<_, _> = ["running", "current", "all", "archived"].iter().map(|x| (x.to_string(), json!({"families": 1, "sessions": scoped(x).len()}))).collect();
        let sessions: Vec<&Session> = found.iter().filter(|x| page.iter().any(|y| y.id == x.id) || x.id == "crew").collect();
        let next = if from + most < families.len() { format!("n{}", from + most) } else { String::new() };
        json!({"sessions": sessions, "nextCursor": next, "view": {"counts": counts, "surfaces": [{"surface": "claude"}, {"surface": "codex"}, {"surface": "pi"}], "projects": projects, "families": page.iter().map(family).collect::<Vec<_>>()}})
    }
}

fn known(rows: &[Session], seq: u64) -> feed::derive::Recorded {
    let mut raw = recorded(seq, rows.iter().filter(|x| !x.archived && !x.id.starts_with('m')).cloned().collect());
    raw.projects = serde_json::from_value(json!([
        {"id": "p1", "displayName": "agenthail", "coordinators": [{"name": "lead", "sessionId": "lead"}]},
        {"id": "p2", "displayName": "site", "coordinators": [{"name": "anna", "sessionId": "here"}]},
        {"id": "p3", "displayName": "site", "coordinators": [{"name": "ben", "sessionId": "other"}]},
    ]))
    .unwrap();
    raw
}

fn opened(dir: &Dir, size: (f32, f32)) -> (Runtime<App>, Server) {
    let server = Server::new();
    let ov = Overview::recorded(known(&rows(), 1));
    let mut app = crate::empty(ov, false);
    app.sessions = app.ov.d.sessions.clone();
    app.now = app.ov.d.now;
    app.fixtures = Some(Fixtures { dir: dir.path(), streams: HashMap::new(), speed: 1.0 });
    app.status = "fixtures".into();
    let mut rt = runtime(app, size);
    let client = server.client.clone();
    rt.update(move |s, _| {
        s.ov.inbox.inbox = Some(feed::decisions::Inbox::default());
        s.hosts.connected(client);
        crate::over::nav::go(s, Route::chats());
    });
    rest(&mut rt);
    (rt, server)
}

fn frames(rt: &mut Runtime<App>) {
    for _ in 0..4 {
        rt.settle_all();
        rt.frame(DT);
    }
}

/// Until every pane's list has what's asked of it.
fn rest(rt: &mut Runtime<App>) {
    let start = std::time::Instant::now();
    loop {
        frames(rt);
        let mut resting = true;
        rt.update_if(|s, _| {
            chat_pane::each(s, |s| {
                let on = s.route().is_some_and(|at| at.is(agenthail_ui::nav::CHATS));
                resting &= !on || !listing::state(s).loading() && (listing::current(s) || listing::state(s).error.is_some());
            });
            false
        });
        if resting {
            break frames(rt);
        }
        assert!(start.elapsed() < WAIT, "the list is read: {:?}", texts(rt));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn texts(rt: &Runtime<App>) -> Vec<String> {
    rt.elements().into_iter().filter(|e| !e.exiting && !e.path.contains("sidebar")).filter_map(|e| e.text).collect()
}

fn click(rt: &mut Runtime<App>, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    rt.frame(DT);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rest(rt);
}

#[test]
fn chats_are_narrowed_only_by_a_person_and_only_on_their_page() {
    if !isolated("chats::chats_are_narrowed_only_by_a_person_and_only_on_their_page") {
        return;
    }
    let ui = r#"import { chats, open } from "@agenthail/api";
    let said = "";
    const tried = (what) => { try { what(); return "done"; } catch (e) { return e.message; } };
    export function render() {
        const drawn = [tried(() => chats.narrow({ scope: "all" })), tried(() => chats.load("more")), tried(() => chats.unfold("p1", true))];
        return <col>
            <text>{`drawing ${drawn.every((x) => x.includes("only straight from a press"))}`}</text>
            <text>{`here ${tried(() => chats.list().groups.length)}`}</text>
            <text>{`said ${said}`}</text>
            {tried(() => chats.list()) === "done" ? <chat id="nobody" /> : null}
            <row key="wrong" h={30} onPress={() => { said = tried(() => chats.narrow({ scope: "none" })); open("session/lead"); }}>Wrong</row>
            <row key="odd" h={30} onPress={() => { said = tried(() => chats.narrow({ colour: "red" })); }}>Odd</row>
            <row key="late" h={30} onPress={() => { Promise.resolve().then(() => tried(() => chats.narrow({ scope: "all" }))); }}>Late</row>
            <row key="both" h={30} onPress={() => { chats.narrow({ search: "same", agent: "claude" }); chats.unfold("p2", true); }}>Both</row>
        </col>;
    }
    export function widen() { chats.narrow({ scope: "all" }); }"#;
    let write = |dir: &std::path::Path, manifest: serde_json::Value| {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("ui.tsx"), ui).unwrap();
        std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    };
    let dir = Dir::new("chats-rules");
    let plugins = std::path::PathBuf::from(dir.path()).join("plugins");
    write(&plugins.join("mine"), json!({"title": "Chats", "replaces": "chats", "commands": [{"name": "widen", "title": "Every chat"}]}));
    write(&plugins.join("page"), json!({"title": "Mine", "page": true}));
    let (mut rt, server) = opened(&dir, (1440.0, 900.0));
    let asked = |server: &Server| server.asked.lock().unwrap().len();
    rt.update(move |s, _| crate::plugins::start(s, plugins));
    let start = std::time::Instant::now();
    while rt.state.plugins.plugins.len() < 2 {
        assert!(start.elapsed() < WAIT, "they load");
        std::thread::sleep(std::time::Duration::from_millis(10));
        rt.frame(DT);
    }
    rest(&mut rt);
    let says = |rt: &Runtime<App>, words: &str| texts(rt).iter().any(|t| t.contains(words));
    assert!(says(&rt, "drawing true") && says(&rt, "here done"), "{:?}", texts(&rt));
    assert_eq!(asked(&server), 1, "drawing reads nothing");
    let tap = |rt: &mut Runtime<App>, key: &str| {
        let at = rt.find(key).unwrap();
        click(rt, at);
    };
    tap(&mut rt, "wrong");
    assert!(says(&rt, "there's running, current, all, archived"), "{:?}", texts(&rt));
    assert!(rt.state.route().is_some_and(|at| at.is(agenthail_ui::nav::CHATS)), "and nothing else asked for is done");
    assert!(rt.state.ov.notice.take().is_some_and(|x| x.starts_with("Nothing was done.")));
    tap(&mut rt, "odd");
    assert!(says(&rt, "can't be narrowed by"), "{:?}", texts(&rt));
    rt.state.ov.notice = None;
    tap(&mut rt, "late");
    assert_eq!((asked(&server), listing::request(&rt.state).scope.as_str()), (1, "current"));
    tap(&mut rt, "both");
    let now = listing::request(&rt.state);
    assert_eq!((now.query.as_str(), now.surface.as_deref(), now.scope.as_str()), ("same", Some("claude"), "current"), "what's left out stays");
    rt.update(|s, tx| _ = crate::commands::run(s, "plugin.mine.widen", tx));
    rest(&mut rt);
    assert_eq!(listing::request(&rt.state).scope, "all", "a command is a person's doing too");
    rt.update(|s, _| crate::over::nav::go(s, Route::at("plugin", vec!["page".into()])));
    frames(&mut rt);
    assert!(says(&rt, "here chats works only on a page that draws Chats"), "{:?}", texts(&rt));
    let was = asked(&server);
    rt.update(|s, tx| _ = crate::commands::run(s, "plugin.mine.widen", tx));
    frames(&mut rt);
    assert_eq!(asked(&server), was);
    assert!(rt.state.ov.notice.take().is_some(), "a command says it didn't work");
}
