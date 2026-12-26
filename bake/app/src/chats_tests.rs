//! Chats as the app draws it and as the plugin in `bake/plugins` does, side by side.
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};

use agenthail_ui::nav::Route;
use rune::{Key, KeyEvent, Mods};

use super::*;
use crate::over::listing;
use crate::ui::chat_pane;

const CMD: Mods = Mods { shift: false, cmd: true, alt: false, ctrl: false, logo: false };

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
                    let (mut line, mut length) = (String::new(), 0);
                    while reader.read_line(&mut line).unwrap_or(0) > 2 {
                        if let Some((_, n)) = line.trim_end().split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("content-length")) {
                            length = n.trim().parse().unwrap_or(0);
                        }
                        line.clear();
                    }
                    // Hanging up on what's sent, unread, can cut the answer off.
                    let _ = std::io::Read::read_exact(&mut reader, &mut vec![0; length]);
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

fn opened(dir: &Dir, size: (f32, f32), plugin: bool) -> (Runtime<App>, Server) {
    let server = Server::new();
    let ov = Overview::recorded(known(&rows(), 1));
    let mut app = crate::empty(ov, false);
    app.sessions = app.ov.d.sessions.clone();
    app.now = app.ov.d.now;
    app.fixtures = Some(Fixtures { dir: dir.path(), streams: HashMap::new(), speed: 1.0 });
    app.status = "fixtures".into();
    let mut rt = runtime(app, size);
    if plugin {
        with_the_plugin(&mut rt);
    }
    let client = server.client.clone();
    rt.update(move |s, _| {
        s.ov.inbox.inbox = Some(feed::decisions::Inbox::default());
        s.hosts.connected(client);
        crate::over::nav::go(s, Route::chats());
    });
    rest(&mut rt);
    assert_eq!(rt.presented("plugin-page-chats").is_some(), plugin, "who draws Chats");
    (rt, server)
}

fn with_the_plugin(rt: &mut Runtime<App>) {
    rt.update(|s, _| crate::plugins::start(s, concat!(env!("CARGO_MANIFEST_DIR"), "/../plugins").into()));
    let start = std::time::Instant::now();
    while crate::plugins::get(&rt.state, "chats").is_none() {
        assert!(start.elapsed().as_secs() < 8, "the plugin loads");
        std::thread::sleep(std::time::Duration::from_millis(10));
        rt.frame(DT);
    }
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

/// What's on screen right of the sidebar, what it's called, and where.
fn laid(rt: &Runtime<App>, tall: f32) -> Vec<(String, [i32; 4])> {
    let mut laid: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && !e.path.contains("sidebar") && e.rect[1] < tall && e.rect[1] + e.rect[3] > 0.0)
        .filter_map(|e| Some((format!("{} {}", e.text?, e.help.unwrap_or_default()), e.rect.map(|v| (v * 2.0).round() as i32))))
        .collect();
    laid.sort_by_key(|(text, at)| (at[1], at[0], text.clone()));
    laid
}

fn at_words(rt: &Runtime<App>, wanted: impl Fn(&str) -> bool, within: &str) -> Option<(f32, f32)> {
    let mut found: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && !e.path.contains("sidebar") && e.path.contains(within) && e.text.as_deref().is_some_and(&wanted)).map(|e| e.rect).collect();
    found.sort_by(|a, b| a[1].total_cmp(&b[1]));
    found.first().map(|[x, y, w, h]| (x + w / 2.0, y + h / 2.0))
}

fn click(rt: &mut Runtime<App>, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    rt.frame(DT);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rest(rt);
}

fn press_words(rt: &mut Runtime<App>, words: &str) {
    let at = at_words(rt, |t| t == words, "").unwrap_or_else(|| panic!("{words:?} is on screen: {:?}", texts(rt)));
    click(rt, at);
}

/// A scope, whose label ends in how many it has once that's known.
fn press_scope(rt: &mut Runtime<App>, label: &str) {
    let is = |t: &str| t.strip_prefix(label).is_some_and(|n| n.trim().chars().all(|c| c.is_ascii_digit()));
    let at = at_words(rt, is, "").unwrap_or_else(|| panic!("{label:?} is on screen: {:?}", texts(rt)));
    click(rt, at);
}

fn pick(rt: &mut Runtime<App>, was: &str, option: &str) {
    press_words(rt, was);
    assert!(crate::kinds::menu_open(&rt.state), "{was} opens");
    let at = at_words(rt, |t| t == option, "-content").unwrap_or_else(|| panic!("{option:?} is offered: {:?}", texts(rt)));
    click(rt, at);
    assert!(!crate::kinds::menu_open(&rt.state), "{option} closes it");
}

fn type_in(rt: &mut Runtime<App>, words: &str) {
    // However long the letters take here, the search is for the whole of them.
    let pause = listing::PAUSE.replace(std::time::Duration::from_secs(600));
    for (i, c) in words.char_indices() {
        if i + c.len_utf8() == words.len() {
            listing::PAUSE.set(pause);
        }
        rt.key(KeyEvent { key: Key::Text(c.into()), mods: Mods::default() });
        rt.frame(DT);
    }
    rest(rt);
}

