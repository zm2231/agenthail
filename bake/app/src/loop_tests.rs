use std::collections::HashMap;
use std::path::PathBuf;

use feed::catalog::Session;
use feed::derive::Recorded;
use feed::derive::live::{Fetched, Overview};
use rune::{AppSpec, Env, Runtime};
use serde_json::json;

use crate::transcript::Pane;
use crate::{App, Bg, Fixtures};

#[path = "text_scale_tests.rs"]
mod text_scale;
#[path = "keyboard_tests.rs"]
mod keyboard;
#[path = "role_pickers_tests.rs"]
mod role_pickers;
#[path = "project_menus_tests.rs"]
mod project_menus;
#[path = "mac_titlebar_tests.rs"]
mod mac_titlebar;
#[path = "shortcut_handler_tests.rs"]
mod shortcut_handlers;
#[path = "work_steps_tests.rs"]
mod work_steps;
#[path = "turn_speed_tests.rs"]
mod turn_speed;
#[path = "review_back_tests.rs"]
mod review_back;
#[path = "work_words_tests.rs"]
mod work_words;
#[path = "row_memo_tests.rs"]
mod rows_memo;
#[path = "row_memo_lines_tests.rs"]
mod rows_memo_lines;
#[path = "now_regions_tests.rs"]
mod now_regions;
#[path = "cream_tests.rs"]
mod cream;
#[path = "open_need_tests.rs"]
mod open_need;
#[path = "card_scroll_tests.rs"]
mod card_scroll;
#[path = "lead_ask_tests.rs"]
mod lead_ask;
#[path = "catchup_tests.rs"]
mod catchup;
#[path = "about_chat_tests.rs"]
mod about_chat;
#[path = "answers_tests.rs"]
mod answers;
#[path = "decisions_page_tests.rs"]
mod decisions_page;
#[path = "written_catchup_tests.rs"]
mod written_catchup;
#[path = "nav_tests.rs"]
mod nav;
#[path = "beside_tests.rs"]
mod beside;
#[path = "narrow_tests.rs"]
mod narrow;
#[path = "settings_touch_tests.rs"]
mod settings_touch;
#[path = "tab_move_tests.rs"]
mod tab_move;
#[path = "unreached_tests.rs"]
mod unreached;
#[path = "end_turn_wait_tests.rs"]
mod end_turn_wait;
#[path = "paste_unfocused_tests.rs"]
mod paste_unfocused;
#[path = "attach_phone_tests.rs"]
mod attach_phone;
#[path = "goal_queue_tests.rs"]
mod goal_queue;
#[path = "draft_import_tests.rs"]
mod draft_import;
#[path = "panel_toggle_tests.rs"]
mod panel_toggle;
#[path = "lanes_tests.rs"]
mod lanes;
#[path = "phone_tests.rs"]
pub(crate) mod phone;
#[path = "phone_pages_tests.rs"]
mod phone_pages;
#[path = "phone_frame_tests.rs"]
mod phone_frame;
#[path = "home_tests.rs"]
mod home;
#[path = "chats_tests.rs"]
mod chats;
#[path = "need_count_tests.rs"]
mod need_count;
#[path = "panel_tabs_tests.rs"]
mod panel_tabs;
#[path = "panel_decisions_tests.rs"]
mod panel_decisions;
#[path = "panel_card_tests.rs"]
mod panel_card;
#[path = "glass_keys_tests.rs"]
mod glass_keys;
#[path = "project_page_tests.rs"]
mod project_page;
#[path = "chat_target_tests.rs"]
mod chat_target;
#[path = "tab_overflow_tests.rs"]
mod tab_overflow;
#[path = "small_screen_tests.rs"]
mod small_screen;
#[path = "polish_tests.rs"]
mod polish;
#[path = "composer_fit_tests.rs"]
mod composer_fit;
#[path = "diff_colours_tests.rs"]
mod diff_colours;
#[path = "plugins_tests.rs"]
mod plugins;
#[path = "slow_disk_tests.rs"]
mod slow_disk;
#[path = "kinds_tests.rs"]
mod kinds;
#[path = "split_tests.rs"]
mod split;
#[path = "two_chats_tests.rs"]
mod two_chats;
#[path = "steer_now_tests.rs"]
mod steer_now;
#[path = "session_rows_tests.rs"]
mod session_rows;
#[path = "agent_rows_tests.rs"]
mod agent_rows;
#[path = "sidebar_tests.rs"]
mod sidebar;
#[cfg(feature = "frame-profile")]
#[path = "live_shape_tests.rs"]
mod live_shape;
#[cfg(feature = "frame-profile")]
#[path = "row_cost_tests.rs"]
mod row_cost;
#[cfg(feature = "frame-profile")]
#[path = "perf_probe_tests.rs"]
mod perf_probe;
#[path = "redraw_tests.rs"]
mod redraw;
#[path = "launch_reads_tests.rs"]
mod launch_reads;
#[path = "ledger_pace_tests.rs"]
mod ledger_pace;
#[path = "uptime_tests.rs"]
mod uptime;
#[path = "context_refetch_tests.rs"]
mod context_refetch;
#[path = "cut_results_tests.rs"]
mod cut_results;

const DT: f64 = 1.0 / 60.0;
const EPOCH: &str = "e1";

fn at(seq: u64) -> String {
    format!("2026-11-27T10:{:02}:00Z", seq % 60)
}

fn session(id: &str, minutes_ago: u64, extra: serde_json::Value) -> Session {
    let mut row = json!({
        "id": id,
        "surface": "claude",
        "name": id,
        "status": "idle",
        "lastActive": format!("2026-11-27T08:{:02}:00Z", 59 - minutes_ago.min(59)),
        "open": true,
        "project": {"id": "p1", "name": "Alpha"},
    });
    if let (Some(row), Some(extra)) = (row.as_object_mut(), extra.as_object()) {
        row.extend(extra.clone());
    }
    serde_json::from_value(row).unwrap()
}

fn sessions(ids: &[&str]) -> Vec<Session> {
    ids.iter().enumerate().map(|(i, id)| session(id, i as u64, json!({}))).collect()
}

fn recorded(seq: u64, sessions: Vec<Session>) -> Recorded {
    let mut raw: Recorded = serde_json::from_value(json!({
        "updatedAt": at(seq),
        "hostEpoch": EPOCH,
        "catalogSeq": seq,
        "projects": [{"id": "p1", "displayName": "Alpha", "lastActive": at(seq)}],
    }))
    .unwrap();
    raw.sessions = sessions;
    raw
}

fn snapshot(seq: u64, sessions: Vec<Session>, touched: Option<&[&str]>) -> Bg {
    Bg::Snapshot(at(seq), EPOCH.into(), seq, sessions, touched.map(|t| t.iter().map(|x| x.to_string()).collect()))
}

fn overview(seq: u64, sessions: Vec<Session>) -> Bg {
    Bg::Overview(Box::new(fetched(recorded(seq, sessions))))
}

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let dir = std::env::temp_dir().join(format!("agenthail-loop-{}-{unique}-{name}", std::process::id()));
        std::fs::create_dir_all(dir.join("items")).unwrap();
        Dir(dir)
    }

    fn path(&self) -> String {
        self.0.display().to_string()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn isolated(test: &str) -> bool {
    alone(&format!("loop_tests::{test}"))
}

pub(crate) fn alone(test: &str) -> bool {
    if std::env::var_os("AGENTHAIL_LOOP_CHILD").is_some() {
        return true;
    }
    let home = Dir::new(&format!("home-{test}"));
    let api = crate::api_watch::ApiWatch::new();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env("AGENTHAIL_LOOP_CHILD", "1")
        .env("HOME", &home.0)
        .env("CFFIXED_USER_HOME", &home.0)
        .env("AGENTHAIL_API_URL", api.url())
        .env_remove("AGENTHAIL_API_TOKEN")
        .env_remove("AGENTHAIL_FIXTURES")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_STATE_HOME")
        .output()
        .unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && said.contains("1 passed"), "{said}");
    assert_eq!(api.reached(), None, "the test reached the API");
    false
}

/// What a pretend server is asked: its path, and what's sent with it.
struct Ask {
    path: String,
    body: serde_json::Value,
}

/// A pretend server, each request on a thread of its own. Gives its address.
fn pretend(answer: impl Fn(Ask) -> (u16, serde_json::Value) + Send + Sync + 'static) -> String {
    use std::io::{BufRead, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let answer = std::sync::Arc::new(answer);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let answer = answer.clone();
            std::thread::spawn(move || {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let (mut first, mut line, mut length) = (String::new(), String::new(), 0);
                let _ = reader.read_line(&mut first);
                while reader.read_line(&mut line).unwrap_or(0) > 2 {
                    if let Some((_, n)) = line.trim_end().split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("content-length")) {
                        length = n.trim().parse().unwrap_or(0);
                    }
                    line.clear();
                }
                let mut body = vec![0; length];
                let _ = reader.read_exact(&mut body);
                let (status, reply) = answer(Ask { path: first.split_whitespace().nth(1).unwrap_or_default().into(), body: serde_json::from_slice(&body).unwrap_or_default() });
                let reply = reply.to_string();
                let _ = write!(stream, "HTTP/1.1 {status} X\r\nX-Agenthail-View-Version: 2\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
            });
        }
    });
    base
}

/// The app's connection to a server that takes every message, and what it's sent.
fn takes_messages(rt: &mut Runtime<App>) -> std::sync::mpsc::Receiver<serde_json::Value> {
    let (heard, messages) = std::sync::mpsc::channel();
    let base = pretend(move |ask| {
        if ask.body.to_string().contains("\"message\"") {
            let _ = heard.send(ask.body);
        }
        (200, json!({}))
    });
    rt.update(move |s, _| {
        let endpoint = feed::host::Endpoint::new(&base, feed::host::TokenSource::Given("t".into()));
        let client = endpoint.client().unwrap();
        s.hosts = feed::host::Hosts::at(endpoint);
        s.hosts.connected(client);
    });
    messages
}

fn app(sessions: Vec<Session>, dir: &Dir) -> App {
    let mut app = crate::empty(Overview::recorded(recorded(1, sessions)), false);
    app.sessions = app.ov.d.sessions.clone();
    app.now = app.ov.d.now;
    app.fixtures = Some(Fixtures { dir: dir.path(), streams: HashMap::new(), speed: 1.0 });
    app.status = "fixtures".into();
    app
}

fn runtime(app: App, size: (f32, f32)) -> Runtime<App> {
    crate::shell::keep::forget();
    let spec = AppSpec::<App> {
        poll: Some(crate::poll),
        on_key: Some(crate::on_key),
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        ..AppSpec::new("Agenthail", size, crate::init, crate::ui::view)
    };
    let mut rt = rune::App::new(spec).init(move || app).headless_runtime(size, Env { system_dark: true, scale: 1.0 });
    rt.frame(DT);
    rt.frame(DT);
    rt
}

fn send(rt: &Runtime<App>, message: Bg) {
    rt.state.outbox.send(message).unwrap();
}

fn fetched(mut recorded: Recorded) -> Fetched {
    Fetched { sessions: std::sync::Arc::new(std::mem::take(&mut recorded.sessions)), recorded, ledgers: HashMap::new(), held: Vec::new(), usage: None, moved: Vec::new() }
}

fn wake_in(rt: &Runtime<App>) -> f64 {
    rt.wake_deadline().expect("the loop always asks to wake") - rt.state.clock
}

fn shown_in_sidebar(rt: &Runtime<App>, id: &str) -> bool {
    let Some(([_, top, _, height], _)) = rt.presented("sidebar-scroll") else { return false };
    let Some(([_, y, _, h], _)) = rt.presented(&crate::shell::rows::chat_key(id)) else { return false };
    y >= top && y + h <= top + height
}

#[test]
fn a_burst_of_updates_in_one_frame_rebuilds_the_overview_once_from_the_newest() {
    if !isolated("a_burst_of_updates_in_one_frame_rebuilds_the_overview_once_from_the_newest") {
        return;
    }
    let dir = Dir::new("burst");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    let before = rt.state.rebuilds;

    send(&rt, snapshot(2, sessions(&["a", "b"]), None));
    send(&rt, snapshot(3, sessions(&["a", "b", "c"]), None));
    send(&rt, overview(4, sessions(&["a", "b", "c", "d"])));
    send(&rt, snapshot(5, sessions(&["a", "b", "c", "d", "e"]), None));
    send(&rt, snapshot(6, sessions(&["a", "b", "c", "d", "e", "f"]), None));
    rt.frame(DT);

    assert!(rt.state.inbox.try_recv().is_err(), "one frame takes every queued message");
    assert!(!rt.state.ov.live.stale(), "the overview is rebuilt in the same frame");
    assert_eq!(rt.state.rebuilds, before + 1, "five updates in one frame rebuild the overview once");
    assert_eq!(rt.state.ov.d.sessions.len(), 6);
    assert!(rt.state.ov.d.session("f").is_some());
    assert_eq!(rt.state.sessions.len(), 6);

    rt.frame(DT);
    rt.frame(DT);
    assert_eq!(rt.state.rebuilds, before + 1, "quiet frames don't rebuild again");
}

#[test]
fn a_reread_that_finds_the_same_sessions_does_not_rebuild_the_overview() {
    if !isolated("a_reread_that_finds_the_same_sessions_does_not_rebuild_the_overview") {
        return;
    }
    let dir = Dir::new("same");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    send(&rt, snapshot(2, sessions(&["a", "b"]), None));
    rt.frame(DT);
    let before = rt.state.rebuilds;

    send(&rt, Bg::Snapshot("2026-11-27T10:02:40Z".into(), EPOCH.into(), 3, sessions(&["a", "b"]), None));
    rt.frame(DT);
    assert_eq!(rt.state.rebuilds, before, "nothing the overview shows moved");

    send(&rt, snapshot(3, sessions(&["a", "b"]), None));
    rt.frame(DT);
    assert_eq!(rt.state.rebuilds, before + 1, "a new minute rebuilds so ages and time windows move on");

    send(&rt, Bg::Snapshot("2026-11-27T10:03:20Z".into(), EPOCH.into(), 4, sessions(&["a", "b", "c"]), None));
    rt.frame(DT);
    assert_eq!(rt.state.rebuilds, before + 2, "a real change still rebuilds in the same frame");
    assert!(rt.state.ov.d.session("c").is_some());
}

#[test]
fn a_failed_project_order_is_sent_again_on_the_next_read_within_the_same_minute() {
    if !isolated("a_failed_project_order_is_sent_again_on_the_next_read_within_the_same_minute") {
        return;
    }
    let dir = Dir::new("tiles-retry");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    let read = |at: &str| {
        let mut raw = recorded(2, sessions(&["a"]));
        raw.updated_at = at.into();
        raw.projects.push(serde_json::from_value(json!({"id": "p2", "displayName": "Beta"})).unwrap());
        raw.tile_order = Some(feed::projects::TileOrder { order: vec!["p1".into(), "p2".into()], pinned: Vec::new(), revision: 1 });
        Bg::Overview(Box::new(fetched(raw)))
    };
    send(&rt, read("2026-11-27T10:02:10Z"));
    rt.frame(DT);
    let fail = |rt: &mut Runtime<App>| {
        rt.update(|s, _| {
            let tiles = &mut s.ov.projects.tiles;
            let arranged: Vec<String> = tiles.saved().order;
            let arranged = if arranged.is_empty() { vec!["p1".to_string(), "p2".to_string()] } else { arranged };
            assert!(tiles.change(&feed::projects::TileChange::Step(arranged[1].clone(), -1), &arranged).is_some());
            tiles.answered(feed::projects::TileReply::Failed("timed out".into()));
            assert!(tiles.unsent());
        });
        rt.frame(DT);
    };
    fail(&mut rt);
    assert!(rt.state.ov.projects.tiles.unsent(), "nothing is sent again before a new read");
    let rebuilds = rt.state.rebuilds;
    send(&rt, read("2026-11-27T10:02:40Z"));
    rt.frame(DT);
    assert_eq!(rt.state.rebuilds, rebuilds, "the read changed nothing shown");
    assert!(!rt.state.ov.projects.tiles.unsent(), "the next read sends the order again");

    send(&rt, snapshot(5, sessions(&["a"]), None));
    rt.frame(DT);
    fail(&mut rt);
    send(&rt, read("2026-11-27T10:04:30Z"));
    rt.frame(DT);
    assert!(!rt.state.ov.projects.tiles.unsent(), "an overview read older than the chat list still sends the order again");
}