fn clear(rt: &mut Runtime<App>) {
    rt.key(KeyEvent { key: Key::Command('a'), mods: CMD });
    rt.key(KeyEvent { key: Key::Backspace, mods: Mods::default() });
    rest(rt);
}

struct Both {
    rts: [Runtime<App>; 2],
    servers: [Server; 2],
    size: (f32, f32),
    _dirs: [Dir; 2],
}

impl Both {
    fn new(size: (f32, f32)) -> Both {
        // The first window to draw a symbol the font lacks measures it before its fallback is in, so one goes first.
        drop(opened(&Dir::new("chats-first"), size, false));
        let dirs = [Dir::new("chats-app"), Dir::new("chats-plugin")];
        let ((app, one), (plugin, two)) = (opened(&dirs[0], size, false), opened(&dirs[1], size, true));
        Both { rts: [app, plugin], servers: [one, two], size, _dirs: dirs }
    }

    fn each(&mut self, step: &str, f: impl Fn(&mut Runtime<App>)) {
        self.rts.iter_mut().for_each(|rt| {
            f(rt);
            rest(rt);
        });
        // What the open chat hears from elsewhere comes to each in its own time.
        let start = std::time::Instant::now();
        let asked = || self.servers.each_ref().map(|server| server.asked.lock().unwrap().clone());
        let unlike = |rts: &[Runtime<App>; 2]| laid(&rts[0], self.size.1) != laid(&rts[1], self.size.1) || { let [app, plugin] = asked(); app != plugin };
        while unlike(&self.rts) && start.elapsed().as_millis() < 1500 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            self.rts.iter_mut().for_each(frames);
        }
        self.same(step);
    }

    fn same(&self, step: &str) {
        let (app, plugin) = (laid(&self.rts[0], self.size.1), laid(&self.rts[1], self.size.1));
        assert!(app.len() > 5, "{step}: {app:?}");
        let (gone, new): (Vec<_>, Vec<_>) = (app.iter().filter(|x| !plugin.contains(x)).collect(), plugin.iter().filter(|x| !app.contains(x)).collect());
        assert!(gone.is_empty() && new.is_empty(), "{step} at {:?}\n the app: {gone:?}\n the plugin: {new:?}", self.size);
        let asked = self.servers.each_ref().map(|server| server.asked.lock().unwrap().clone());
        assert_eq!(asked[0], asked[1], "{step}: both read the same");
        let kept = self.rts.each_ref().map(|rt| (rt.state.route().cloned(), rt.state.chat().nav.ids().len(), listing::request(&rt.state), listing::state(&rt.state).query.focused));
        assert_eq!(kept[0], kept[1], "{step}: and leave the app the same");
    }
}

#[test]
fn a_plugin_draws_chats_as_the_app_does_step_by_step() {
    if !isolated("chats::a_plugin_draws_chats_as_the_app_does_step_by_step") {
        return;
    }
    for (size, scale) in [((1440.0, 2000.0), 1.0), ((1100.0, 800.0), 1.0), ((1440.0, 2000.0), 1.3)] {
        crate::look::hold_text_scale(Some(scale));
        let mut both = Both::new(size);
        both.same("as it opens");
        for label in ["All", "Working", "Archived", "Recent"] {
            both.each(label, |rt| press_scope(rt, label));
        }
        both.each("a menu opens", |rt| press_words(rt, "All statuses"));
        both.each("and Escape closes it", |rt| _ = rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() }));
        both.each("a status", |rt| pick(rt, "All statuses", "Waiting on you"));
        both.each("a status with none", |rt| pick(rt, "Waiting on you", "Stopped"));
        both.each("an agent too", |rt| pick(rt, "All agents", "Codex"));
        both.each("neither", |rt| press_words(rt, "Clear filters"));
        both.each("one of two projects of a name", |rt| pick(rt, "All projects", "site (led by @ben)"));
        both.each("every project", |rt| pick(rt, "site (led by @ben)", "All projects"));
        both.each("Find chat", |rt| _ = rt.key(KeyEvent { key: Key::Command('f'), mods: CMD }));
        both.each("a search", |rt| type_in(rt, "number 1"));
        both.each("a search for nothing there is", |rt| type_in(rt, "zz"));
        both.each("no search", clear);
        if size.1 > 1000.0 {
            both.each("all of a project", |rt| {
                let more = texts(rt).into_iter().find(|t| t.starts_with("Show ") && t.ends_with(" more") && t != "Show more").expect("it's folded");
                press_words(rt, &more);
            });
            both.each("less of it", |rt| press_words(rt, "Show less"));
            both.each("All again", |rt| press_scope(rt, "All"));
            both.each("the next page", |rt| press_words(rt, "Show more"));
        }
        for size in [(900.0, 700.0), (1440.0, 620.0), size] {
            both.size = size;
            both.each("resized", |rt| _ = rt.set_viewport(size, 1.0));
        }
        both.each("Recent once more", |rt| press_scope(rt, "Recent"));
        both.servers.iter().for_each(|x| x.down.store(true, Ordering::SeqCst));
        both.each("what can't be read", |rt| press_scope(rt, "Archived"));
        assert!(texts(&both.rts[1]).iter().any(|t| t == "Try again"), "{:?}", texts(&both.rts[1]));
        both.servers.iter().for_each(|x| x.down.store(false, Ordering::SeqCst));
        both.each("tried again", |rt| press_words(rt, "Try again"));
        both.each("back", |rt| press_scope(rt, "Recent"));
        for server in &both.servers {
            server.rows.lock().unwrap()[1].name = "Fix the exporter".into();
        }
        let news = both.servers[0].rows.lock().unwrap().clone();
        both.each("a chat renamed", |rt| {
            rt.update(|s, _| {
                s.ov.live = feed::derive::live::Overview::recorded(known(&news, 2));
                s.panes_moved = true;
                s.built_at = f64::NEG_INFINITY;
                listing::reopened(s);
            });
            frames(rt);
        });
        assert!(texts(&both.rts[1]).iter().any(|t| t == "Fix the exporter"), "{:?}", texts(&both.rts[1]));
        for server in &both.servers {
            server.rows.lock().unwrap().insert(0, session("new", 0, json!({"name": "Just started", "project": {"id": "p1", "name": "agenthail"}, "checkout": {"path": "/code/new", "branch": "new"}})));
        }
        both.each("a chat comes in at the top", |rt| {
            rt.update(|s, _| listing::reopened(s));
            frames(rt);
        });
        assert!(texts(&both.rts[1]).iter().any(|t| t == "Just started"));
        both.each("a request arrives", |rt| {
            rt.update(|s, _| {
                let one = feed::derive::needs::Need { kind: feed::derive::needs::NeedKind::Question, group: feed::derive::needs::Group::Waiting, project: "site".into(), project_key: "p2".into(), title: "May I run the migration?".into(), who: "@a".into(), at: "2026-11-27T08:45:00Z".into(), target: crate::over::Target::Session("here".into()), host: String::new(), label: None, questions: 1, full: String::new() };
                s.ov.needs.push(one);
            });
        });
        assert!(texts(&both.rts[1]).iter().any(|t| t.contains("run the migration")), "{:?}", texts(&both.rts[1]));
        both.each("a chat goes", |rt| rt.update(|s, _| listing::removed(s, &[feed::watch::Removal { id: "m3".into(), unlisted: false, rekeyed_to: None }])));
    }
}

#[test]
fn a_chat_in_the_plugins_list_opens_and_has_its_menu_as_in_the_apps() {
    if !isolated("chats::a_chat_in_the_plugins_list_opens_and_has_its_menu_as_in_the_apps") {
        return;
    }
    let mut both = Both::new((1440.0, 900.0));
    let row = |rt: &Runtime<App>| at_words(rt, |t| t == "Fix the importer", "").expect("it's listed");
    both.each("right-click", |rt| {
        let (x, y) = row(rt);
        rt.pointer_move(x, y);
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
    });
    assert!(both.rts[1].state.menus.open.as_ref().is_some_and(|open| open.session == "crew"), "the chat's own menu");
    both.each("closed", |rt| _ = rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() }));
    both.each("its button", |rt| {
        let [x, y, w, h] = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("chat-more") && e.path.contains("srow-crew")).expect("it has one").rect;
        click(rt, (x + w / 2.0, y + h / 2.0));
    });
    assert!(both.rts[1].state.menus.open.as_ref().is_some_and(|open| open.session == "crew"));
    both.each("closed again", |rt| _ = rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() }));
    let back = |both: &mut Both| both.each("back", |rt| rt.update(|s, _| crate::over::nav::go(s, Route::chats())));
    both.each("opened", |rt| click(rt, row(rt)));
    assert_eq!(both.rts[1].state.route(), Some(&Route::session("crew")));
    back(&mut both);
    both.each("in a tab", |rt| {
        let (x, y) = row(rt);
        rt.pointer_move(x, y);
        rt.button_down(x, y, rune::PointerButton::Middle);
        rt.button_up(x, y, rune::PointerButton::Middle);
    });
    assert_eq!(both.rts[1].state.chat().nav.ids().len(), 2);
    back(&mut both);
    both.each("archived", |rt| press_scope(rt, "Archived"));
    both.each("one only the list knows", |rt| press_words(rt, "Ended work"));
    assert_eq!(both.rts[1].state.route(), Some(&Route::session("old")));
    back(&mut both);
    both.each("recent", |rt| press_scope(rt, "Recent"));
    both.each("a project's heading", |rt| press_words(rt, "agenthail"));
    assert_eq!(both.rts[1].state.route(), Some(&Route::project("p1")));
}