#[test]
fn a_session_list_that_brings_a_quiet_project_back_reads_its_work_at_once() {
    if !isolated("a_session_list_that_brings_a_quiet_project_back_reads_its_work_at_once") {
        return;
    }
    let dir = Dir::new("quiet");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    let (poke, asked) = std::sync::mpsc::channel();
    rt.state.overview_poke = Some(poke);
    let quiet = |last: &str| session("q", 0, json!({"lastActive": last, "project": {"id": "p2", "name": "Beta"}}));
    let mut raw = recorded(2, vec![session("a", 0, json!({})), quiet("2026-11-01T10:00:00Z")]);
    raw.projects.push(serde_json::from_value(json!({"id": "p2", "displayName": "Beta"})).unwrap());
    send(&rt, Bg::Overview(Box::new(fetched(raw))));
    rt.frame(DT);
    assert!(!asked.try_iter().any(|a| a == crate::Ask::Read("p2".into())), "a project quiet for weeks isn't read");

    send(&rt, snapshot(3, vec![session("a", 0, json!({})), quiet("2026-11-27T10:02:00Z")], Some(&["q"])));
    rt.frame(DT);
    assert!(asked.try_iter().any(|a| a == crate::Ask::Read("p2".into())), "its work is asked for in the same frame, not at the next overview read");
}

fn daemon_log() -> (feed::catalog::Client, std::sync::mpsc::Receiver<(String, std::time::Instant)>, std::sync::mpsc::Sender<()>) {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (heard, log) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = std::sync::Arc::new(std::sync::Mutex::new(Some(held)));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (heard, held) = (heard.clone(), held.clone());
            std::thread::spawn(move || {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap_or_default();
                let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                        break;
                    }
                }
                let first = path.starts_with("/api/v1/snapshot").then(|| held.lock().unwrap().take()).flatten();
                let _ = heard.send((path, std::time::Instant::now()));
                if let Some(held) = first {
                    let _ = held.recv();
                }
                let mut stream = stream;
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}");
            });
        }
    });
    (feed::catalog::Client::new(&base, "t"), log, release)
}

#[test]
fn a_ledger_asked_for_between_overview_reads_is_read_without_waiting_for_the_next_one() {
    let (client, log, release) = daemon_log();
    let (outbox, inbox) = agenthail_ui::wake::channel();
    let (poke, poked) = std::sync::mpsc::channel();
    let stream = feed::watch::Stream::default();
    stream.open();
    crate::watch_overview(client, outbox, poked, stream);
    let deadline = std::time::Instant::now() + WAIT;
    while !log.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())).is_ok_and(|(path, _)| path.starts_with("/api/v1/snapshot")) {
        assert!(std::time::Instant::now() < deadline, "the first overview read never came");
    }
    poke.send(crate::Ask::Refresh).unwrap();
    poke.send(crate::Ask::Read("p2".into())).unwrap();
    release.send(()).unwrap();
    let asked = std::time::Instant::now();
    let deadline = asked + WAIT;
    while !inbox.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())).is_ok_and(|m| matches!(m, Bg::Overview(_) | Bg::OverviewError(..))) {
        assert!(std::time::Instant::now() < deadline, "the first overview read never landed");
    }
    loop {
        let (path, _) = log.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())).expect("the ledger was never read");
        assert!(!path.starts_with("/api/v1/snapshot"), "the ledger read waited behind the next overview read");
        if path.starts_with("/api/v1/ledger") {
            break;
        }
    }
}

#[test]
fn an_older_snapshot_in_a_burst_does_not_replace_a_newer_one() {
    if !isolated("an_older_snapshot_in_a_burst_does_not_replace_a_newer_one") {
        return;
    }
    let dir = Dir::new("older");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));

    let before = rt.state.rebuilds;
    send(&rt, snapshot(5, sessions(&["a", "b", "c"]), None));
    send(&rt, snapshot(3, sessions(&["a"]), None));
    rt.frame(DT);

    assert_eq!(rt.state.rebuilds, before + 1);
    assert_eq!(rt.state.ov.d.sessions.len(), 3);
    assert!(!rt.state.ov.live.stale());
}

fn bare(_: &App, _: &mut rune::Cx<App>) -> rune::El {
    rune::col()
}

fn unframed(app: App) -> Runtime<App> {
    let spec = AppSpec::<App> { poll: Some(crate::poll), ..AppSpec::new("Agenthail", (1440.0, 900.0), crate::init, bare) };
    rune::App::new(spec).init(move || app).headless_runtime((1440.0, 900.0), Env { system_dark: true, scale: 1.0 })
}

fn streaming(app: &mut App, id: &str) -> feed::wake::Sender<feed::source::Message> {
    let (stream, live) = agenthail_ui::wake::channel();
    let mut pane = Pane::new();
    pane.live = Some(feed::source::Feed::new(live).0);
    app.panes.insert(id.into(), pane);
    stream
}

fn rings() -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
    let rings = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = rings.clone();
    agenthail_ui::wake::MAIN.install(move || {
        counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    rings
}

type Rang = std::sync::Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>>;

fn tagged_rings() -> Rang {
    let rang = Rang::default();
    let heard = rang.clone();
    agenthail_ui::wake::MAIN.install(move || heard.lock().unwrap().push(std::thread::current().id()));
    rang
}

fn rang_by(rang: &Rang, from: usize, id: std::thread::ThreadId) -> usize {
    rang.lock().unwrap()[from..].iter().filter(|x| **x == id).count()
}

fn rang_by_others(rang: &Rang, from: usize, id: std::thread::ThreadId) -> bool {
    rang.lock().unwrap()[from..].iter().any(|x| *x != id)
}

fn rung(rings: &std::sync::atomic::AtomicUsize) -> usize {
    rings.load(std::sync::atomic::Ordering::SeqCst)
}

fn settle(rt: &mut Runtime<App>) {
    let started = std::time::Instant::now();
    while agenthail_ui::wake::MAIN.rung() {
        assert!(started.elapsed() < WAIT, "the loop keeps waking itself");
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn settle_poll(rt: &mut Runtime<App>) {
    let started = std::time::Instant::now();
    while agenthail_ui::wake::MAIN.rung() {
        assert!(started.elapsed() < WAIT, "the loop keeps waking itself");
        let clock = rt.state.clock + DT;
        rt.update_if(|s, tx| crate::poll(s, clock, tx));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn answering(body: &'static str) -> feed::catalog::Client {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                let mut stream = stream;
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
        }
    });
    feed::catalog::Client::new(&base, "t")
}

#[test]
fn an_idle_loop_arms_no_timer_and_a_poll_with_nothing_to_drain_changes_nothing() {
    if !isolated("an_idle_loop_arms_no_timer_and_a_poll_with_nothing_to_drain_changes_nothing") {
        return;
    }
    let dir = Dir::new("idle");
    let mut rt = runtime(app(sessions(&["a", "b"]), &dir), (1440.0, 900.0));
    rt.frame(DT);
    assert_eq!(rt.wake_deadline(), None, "nothing pending arms no timer");
    let clock = rt.state.clock + DT;
    let mut drew = true;
    rt.update_if(|s, tx| {
        drew = crate::poll(s, clock, tx);
        drew
    });
    assert!(!drew, "a poll that drains nothing changes nothing, so nothing draws");
    assert_eq!(rt.wake_deadline(), None);
}

#[test]
fn a_session_list_posted_with_no_timer_armed_wakes_the_loop_and_shows_in_one_frame() {
    if !isolated("a_session_list_posted_with_no_timer_armed_wakes_the_loop_and_shows_in_one_frame") {
        return;
    }
    let rang = tagged_rings();
    let dir = Dir::new("posted");
    let mut rt = runtime(app(sessions(&["a"]), &dir), (1440.0, 900.0));
    let started = std::time::Instant::now();
    let mut seq = 2;
    let name = loop {
        assert!(started.elapsed() < WAIT, "no attempt saw the post wake the loop on its own");
        settle(&mut rt);
        assert_eq!(rt.wake_deadline(), None);
        let base = rang.lock().unwrap().len();
        let out = rt.state.outbox.clone();
        let name = format!("b{seq}");
        let posted = name.clone();
        let poster = std::thread::spawn(move || {
            out.send(snapshot(seq, sessions(&["a", &posted]), None)).unwrap();
            std::thread::current().id()
        })
        .join()
        .unwrap();
        let by = rang_by(&rang, base, poster);
        assert!(by <= 1, "the post wakes the loop once, not {by} times");
        if by == 1 && !rang_by_others(&rang, base, poster) {
            break name;
        }
        seq += 1;
    };
    rt.frame(DT);
    assert!(rt.state.ov.d.session(&name).is_some() && !rt.state.ov.live.stale(), "the next frame takes it and rebuilds what shows");
}

#[test]
fn a_post_that_lands_while_the_loop_drains_wakes_it_again() {
    if !isolated("a_post_that_lands_while_the_loop_drains_wakes_it_again") {
        return;
    }
    let rang = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let heard = rang.clone();
    agenthail_ui::wake::MAIN.install(move || heard.lock().unwrap().push(std::thread::current().id()));
    let me = std::thread::current().id();
    let mine = |from: usize| rang.lock().unwrap()[from..].iter().filter(|id| **id == me).count();
    let others = |from: usize| rang.lock().unwrap()[from..].iter().any(|id| *id != me);
    let dir = Dir::new("mid");
    let mut rt = unframed(app(sessions(&["a"]), &dir));
    let started = std::time::Instant::now();
    let mut seq = 2;
    let added = loop {
        assert!(started.elapsed() < WAIT, "no attempt saw the post after the drain began wake the loop on its own");
        settle(&mut rt);
        let base = rang.lock().unwrap().len();
        let out = rt.state.outbox.clone();
        out.send(snapshot(seq, sessions(&["a", "b"]), None)).unwrap();
        out.send(snapshot(seq + 1, sessions(&["a", "b"]), None)).unwrap();
        let first = rang.lock().unwrap().len();
        let clock = rt.state.clock + DT;
        let posted = std::sync::Arc::new(std::sync::Mutex::new(0));
        let at = posted.clone();
        let latest = rang.clone();
        rt.update_if(move |s, tx| {
            let changed = crate::poll(s, clock, tx);
            *at.lock().unwrap() = latest.lock().unwrap().len();
            out.send(snapshot(seq + 2, sessions(&["a", "b", &format!("c{seq}")]), None)).unwrap();
            changed
        });
        let posted = *posted.lock().unwrap();
        let (burst, post) = (mine(base) - mine(first), mine(posted));
        assert!(burst <= 1 && post <= 1, "a burst wakes once and a post after the drain began once more: {burst} and {post}");
        if others(base) || burst == 0 || post == 0 {
            seq += 3;
            continue;
        }
        break format!("c{seq}");
    };
    rt.frame(DT);
    assert!(rt.state.ov.d.session(&added).is_some());
}

#[test]
fn a_stream_batch_wakes_the_loop_and_an_open_stream_does_not_poll_every_frame() {
    if !isolated("a_stream_batch_wakes_the_loop_and_an_open_stream_does_not_poll_every_frame") {
        return;
    }
    let rang = tagged_rings();
    let dir = Dir::new("stream");
    let mut first = app(sessions(&["a"]), &dir);
    let stream = streaming(&mut first, "a");
    let mut rt = unframed(first);
    let started = std::time::Instant::now();
    let mut tries = 0;
    let status = loop {
        assert!(started.elapsed() < WAIT, "no attempt saw the stream wake the loop on its own");
        settle(&mut rt);
        assert!(rt.wake_deadline().is_none_or(|at| at - rt.state.clock > 0.1), "an open stream doesn't ask for every frame");
        tries += 1;
        let status = format!("live {tries}");
        let base = rang.lock().unwrap().len();
        let (sending, sent) = (stream.clone(), status.clone());
        let streamer = std::thread::spawn(move || {
            sending.send(feed::source::Message::Status(sent)).unwrap();
            std::thread::current().id()
        })
        .join()
        .unwrap();
        let by = rang_by(&rang, base, streamer);
        assert!(by <= 1, "the stream wakes the loop once, not {by} times");
        if by == 1 && !rang_by_others(&rang, base, streamer) {
            break status;
        }
    };
    let clock = rt.state.clock + DT;
    let mut drew = false;
    rt.update_if(|s, tx| {
        drew = crate::poll(s, clock, tx);
        drew
    });
    assert!(drew, "a new stream status redraws");
    assert_eq!(rt.state.panes["a"].status, status);
}

#[test]
fn an_unconfirmed_change_that_expires_shows_the_daemon_value_in_the_same_poll() {
    if !isolated("an_unconfirmed_change_that_expires_shows_the_daemon_value_in_the_same_poll") {
        return;
    }
    let dir = Dir::new("expire");
    let mut rt = unframed(app(sessions(&["a"]), &dir));
    rt.frame(DT);
    let started = std::time::Instant::now();
    let mut tries = 0;
    let expires = loop {
        assert!(started.elapsed() < WAIT, "every change expired before a frame showed it");
        tries += 1;
        let alias = format!("renamed {tries}");
        let expires = std::time::Instant::now() + std::time::Duration::from_millis(40);
        let mut patched = false;
        rt.update(|s, _| patched = s.ov.live.patch("a", feed::menu::Patch::Alias(Some(alias.clone())), expires - feed::derive::live::EXPECT_HOLD));
        rt.frame(DT);
        if patched && std::time::Instant::now() < expires {
            assert_eq!(rt.state.ov.d.session("a").and_then(|x| x.alias.clone()), Some(alias), "the change shows while it waits");
            break expires;
        }
    };
    std::thread::sleep(expires.saturating_duration_since(std::time::Instant::now()));
    rt.frame(DT);
    assert!(!rt.state.ov.live.stale());
    assert_eq!(rt.state.ov.d.session("a").and_then(|x| x.alias.clone()), None, "the expiry poll shows the daemon value");
}

#[test]
fn a_second_unconfirmed_change_keeps_its_own_expiry_after_the_first_lapses() {
    if !isolated("a_second_unconfirmed_change_keeps_its_own_expiry_after_the_first_lapses") {
        return;
    }
    let dir = Dir::new("expire-two");
    let mut rt = unframed(app(sessions(&["a", "b"]), &dir));
    rt.frame(DT);
    let hold = feed::derive::live::EXPECT_HOLD;
    let started = std::time::Instant::now();
    let mut tries = 0;
    loop {
        assert!(started.elapsed() < WAIT, "the second change always expired before the first one's poll");
        tries += 1;
        let now = std::time::Instant::now();
        let (first, second) = (now + std::time::Duration::from_millis(40), now + std::time::Duration::from_millis(400));
        let mut patched = false;
        rt.update(|s, _| {
            patched = s.ov.live.patch("a", feed::menu::Patch::Alias(Some(format!("one {tries}"))), first - hold);
            patched &= s.ov.live.patch("b", feed::menu::Patch::Alias(Some(format!("two {tries}"))), second - hold);
        });
        rt.frame(DT);
        std::thread::sleep(first.saturating_duration_since(std::time::Instant::now()));
        let clock = rt.state.clock + now.elapsed().as_secs_f64();
        rt.update_if(|s, tx| crate::poll(s, clock, tx));
        if !patched || std::time::Instant::now() >= second {
            std::thread::sleep(second.saturating_duration_since(std::time::Instant::now()) + std::time::Duration::from_millis(10));
            rt.frame(DT);
            continue;
        }
        assert_eq!(rt.state.ov.d.session("a").and_then(|x| x.alias.clone()), None);
        let next = agenthail_ui::wake::next(agenthail_ui::wake::Window::Main).expect("a deadline is armed");
        assert_eq!(next, second, "the second change's expiry is armed");
        break;
    }
}

#[test]
fn a_stream_that_goes_quiet_catches_up_at_its_deadline_and_redraws() {
    if !isolated("a_stream_that_goes_quiet_catches_up_at_its_deadline_and_redraws") {
        return;
    }
    let dir = Dir::new("quiet-stream");
    let mut first = app(sessions(&["a"]), &dir);
    let stream = streaming(&mut first, "a");
    let mut rt = unframed(first);
    rt.frame(DT);
    std::thread::sleep(std::time::Duration::from_millis(200));
    settle(&mut rt);
    stream.send(feed::source::Message::Status("live".into())).unwrap();
    rt.frame(DT);
    let wake = wake_in(&rt);
    assert!((wake - crate::streams::REPLAY_QUIET_SECS).abs() < 0.1, "wakes when the stream goes quiet, in {wake}");
    let poll_at = |rt: &mut Runtime<App>, clock: f64| {
        let mut drew = false;
        rt.update_if(|s, tx| {
            drew = crate::poll(s, clock, tx);
            drew
        });
        drew
    };
    let before = rt.state.clock + wake / 2.0;
    assert!(!poll_at(&mut rt, before), "nothing changes before the stream goes quiet");
    assert!(poll_at(&mut rt, before + wake), "catching up changes what shows");
    assert!(rt.state.panes["a"].caught_up);
}

#[test]
fn a_layout_that_cannot_be_written_retries_on_a_wait_not_in_a_loop() {
    if !isolated("a_layout_that_cannot_be_written_retries_on_a_wait_not_in_a_loop") {
        return;
    }
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Application Support");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("Agenthail"), "not a folder").unwrap();
    let rings = rings();
    let dir = Dir::new("layout");
    let mut first = app(sessions(&["a"]), &dir);
    first.ov.persist = true;
    let mut rt = unframed(first);
    rt.frame(DT);
    let mut last = std::time::Instant::now();
    let mut run = |rt: &mut Runtime<App>, for_ms: u64, done: &dyn Fn() -> bool| {
        let mut polls = 0;
        let started = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_millis(for_ms) || !done() {
            assert!(started.elapsed() < WAIT, "the layout never reached the state it waits for");
            let due = agenthail_ui::wake::next(agenthail_ui::wake::Window::Main).is_some_and(|at| at <= std::time::Instant::now());
            if agenthail_ui::wake::MAIN.rung() || due {
                rt.frame(last.elapsed().as_secs_f64().max(DT));
                last = std::time::Instant::now();
                polls += 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        polls
    };
    let mut polls = run(&mut rt, 800, &|| true);
    assert!(polls <= 3, "a failing write waits before trying again: {polls} polls, {} rings", rung(&rings));
    polls += run(&mut rt, 0, &|| crate::over::layout::failure().is_some());
    assert!(crate::over::layout::failure().is_some(), "the failure shows");
    let first = crate::over::layout::failed_at();
    polls += run(&mut rt, 1900, &|| crate::over::layout::failed_at() != first);
    assert!(crate::over::layout::failure().is_some(), "the first retry fails the same way");
    std::fs::remove_file(home.join("Agenthail")).unwrap();
    polls += run(&mut rt, 0, &|| crate::over::layout::failure().is_none() && home.join("Agenthail/layout.json").exists());
    assert!(crate::over::layout::failure().is_none(), "the retry after the wait saves and clears the warning");
    assert!(home.join("Agenthail/layout.json").exists());
    assert!(polls <= 12, "retries stay paced: {polls} polls");
}

#[test]
fn a_quiet_poll_does_not_encode_the_layout_and_a_typed_draft_is_still_saved() {
    if !isolated("a_quiet_poll_does_not_encode_the_layout_and_a_typed_draft_is_still_saved") {
        return;
    }
    let dir = Dir::new("layout-quiet");
    let mut first = app(sessions(&["a"]), &dir);
    first.ov.persist = true;
    let mut rt = runtime(first, (1440.0, 900.0));
    for _ in 0..30 {
        rt.frame(DT);
    }
    let before = crate::over::layout::encodes();
    for _ in 0..30 {
        let clock = rt.state.clock + DT;
        rt.update_if(|s, tx| crate::poll(s, clock, tx));
    }
    assert_eq!(crate::over::layout::encodes(), before, "polls with nothing new encode nothing");

    rt.update(|s, _| s.drafts.set("x", "typed just now"));
    let saved = std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Application Support/Agenthail/layout.json");
    let started = std::time::Instant::now();
    while !std::fs::read_to_string(&saved).is_ok_and(|t| t.contains("typed just now")) {
        assert!(started.elapsed() < WAIT, "the typed draft reaches the saved layout");
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    for _ in 0..3 {
        let clock = rt.state.clock + DT;
        rt.update_if(|s, tx| crate::poll(s, clock, tx));
    }
    let settled = crate::over::layout::encodes();
    for _ in 0..30 {
        let clock = rt.state.clock + DT;
        rt.update_if(|s, tx| crate::poll(s, clock, tx));
    }
    assert_eq!(crate::over::layout::encodes(), settled, "quiet again after the save");
}

#[test]
fn a_change_reaches_the_saved_layout_with_no_wake_but_its_own() {
    if !isolated("a_change_reaches_the_saved_layout_with_no_wake_but_its_own") {
        return;
    }
    let _rings = rings();
    let dir = Dir::new("layout-own-wake");
    let mut first = app(vec![session("a", 0, json!({"capabilities": {"send": true}}))], &dir);
    first.ov.persist = true;
    let mut rt = runtime(first, (1440.0, 900.0));
    let saved = std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Application Support/Agenthail/layout.json");
    let run = |rt: &mut Runtime<App>, for_ms: u64| {
        let started = std::time::Instant::now();
        let mut last = started;
        while started.elapsed() < std::time::Duration::from_millis(for_ms) {
            let since = last.elapsed().as_secs_f64();
            let due = rt.wake_deadline().is_some_and(|at| at <= rt.state.clock + since);
            if agenthail_ui::wake::MAIN.rung() || due {
                rt.frame(since.max(DT));
                last = std::time::Instant::now();
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    };
    rt.settle_all();
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("a")));
    let frames = |rt: &mut Runtime<App>| {
        for _ in 0..100 {
            rt.frame(DT);
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
    };
    frames(&mut rt);
    rt.update(|s, tx| {
        s.chat_mut().composer.focused = true;
        tx.focus("composer", false);
    });
    frames(&mut rt);
    run(&mut rt, 500);
    assert!(rt.presented("composer").is_some_and(|_| rt.state.chat().composer.focused), "the message box is ready: {:?} {:?}", rt.state.route(), rt.elements().iter().filter(|e| e.focused).map(|e| e.path.clone()).collect::<Vec<_>>());
    type Change = (&'static str, fn(&mut Runtime<App>));
    let changes: [Change; 4] = [
        ("typed in the box", |rt| rt.ime(rune::Ime::Commit("typed in the box".into()))),
        (" and more", |rt| rt.ime(rune::Ime::Commit(" and more".into()))),
        ("a lead's draft", |rt| rt.update(|s, _| { s.ov.projects.lead_drafts.insert("p1".into(), rune::TextEdit::new("a lead's draft")); })),
        ("folded-group", |rt| rt.update(|s, _| { s.ov.groups.insert("folded-group".into(), true); })),
    ];
    let mut missed = Vec::new();
    for (mark, change) in changes {
        change(&mut rt);
        rt.frame(DT);
        run(&mut rt, 800);
        if !std::fs::read_to_string(&saved).unwrap_or_default().contains(mark) {
            missed.push(mark);
        }
    }
    assert!(rt.state.chat().composer.text.contains("typed in the box and more"), "{:?}", rt.state.chat().composer.text);
    let (views, encodes) = (agenthail_ui::rows::built::views(), crate::over::layout::encodes());
    run(&mut rt, 1500);
    assert_eq!((agenthail_ui::rows::built::views() - views, crate::over::layout::encodes() - encodes), (0, 0), "a save redraws nothing, and nothing more is encoded once it is made");
    rt.ime(rune::Ime::Commit("!".into()));
    rt.frame(DT);
    let views = agenthail_ui::rows::built::views();
    let encodes = crate::over::layout::encodes();
    run(&mut rt, 250);
    assert!(crate::over::layout::encodes() - encodes <= 2, "one more key is saved once or twice");
    run(&mut rt, 1500);
    assert!(agenthail_ui::rows::built::views() - views <= 1, "the save after a key draws no more frames: {}", agenthail_ui::rows::built::views() - views);
    assert!(missed.is_empty(), "not saved within a second of the change: {missed:?}");
}

#[test]
fn opening_renaming_and_closing_a_window_each_reach_the_saved_layout_without_a_redraw() {
    if !isolated("opening_renaming_and_closing_a_window_each_reach_the_saved_layout_without_a_redraw") {
        return;
    }
    let dir = Dir::new("layout-windows");
    let mut first = app(sessions(&["a", "b"]), &dir);
    first.ov.persist = true;
    let mut rt = runtime(first, (1440.0, 900.0));
    for _ in 0..30 {
        rt.frame(DT);
    }
    let saved = std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Application Support/Agenthail/layout.json");
    let windows = || -> Vec<String> {
        let layout: serde_json::Value = std::fs::read_to_string(&saved).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        feed::windows::read(&layout["windows"]).into_iter().map(|w| w.session).collect()
    };
    let mut reaches = |act: &dyn Fn(&mut App), want: &[&str]| {
        rt.update_if(|s, _| {
            act(s);
            false
        });
        let started = std::time::Instant::now();
        while windows() != want {
            assert!(started.elapsed() < WAIT, "the saved windows are {:?}, not {want:?}", windows());
            rt.update_if(|s, _| {
                crate::over::layout::save_if_touched(s, false);
                false
            });
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    reaches(
        &|s| {
            crate::ui::window::open(s, "b");
        },
        &["b"],
    );
    reaches(&|s| crate::ui::window::rekeyed(s, "b", "c"), &["c"]);
    reaches(
        &|s| {
            let id = s.windows.of("c").unwrap();
            crate::ui::window::close(s, id);
        },
        &[],
    );
}

#[test]
fn a_copied_path_note_arms_its_own_expiry() {
    if !isolated("a_copied_path_note_arms_its_own_expiry") {
        return;
    }
    let dir = Dir::new("copied");
    let mut rt = unframed(app(sessions(&["a"]), &dir));
    rt.frame(DT);
    let copied = std::time::Instant::now();
    rt.update(|s, _| s.attach.sent.entry("k".into()).or_default().copied = Some(copied));
    let clock = rt.state.clock + DT;
    rt.update_if(|s, tx| crate::poll(s, clock, tx));
    let next = agenthail_ui::wake::next(agenthail_ui::wake::Window::Main).expect("the note's expiry is woken for");
    assert_eq!(next, copied + std::time::Duration::from_secs(2), "wakes when the note lapses");
}

#[test]
fn a_module_result_wakes_the_loop_and_shows_in_one_frame() {
    if !isolated("a_module_result_wakes_the_loop_and_shows_in_one_frame") {
        return;
    }
    let rings = rings();
    let dir = Dir::new("module");
    let mut a = app(sessions(&["a"]), &dir);
    a.hosts.connected(answering(r#"{"role":{"label":"worker","source":"assigned"}}"#));
    let mut rt = unframed(a);
    rt.frame(DT);
    settle(&mut rt);
    let mut seen = rung(&rings);
    rt.update(|s, _| crate::ui::role::refresh(s, "a"));
    let started = std::time::Instant::now();
    while crate::ui::role::shown(&rt.state, "a").is_none() && started.elapsed() < WAIT {
        std::thread::sleep(std::time::Duration::from_millis(10));
        if rung(&rings) != seen {
            seen = rung(&rings);
            rt.frame(DT);
        }
    }
    assert_eq!(crate::ui::role::shown(&rt.state, "a"), Some(("worker", "assigned")), "frames ran only when a result rang");
}

#[test]
fn a_post_while_only_a_session_window_runs_rings_main_which_drains_it() {
    if !isolated("a_post_while_only_a_session_window_runs_rings_main_which_drains_it") {
        return;
    }
    let rang = tagged_rings();
    let started = std::time::Instant::now();
    let mut tries = 0;
    loop {
        assert!(started.elapsed() < WAIT, "other wakes landed on every attempt");
        tries += 1;
        let dir = Dir::new(&format!("window-{tries}"));
        let mut main = unframed(app(sessions(&["a"]), &dir));
        main.frame(DT);
        let mut id = 0;
        main.update(|s, _| id = crate::ui::window::open(s, "a"));
        settle(&mut main);
        let spec = AppSpec::<App> { poll: Some(crate::ui::window::poll), ..AppSpec::new("Session", (900.0, 820.0), crate::placeholder, crate::ui::session_window) };
        let mut window = rune::App::new(spec).headless_runtime((900.0, 820.0), Env { system_dark: true, scale: 1.0 });
        std::mem::swap(&mut main.state, &mut window.state);
        crate::ui::window::on_enter(&mut window.state, Some(&format!("session-{id}")));
        window.frame(DT);
        settle_poll(&mut window);
        let base = rang.lock().unwrap().len();
        let out = window.state.outbox.clone();
        let poster = std::thread::spawn(move || {
            out.send(snapshot(2, sessions(&["a", "b"]), None)).unwrap();
            std::thread::current().id()
        })
        .join()
        .unwrap();
        assert!(agenthail_ui::wake::MAIN.rung(), "main's wake is asked for since main last polled, whichever window is in front");
        for _ in 0..3 {
            window.frame(DT);
        }
        assert!(window.state.ov.d.session("b").is_none(), "the app-wide drain runs only in main's poll");
        assert!(agenthail_ui::wake::MAIN.rung(), "main's wake stays owed until main polls");
        crate::ui::window::on_leave(&mut window.state, Some(&format!("session-{id}")));
        std::mem::swap(&mut main.state, &mut window.state);
        let polled = rang.lock().unwrap().len();
        main.frame(DT);
        assert!(main.state.ov.d.session("b").is_some(), "main's poll takes it");
        let clock = main.state.clock + DT;
        main.update_if(|s, tx| crate::poll(s, clock, tx));
        let owed = agenthail_ui::wake::MAIN.rung();
        let by = rang_by(&rang, base, poster);
        assert!(by <= 1, "the post rings main once, not {by} times");
        if owed {
            let waited = std::time::Instant::now();
            while rang.lock().unwrap().len() == polled {
                assert!(waited.elapsed() < WAIT, "main's poll left its wake owed with nothing new to wake for");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            continue;
        }
        if by == 1 && !rang_by_others(&rang, base, poster) {
            break;
        }
    }
}

#[test]
fn a_closed_tab_note_arms_its_own_expiry_and_no_other_timer() {
    if !isolated("a_closed_tab_note_arms_its_own_expiry_and_no_other_timer") {
        return;
    }
    let dir = Dir::new("expiry");
    let mut rt = unframed(app(sessions(&["a"]), &dir));
    rt.frame(DT);
    rt.update(|s, _| s.chat_mut().strip.closed = Some((agenthail_ui::nav::Route::session("a"), "a".into(), s.clock + 5.0)));
    rt.frame(DT);
    let wake = wake_in(&rt);
    assert!((wake - 5.0).abs() < 0.1, "wakes when the note expires, in {wake}");
    rt.frame(wake + DT);
    assert!(rt.state.chat().strip.closed.is_none());
    assert_eq!(rt.wake_deadline(), None);
}

fn many(target: &str) -> Vec<Session> {
    let mut list: Vec<Session> = (0..20).map(|i| session(&format!("s{i:02}"), i, json!({}))).collect();
    list.push(session(target, 50, json!({"alias": "far"})));
    list
}

#[test]
fn a_link_waiting_for_the_list_opens_when_a_snapshot_lists_its_session_and_reveals_it() {
    if !isolated("a_link_waiting_for_the_list_opens_when_a_snapshot_lists_its_session_and_reveals_it") {
        return;
    }
    let dir = Dir::new("link");
    let mut first = app(sessions(&["s00"]), &dir);
    let fixtures = first.fixtures.take();
    let mut rt = runtime(first, (1100.0, 420.0));

    rt.update(|s, tx| crate::link::on_open_url(s, &format!("{}://session/@far", crate::link::SCHEME), tx));
    rt.frame(DT);
    assert_eq!(rt.state.selected(), None, "the link waits until the chats are listed");

    rt.state.fixtures = fixtures;
    send(&rt, snapshot(2, many("target"), None));
    rt.frame(DT);
    assert_eq!(rt.state.selected(), Some("target"));
    assert!(rt.state.selected().is_some());
    assert_eq!(rt.state.revealed.as_deref(), Some("s-target"));

    rt.settle_all();
    rt.frame(DT);
    rt.frame(DT);
    assert!(shown_in_sidebar(&rt, "target"), "the opened session is scrolled into the sidebar");
}

#[test]
fn selecting_a_session_scrolls_the_sidebar_to_it() {
    if !isolated("selecting_a_session_scrolls_the_sidebar_to_it") {
        return;
    }
    let dir = Dir::new("reveal");
    let mut rt = runtime(app(many("target"), &dir), (1100.0, 300.0));

    rt.update(|s, _| {
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("target"));
        s.revealed = Some("s-target".into());
    });
    rt.settle_all();
    rt.frame(DT);
    rt.frame(DT);
    assert!(!shown_in_sidebar(&rt, "target"), "without the reveal the row sits below the fold");

    rt.state.revealed = None;
    rt.frame(DT);
    assert_eq!(rt.state.revealed.as_deref(), Some("s-target"));
    rt.settle_all();
    rt.frame(DT);
    rt.frame(DT);
    assert!(shown_in_sidebar(&rt, "target"));
}

#[test]
fn previous_and_next_session_from_now_walk_needs_you_from_its_first_session() {
    if !isolated("previous_and_next_session_from_now_walk_needs_you_from_its_first_session") {
        return;
    }
    use crate::over::{Need, NeedKind, Target};
    use feed::derive::Group;
    let dir = Dir::new("now-step");
    let mut rt = runtime(app(sessions(&["a", "b", "c"]), &dir), (1440.0, 900.0));
    let need = |target: Target, title: &str| Need { kind: NeedKind::Question, group: Group::Waiting, project: "Alpha".into(), project_key: "p1".into(), title: title.into(), who: "a".into(), at: "2026-11-27T08:50:00Z".into(), target, host: String::new(), label: None, questions: 0, full: String::new() };
    let cmd = |key: rune::Key| rune::KeyEvent { key, mods: rune::Mods { cmd: true, ..rune::Mods::default() } };
    rt.update(|s, _| {
        s.ov.needs = vec![need(Target::Work(zk("p1", "p1-W1")), "Approve the plan"), need(Target::Session("c".into()), "First question"), need(Target::Session("a".into()), "Second question")];
        crate::over::nav::go(s, agenthail_ui::nav::Route::home());
    });
    rt.frame(DT);
    let on = |rt: &Runtime<App>| ((rt.state.route() == Some(&agenthail_ui::nav::Route::home())), crate::over::search::selected(&rt.state));

    rt.key(cmd(rune::Key::Down));
    rt.frame(DT);
    assert_eq!(on(&rt), (false, Some("c".into())), "next session from Now opens the first session in Needs you");
    rt.key(cmd(rune::Key::Down));
    rt.frame(DT);
    assert_eq!(on(&rt), (false, Some("a".into())), "and next again walks down Needs you");
    rt.key(cmd(rune::Key::Up));
    rt.frame(DT);
    assert_eq!(on(&rt), (false, Some("c".into())), "previous walks back up");

    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::home()));
    rt.frame(DT);
    rt.key(cmd(rune::Key::Up));
    rt.frame(DT);
    assert_eq!(on(&rt), (false, Some("c".into())), "previous session from Now opens the first session in Needs you, as the Mac app does with none selected");
    rt.key(cmd(rune::Key::Up));
    rt.frame(DT);
    assert_eq!(on(&rt), (false, Some("c".into())), "and stops there");

    rt.update(|s, _| {
        s.ov.needs = (2..=5).map(|i| need(Target::Work(zk("p1", &format!("p1-W{i}"))), "Approve the plan")).chain([need(Target::Session("b".into()), "A later question")]).collect();
        crate::over::nav::go(s, agenthail_ui::nav::Route::home());
    });
    rt.frame(DT);
    rt.key(cmd(rune::Key::Down));
    rt.frame(DT);
    assert_eq!(on(&rt), (false, Some("b".into())), "Now reaches a session below more needs than the sidebar shows");

    rt.update(|s, _| {
        s.ov.needs.clear();
        crate::over::nav::go(s, agenthail_ui::nav::Route::home());
    });
    rt.frame(DT);
    rt.key(cmd(rune::Key::Down));
    rt.frame(DT);
    assert_eq!(on(&rt), (true, None), "with nothing in Needs you Now stays put");
}

#[test]
fn a_snapshot_that_did_not_touch_the_selected_session_does_not_reread_it() {
    if !isolated("a_snapshot_that_did_not_touch_the_selected_session_does_not_reread_it") {
        return;
    }
    let dir = Dir::new("touched");
    std::fs::write(dir.0.join("items/W1.json"), r#"{"id":"W1","text":"Ship it","state":"in_progress"}"#).unwrap();
    let held = json!({"heldWork": [{"itemId": "W1", "projectKey": "p1", "state": "in_progress"}]});
    let list = || vec![session("a", 0, held.clone()), session("b", 1, json!({}))];
    let mut rt = runtime(app(list(), &dir), (1440.0, 900.0));

    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("a")));
    rt.frame(DT);
    assert!(rt.state.items.contains_key(&zk("p1", "W1")), "opening the chat reads its work item");

    rt.state.items.clear();
    send(&rt, snapshot(2, list(), Some(&["b"])));
    rt.frame(DT);
    assert!(!rt.state.items.contains_key(&zk("p1", "W1")), "an untouched selected session isn't read again");

    send(&rt, snapshot(3, list(), Some(&["a"])));
    rt.frame(DT);
    assert!(rt.state.items.contains_key(&zk("p1", "W1")), "a touched selected session is read again");

    rt.state.items.clear();
    send(&rt, snapshot(4, list(), None));
    rt.frame(DT);
    assert!(rt.state.items.contains_key(&zk("p1", "W1")), "a snapshot without a touched set rereads it");
}

#[test]
fn a_refused_send_does_not_pass_its_retry_wait_to_the_next_message() {
    if !isolated("a_refused_send_does_not_pass_its_retry_wait_to_the_next_message") {
        return;
    }
    let dir = Dir::new("refused");
    let mut s = app(sessions(&["a"]), &dir);
    s.clock = 100.0;
    let refused = |answered: bool| feed::catalog::RespondError { message: "no".into(), code: String::new(), maybe_delivered: false, reply: serde_json::Value::Null, answered, status: if answered { 409 } else { 0 } };
    let first = crate::fresh(&s, "a", "first".into(), Vec::new());
    for _ in 0..6 {
        crate::take_sent(&mut s, "a".into(), first.clone(), true, Err(refused(false)));
    }
    crate::take_sent(&mut s, "a".into(), first, true, Err(refused(true)));
    let next = crate::fresh(&s, "a", "next".into(), Vec::new());
    crate::take_sent(&mut s, "a".into(), next, false, Err(refused(false)));
    assert_eq!(s.redeliver["a"].due, 101.0, "the next message retries a second later");
}

#[test]
fn earlier_keeps_a_session_dropped_from_the_list_and_blocks_one_removed() {
    if !isolated("earlier_keeps_a_session_dropped_from_the_list_and_blocks_one_removed") {
        return;
    }
    let dir = Dir::new("earlier");
    let mut s = app(sessions(&["kept", "gone", "moved"]), &dir);
    let removal = |id: &str, unlisted| feed::watch::Removal { id: id.into(), unlisted, rekeyed_to: None };
    let seq = crate::over::earlier::asking(&mut s, "p1");
    crate::over::earlier::removed(&mut s, &[removal("kept", true), removal("gone", false), removal("moved", false)]);
    assert_eq!(crate::over::earlier::fetched(&s, "p1"), vec!["kept".to_string()], "a session dropped from the list keeps its last row");
    crate::over::earlier::answer(&mut s, "p1", seq, sessions(&["kept", "gone", "moved"]));
    assert_eq!(crate::over::earlier::fetched(&s, "p1"), vec!["kept".to_string()], "a page already asked for doesn't bring back a removed or rekeyed session");
}

#[test]
fn earlier_reads_its_pages_again_when_a_shown_session_leaves_the_list() {
    if !isolated("earlier_reads_its_pages_again_when_a_shown_session_leaves_the_list") {
        return;
    }
    let dir = Dir::new("earlier-reread");
    let busy = session("kept", 0, json!({"status": "busy"}));
    let unlisted = [feed::watch::Removal { id: "kept".into(), unlisted: true, rekeyed_to: None }];
    let mut s = app(vec![busy.clone()], &dir);
    let seq = crate::over::earlier::asking(&mut s, "p1");
    crate::over::earlier::removed(&mut s, &unlisted);
    assert!(crate::over::earlier::rereads(&s, "p1"), "leaving the list while the first page loads reads it again");
    crate::over::earlier::answer(&mut s, "p1", seq, vec![busy.clone()]);
    assert!(crate::over::earlier::rereads(&s, "p1"), "the page asked before still reads again");
    let first = crate::over::earlier::start_reread(&mut s, "p1");
    crate::over::earlier::answer_reread(&mut s, "p1", first, None);
    assert!(crate::over::earlier::error(&s, "p1").is_some() && crate::over::earlier::rereads(&s, "p1"), "a failed reread is what Try again does next");
    let second = crate::over::earlier::start_reread(&mut s, "p1");
    crate::over::earlier::answer_reread(&mut s, "p1", second, Some(vec![session("kept", 0, json!({})), session("other", 1, json!({}))]));
    assert!(!crate::over::earlier::rereads(&s, "p1"));
    assert_eq!(crate::over::earlier::status(&s, "p1", "kept").as_deref(), Some("idle"), "the reread replaces the last listed row");
    assert_eq!(crate::over::earlier::fetched(&s, "p1"), vec!["kept".to_string(), "other".to_string()]);

    crate::over::earlier::removed(&mut s, &unlisted);
    assert!(crate::over::earlier::rereads(&s, "p1"), "a loaded Earlier reads again too");
    let third = crate::over::earlier::start_reread(&mut s, "p1");
    crate::over::earlier::removed(&mut s, &unlisted);
    crate::over::earlier::answer_reread(&mut s, "p1", third, Some(vec![session("kept", 0, json!({}))]));
    assert!(crate::over::earlier::asks_again(&s, "p1"), "leaving the list during a reread reads once more after it");

    let seq = crate::over::earlier::asking(&mut s, "p2");
    let other = [feed::watch::Removal { id: "elsewhere".into(), unlisted: true, rekeyed_to: None }];
    crate::over::earlier::removed(&mut s, &other);
    crate::over::earlier::fail(&mut s, "p2", seq);
    let retry = crate::over::earlier::start_reread(&mut s, "p2");
    crate::over::earlier::answer_reread(&mut s, "p2", retry, Some(Vec::new()));
    crate::over::earlier::removed(&mut s, &other);
    assert!(crate::over::earlier::asks_again(&s, "p2"), "a project first read by a reread still reads again");
}

#[test]
fn a_moved_ledger_key_drops_the_ready_count_and_its_old_read_and_follows_the_new_key() {
    if !isolated("a_moved_ledger_key_drops_the_ready_count_and_its_old_read_and_follows_the_new_key") {
        return;
    }
    let dir = Dir::new("ready-moved");
    let mut rt = unframed(app(sessions(&["a"]), &dir));
    let ready = |key: &str, count| feed::activity::Ready { ledger_key: key.into(), count };
    let first = crate::ui::ready::asking(&mut rt.state, "p1");
    crate::ui::ready::answer(&mut rt.state, "p1", first, ready("old", 3));
    assert_eq!(crate::ui::ready::count(&rt.state, "p1"), 3);
    let before = crate::ui::ready::asking(&mut rt.state, "p1");

    let mut moved = Fetched { moved: vec!["p1".into()], ..fetched(recorded(2, sessions(&["a"]))) };
    moved.recorded.projects[0].ledger_key = "new".into();
    send(&rt, Bg::Overview(Box::new(moved)));
    rt.frame(DT);
    assert_eq!(crate::ui::ready::count(&rt.state, "p1"), 0, "a moved ledger key drops the old count");
    let after = crate::ui::ready::asking(&mut rt.state, "p1");
    crate::ui::ready::answer(&mut rt.state, "p1", before, ready("old", 5));
    assert_eq!(crate::ui::ready::count(&rt.state, "p1"), 0, "a read asked before the move doesn't come back");
    crate::ui::ready::answer(&mut rt.state, "p1", after, ready("new", 7));
    assert_eq!(crate::ui::ready::count(&rt.state, "p1"), 7);
    crate::ui::ready::ledger_changed(&mut rt.state, "old");
    assert_eq!(crate::ui::ready::count(&rt.state, "p1"), 7, "the old key's events no longer touch it");
    crate::ui::ready::ledger_changed(&mut rt.state, "new");
    assert_eq!(crate::ui::ready::count(&rt.state, "p1"), 0, "the new key's events refresh it");
}

#[test]
fn an_overview_that_comes_back_clears_its_failure_but_not_other_notices() {
    if !isolated("an_overview_that_comes_back_clears_its_failure_but_not_other_notices") {
        return;
    }
    let dir = Dir::new("overview-back");
    let mut rt = unframed(app(sessions(&["a"]), &dir));
    send(&rt, Bg::OverviewError("Agenthail didn't answer".into(), false));
    rt.frame(DT);
    assert_eq!(rt.state.ov.notice.as_deref(), Some("Couldn't refresh the overview: Agenthail didn't answer"));
    send(&rt, Bg::Overview(Box::new(fetched(recorded(2, sessions(&["a"]))))));
    rt.frame(DT);
    assert_eq!(rt.state.ov.notice, None, "a refresh that works takes the failure down");
    rt.state.ov.notice = Some("Renamed.".into());
    send(&rt, Bg::Overview(Box::new(fetched(recorded(3, sessions(&["a"]))))));
    rt.frame(DT);
    assert_eq!(rt.state.ov.notice.as_deref(), Some("Renamed."), "other notices stay");
}

#[test]
fn a_timed_out_overview_refresh_leaves_the_word_to_the_bar_while_it_says_so() {
    if !isolated("a_timed_out_overview_refresh_leaves_the_word_to_the_bar_while_it_says_so") {
        return;
    }
    let dir = Dir::new("overview-slow");
    let failed = |words: &str| Some(format!("Couldn't refresh the overview: {words}"));
    let timeout = || Bg::OverviewError("Agenthail timed out".into(), true);
    let slow = || Bg::Down(feed::connect::Problem::Slow);
    let kept = Overview::last_seen(recorded(1, sessions(&["a"])), None, HashMap::new());
    let mut first = crate::empty(kept, false);
    first.sessions = first.ov.d.sessions.clone();
    first.fixtures = Some(Fixtures { dir: dir.path(), streams: HashMap::new(), speed: 1.0 });
    let mut rt = unframed(first);
    send(&rt, timeout());
    rt.frame(DT);
    assert_eq!(rt.state.ov.notice, None, "the kept state's bar already says it is updating");
    send(&rt, Bg::OverviewError("Agenthail isn't reachable".into(), false));
    rt.frame(DT);
    assert_eq!(rt.state.ov.notice, failed("Agenthail isn't reachable"), "a real error still says so");

    let mut rt = unframed(app(sessions(&["a"]), &dir));
    send(&rt, timeout());
    rt.frame(DT);
    assert_eq!(rt.state.ov.notice, failed("Agenthail timed out"), "live, with nothing else saying it, a timeout still shows");
    rt.state.ov.notice = None;
    send(&rt, slow());
    send(&rt, timeout());
    rt.frame(DT);
    assert_eq!(rt.state.ov.notice, None, "the bar already says Agenthail is slow to respond");
    crate::ui::connect::up(&mut rt.state);
    rt.frame(DT);
    assert_eq!(rt.state.ov.notice, failed("Agenthail timed out"), "once the bar clears with the overview still unread, the failure shows");
    send(&rt, slow());
    rt.frame(DT);
    assert_eq!(rt.state.ov.notice, None, "a timeout already showing gives way when the bar starts saying it is slow");
    crate::ui::connect::up(&mut rt.state);
    rt.frame(DT);
    assert_eq!(rt.state.ov.notice, failed("Agenthail timed out"), "and comes back if the bar clears first");
    for (first, second) in [(timeout(), slow()), (slow(), timeout())] {
        send(&rt, first);
        send(&rt, second);
        rt.frame(DT);
        assert_eq!(rt.state.ov.notice, None, "another timeout and the slow bar in one go, either order");
        crate::ui::connect::up(&mut rt.state);
        rt.frame(DT);
        assert_eq!(rt.state.ov.notice, failed("Agenthail timed out"));
    }

    rt.state.ov.notice = None;
    send(&rt, slow());
    rt.frame(DT);
    crate::ui::connect::up(&mut rt.state);
    rt.frame(DT);
    assert_eq!(rt.state.ov.notice, None, "a timeout the person dismissed stays dismissed");

    send(&rt, slow());
    send(&rt, timeout());
    rt.frame(DT);
    rt.state.ov.notice = Some("Renamed.".into());
    crate::ui::connect::up(&mut rt.state);
    rt.frame(DT);
    assert_eq!(rt.state.ov.notice.as_deref(), Some("Renamed."), "a newer notice isn't covered over by the held timeout");
    rt.state.ov.notice = None;
    rt.frame(DT);
    assert_eq!(rt.state.ov.notice, failed("Agenthail timed out"), "the held timeout shows once that notice is gone");

    send(&rt, slow());
    send(&rt, timeout());
    send(&rt, Bg::Overview(Box::new(fetched(recorded(2, sessions(&["a"]))))));
    rt.frame(DT);
    crate::ui::connect::up(&mut rt.state);
    rt.frame(DT);
    assert_eq!(rt.state.ov.notice, None, "an overview that came back in the meantime leaves nothing to say");

    send(&rt, Bg::OverviewError("Agenthail isn't reachable".into(), false));
    send(&rt, slow());
    rt.frame(DT);
    assert_eq!(rt.state.ov.notice, failed("Agenthail isn't reachable"), "a real error stays while the bar says slow");
}

fn ledger_api(paths: std::sync::mpsc::Sender<String>, held: std::sync::mpsc::Receiver<()>, holding: std::sync::Arc<std::sync::atomic::AtomicBool>) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let w8 = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let w5 = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let held = std::sync::Arc::new(std::sync::Mutex::new(held));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (paths, w8, w5, held, holding) = (paths.clone(), w8.clone(), w5.clone(), held.clone(), holding.clone());
            std::thread::spawn(move || {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
                let mut length = 0usize;
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap() == 0 || header.trim_end().is_empty() {
                        break;
                    }
                    if let Some((name, value)) = header.trim_end().split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        length = value.trim().parse().unwrap_or(0);
                    }
                }
                let mut sent = vec![0; length];
                std::io::Read::read_exact(&mut reader, &mut sent).unwrap();
                let sent = String::from_utf8_lossy(&sent).to_string();
                let hold = holding.load(std::sync::atomic::Ordering::SeqCst);
                paths.send(if sent.is_empty() { path.clone() } else { format!("{path} {sent}") }).unwrap();
                let item = |id: &str, title: &str| json!({"projectKey": "shared:z", "projectName": "Zed", "id": id, "title": title, "state": "parked", "updatedAt": "2026-09-01T00:00:00Z", "matched": "description", "snippet": "…a parked\nexport…"});
                if hold {
                    let _ = held.lock().unwrap().recv();
                }
                let (status, body) = if path.starts_with("/api/v1/ledger/search?q=exp&") {
                    let _ = held.lock().unwrap().recv();
                    (200, json!({"items": [item("z-W1", "Old export")], "truncated": false}))
                } else if path.starts_with("/api/v1/ledger/search?q=export&") {
                    (200, json!({"items": [item("z-W9", "Parked export")], "truncated": false}))
                } else if path.starts_with("/api/v1/ledger/search?") || path.ends_with("&id=z-W6") || (path == "/api/v1/ledger?projectKey=shared%3Az&view=item&id=z-W8" && w8.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0) {
                    (500, json!({"error": {"code": "internal", "message": "the ledger store is busy"}}))
                } else if path == "/api/v1/ledger?projectKey=shared%3Aq&view=item&id=z-W9" {
                    (200, json!({"item": {"item": {"id": "z-W9", "text": "Other export", "state": "open", "type": "task", "priority": "P3"}}}))
                } else if path.starts_with("/api/v1/ledger?projectKey=shared%3Az&view=item&id=") {
                    let id = path.rsplit('=').next().unwrap_or_default();
                    let state = match id {
                        "z-W5" if w5.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0 => "open",
                        "z-W5" => "done",
                        _ => "parked",
                    };
                    if id == "z-W7" {
                        let _ = held.lock().unwrap().recv();
                    }
                    (200, json!({"item": {"item": {"id": id, "text": "Parked export", "state": state, "type": "task", "priority": "P3"}}}))
                } else if path == "/api/v1/ledger/work" {
                    (200, json!({"ok": true}))
                } else {
                    (404, json!({"error": {"code": "unknown_route", "message": "no"}}))
                };
                let body = body.to_string();
                let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
        }
    });
    base
}

fn zk(ledger: &str, id: &str) -> feed::derive::WorkKey {
    feed::derive::WorkKey::new(ledger, id)
}

fn until(rt: &mut Runtime<App>, done: impl Fn(&App) -> bool) {
    let started = std::time::Instant::now();
    while !done(&rt.state) {
        assert!(started.elapsed() < WAIT, "timed out");
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
    }
}

const WAIT: std::time::Duration = std::time::Duration::from_secs(10);

fn read_here(rt: &mut Runtime<App>) {
    let asked = std::time::Instant::now();
    while !rt.state.ov.inbox.read_here.is_some_and(|at| at >= asked) {
        assert!(asked.elapsed() < WAIT, "this computer's decisions were not read again");
        rt.update(|s, _| crate::over::inbox::refresh(s.hosts.client().unwrap(), &s.ov.inbox));
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
    }
}

fn highlighted_session(rt: &Runtime<App>) -> Option<String> {
    match crate::over::jump::highlighted_pick(&rt.state)? {
        crate::over::jump::Pick::Target(crate::over::Target::Session(id)) => Some(id),
        _ => None,
    }
}

fn work_found(s: &App) -> Option<Result<Vec<String>, String>> {
    match crate::over::worksearch::found_for(s)? {
        Some(Ok(found)) => Some(Ok(found.items.iter().map(|f| f.id.clone()).collect())),
        Some(Err(e)) => Some(Err(e.clone())),
        None => None,
    }
}

#[test]
fn jump_finds_a_session_only_the_daemon_lists_and_opens_it() {
    if !isolated("jump_finds_a_session_only_the_daemon_lists_and_opens_it") {
        return;
    }
    let dir = Dir::new("jump-daemon-sessions");
    let mut a = app(sessions(&["a"]), &dir);
    a.hosts.connected(answering(r#"{"sessions": [{"id": "dead1-id", "surface": "claude", "name": "Ended work", "alias": "dead1", "display": {"kind": "offline", "label": "Offline"}}], "view": {}}"#));
    let mut rt = runtime(a, (1440.0, 900.0));
    rt.state.ov.jump = Some(rune::TextEdit::new("d1"));
    rt.frame(DT);
    rt.frame(0.26);
    until(&mut rt, |s| crate::over::search::sessions_for(s).is_some_and(|f| f.is_some()));
    rt.frame(DT);
    rt.frame(DT);
    let key = "hit-l:dead1-id";
    assert!(crate::over::jump::hit_keys(&rt.state).contains(&key.to_string()), "the daemon's match is listed: {:?}", crate::over::jump::hit_keys(&rt.state));
    let (x, y) = rt.find(key).expect("the match is on screen");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
    assert!(rt.state.selected().is_some() && rt.state.selected() == Some("dead1-id"), "pressing it opens the chat");
    assert!(rt.state.ov.jump.is_none(), "Jump closes");
    assert_eq!(crate::session(&rt.state, "dead1-id").and_then(|x| x.alias.clone()).as_deref(), Some("dead1"), "the chat reads from the daemon's row");
}

#[test]
fn jump_opens_a_session_only_the_daemon_lists_on_a_middle_click() {
    if !isolated("jump_opens_a_session_only_the_daemon_lists_on_a_middle_click") {
        return;
    }
    let dir = Dir::new("jump-daemon-middle");
    let mut a = app(sessions(&["a"]), &dir);
    a.hosts.connected(answering(r#"{"sessions": [{"id": "dead1-id", "surface": "claude", "name": "Ended work", "alias": "dead1", "display": {"kind": "offline", "label": "Offline"}}], "view": {}}"#));
    let mut rt = runtime(a, (1440.0, 900.0));
    rt.state.ov.jump = Some(rune::TextEdit::new("d1"));
    rt.frame(DT);
    rt.frame(0.26);
    until(&mut rt, |s| crate::over::search::sessions_for(s).is_some_and(|f| f.is_some()));
    rt.frame(DT);
    rt.frame(DT);
    let (x, y) = rt.find("hit-l:dead1-id").expect("the match is on screen");
    rt.pointer_move(x, y);
    rt.button_down(x, y, rune::PointerButton::Middle);
    rt.frame(DT);
    rt.button_up(x, y, rune::PointerButton::Middle);
    rt.frame(DT);
    assert!(rt.state.ov.jump.is_none(), "Jump closes");
    assert_eq!(crate::session(&rt.state, "dead1-id").and_then(|x| x.alias.clone()).as_deref(), Some("dead1"), "the chat reads from the daemon's row");
}

#[test]
fn jump_keeps_search_failures_out_of_the_palette() {
    if !isolated("jump_keeps_search_failures_out_of_the_palette") {
        return;
    }
    let failure = "stat /home/someone/.codex/sessions: no such file or directory";
    let refused = (500, json!({"error": failure}).to_string());
    let every_search_fails = Searches { chats: refused.clone(), work: refused.clone(), codex: refused };
    let codex_flags_its_history = Searches {
        chats: (200, r#"{"sessions": [], "view": {}}"#.into()),
        work: (200, r#"{"items": []}"#.into()),
        codex: (200, json!({"results": [], "remoteError": failure}).to_string()),
    };
    let cases = [
        (every_search_fails, vec![crate::over::jump::CHATS_UNSEARCHABLE, crate::over::jump::WORK_UNSEARCHABLE, feed::search::CODEX_UNSEARCHABLE]),
        (codex_flags_its_history, vec![feed::search::CODEX_UNSEARCHABLE]),
    ];
    for (n, (searches, lines)) in cases.into_iter().enumerate() {
        let dir = Dir::new(&format!("jump-search-failure-{n}"));
        let mut a = app(sessions(&["a"]), &dir);
        a.hosts.connected(searches_answering(searches));
        let mut rt = runtime(a, (1440.0, 900.0));
        rt.state.ov.jump = Some(rune::TextEdit::new("importer"));
        rt.frame(DT);
        rt.frame(0.26);
        until(&mut rt, |s| {
            crate::over::search::codex_for(s).is_some_and(|f| f.is_some())
                && crate::over::search::sessions_for(s).is_some_and(|f| f.is_some())
                && crate::over::worksearch::found_for(s).is_some_and(|f| f.is_some())
        });
        rt.frame(DT);
        let texts: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).collect();
        for line in lines {
            assert!(texts.iter().any(|t| t == line), "the palette says {line:?}: {texts:?}");
        }
        assert!(!texts.iter().any(|t| t.contains("stat ") || t.contains("/home") || t.contains("/.codex")), "no part of the daemon's error reaches the palette: {texts:?}");
    }
}

struct Searches {
    chats: (u16, String),
    work: (u16, String),
    codex: (u16, String),
}

fn searches_answering(searches: Searches) -> feed::catalog::Client {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let searches = std::sync::Arc::new(searches);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let searches = searches.clone();
            std::thread::spawn(move || {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut request = String::new();
                let _ = reader.read_line(&mut request);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                let (status, body) = if request.contains("surface=codex") {
                    &searches.codex
                } else if request.contains("/api/v1/ledger/search") {
                    &searches.work
                } else {
                    &searches.chats
                };
                let mut stream = stream;
                let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
        }
    });
    feed::catalog::Client::new(&base, "t")
}

const HELD: u64 = u64::MAX;

fn sessions_api(replies: Vec<(u64, &'static str)>) -> feed::catalog::Client {
    sessions_api_heard(replies, false).0
}

fn sessions_api_heard(replies: Vec<(u64, &'static str)>, items: bool) -> (feed::catalog::Client, std::sync::mpsc::Receiver<String>) {
    sessions_server(replies, items, std::sync::mpsc::channel().1)
}

fn sessions_api_holding(replies: Vec<(u64, &'static str)>) -> (feed::catalog::Client, std::sync::mpsc::Receiver<String>, std::sync::mpsc::Sender<()>) {
    let (release, held) = std::sync::mpsc::channel();
    let (client, heard) = sessions_server(replies, false, held);
    (client, heard, release)
}

fn sessions_server(replies: Vec<(u64, &'static str)>, items: bool, held: std::sync::mpsc::Receiver<()>) -> (feed::catalog::Client, std::sync::mpsc::Receiver<String>) {
    use std::io::{BufRead, Write};
    let held = std::sync::Arc::new(std::sync::Mutex::new(held));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let replies = std::sync::Arc::new(std::sync::Mutex::new(replies.into_iter()));
    let (heard, log) = std::sync::mpsc::channel();
    let works = std::sync::atomic::AtomicU32::new(0);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            let _ = reader.read_line(&mut first);
            let _ = heard.send(first.split_whitespace().nth(1).unwrap_or_default().to_string());
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let (delay, id) = if first.contains("/api/v1/snapshot") { replies.lock().unwrap().next().unwrap_or((0, "none")) } else { (0, "") };
            let work = (items && first.contains("/api/v1/ledger/search")).then(|| works.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1);
            let held = held.clone();
            std::thread::spawn(move || {
                if delay == HELD {
                    let _ = held.lock().unwrap().recv();
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(delay));
                }
                let body = if let Some(n) = work { format!(r#"{{"items": [{{"projectKey": "p9", "projectName": "Elsewhere", "id": "W{n}", "title": "Ended work {n}", "state": "open"}}]}}"#) } else if id.is_empty() { r#"{"results": []}"#.to_string() } else { format!(r#"{{"sessions": [{{"id": "{id}", "surface": "claude", "name": "Ended {id}", "alias": "{id}"}}], "view": {{}}}}"#) };
                let mut stream = stream;
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
        }
    });
    (feed::catalog::Client::new(&base, "t"), log)
}

fn found_ids(s: &App) -> Option<Vec<String>> {
    match crate::over::search::sessions_for(s)? {
        Some(Ok(found)) => Some(found.iter().map(|x| x.id.clone()).collect()),
        _ => None,
    }
}

#[test]
fn an_open_jump_asks_again_when_sessions_or_a_ledger_change_and_keeps_its_text_and_highlight() {
    if !isolated("an_open_jump_asks_again_when_sessions_or_a_ledger_change_and_keeps_its_text_and_highlight") {
        return;
    }
    let dir = Dir::new("jump-asks-again");
    let mut a = app(sessions(&["ended-a", "ended-b"]), &dir);
    let (client, heard) = sessions_api_heard(vec![(0, "first"), (0, "second"), (0, "third"), (0, "fourth")], true);
    a.hosts.connected(client);
    let mut rt = runtime(a, (1440.0, 900.0));
    rt.state.ov.jump = Some(rune::TextEdit::new("ended"));
    rt.frame(DT);
    rt.frame(0.26);
    let showing = |rt: &mut Runtime<App>, session: &str, work: &str| until(rt, |s| found_ids(s).is_some_and(|f| f == [session]) && work_found(s).is_some_and(|w| w.is_ok_and(|w| w == [work])));
    let asked = |log: &std::sync::mpsc::Receiver<String>| {
        let paths: Vec<String> = log.try_iter().collect();
        (paths.iter().filter(|p| p.starts_with("/api/v1/snapshot")).count(), paths.iter().filter(|p| p.starts_with("/api/v1/ledger/search")).count())
    };
    showing(&mut rt, "first", "W1");
    assert_eq!(asked(&heard), (1, 1), "one session search and one work search for the typed text");
    let ix = crate::over::jump::hit_keys(&rt.state).iter().position(|k| k == "hit-s:ended-b").expect("ended-b is listed");
    rt.state.ov.jump_ix = ("ended".into(), ix);
    let before = search_asks(&rt.state);
    send(&rt, overview(2, sessions(&["ended-b"])));
    rt.frame(DT);
    rt.frame(DT);
    let changed = std::time::Instant::now();
    let mut waiting = Vec::new();
    for ((was, due), (now, _)) in before.into_iter().zip(search_asks(&rt.state)) {
        assert!(now == was || due.is_some_and(|due| changed >= due), "a change right after a reply waits out the gap from that reply");
        waiting.extend(due.filter(|_| now == was));
    }
    let wakes = agenthail_ui::wake::pending(agenthail_ui::wake::Window::Main);
    assert!(waiting.iter().all(|due| wakes.contains(due)), "the gap's end is a wake: {waiting:?} in {wakes:?}");
    if let Some(due) = waiting.iter().max() {
        std::thread::sleep(due.saturating_duration_since(std::time::Instant::now()));
        rt.frame(DT);
    }
    assert!(search_asks(&rt.state).iter().zip(before).all(|((now, _), (was, _))| *now != was), "a session leaving the list asks both searches once more, by the one frame at the wake");
    assert_eq!(heard_searches(&heard, (1, 1)), (1, 1));
    showing(&mut rt, "second", "W2");
    assert_eq!(rt.state.ov.jump.as_ref().map(|e| e.text.as_str()), Some("ended"), "the typed text stays");
    assert_eq!(highlighted_session(&rt).as_deref(), Some("ended-b"), "the highlight stays on its row");
    send(&rt, overview(3, sessions(&["ended-b"])));
    send(&rt, Bg::SessionsMoved);
    send(&rt, Bg::Removed(vec![feed::watch::Removal { id: "elsewhere".into(), unlisted: true, rekeyed_to: None }]));
    let settled = search_asks(&rt.state);
    past_gaps(&mut rt);
    assert_eq!(search_asks(&rt.state), settled, "a refresh, a move or a removal that touches no match asks nothing again");
    assert_eq!(asked(&heard), (0, 0));
    send(&rt, Bg::LedgerChanged("p1".into(), std::time::Instant::now()));
    showing(&mut rt, "second", "W3");
    past_gaps(&mut rt);
    assert_eq!(asked(&heard), (0, 1), "a ledger change asks the work search again");
    send(&rt, Bg::Removed(vec![feed::watch::Removal { id: "second".into(), unlisted: true, rekeyed_to: None }]));
    showing(&mut rt, "third", "W3");
    assert_eq!(asked(&heard), (1, 0), "removing a shown match asks the chat search again");
    assert_eq!(highlighted_session(&rt).as_deref(), Some("ended-b"));
    std::thread::sleep(crate::over::search::AGAIN);
    agenthail_ui::wake::begin(agenthail_ui::wake::Window::Main);
    assert!(rt.state.ov.live.patch("ended-b", feed::menu::Patch::Alias(Some("eb".into())), std::time::Instant::now()), "the alias lands");
    crate::rebuild(&mut rt.state);
    let wakes = agenthail_ui::wake::pending(agenthail_ui::wake::Window::Main);
    assert!(wakes.iter().any(|at| *at <= std::time::Instant::now()), "a rebuild after the searches drained asks for a wake itself: {wakes:?}");
    let before = search_asks(&rt.state);
    rt.frame(DT);
    assert!(search_asks(&rt.state).iter().zip(before).all(|((now, _), (was, _))| *now != was), "and that one frame asks both again");
    assert_eq!(heard_searches(&heard, (1, 1)), (1, 1));
    showing(&mut rt, "fourth", "W4");
    let places = rt.state.ov.d.places();
    let mut moved = fetched(recorded(4, sessions(&["ended-b"])));
    moved.recorded.projects[0].ledger_key = "p1-moved".into();
    send(&rt, Bg::Overview(Box::new(moved)));
    rt.frame(DT);
    assert!(!rt.state.ov.d.moved_ledgers(&places).is_empty(), "the ledger moved");
    showing(&mut rt, "fourth", "W5");
    past_gaps(&mut rt);
    assert_eq!(asked(&heard), (0, 1), "a moved ledger asks the work search again");
}

fn search_asks(s: &App) -> [(u64, Option<std::time::Instant>); 2] {
    [crate::over::search::last_ask(s), crate::over::worksearch::last_ask(s)]
}

fn past_gaps(rt: &mut Runtime<App>) {
    let due = search_asks(&rt.state).into_iter().filter_map(|(_, due)| due).max();
    while due.is_some_and(|due| std::time::Instant::now() <= due) {
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
    }
    rt.frame(DT);
}

fn heard_searches(log: &std::sync::mpsc::Receiver<String>, want: (usize, usize)) -> (usize, usize) {
    let started = std::time::Instant::now();
    let mut got = (0, 0);
    while got.0 < want.0 || got.1 < want.1 {
        let Ok(path) = log.recv_timeout(WAIT.saturating_sub(started.elapsed())) else { break };
        if path.starts_with("/api/v1/snapshot") {
            got.0 += 1;
        } else if path.starts_with("/api/v1/ledger/search") {
            got.1 += 1;
        }
    }
    got
}

#[test]
fn a_change_before_the_session_search_asks_still_asks_the_work_search_again() {
    if !isolated("a_change_before_the_session_search_asks_still_asks_the_work_search_again") {
        return;
    }
    let dir = Dir::new("jump-work-before-sessions");
    let mut a = app(sessions(&["ended-a", "ended-b"]), &dir);
    let (client, heard) = sessions_api_heard(vec![(0, "first")], true);
    a.hosts.connected(client);
    let mut rt = runtime(a, (1440.0, 900.0));
    rt.state.ov.jump = Some(rune::TextEdit::new("ended"));
    rt.frame(DT);
    rt.frame(0.21);
    until(&mut rt, |s| work_found(s).is_some_and(|w| w.is_ok_and(|w| w == ["W1"])));
    crate::over::search::forget_codex(&mut rt.state);
    send(&rt, overview(2, sessions(&["ended-b"])));
    rt.frame(DT);
    assert!(crate::over::search::sessions_for(&rt.state).is_none(), "the chat search hasn't asked when the change lands");
    until(&mut rt, |s| work_found(s).is_some_and(|w| w.is_ok_and(|w| w == ["W2"])) && found_ids(s).is_some());
    let works = heard.try_iter().filter(|p| p.starts_with("/api/v1/ledger/search")).count();
    assert_eq!(works, 2, "the work search asked before the change asks once more");
}

#[test]
fn a_match_removed_while_jump_waits_for_the_daemon_is_asked_for_again() {
    if !isolated("a_match_removed_while_jump_waits_for_the_daemon_is_asked_for_again") {
        return;
    }
    let dir = Dir::new("jump-removed-in-flight");
    let mut a = app(sessions(&["a"]), &dir);
    let (client, heard, release) = sessions_api_holding(vec![(HELD, "first"), (0, "second")]);
    a.hosts.connected(client);
    let mut rt = runtime(a, (1440.0, 900.0));
    rt.state.ov.jump = Some(rune::TextEdit::new("ended"));
    rt.frame(DT);
    rt.frame(0.26);
    until(&mut rt, |_| heard.try_iter().any(|p| p.starts_with("/api/v1/snapshot")));
    let removal = |id: &str| Bg::Removed(vec![feed::watch::Removal { id: id.into(), unlisted: true, rekeyed_to: None }]);
    send(&rt, removal("elsewhere"));
    send(&rt, removal("first"));
    rt.frame(DT);
    release.send(()).unwrap();
    until(&mut rt, |s| found_ids(s).is_some_and(|f| f == ["first"]));
    until(&mut rt, |s| found_ids(s).is_some_and(|f| f == ["second"]));
    assert_eq!(heard.try_iter().filter(|p| p.starts_with("/api/v1/snapshot")).count(), 1, "asked once more for the removed match");
}

#[test]
fn a_removal_while_jump_waits_that_the_reply_does_not_list_asks_nothing_again() {
    if !isolated("a_removal_while_jump_waits_that_the_reply_does_not_list_asks_nothing_again") {
        return;
    }
    let dir = Dir::new("jump-unrelated-removal");
    let mut a = app(sessions(&["a"]), &dir);
    let (client, heard, release) = sessions_api_holding(vec![(HELD, "first"), (0, "second")]);
    a.hosts.connected(client);
    let mut rt = runtime(a, (1440.0, 900.0));
    rt.state.ov.jump = Some(rune::TextEdit::new("ended"));
    rt.frame(DT);
    rt.frame(0.26);
    until(&mut rt, |_| heard.try_iter().any(|p| p.starts_with("/api/v1/snapshot")));
    send(&rt, Bg::Removed(vec![feed::watch::Removal { id: "elsewhere".into(), unlisted: true, rekeyed_to: None }]));
    rt.frame(DT);
    release.send(()).unwrap();
    until(&mut rt, |s| found_ids(s).is_some_and(|f| f == ["first"]));
    let end = std::time::Instant::now() + std::time::Duration::from_millis(1200);
    while std::time::Instant::now() < end {
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(heard.try_iter().filter(|p| p.starts_with("/api/v1/snapshot")).count(), 0, "an unrelated removal asks nothing again");
    assert_eq!(found_ids(&rt.state), Some(vec!["first".to_string()]));
}

fn renamed_on_the_daemon(id: &str) -> Bg {
    let frame = format!("id: 7\nevent: state.changed\ndata: {{\"id\":7,\"type\":\"state.changed\",\"entityId\":\"{id}\",\"data\":{{\"action\":\"alias\",\"source\":\"action\"}}}}\n\n");
    let mut out = None;
    feed::watch::read(std::io::Cursor::new(frame), |e| {
        out = Some(feed::watch::wants(&e));
        false
    })
    .unwrap();
    Bg::Changed(out.expect("one event"))
}

fn ended(id: &str, alias: &str) -> serde_json::Value {
    json!({"id": id, "surface": "claude", "name": "Ended work", "alias": alias})
}

fn held_sessions_api(replies: Vec<serde_json::Value>) -> (feed::catalog::Client, std::sync::mpsc::Receiver<String>, std::sync::mpsc::Sender<()>) {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (heard, log) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let mut replies = replies.into_iter();
        for mut stream in listener.incoming().flatten() {
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            let _ = reader.read_line(&mut first);
            let _ = heard.send(first.split_whitespace().nth(1).unwrap_or_default().to_string());
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let body = match first.contains("/api/v1/snapshot").then(|| replies.next()).flatten() {
                Some(row) => {
                    let _ = held.recv();
                    json!({"sessions": [row], "view": {}}).to_string()
                }
                None => r#"{"results": []}"#.to_string(),
            };
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (feed::catalog::Client::new(&base, "t"), log, release)
}

fn found_aliases(s: &App) -> Option<Vec<String>> {
    match crate::over::search::sessions_for(s)? {
        Some(Ok(found)) => Some(found.iter().map(|x| x.alias.clone().unwrap_or_default()).collect()),
        _ => None,
    }
}

fn snapshot_asks(log: &std::sync::mpsc::Receiver<String>) -> usize {
    log.try_iter().filter(|p| p.starts_with("/api/v1/snapshot")).count()
}

fn pump_for(rt: &mut Runtime<App>, ms: u64) {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    while std::time::Instant::now() < end {
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn an_open_jump_shows_the_new_name_of_a_match_only_the_daemon_finds() {
    if !isolated("an_open_jump_shows_the_new_name_of_a_match_only_the_daemon_finds") {
        return;
    }
    let dir = Dir::new("jump-daemon-match-renamed");
    let mut a = app(sessions(&["a"]), &dir);
    let (client, heard, release) = held_sessions_api(vec![ended("dead1", "old"), ended("dead1", "renamed"), ended("a", "a")]);
    a.hosts.connected(client);
    let mut rt = runtime(a, (1440.0, 900.0));
    release.send(()).unwrap();
    rt.state.ov.jump = Some(rune::TextEdit::new("ended"));
    rt.frame(DT);
    rt.frame(0.26);
    until(&mut rt, |s| found_aliases(s).is_some_and(|f| f == ["old"]));
    rt.frame(DT);
    assert_eq!(snapshot_asks(&heard), 1);
    let key = "hit-l:dead1";
    let ix = crate::over::jump::hit_keys(&rt.state).iter().position(|k| k == key).expect("the daemon's match is listed");
    rt.state.ov.jump_ix = ("ended".into(), ix);
    send(&rt, renamed_on_the_daemon("elsewhere"));
    send(&rt, renamed_on_the_daemon("a"));
    pump_for(&mut rt, 1200);
    assert_eq!(snapshot_asks(&heard), 0, "a change to a session Jump doesn't show, or one the live list carries, asks nothing again");
    release.send(()).unwrap();
    send(&rt, renamed_on_the_daemon("dead1"));
    until(&mut rt, |s| found_aliases(s).is_some_and(|f| f == ["renamed"]));
    rt.frame(DT);
    assert_eq!(snapshot_asks(&heard), 1, "renaming a match only the daemon finds asks again");
    let shown: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("jump-list")).filter_map(|e| e.text.or(e.label)).collect();
    assert!(shown.iter().any(|t| t == "@renamed") && !shown.iter().any(|t| t == "@old"), "the hit shows the new name: {shown:?}");
    assert_eq!(crate::over::jump::highlighted_pick(&rt.state).map(|p| crate::over::jump::hit_key(&p)).as_deref(), Some(key), "the highlight stays on the renamed hit");
    assert_eq!(rt.state.ov.jump.as_ref().map(|e| e.text.as_str()), Some("ended"), "the typed text stays");
    release.send(()).unwrap();
    pump_for(&mut rt, 600);
    send(&rt, renamed_on_the_daemon("dead1"));
    until(&mut rt, |s| found_ids(s).is_some_and(|f| f == ["a"]));
    assert_eq!(snapshot_asks(&heard), 1);
    send(&rt, renamed_on_the_daemon("a"));
    pump_for(&mut rt, 1200);
    assert_eq!(snapshot_asks(&heard), 0, "a match the live list carries follows the live list instead");
}

#[test]
fn naming_a_hidden_match_only_the_daemon_finds_brings_it_into_an_open_jump() {
    if !isolated("naming_a_hidden_match_only_the_daemon_finds_brings_it_into_an_open_jump") {
        return;
    }
    let dir = Dir::new("jump-ghost-named");
    let mut a = app(sessions(&["a"]), &dir);
    let unnamed = "<command-name>/clear</command-name> ended";
    let ghost = json!({"id": "ghost1", "surface": "claude", "name": unnamed});
    let named = json!({"id": "ghost1", "surface": "claude", "name": unnamed, "alias": "named"});
    let (client, heard, release) = held_sessions_api(vec![ghost, named]);
    a.hosts.connected(client);
    let mut rt = runtime(a, (1440.0, 900.0));
    release.send(()).unwrap();
    rt.state.ov.jump = Some(rune::TextEdit::new("ended"));
    rt.frame(DT);
    rt.frame(0.26);
    until(&mut rt, |s| found_ids(s).is_some_and(|f| f == ["ghost1"]));
    rt.frame(DT);
    assert!(!crate::over::jump::hit_keys(&rt.state).contains(&"hit-l:ghost1".to_string()), "Jump hides the unnamed match");
    assert_eq!(snapshot_asks(&heard), 1);
    release.send(()).unwrap();
    send(&rt, renamed_on_the_daemon("ghost1"));
    until(&mut rt, |s| found_aliases(s).is_some_and(|f| f == ["named"]));
    rt.frame(DT);
    assert!(crate::over::jump::hit_keys(&rt.state).contains(&"hit-l:ghost1".to_string()), "once named it shows");
}

#[test]
fn a_change_while_jump_waits_for_the_daemon_asks_again_only_for_a_match_the_reply_lists() {
    if !isolated("a_change_while_jump_waits_for_the_daemon_asks_again_only_for_a_match_the_reply_lists") {
        return;
    }
    let dir = Dir::new("jump-changed-in-flight");
    let mut a = app(sessions(&["a"]), &dir);
    let (client, heard, release) = held_sessions_api(vec![ended("dead1", "old"), ended("dead1", "renamed"), ended("dead1", "renamed again")]);
    a.hosts.connected(client);
    let mut rt = runtime(a, (1440.0, 900.0));
    rt.state.ov.jump = Some(rune::TextEdit::new("ended"));
    rt.frame(DT);
    rt.frame(0.26);
    until(&mut rt, |_| heard.try_iter().any(|p| p.starts_with("/api/v1/snapshot")));
    send(&rt, renamed_on_the_daemon("elsewhere"));
    rt.frame(DT);
    release.send(()).unwrap();
    until(&mut rt, |s| found_aliases(s).is_some_and(|f| f == ["old"]));
    pump_for(&mut rt, 1200);
    assert_eq!(snapshot_asks(&heard), 0, "a change during the request to a session the reply doesn't list asks nothing again");
    send(&rt, renamed_on_the_daemon("dead1"));
    until(&mut rt, |_| heard.try_iter().any(|p| p.starts_with("/api/v1/snapshot")));
    send(&rt, renamed_on_the_daemon("dead1"));
    rt.frame(DT);
    release.send(()).unwrap();
    until(&mut rt, |s| found_aliases(s).is_some_and(|f| f == ["renamed"]));
    release.send(()).unwrap();
    until(&mut rt, |s| found_aliases(s).is_some_and(|f| f == ["renamed again"]));
    assert_eq!(snapshot_asks(&heard), 1, "a change during the request to a match the reply lists asks once more");
}

#[test]
fn an_older_session_search_reply_is_dropped() {
    if !isolated("an_older_session_search_reply_is_dropped") {
        return;
    }
    let dir = Dir::new("jump-session-replies");
    let mut a = app(sessions(&["a"]), &dir);
    let (client, heard, release) = sessions_api_holding(vec![(HELD, "older"), (0, "newer")]);
    a.hosts.connected(client);
    let mut rt = runtime(a, (1440.0, 900.0));
    let typed = |rt: &mut Runtime<App>, q: &str| {
        rt.state.ov.jump = Some(rune::TextEdit::new(q));
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(270));
        rt.frame(DT);
    };
    typed(&mut rt, "ssion");
    until(&mut rt, |_| heard.try_iter().any(|p| p.starts_with("/api/v1/snapshot")));
    rt.state.ov.jump = Some(rune::TextEdit::new(""));
    rt.frame(DT);
    typed(&mut rt, "ssion");
    until(&mut rt, |s| found_ids(s).is_some());
    assert_eq!(found_ids(&rt.state), Some(vec!["newer".to_string()]));
    release.send(()).unwrap();
    until(&mut rt, |s| crate::over::search::drained(s) == 2);
    assert_eq!(found_ids(&rt.state), Some(vec!["newer".to_string()]), "the first ask's slower reply is dropped");
}

#[test]
fn a_late_session_match_keeps_the_highlighted_row() {
    if !isolated("a_late_session_match_keeps_the_highlighted_row") {
        return;
    }
    let dir = Dir::new("jump-session-highlight");
    let mut a = app(sessions(&["a"]), &dir);
    let (client, heard, release) = sessions_api_holding(vec![(HELD, "late")]);
    a.hosts.connected(client);
    let mut rt = runtime(a, (1440.0, 900.0));
    rt.state.ov.jump = Some(rune::TextEdit::new("chat"));
    rt.frame(DT);
    until(&mut rt, |_| heard.try_iter().any(|p| p.starts_with("/api/v1/snapshot")));
    let before = crate::over::jump::highlighted_pick(&rt.state).map(|p| crate::over::jump::hit_key(&p));
    assert_eq!(before.as_deref(), Some("hit-cmd:newSession"), "the command is highlighted before the daemon answers");
    release.send(()).unwrap();
    until(&mut rt, |s| found_ids(s).is_some());
    rt.frame(DT);
    assert!(crate::over::jump::hit_keys(&rt.state).first().is_some_and(|k| k == "hit-l:late"), "the match lists above the command: {:?}", crate::over::jump::hit_keys(&rt.state));
    let after = crate::over::jump::highlighted_pick(&rt.state).map(|p| crate::over::jump::hit_key(&p));
    assert_eq!(after, before, "the daemon's match arriving doesn't move the highlight");
}

#[test]
fn a_highlighted_daemon_match_stays_highlighted_once_the_session_is_listed_here() {
    if !isolated("a_highlighted_daemon_match_stays_highlighted_once_the_session_is_listed_here") {
        return;
    }
    let dir = Dir::new("jump-listed-becomes-target");
    let mut a = app(vec![session("other", 30, json!({"name": "late other", "alias": "other"}))], &dir);
    a.hosts.connected(sessions_api(vec![(0, "late")]));
    let mut rt = runtime(a, (1440.0, 900.0));
    rt.state.ov.jump = Some(rune::TextEdit::new("late"));
    rt.frame(DT);
    std::thread::sleep(std::time::Duration::from_millis(270));
    rt.frame(DT);
    until(&mut rt, |s| found_ids(s).is_some());
    rt.frame(DT);
    let keys = crate::over::jump::hit_keys(&rt.state);
    let ix = keys.iter().position(|k| k == "hit-l:late").expect("the daemon's match is listed");
    rt.state.ov.jump_ix = ("late".into(), ix);
    crate::over::jump::keep_highlight(&mut rt.state, |s| {
        feed::shared::own(&mut s.ov.d.sessions).push(session("late", 0, json!({"name": "Ended late", "alias": "late"})));
        s.ov.world_changed();
    });
    rt.frame(DT);
    let after = crate::over::jump::highlighted_pick(&rt.state).map(|p| crate::over::jump::hit_key(&p));
    assert!(after.as_deref().is_some_and(|k| k.ends_with(":late")), "the same session stays highlighted once it is listed here: {after:?} in {:?}", crate::over::jump::hit_keys(&rt.state));
}

#[test]
fn jump_searches_every_ledger_after_typing_settles_and_opens_an_unloaded_item() {
    if !isolated("jump_searches_every_ledger_after_typing_settles_and_opens_an_unloaded_item") {
        return;
    }
    let dir = Dir::new("worksearch");
    let (tx, paths) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel();
    let holding = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut a = app(sessions(&["a", "exporter"]), &dir);
    a.hosts.connected(feed::catalog::Client::new(&ledger_api(tx, held, holding.clone()), "t"));
    let mut rt = runtime(a, (1440.0, 900.0));
    let typed = |rt: &mut Runtime<App>, q: &str| {
        rt.state.ov.jump = Some(rune::TextEdit::new(q));
        rt.frame(DT);
    };
    let asked = |paths: &std::sync::mpsc::Receiver<String>| -> Vec<String> { paths.try_iter().filter(|p| p.starts_with("/api/v1/ledger")).collect() };
    let quiet = |rt: &mut Runtime<App>| {
        for _ in 0..4 {
            std::thread::sleep(std::time::Duration::from_millis(30));
            rt.frame(DT);
        }
    };
    let asked_n = |rt: &mut Runtime<App>, paths: &std::sync::mpsc::Receiver<String>, n: usize| -> Vec<String> {
        let started = std::time::Instant::now();
        let mut got = asked(paths);
        while got.len() < n {
            assert!(started.elapsed() < WAIT, "only {got:?} was asked");
            std::thread::sleep(std::time::Duration::from_millis(5));
            rt.frame(DT);
            got.extend(asked(paths));
        }
        quiet(rt);
        got.extend(asked(paths));
        got
    };

    typed(&mut rt, "e");
    assert!(work_found(&rt.state).is_none(), "one character doesn't search");
    typed(&mut rt, "exp");
    let settles = crate::over::worksearch::wait(&rt.state).expect("the search waits for typing to settle") - rt.state.clock;
    assert!((settles - 0.2).abs() < 0.02, "typing settles in {settles}");
    assert!(wake_in(&rt) <= settles + 0.001, "the loop wakes by the time typing settles, in {}", wake_in(&rt));
    rt.frame(0.1);
    assert!(asked(&paths).is_empty(), "no search before typing settles");
    rt.frame(crate::over::worksearch::wait(&rt.state).expect("typing has not settled yet") - rt.state.clock + 0.001);
    typed(&mut rt, "export");
    assert_eq!(highlighted_session(&rt), Some("exporter".into()));
    rt.frame(0.21);
    until(&mut rt, |s| work_found(s).is_some());
    assert_eq!(highlighted_session(&rt), Some("exporter".into()), "arriving matches don't move the highlight");
    release.send(()).unwrap();
    until(&mut rt, |s| crate::over::worksearch::drained(s) == 2);
    assert_eq!(work_found(&rt.state), Some(Ok(vec!["z-W9".to_string()])), "the older, slower search's reply is dropped");
    let mut both = asked(&paths);
    both.sort();
    assert_eq!(both, ["/api/v1/ledger/search?q=exp&limit=20", "/api/v1/ledger/search?q=export&limit=20"], "the newer query doesn't wait for the older one");
    let hits = crate::over::jump::hit_keys(&rt.state);
    assert!(hits.len() == 2 && hits.iter().all(|h| rt.presented(h).is_some()), "the work match and the chat are listed: {hits:?}");

    typed(&mut rt, "broken");
    rt.frame(0.21);
    until(&mut rt, |s| work_found(s).is_some());
    assert_eq!(work_found(&rt.state), Some(Err("the ledger store is busy".to_string())));
    for _ in 0..20 {
        rt.frame(0.25);
    }
    assert_eq!(asked(&paths).len(), 1, "a failed search waits for the next keystroke");
    typed(&mut rt, "broken2");
    rt.frame(0.21);
    until(&mut rt, |s| work_found(s).is_some());
    assert_eq!(asked(&paths).len(), 1, "the next keystroke retries");

    let item = "/api/v1/ledger?projectKey=shared%3Az&view=item&id=z-W9";
    crate::over::worksearch::open(&mut rt.state, &zk("shared:z", "z-W9"));
    assert!((rt.state.route() == Some(&agenthail_ui::nav::Route::work(zk("shared:z", "z-W9")))));
    assert!(rt.state.ov.jump.is_none());
    assert_eq!(crate::over::worksearch::note(&rt.state, &zk("shared:z", "z-W9")).as_deref(), Some("Loading this work item…"));
    until(&mut rt, |s| s.ov.d.work.contains_key(&zk("shared:z", "z-W9")));
    assert_eq!(asked(&paths), [item]);
    send(&rt, overview(2, sessions(&["a"])));
    rt.frame(DT);
    let w = &rt.state.ov.d.work[&zk("shared:z", "z-W9")];
    assert_eq!((w.state.as_str(), w.ledger_key(), w.project.as_str()), ("parked", "shared:z", "shared:z"), "a rebuild keeps the opened item");
    assert_eq!(rt.state.ov.d.project_name("shared:z"), "Zed", "and the project name the search gave it");
    assert_eq!(crate::over::worksearch::note(&rt.state, &zk("shared:z", "z-W9")), None);

    let w9 = zk("shared:z", "z-W9");
    let taken = crate::over::worksearch::taken(&rt.state, &w9);
    crate::over::open_target(&mut rt.state, &crate::over::Target::Work(w9.clone()));
    assert_eq!(asked_n(&mut rt, &paths, 1), [item], "opening a found item again rereads it");
    until(&mut rt, |s| crate::over::worksearch::taken(s, &w9) > taken);

    holding.store(true, std::sync::atomic::Ordering::SeqCst);
    let taken = crate::over::worksearch::taken(&rt.state, &w9);
    crate::over::worksearch::open(&mut rt.state, &zk("shared:z", "z-W9"));
    assert_eq!(asked_n(&mut rt, &paths, 1), [item]);
    holding.store(false, std::sync::atomic::Ordering::SeqCst);
    let mut loaded = fetched(recorded(3, sessions(&["a"])));
    let row: feed::derive::world::Work = serde_json::from_value(json!({"id": "z-W9", "text": "Parked export", "state": "in_progress"})).unwrap();
    loaded.recorded.projects[0].ledger_key = "shared:z".into();
    loaded.ledgers.insert("p1".into(), (std::time::Instant::now(), Ok(vec![row.into()])));
    send(&rt, Bg::Overview(Box::new(loaded)));
    rt.frame(DT);
    release.send(()).unwrap();
    until(&mut rt, |s| crate::over::worksearch::taken(s, &w9) > taken);
    assert!(asked(&paths).is_empty());
    let w = &rt.state.ov.d.work[&zk("shared:z", "z-W9")];
    assert_eq!((w.state.as_str(), w.project.as_str()), ("in_progress", "p1"), "a read that lands after the ledger loads leaves the loaded item");
    crate::over::worksearch::open(&mut rt.state, &zk("shared:z", "z-W9"));
    quiet(&mut rt);
    assert!(asked(&paths).is_empty(), "a loaded item opens without a read");

    typed(&mut rt, "export");
    rt.frame(0.21);
    until(&mut rt, |s| work_found(s).is_some());
    assert_eq!(crate::over::jump::shown(&rt.state), [("Parked export".to_string(), "In progress · Someone's move · Alpha · …a parked export…".to_string())], "a loaded match takes the search's snippet instead of listing twice");
    assert_eq!(asked(&paths), ["/api/v1/ledger/search?q=export&limit=20"]);

    let (mine, other) = (zk("shared:z", "z-W9"), zk("shared:q", "z-W9"));
    crate::over::worksearch::open(&mut rt.state, &other);
    assert!((rt.state.route() == Some(&agenthail_ui::nav::Route::work(other.clone()))) && rt.state.ov.notice.is_none());
    until(&mut rt, |s| s.ov.d.work.contains_key(&other));
    assert_eq!(asked(&paths), ["/api/v1/ledger?projectKey=shared%3Aq&view=item&id=z-W9"], "the same id in another ledger is read from that ledger");
    let w = &rt.state.ov.d.work[&mine];
    assert_eq!((w.text.as_str(), w.state.as_str(), w.project.as_str()), ("Parked export", "in_progress", "p1"), "the loaded item keeps its place");
    let w = &rt.state.ov.d.work[&other];
    assert_eq!((w.text.as_str(), w.state.as_str(), w.ledger_key()), ("Other export", "open", "shared:q"), "and the other ledger's item is its own");
    crate::over::work::start(&mut rt.state, &other, feed::ledger::Move::Claim);
    let claimed = asked_n(&mut rt, &paths, 2);
    let posted: serde_json::Value = serde_json::from_str(claimed[0].strip_prefix("/api/v1/ledger/work ").expect("the claim is posted first")).unwrap();
    assert_eq!((posted["projectKey"].as_str(), posted["itemId"].as_str(), posted["action"].as_str()), (Some("shared:q"), Some("z-W9"), Some("claim")), "a move on one of them goes to its own ledger");
    assert_eq!(claimed[1], "/api/v1/ledger?projectKey=shared%3Aq&view=item&id=z-W9", "and only that one is read again");
    assert_eq!(rt.state.ov.d.work[&mine].state, "in_progress", "the other is untouched");
    crate::over::nav::go(&mut rt.state, agenthail_ui::nav::Route::work(mine.clone()));
    quiet(&mut rt);
    assert!(asked(&paths).is_empty(), "the loaded one still opens without a read");
    crate::over::work::start(&mut rt.state, &mine, feed::ledger::Move::Comment);
    rt.state.ov.work.words.as_mut().expect("a comment opens its dialog").text = rune::TextEdit::new("Check the other one too");
    let held = rt.state.ov.d.work.remove(&mine).expect("the loaded one");
    crate::over::work::send_words(&mut rt.state);
    quiet(&mut rt);
    assert!(rt.state.ov.work.words.as_ref().is_some_and(|n| n.text.text == "Check the other one too"), "a comment on an item that left keeps its words");
    assert!(asked(&paths).is_empty(), "and isn't sent");
    rt.state.ov.d.work.insert(mine.clone(), held);
    crate::over::work::send_words(&mut rt.state);
    let commented = asked_n(&mut rt, &paths, 1);
    assert_eq!(commented.len(), 1, "{commented:?}");
    let posted: serde_json::Value = serde_json::from_str(commented[0].strip_prefix("/api/v1/ledger/work ").expect("the comment is posted")).unwrap();
    assert_eq!((posted["projectKey"].as_str(), posted["itemId"].as_str(), posted["action"].as_str(), posted["text"].as_str()), (Some("shared:z"), Some("z-W9"), Some("comment"), Some("Check the other one too")), "the other one's move goes to its own ledger");
    assert!(rt.state.ov.work.words.is_none());
    crate::over::work::start(&mut rt.state, &other, feed::ledger::Move::Park);
    rt.state.ov.work.words.as_mut().expect("a park opens its dialog").text = rune::TextEdit::new("Wait for the export fix");
    feed::shared::own(rt.state.ov.d.work.get_mut(&other).expect("the found one")).state = "parked".into();
    crate::over::work::send_words(&mut rt.state);
    quiet(&mut rt);
    assert!(rt.state.ov.work.words.as_ref().is_some_and(|n| n.text.text == "Wait for the export fix"), "a park reason stays when the item was parked meanwhile");
    assert!(asked(&paths).is_empty(), "and isn't sent");
    rt.state.ov.work.words = None;

    crate::over::worksearch::open(&mut rt.state, &zk("shared:z", "z-W8"));
    until(&mut rt, |s| s.ov.d.work.contains_key(&zk("shared:z", "z-W8")));
    crate::over::open_target(&mut rt.state, &crate::over::Target::Work(zk("shared:z", "z-W8")));
    until(&mut rt, |s| crate::over::worksearch::note(s, &zk("shared:z", "z-W8")).is_some());
    assert_eq!(rt.state.ov.d.work[&zk("shared:z", "z-W8")].state, "parked", "a failed refresh keeps what it last had");
    assert_eq!(crate::over::worksearch::note(&rt.state, &zk("shared:z", "z-W8")).as_deref(), Some("Couldn't refresh this work item, so it may be out of date: the ledger store is busy"));

    assert_eq!(asked_n(&mut rt, &paths, 2).len(), 2, "z-W8 was read on open and again on reopen");
    send(&rt, Bg::LedgerChanged("shared:q".into(), std::time::Instant::now()));
    rt.frame(DT);
    quiet(&mut rt);
    assert!(asked(&paths).is_empty(), "another ledger's change leaves the open item alone");
    send(&rt, Bg::LedgerChanged("shared:z".into(), std::time::Instant::now()));
    rt.frame(DT);
    assert_eq!(asked_n(&mut rt, &paths, 1), ["/api/v1/ledger?projectKey=shared%3Az&view=item&id=z-W8"], "a change to its ledger rereads the open found item");
    send(&rt, Bg::LedgersReopened);
    rt.frame(DT);
    assert_eq!(asked_n(&mut rt, &paths, 1).len(), 1, "so does a reconnect that may have missed changes");
    crate::over::nav::go(&mut rt.state, agenthail_ui::nav::Route::home());
    send(&rt, Bg::LedgerChanged("shared:z".into(), std::time::Instant::now()));
    rt.frame(DT);
    quiet(&mut rt);
    assert!(asked(&paths).is_empty(), "a found item that isn't on screen isn't reread on every change");
    crate::over::nav::go(&mut rt.state, agenthail_ui::nav::Route::work(zk("shared:z", "z-W8")));
    assert_eq!(asked_n(&mut rt, &paths, 1).len(), 1, "coming back to a found item rereads it");

    crate::over::worksearch::open(&mut rt.state, &zk("shared:z", "z-W7"));
    rt.frame(DT);
    send(&rt, Bg::LedgerChanged("shared:z".into(), std::time::Instant::now()));
    rt.frame(DT);
    release.send(()).unwrap();
    release.send(()).unwrap();
    until(&mut rt, |s| s.ov.d.work.contains_key(&zk("shared:z", "z-W7")));
    assert_eq!(asked_n(&mut rt, &paths, 2).len(), 2, "a change during the first read reads it again");

    crate::over::worksearch::open(&mut rt.state, &zk("shared:z", "z-W6"));
    until(&mut rt, |s| crate::over::worksearch::note(s, &zk("shared:z", "z-W6")).is_some_and(|n| n.starts_with("Couldn't open")));
    crate::over::nav::go(&mut rt.state, agenthail_ui::nav::Route::home());
    crate::over::nav::go(&mut rt.state, agenthail_ui::nav::Route::work(zk("shared:z", "z-W6")));
    quiet(&mut rt);
    send(&rt, Bg::LedgerChanged("shared:z".into(), std::time::Instant::now()));
    rt.frame(DT);
    assert_eq!(asked_n(&mut rt, &paths, 3), ["/api/v1/ledger?projectKey=shared%3Az&view=item&id=z-W6"; 3], "a failed first read still rereads on return and on its ledger's change");
    crate::over::worksearch::open(&mut rt.state, &zk("shared:z", "z-W6"));
    assert_eq!(asked_n(&mut rt, &paths, 1).len(), 1, "reopening it from search reads it once");

    crate::over::worksearch::open(&mut rt.state, &zk("shared:z", "z-W5"));
    until(&mut rt, |s| s.ov.d.work.contains_key(&zk("shared:z", "z-W5")));
    assert_eq!(asked(&paths).len(), 1);
    crate::over::work::start(&mut rt.state, &zk("shared:z", "z-W5"), feed::ledger::Move::Reopen);
    until(&mut rt, |s| s.ov.d.work[&zk("shared:z", "z-W5")].state == "open");
    let moved = asked_n(&mut rt, &paths, 2);
    assert_eq!(moved.len(), 2, "{moved:?}");
    assert_eq!(rt.state.ov.d.work[&zk("shared:z", "z-W5")].state, "open", "the screen shows the reopened item");
    let posted: serde_json::Value = serde_json::from_str(moved[0].strip_prefix("/api/v1/ledger/work ").expect("the move is posted first")).unwrap();
    assert_eq!((posted["projectKey"].as_str(), posted["itemId"].as_str(), posted["action"].as_str()), (Some("shared:z"), Some("z-W5"), Some("reopen")), "a move on found work goes to its own ledger");
    assert_eq!(moved[1], "/api/v1/ledger?projectKey=shared%3Az&view=item&id=z-W5", "and the item is read again after it");

    holding.store(true, std::sync::atomic::Ordering::SeqCst);
    let drained = crate::over::worksearch::drained(&rt.state);
    typed(&mut rt, "export");
    rt.frame(0.21);
    assert_eq!(asked_n(&mut rt, &paths, 1), ["/api/v1/ledger/search?q=export&limit=20"]);
    rt.state.ov.jump = Some(rune::TextEdit::new("e"));
    rt.state.ov.d.found_names.clear();
    rt.frame(DT);
    holding.store(false, std::sync::atomic::Ordering::SeqCst);
    release.send(()).unwrap();
    until(&mut rt, |s| crate::over::worksearch::drained(s) > drained);
    assert!(!rt.state.ov.d.found_names.contains_key("shared:z"), "a reply to text since changed is dropped whole");
    assert!(work_found(&rt.state).is_none());

    send(&rt, overview(4, sessions(&["a", "exporter"])));
    rt.frame(DT);
    typed(&mut rt, "exporter");
    assert_eq!(highlighted_session(&rt), Some("exporter".into()));
    let mut grew = fetched(recorded(5, sessions(&["a", "exporter"])));
    grew.ledgers.insert("p1".into(), (std::time::Instant::now(), Ok(vec![std::sync::Arc::new(serde_json::from_value(json!({"id": "p1-W1", "text": "Fix the exporter", "state": "in_progress"})).unwrap())])));
    send(&rt, Bg::Overview(Box::new(grew)));
    rt.frame(DT);
    assert!(rt.state.ov.d.work.contains_key(&zk("p1", "p1-W1")));
    assert_eq!(highlighted_session(&rt), Some("exporter".into()), "a rebuild that adds a matching row above keeps the highlight");
    assert_eq!(crate::over::worksearch::note(&rt.state, &zk("shared:z", "z-W9")), None);
}

#[test]
fn showing_one_surface_opens_every_session_of_it_with_the_search_cleared() {
    if !isolated("showing_one_surface_opens_every_session_of_it_with_the_search_cleared") {
        return;
    }
    let dir = Dir::new("show-surface");
    let mut s = app(sessions(&["a"]), &dir);
    crate::over::listing::state_mut(&mut s).query = rune::TextEdit::new("old search");
    crate::over::listing::state_mut(&mut s).scope = 0;
    crate::over::listing::state_mut(&mut s).status = Some("idle".into());
    crate::over::sessions::show_surface(&mut s, "codex");
    let want = crate::over::listing::request(&s);
    assert!(s.route().is_some_and(|r| r.is(agenthail_ui::nav::CHATS)));
    assert_eq!((want.scope.as_str(), want.surface.as_deref(), want.query.as_str(), want.status.as_deref()), ("all", Some("codex"), "", Some("idle")), "like the Mac app, the status filter stays");
}

fn history_api() -> (feed::catalog::Client, std::sync::mpsc::Receiver<String>) {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (heard, log) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut reads: HashMap<String, i64> = HashMap::new();
        for stream in listener.incoming().flatten() {
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            let _ = reader.read_line(&mut first);
            let path = first.split_whitespace().nth(1).unwrap_or_default().to_string();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let session = path.strip_prefix("/api/v1/history?sessionId=").map(|rest| rest.split('&').next().unwrap_or_default().to_string());
            let body = if let Some(session) = session {
                let read = reads.entry(session.clone()).or_default();
                *read += 1;
                let items: Vec<String> = (1..=*read).rev().map(|id| format!(r#"{{"id": {id}, "kind": "delivered", "sessionId": "{session}", "message": "send {id}"}}"#)).collect();
                format!(r#"{{"items": [{}]}}"#, items.join(","))
            } else {
                r#"{"items": []}"#.to_string()
            };
            let _ = heard.send(path);
            let mut stream = stream;
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (feed::catalog::Client::new(&base, "t"), log)
}

#[test]
fn a_turn_event_for_the_shown_session_rereads_its_deliveries() {
    if !isolated("a_turn_event_for_the_shown_session_rereads_its_deliveries") {
        return;
    }
    let dir = Dir::new("deliveries-turn");
    let mut rt = unframed(app(sessions(&["a", "b"]), &dir));
    let (client, heard) = history_api();
    rt.update(|s, _| {
        s.hosts.connected(client);
        s.fixtures = None;
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("a"));
    });
    until(&mut rt, |s| !crate::ui::delivery::shown_ids(s, "a").is_empty());
    assert_eq!(crate::ui::delivery::shown_ids(&rt.state, "a"), vec![1], "opening the chat reads its deliveries");
    let history = |heard: &std::sync::mpsc::Receiver<String>| heard.try_iter().filter(|p| p.starts_with("/api/v1/history?sessionId=a")).count();
    history(&heard);
    let turn = |id: &str| Bg::Changed(feed::watch::wants(&feed::watch::Event { id: 1, kind: "turn.completed".into(), data: serde_json::json!({"entityId": id}) }));
    send(&rt, turn("b"));
    pump_for(&mut rt, 500);
    assert_eq!(history(&heard), 0, "another session's turn reads nothing");
    assert_eq!(crate::ui::delivery::shown_ids(&rt.state, "a"), vec![1]);
    send(&rt, turn("a"));
    until(&mut rt, |s| crate::ui::delivery::shown_ids(s, "a").len() > 1);
    assert_eq!(crate::ui::delivery::shown_ids(&rt.state, "a"), vec![2, 1], "the shown session's turn shows the delivery it brought");
    assert_eq!(history(&heard), 1, "one read for one turn");
}

#[test]
fn a_background_session_window_keeps_its_own_deliveries() {
    if !isolated("a_background_session_window_keeps_its_own_deliveries") {
        return;
    }
    let dir = Dir::new("deliveries-windows");
    let mut rt = unframed(app(sessions(&["a", "b"]), &dir));
    let (client, heard) = history_api();
    rt.update(|s, _| {
        s.hosts.connected(client);
        s.fixtures = None;
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("a"));
        crate::ui::window::open(s, "b");
    });
    let shown = |rt: &Runtime<App>, id: &str| crate::ui::delivery::shown_ids(&rt.state, id);
    until(&mut rt, |s| !crate::ui::delivery::shown_ids(s, "a").is_empty() && !crate::ui::delivery::shown_ids(s, "b").is_empty());
    assert_eq!((shown(&rt, "a"), shown(&rt, "b")), (vec![1], vec![1]), "the main window and the background session window each read their own session");
    let reads = |heard: &std::sync::mpsc::Receiver<String>, id: &str| heard.try_iter().filter(|p| p.starts_with(&format!("/api/v1/history?sessionId={id}&"))).count();
    heard.try_iter().count();
    let turn = |id: &str| Bg::Changed(feed::watch::wants(&feed::watch::Event { id: 1, kind: "turn.completed".into(), data: serde_json::json!({"entityId": id}) }));
    send(&rt, turn("b"));
    until(&mut rt, |s| crate::ui::delivery::shown_ids(s, "b").len() > 1);
    assert_eq!((shown(&rt, "a"), shown(&rt, "b")), (vec![1], vec![2, 1]), "a turn in the background window's session refreshes only its panel");
    assert_eq!(reads(&heard, "a"), 0, "the main window's session wasn't read again");
    rt.update(|s, _| {
        let w = s.windows.of("b").expect("b has a window");
        crate::ui::window::close(s, w);
    });
    pump_for(&mut rt, 300);
    assert!(shown(&rt, "b").is_empty(), "closing the window drops its panel");
    assert_eq!(shown(&rt, "a"), vec![1]);
}

#[test]
fn an_open_pane_read_to_the_end_replaces_a_kept_hands_on_time_at_once() {
    if !isolated("an_open_pane_read_to_the_end_replaces_a_kept_hands_on_time_at_once") {
        return;
    }
    let dir = Dir::new("kept-pane");
    let kept = Overview::last_seen(recorded(1, sessions(&["a"])), None, HashMap::from([("a".to_string(), at(1))]));
    let mut first = crate::empty(kept, false);
    first.sessions = first.ov.d.sessions.clone();
    first.now = first.ov.d.now;
    first.fixtures = Some(Fixtures { dir: dir.path(), streams: HashMap::new(), speed: 1.0 });
    let stream = streaming(&mut first, "a");
    let mut rt = unframed(first);
    rt.frame(DT);
    settle(&mut rt);
    let hands_on = |rt: &Runtime<App>| rt.state.ov.d.hands_on(&[]).iter().map(|s| s.id.clone()).collect::<Vec<_>>();
    assert_eq!(hands_on(&rt), ["a"], "the kept time shows while the pane loads");
    stream.send(feed::source::Message::CaughtUp).unwrap();
    rt.frame(DT);
    assert!(hands_on(&rt).is_empty(), "a pane read to the end with nothing from the person replaces the kept time in the same frame");
}

#[test]
fn a_pane_still_replaying_keeps_the_kept_hands_on_time_after_a_transcript_read_finishes() {
    if !isolated("a_pane_still_replaying_keeps_the_kept_hands_on_time_after_a_transcript_read_finishes") {
        return;
    }
    let dir = Dir::new("replaying-pane");
    let kept = Overview::last_seen(recorded(1, sessions(&["a"])), None, HashMap::from([("a".to_string(), at(1))]));
    let mut first = crate::empty(kept, false);
    first.sessions = first.ov.d.sessions.clone();
    first.now = first.ov.d.now;
    first.fixtures = Some(Fixtures { dir: dir.path(), streams: HashMap::new(), speed: 1.0 });
    let stream = streaming(&mut first, "a");
    let said = |id: &str, at: String| json!({"id": id, "kind": "message", "role": "user", "text": id, "timestamp": at});
    let read: Vec<feed::Item> = serde_json::from_value(json!([said("u1", at(0))])).unwrap();
    first.ov.live.take_tail("a", first.ov.d.sessions[0].last_active.clone(), Ok(feed::derive::tails::Tail { items: read.into(), prompted_before: false, seq: 1 }), None);
    let mut rt = unframed(first);
    let opening: Vec<feed::Item> = serde_json::from_value(json!([said("u1", at(0))])).unwrap();
    stream.send(feed::source::Message::Batch(feed::source::Batch { seq: 1, events: opening.into_iter().map(feed::wire::Event::Upsert).collect() })).unwrap();
    rt.frame(DT);
    settle(&mut rt);
    let hands_on = |rt: &Runtime<App>| rt.state.ov.d.hands_on(&[]).iter().map(|s| s.id.clone()).collect::<Vec<_>>();
    assert_eq!(rt.state.panes["a"].transcript.items().len(), 1, "the pane has only its opening so far");
    assert_eq!(hands_on(&rt), ["a"], "the kept time holds while the pane replays, even after a transcript read finished that shows only the opening");
    let rest: Vec<feed::Item> = serde_json::from_value(json!([said("u2", at(1))])).unwrap();
    stream.send(feed::source::Message::Batch(feed::source::Batch { seq: 2, events: rest.into_iter().map(feed::wire::Event::Upsert).collect() })).unwrap();
    stream.send(feed::source::Message::CaughtUp).unwrap();
    rt.frame(DT);
    assert_eq!(hands_on(&rt), ["a"], "and the pane read to the end agrees");
}

fn read_pane(tail: serde_json::Value, dir: &Dir) -> (Runtime<App>, feed::wake::Sender<feed::source::Message>) {
    let mut first = app(sessions(&["a"]), dir);
    let read: Vec<feed::Item> = serde_json::from_value(tail).unwrap();
    let last_active = first.ov.d.sessions[0].last_active.clone();
    first.ov.live.take_tail("a", last_active, Ok(feed::derive::tails::Tail { items: read.into(), prompted_before: false, seq: 2 }), None);
    let stream = streaming(&mut first, "a");
    let mut rt = unframed(first);
    rt.frame(DT);
    settle(&mut rt);
    (rt, stream)
}

fn person(id: &str, seq: u64) -> serde_json::Value {
    json!({"id": id, "kind": "message", "role": "user", "text": id, "timestamp": at(seq)})
}

fn batch(stream: &feed::wake::Sender<feed::source::Message>, seq: u64, rows: serde_json::Value) {
    let items: Vec<feed::Item> = serde_json::from_value(rows).unwrap();
    stream.send(feed::source::Message::Batch(feed::source::Batch { seq, events: items.into_iter().map(feed::wire::Event::Upsert).collect() })).unwrap();
}

fn rebuilt(rt: &mut Runtime<App>) -> Vec<String> {
    rt.frame(DT);
    let clock = rt.state.built_at + crate::PANE_REBUILD_SECS + 0.1;
    rt.update_if(|s, tx| crate::poll(s, clock, tx));
    rt.state.ov.d.hands_on(&[]).iter().map(|s| s.id.clone()).collect()
}

#[test]
fn a_pane_takes_over_from_a_finished_transcript_read_when_its_stream_is_read_through() {
    if !isolated("a_pane_takes_over_from_a_finished_transcript_read_when_its_stream_is_read_through") {
        return;
    }
    let dir = Dir::new("read-through-pane");
    let (mut rt, stream) = read_pane(json!([person("u1", 0), person("u2", 1)]), &dir);
    batch(&stream, 1, json!([person("u1", 0)]));
    assert_eq!(rebuilt(&mut rt), ["a"], "the finished read shows the person steering while the pane replays");
    assert_eq!(rt.state.panes["a"].transcript.items().len(), 1);
    stream.send(feed::source::Message::CaughtUp).unwrap();
    assert_eq!(rebuilt(&mut rt), ["a"], "a pane read through but behind the finished read doesn't outrank it");
    assert!(rt.state.panes["a"].read_through);
    batch(&stream, 2, json!([person("u2", 1)]));
    stream.send(feed::source::Message::Batch(feed::source::Batch { seq: 3, events: vec![feed::wire::Event::Remove("u2".into())] })).unwrap();
    assert!(rebuilt(&mut rt).is_empty(), "once the pane is past the finished read, it is the transcript that counts");
    stream.send(feed::source::Message::Ended).unwrap();
    assert_eq!(rebuilt(&mut rt), ["a"], "a pane that lost its stream no longer outranks the finished read");
    stream.send(feed::source::Message::CaughtUp).unwrap();
    assert!(rebuilt(&mut rt).is_empty(), "until it is read through again");
}

#[test]
fn a_pane_read_through_empty_stays_the_transcript_as_live_messages_arrive() {
    if !isolated("a_pane_read_through_empty_stays_the_transcript_as_live_messages_arrive") {
        return;
    }
    let dir = Dir::new("read-through-empty");
    let (mut rt, stream) = read_pane(json!([person("u1", 0), person("u2", 1)]), &dir);
    stream.send(feed::source::Message::CaughtUp).unwrap();
    assert_eq!(rebuilt(&mut rt), ["a"], "an empty pane behind the finished read doesn't outrank it");
    assert!(rt.state.ov.d.tail_read.contains_key("a"));
    stream.send(feed::source::Message::Batch(feed::source::Batch { seq: 3, events: vec![feed::wire::Event::State(feed::wire::Streamed::Context(None))] })).unwrap();
    assert!(rebuilt(&mut rt).is_empty(), "an empty pane that a context-only batch brings past the finished read takes over");
    assert!(!rt.state.ov.d.tail_read.contains_key("a"), "and the finished read is no longer the one shown as read");
    batch(&stream, 4, json!([person("u3", 1), person("u4", 2)]));
    assert!(rebuilt(&mut rt) == ["a"] && rt.state.panes["a"].read_through, "live messages after an empty read-through count");
}

#[path = "lead_chat_tests.rs"]
mod lead_chat;

#[path = "event_rows_tests.rs"]
mod event_rows;

#[path = "subagent_rows_tests.rs"]
mod subagent_rows;
#[path = "subagent_retry_tests.rs"]
mod subagent_retry;

#[path = "colours_tests.rs"]
mod colours;