#[test]
fn what_opens_chats_narrowed_and_two_panes_of_it_work_with_the_plugin() {
    if !isolated("chats::what_opens_chats_narrowed_and_two_panes_of_it_work_with_the_plugin") {
        return;
    }
    let mut both = Both::new((1440.0, 900.0));
    let run = |rt: &mut Runtime<App>, id: &'static str| rt.update(move |s, tx| _ = crate::commands::run(s, id, tx));
    both.each("home", |rt| rt.update(|s, _| crate::over::nav::go(s, Route::home())));
    both.each("the working chats", |rt| run(rt, "showWorking"));
    assert_eq!(listing::request(&both.rts[1].state).status.as_deref(), Some("working"));
    both.each("one agent's", |rt| rt.update(|s, _| crate::over::sessions::show_surface(s, "codex")));
    both.each("no filters", |rt| press_words(rt, "Clear filters"));
    both.each("home again", |rt| rt.update(|s, _| crate::over::nav::go(s, Route::home())));
    both.each("Find chat from elsewhere", |rt| {
        run(rt, "findSession");
        rest(rt);
        type_in(rt, "same");
    });
    assert_eq!(listing::request(&both.rts[1].state).query, "same");
    both.each("split", |rt| rt.update(|s, _| crate::shell::splits::split(s, rune_kit::shell::DockEdge::Right)));
    let queries = |rt: &Runtime<App>| rt.state.chats.iter().map(|p| p.page::<listing::State>().query.text.clone()).collect::<Vec<_>>();
    both.each("a search in the second", |rt| {
        run(rt, "findSession");
        rest(rt);
        type_in(rt, "importer");
    });
    assert_eq!(queries(&both.rts[1]), ["same", "importer"], "each pane has its own");
    // Each is narrowed where it was pressed.
    both.each("the first pane's status", |rt| pick(rt, "All statuses", "Working"));
    let status = both.rts[1].state.chats.iter().map(|p| p.page::<listing::State>().status.clone()).collect::<Vec<_>>();
    assert_eq!(status, [Some("working".to_string()), None]);
}

#[test]
fn the_app_draws_chats_with_the_same_filters_when_the_plugin_goes() {
    if !isolated("chats::the_app_draws_chats_with_the_same_filters_when_the_plugin_goes") {
        return;
    }
    let dir = Dir::new("chats-goes");
    let (mut rt, server) = opened(&dir, (1440.0, 900.0), true);
    pick(&mut rt, "All statuses", "Waiting on you");
    let read = server.asked.lock().unwrap().len();
    press_words(&mut rt, "Waiting on you");
    assert!(crate::kinds::menu_open(&rt.state));
    rt.update(|s, _| s.plugins.plugins.clear());
    frames(&mut rt);
    assert!(rt.presented("sessions").is_some() && !crate::kinds::menu_open(&rt.state), "the app's own page, with no menu left over");
    assert_eq!(listing::request(&rt.state).status.as_deref(), Some("waiting"));
    assert_eq!(server.asked.lock().unwrap().len(), read, "nothing is read again for it");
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
    let (mut rt, server) = opened(&dir, (1440.0, 900.0), false);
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

#[test]
fn a_list_read_again_the_same_runs_none_of_the_plugin() {
    if !isolated("chats::a_list_read_again_the_same_runs_none_of_the_plugin") {
        return;
    }
    let dir = Dir::new("chats-rests");
    let (mut rt, server) = opened(&dir, (1440.0, 900.0), true);
    let runs = |rt: &Runtime<App>| crate::plugins::get(&rt.state, "chats").unwrap().renders_for_test();
    let again = |rt: &mut Runtime<App>| {
        let (was, asked) = (runs(rt), server.asked.lock().unwrap().len());
        rt.update_if(|s, _| {
            listing::news(s);
            false
        });
        let start = std::time::Instant::now();
        while server.asked.lock().unwrap().len() == asked {
            assert!(start.elapsed() < WAIT, "it's read again");
            std::thread::sleep(std::time::Duration::from_millis(5));
            rt.frame(DT);
        }
        rest(rt);
        runs(rt) - was
    };
    // The first time brings more, as it asks for longer pages.
    again(&mut rt);
    assert_eq!(again(&mut rt), 0, "the same list");
    server.rows.lock().unwrap()[7].name = "Another name".into();
    assert!(again(&mut rt) > 0 && texts(&rt).iter().any(|t| t == "Another name"), "one that changed");
}

/// `n` chats in groups of 50, all shown.
fn long(n: usize, renamed: usize) -> feed::listing::Listing {
    let sessions: Vec<Session> = (0..n).map(|i| session(&format!("n{i}"), i as u64 % 60, json!({"name": format!("Chat {i}{}", if i < renamed { " renamed" } else { "" }), "gist": "Read the files and wrote down what they say", "project": {"id": format!("g{}", i / 50), "name": format!("Project {}", i / 50)}}))).collect();
    let families: Vec<_> = sessions.iter().map(|x| json!({"id": x.id, "rootId": x.id, "projectId": x.project_key(), "members": [{"id": x.id}]})).collect();
    let projects: Vec<_> = sessions.chunks(50).map(|its| json!({"id": its[0].project_key(), "name": its[0].project.as_ref().unwrap().name, "counts": {"families": its.len(), "sessions": its.len()}, "collapsedFamilyIds": its.iter().map(|x| &x.id).collect::<Vec<_>>()})).collect();
    feed::listing::Listing::first(feed::listing::Page { sessions, view: serde_json::from_value(json!({"projects": projects, "families": families})).unwrap(), next: None })
}

#[test]
fn a_long_list_in_the_tallest_window_stays_within_the_plugins_limits() {
    if !isolated("chats::a_long_list_in_the_tallest_window_stays_within_the_plugins_limits") {
        return;
    }
    let dir = Dir::new("chats-tall");
    let (mut rt, _) = opened(&dir, (1440.0, 3840.0), true);
    rt.update(|s, _| listing::show(s, long(2000, 0)));
    frames(&mut rt);
    for by in [-3000.0, -30000.0, 9000.0] {
        rt.wheel(870.0, 1900.0, by);
        frames(&mut rt);
        assert!(rt.presented("plugin-page-chats").is_some(), "the plugin still draws it");
        let rows = rt.elements().iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("srow-n"))).count();
        assert!((40..700).contains(&rows), "{rows} rows are laid out");
    }
}

/// How long each takes, in turns. Run it with `--profile perf` and AGENTHAIL_CHATS_PERF set.
#[test]
fn speed() {
    if std::env::var_os("AGENTHAIL_CHATS_PERF").is_none() || !isolated("chats::speed") {
        return;
    }
    type Do = fn(&mut Runtime<App>, usize, usize);
    let turn = |rt: &mut Runtime<App>, frames: usize| (0..frames).for_each(|_| _ = rt.frame(DT));
    let steps: [(&str, Do); 5] = [
        ("opened from Home", |rt, _, _| {
            rt.update(|s, _| crate::over::nav::go(s, Route::chats()));
            rt.frame(DT);
        }),
        ("drawn again, nothing changed", |rt, _, _| {
            rt.update(|s, _| s.clock += 0.001);
            rt.frame(DT);
        }),
        ("read again, one renamed", |rt, n, i| {
            let list = long(n, 1 + i % 2);
            let start = std::time::Instant::now();
            rt.update(move |s, _| listing::show(s, list));
            rt.frame(DT);
            LAST.set(Some(start.elapsed()));
        }),
        ("a letter typed, found at once", |rt, n, i| {
            let list = long(n.min(20), 0);
            let start = std::time::Instant::now();
            rt.update(move |s, _| {
                listing::state_mut(s).query = rune::TextEdit::new(if i % 2 == 0 { "c" } else { "ch" });
                listing::show(s, list);
            });
            rt.frame(DT);
            LAST.set(Some(start.elapsed()));
        }),
        ("a frame of scrolling", |rt, _, i| {
            rt.wheel(870.0, 600.0, if i % 40 < 20 { -60.0 } else { 60.0 });
            rt.frame(DT);
        }),
    ];
    thread_local!(static LAST: std::cell::Cell<Option<std::time::Duration>> = const { std::cell::Cell::new(None) });
    for n in [50, 1000, 3000] {
        let dirs = [Dir::new("speed-app"), Dir::new("speed-plugin")];
        let mut rts = [false, true].map(|plugin| {
            let mut rt = runtime(app(sessions(&["a"]), &dirs[usize::from(plugin)]), (1440.0, 900.0));
            if plugin {
                with_the_plugin(&mut rt);
            }
            rt
        });
        for (name, go) in &steps {
            let mut took = [Vec::new(), Vec::new()];
            for i in 0..41 {
                for (which, rt) in rts.iter_mut().enumerate() {
                    if i == 0 || *name != "a frame of scrolling" {
                        rt.update(|s, _| {
                            crate::over::nav::go(s, Route::chats());
                            listing::state_mut(s).query = rune::TextEdit::new("");
                            listing::show(s, long(n, 0));
                        });
                        turn(rt, 6);
                    }
                    if *name == "opened from Home" {
                        rt.update(|s, _| crate::over::nav::go(s, Route::home()));
                        turn(rt, 6);
                    }
                    LAST.set(None);
                    let start = std::time::Instant::now();
                    go(rt, n, i);
                    took[which].push(LAST.take().unwrap_or_else(|| start.elapsed()).as_secs_f64() * 1e3);
                }
            }
            assert!(rts[1].presented("plugin-page-chats").is_some() && rts[0].presented("sessions").is_some());
            let of = |v: &mut Vec<f64>| {
                v.sort_by(f64::total_cmp);
                (v[v.len() / 2], v[v.len() * 9 / 10])
            };
            let [mut one, mut two] = took;
            let ((app, app9), (plugin, plugin9)) = (of(&mut one), of(&mut two));
            println!("\nSPEED {n:>4} chats, {name}: app {app:.2} ms ({app9:.2}), plugin {plugin:.2} ms ({plugin9:.2})");
        }
    }
}

/// One renderer takes every picture, as each letter is handed over only once.
fn snap(gpu: &rune::render::Gpu, renderer: &mut rune::render::Renderer, rt: &mut Runtime<App>, size: (f32, f32), path: &std::path::Path) {
    let target = rune::render::Offscreen::new(&gpu.device, size.0 as u32, size.1 as u32);
    rt.frame(DT);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, rt);
    rune::render::write_png(path, size.0 as u32, size.1 as u32, &target.read(&gpu.device)).unwrap();
}

/// Pictures of both, in `app` and `plugin` under AGENTHAIL_SHOT_DIR.
#[test]
fn shot() {
    let Some(out) = std::env::var_os("AGENTHAIL_SHOT_DIR") else { return };
    if !isolated("chats::shot") {
        return;
    }
    let dir = Dir::new("chats-shot");
    drop(opened(&dir, (1440.0, 900.0), false));
    let gpu = rune::render::Gpu::headless();
    let mut renderer = rune::render::Renderer::new(&gpu.device, rune::render::OFFSCREEN_FORMAT);
    for (who, plugin) in [("app", false), ("plugin", true)] {
        let out = std::path::PathBuf::from(&out).join(who);
        std::fs::create_dir_all(&out).unwrap();
        for (look, dark) in [("dark", true), ("light", false)] {
            for size in [(1440.0, 900.0), (1100.0, 800.0), (1440.0, 2000.0)] {
                let (mut rt, server) = opened(&dir, size, plugin);
                rt.set_system_dark(dark);
                rest(&mut rt);
                let mut take = |rt: &mut Runtime<App>, what: &str| {
                    rt.pointer_move(5.0, size.1 - 5.0);
                    for _ in 0..40 {
                        rt.frame(DT);
                    }
                    snap(&gpu, &mut renderer, rt, size, &out.join(format!("{what}-{look}-{}x{}.png", size.0, size.1)));
                };
                take(&mut rt, "list");
                press_words(&mut rt, "All statuses");
                take(&mut rt, "menu");
                let at = at_words(&rt, |t| t == "Working", "-content").unwrap();
                click(&mut rt, at);
                take(&mut rt, "working");
                press_words(&mut rt, "Clear filters");
                press_scope(&mut rt, "Archived");
                take(&mut rt, "archived");
                server.down.store(true, Ordering::SeqCst);
                press_scope(&mut rt, "All");
                take(&mut rt, "error");
                server.down.store(false, Ordering::SeqCst);
                press_words(&mut rt, "Try again");
                rt.update(|s, _| crate::shell::splits::split(s, rune_kit::shell::DockEdge::Right));
                rest(&mut rt);
                take(&mut rt, "split");
            }
        }
    }
}

#[test]
fn two_panes_that_read_as_often_but_not_the_same_each_show_their_own() {
    if !isolated("chats::two_panes_that_read_as_often_but_not_the_same_each_show_their_own") {
        return;
    }
    let dir = Dir::new("chats-own");
    let (mut rt, _server) = opened(&dir, (1440.0, 900.0), true);
    rt.update(|s, _| crate::shell::splits::split(s, rune_kit::shell::DockEdge::Right));
    rest(&mut rt);
    let panes: Vec<_> = rt.state.chats.iter().map(|p| p.id).collect();
    // The same filters and as many changes, and more chats in the second.
    rt.update(|s, _| {
        for (pane, (n, name)) in panes.iter().zip([(2, "Only in the first"), (5, "Only in the second")]) {
            chat_pane::within(s, *pane, |s| {
                let mut listing = long(n, 0);
                listing.rows.values_mut().for_each(|x| x.name = name.into());
                let at = listing::state(s).changes;
                listing::show(s, listing);
                listing::state_mut(s).changes = 1000.max(at);
            });
        }
    });
    rt.frame(DT);
    rt.frame(DT);
    let words = texts(&rt);
    let n = |name: &str| words.iter().filter(|w| w.as_str() == name).count();
    assert_eq!((n("Only in the first"), n("Only in the second")), (2, 5), "{words:?}");
}

#[test]
fn one_press_narrows_and_opens_up_the_list_it_asks_for_and_a_page_that_breaks_has_no_say() {
    if !isolated("chats::one_press_narrows_and_opens_up_the_list_it_asks_for_and_a_page_that_breaks_has_no_say") {
        return;
    }
    let ui = r#"import { chats, open, run } from "@agenthail/api";
    let broken = false, gone = false;
    const list = () => { try { return chats.list(); } catch { return null; } };
    export function render() {
        const here = list();
        if (broken && here !== null) throw new Error("broken");
        if (gone && here !== null) return null;
        return <col gap={100}>
            <row key="come" h={30} onPress={() => { gone = true; open("chats"); run("plugin.mine.archived"); }}>Come</row>
            <row key="round" h={30} onPress={() => { gone = true; open("plugin/mine"); open("chats"); run("plugin.mine.archived"); }}>Round</row>
            <select name="pick" label="Pick" options={[{ value: "a", label: here ? "Of the chats" : "Of the page" }]} onChoose={() => {}} />
            <row key="both" h={30} onPress={() => { chats.narrow({ scope: "all" }); chats.unfold("p4", true); }}>Both</row>
            <row key="mixed" h={30} onPress={() => { chats.narrow({ scope: "archived" }); try { chats.load("more"); } catch {} }}>Mixed</row>
            {here ? here.groups.flatMap((g) => g.unfolded ? [<text key={g.key}>{`open ${g.key}`}</text>] : []) : null}
        </col>;
    }
    export function archived() { chats.narrow({ scope: "archived" }); }
    export function fail() { broken = true; }
    export function mend() { gone = false; }"#;
    let dir = Dir::new("chats-together");
    let plugins = std::path::PathBuf::from(dir.path()).join("plugins");
    std::fs::create_dir_all(plugins.join("mine")).unwrap();
    std::fs::write(plugins.join("mine/ui.tsx"), ui).unwrap();
    std::fs::write(plugins.join("mine/plugin.json"), json!({"title": "Mine", "page": true, "replaces": "chats", "commands": [{"name": "archived", "title": "Archived"}, {"name": "fail", "title": "Fail"}, {"name": "mend", "title": "Mend"}]}).to_string()).unwrap();
    let (mut rt, server) = opened(&dir, (1440.0, 900.0), false);
    rt.update(move |s, _| crate::plugins::start(s, plugins));
    let start = std::time::Instant::now();
    while rt.state.plugins.plugins.is_empty() {
        assert!(start.elapsed() < WAIT, "it loads");
        std::thread::sleep(std::time::Duration::from_millis(10));
        rt.frame(DT);
    }
    rest(&mut rt);
    let tap = |rt: &mut Runtime<App>, key: &str| {
        let at = rt.find(key).unwrap_or_else(|| panic!("{key}: {:?}", texts(rt)));
        click(rt, at);
    };
    let says = |rt: &Runtime<App>, words: &str| texts(rt).iter().any(|t| t == words);
    let asked = |server: &Server| server.asked.lock().unwrap().len();
    tap(&mut rt, "both");
    rest(&mut rt);
    assert!(says(&rt, "open p4") && listing::request(&rt.state).scope == "all", "{:?}", texts(&rt));
    let was = asked(&server);
    tap(&mut rt, "mixed");
    rest(&mut rt);
    assert_eq!((asked(&server), listing::request(&rt.state).scope.as_str()), (was, "all"), "neither is done");
    assert!(rt.state.ov.notice.take().is_some_and(|x| x.contains("another list at once")));

    // A menu is its page's, whatever another page calls one.
    tap(&mut rt, "plugin-select-pick-0-trigger");
    assert!(says(&rt, "Of the chats"));
    rt.update(|s, _| crate::over::nav::go(s, Route::at("plugin", vec!["mine".into()])));
    rt.frame(DT);
    assert!(rt.find("both").is_some() && !says(&rt, "Of the page"), "{:?}", texts(&rt));
    frames(&mut rt);
    assert_eq!(rt.state.plugins.open_for_test(), None);

    rt.update(|s, _| crate::over::nav::go(s, Route::chats()));
    rest(&mut rt);
    let run = |rt: &mut Runtime<App>, id: &'static str| {
        rt.update(move |s, tx| _ = crate::commands::run(s, id, tx));
        rest(rt);
    };
    // What it drew on an earlier visit gives it no say before it has drawn this time.
    rt.update(|s, _| crate::over::nav::go(s, Route::at("plugin", vec!["mine".into()])));
    frames(&mut rt);
    let was = asked(&server);
    tap(&mut rt, "come");
    rest(&mut rt);
    assert!(rt.state.route() == Some(&Route::chats()) && says(&rt, "All statuses"), "the app draws it");
    assert_eq!((asked(&server), listing::request(&rt.state).scope.as_str()), (was, "all"));
    run(&mut rt, "plugin.mine.mend");
    assert!(rt.find("both").is_some());

    // Nor what it drew just before it left and came back.
    let was = asked(&server);
    tap(&mut rt, "round");
    rest(&mut rt);
    assert!(rt.state.route() == Some(&Route::chats()) && says(&rt, "All statuses"));
    assert_eq!((asked(&server), listing::request(&rt.state).scope.as_str()), (was, "all"));
    run(&mut rt, "plugin.mine.mend");

    // Nor does a press begun on one of its pages end on the other.
    let (x, y) = rt.find("plugin-select-pick-0-trigger").unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.update(|s, _| crate::over::nav::go(s, Route::at("plugin", vec!["mine".into()])));
    frames(&mut rt);
    assert_eq!(rt.find("plugin-select-pick-0-trigger"), Some((x, y)));
    rt.pointer_up(x, y);
    frames(&mut rt);
    assert_eq!(rt.state.plugins.open_for_test(), None);
    tap(&mut rt, "plugin-select-pick-0-trigger");
    assert_eq!(rt.state.plugins.open_for_test(), Some("pick"), "one begun there does");
    rt.update(|s, _| crate::over::nav::go(s, Route::chats()));
    rest(&mut rt);

    // What's opened up belongs to the list it was asked of: it waits out a failure, and goes with another search.
    let set = |rt: &mut Runtime<App>, scope: usize| {
        rt.update(|s, _| listing::state_mut(s).scope = scope);
        rest(rt);
    };
    let all = listing::state(&rt.state).scope;
    set(&mut rt, 1);
    server.down.store(true, Ordering::SeqCst);
    let was = asked(&server);
    tap(&mut rt, "both");
    rest(&mut rt);
    let tried = server.asked.lock().unwrap()[was..].to_vec();
    assert!(!tried.is_empty() && tried.iter().all(|x| x.contains("scope=all") && !x.contains("projectId")), "nothing is read of the list before: {tried:?}");
    server.down.store(false, Ordering::SeqCst);
    rt.update(|s, _| listing::retry(s));
    rest(&mut rt);
    assert!(says(&rt, "open p4") && listing::state(&rt.state).scope == all, "{:?}", texts(&rt));
    set(&mut rt, 1);
    server.down.store(true, Ordering::SeqCst);
    tap(&mut rt, "both");
    rest(&mut rt);
    server.down.store(false, Ordering::SeqCst);
    let was = asked(&server);
    set(&mut rt, 1);
    assert!(listing::state(&rt.state).expanded.is_empty() && asked(&server) == was + 1, "another list starts folded, with nothing more read");
    set(&mut rt, all);
    assert!(listing::state(&rt.state).expanded.is_empty(), "and the first, asked for anew, too");

    // So it does if the list between never came either, and news that reads the list again is as good as a retry.
    for news in [false, true] {
        set(&mut rt, 1);
        server.down.store(true, Ordering::SeqCst);
        tap(&mut rt, "both");
        rest(&mut rt);
        if !news {
            set(&mut rt, 3);
        }
        server.down.store(false, Ordering::SeqCst);
        if news {
            rt.update(|s, _| listing::news(s));
            let start = std::time::Instant::now();
            while !listing::current(&rt.state) {
                assert!(start.elapsed() < WAIT, "it's read again");
                std::thread::sleep(std::time::Duration::from_millis(20));
                rt.frame(DT);
            }
            rest(&mut rt);
        } else {
            set(&mut rt, all);
        }
        assert_eq!((says(&rt, "open p4"), listing::state(&rt.state).expanded.len()), (news, usize::from(news)), "news {news}");
    }

    // Two lists asked for in one press: the first's is over all the same.
    set(&mut rt, 1);
    server.down.store(true, Ordering::SeqCst);
    tap(&mut rt, "both");
    rest(&mut rt);
    server.down.store(false, Ordering::SeqCst);
    rt.update(|s, _| {
        for scope in [3, all] {
            listing::state_mut(s).scope = scope;
            listing::retry(s);
        }
    });
    rest(&mut rt);
    assert!(!says(&rt, "open p4") && listing::current(&rt.state));

    run(&mut rt, "plugin.mine.fail");
    assert!(says(&rt, "All statuses"), "the app's own page is back");
    rt.state.ov.notice = None;
    let was = asked(&server);
    run(&mut rt, "plugin.mine.archived");
    assert_eq!((asked(&server), listing::request(&rt.state).scope.as_str()), (was, "all"), "it has no say over the app's page");
    assert!(rt.state.ov.notice.is_some());
}

#[test]
fn a_list_that_fails_to_change_takes_in_nothing_of_the_one_asked_for() {
    if !isolated("chats::a_list_that_fails_to_change_takes_in_nothing_of_the_one_asked_for") {
        return;
    }
    let dir = Dir::new("chats-failed");
    let (mut rt, server) = opened(&dir, (1440.0, 900.0), false);
    // More of the project than was read is asked for just as another list is.
    let all = feed::listing::SCOPES.iter().position(|(_, scope)| *scope == "all").unwrap();
    let recent = listing::state(&rt.state).scope;
    let had: Vec<String> = { let mut ids: Vec<_> = listing::state(&rt.state).listing.as_ref().unwrap().rows.keys().cloned().collect(); ids.sort(); ids };
    server.down.store(true, Ordering::SeqCst);
    let was = server.asked.lock().unwrap().len();
    rt.update(|s, _| {
        listing::unfold(s, "p2".into(), true);
        listing::unfold(s, "p4".into(), true);
        listing::state_mut(s).scope = all;
    });
    rest(&mut rt);
    server.down.store(false, Ordering::SeqCst);
    frames(&mut rt);
    std::thread::sleep(std::time::Duration::from_millis(100));
    frames(&mut rt);
    let tried = server.asked.lock().unwrap()[was..].to_vec();
    assert!(tried.len() == 1 && !tried[0].contains("projectId=p"), "{tried:?}");
    let now: Vec<String> = { let mut ids: Vec<_> = listing::state(&rt.state).listing.as_ref().unwrap().rows.keys().cloned().collect(); ids.sort(); ids };
    assert_eq!(now, had);
    // News reads it after all, and it starts folded, as a list just turned to does.
    rt.update(|s, _| listing::news(s));
    let start = std::time::Instant::now();
    while !listing::current(&rt.state) {
        assert!(start.elapsed() < WAIT, "it's read");
        std::thread::sleep(std::time::Duration::from_millis(20));
        rt.frame(DT);
    }
    assert!(listing::state(&rt.state).expanded.is_empty());
    // The same list read again keeps what's open.
    rt.update(|s, _| listing::unfold(s, "p4".into(), true));
    rest(&mut rt);
    rt.update(|s, _| listing::retry(s));
    rest(&mut rt);
    assert_eq!(listing::state(&rt.state).expanded.len(), 1);
    rt.update(|s, _| listing::state_mut(s).scope = recent);
    rest(&mut rt);
    assert!(!listing::state(&rt.state).listing.as_ref().unwrap().rows.contains_key("old"), "no archived chat among the recent");
}
