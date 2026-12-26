use agenthail_ui::form;
use feed::decisions::{Inbox, Page, Part, Read, Unread};

use super::super::phone::*;
use super::*;

fn placed(mut rt: Runtime<App>, screen: Screen) -> Runtime<App> {
    screen.shape(&mut rt);
    rt.update(|s, _| crate::shell::narrow::launched(s));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::home()));
    for _ in 0..60 {
        rt.frame(DT);
    }
    rt
}

fn on_a_phone() {
    form::follow_width();
    as_phone();
    feed::computers::open(vec![feed::computers::Computer::new("studio", "Studio", "http://127.0.0.1:1", "t")], Some("studio"));
}

fn chat(id: &str, project: &str, name: &str, minutes: u64, doing: Option<&str>, last: &str) -> Session {
    let mut row = json!({"name": name, "status": "idle", "project": {"id": project, "name": project}, "endTurn": {"headline": last}});
    if let Some(doing) = doing {
        row["status"] = json!("busy");
        row["display"] = json!({"kind": "working", "label": "Working", "detail": doing});
        row["activity"] = json!({"turnStartedAt": format!("2026-11-27T09:{:02}:00Z", 59 - minutes)});
    }
    session(id, minutes, row)
}

fn day() -> Scene {
    let sessions = vec![
        chat("a", "p1", "Product lead", 0, Some("Reading the review of the sidebar change"), "The sidebar fix is ready to check"),
        chat("b", "p1", "Home on the phone", 1, Some("Running the tests"), "Home shows what is running"),
        chat("c", "p1", "Keep the sidebar width when the window is resized", 2, Some("Editing the sidebar"), "The width survives a resize"),
        chat("d", "p1", "Overview pictures", 3, None, "All the pictures are retaken"),
        chat("e", "p2", "Markets", 4, Some("Waiting for the backtest"), "The hedge is priced"),
        chat("f", "p3", "Store lead", 5, None, "The live keys are in place"),
        chat("g", "p4", "Backups", 6, None, "Last night's backup finished"),
    ];
    Scene { sessions, ..busy() }
}

fn crowded() -> Scene {
    let names = ["agenthail", "The phone and folding phone layout audit for the installed app", "merchantry", "nannylogic", "contract-parser", "scope-optimizer", "career-coach", "city-builder", "canon", "trackable", "dotfiles", "thesis"];
    let projects = names.iter().enumerate().map(|(i, name)| project(&format!("p{}", i + 1), name, &format!("2026-11-2{}T0{}:10:00Z", 7 - i / 3, 9 - i % 3))).collect();
    let titles = ["Keep the sidebar width when the window is resized below its minimum", "Phone layout audit", "Move the usage meters", "Import last year's invoices from the old store without losing the notes", "Backups", "Release notes"];
    let doing = ["Running the tests", "Reading the review and answering each point before the next round starts", "Editing the sidebar", "Waiting for a build"];
    let sessions = (0..24).map(|i| chat(&format!("s{i}"), &format!("p{}", 1 + i % 8), &format!("{} {}", titles[i % 6], i + 1), i as u64, (i < 14).then(|| doing[i % 4]), "Ready to check")).collect();
    let ledgers = ["p1", "p2", "p3", "p4", "p5"]
        .into_iter()
        .enumerate()
        .map(|(i, p)| (p, json!([shipped(&format!("X{i}"), "The composer keeps two dashes and quotes exactly as you typed them", "2026-11-27T09:35:00Z"), started(&format!("Y{i}"), "One column on the folded cover, with only the clock's corner kept clear", "2026-11-27T09:50:00Z")])))
        .collect();
    let decisions = (0..14)
        .map(|i| ask(&format!("ask-{i}"), &format!("s{}", 14 + i % 10), &format!("p{}", 1 + i % 8), ["Stripe is on 2020-03-02; the keys in the code are another account's. Which account should the app use?", "Ship the price change today or wait for the Monday batch?", "Keep the nightly backup at 2am?"][i % 3], ["Use the live account", "Keep the test account"]))
        .collect();
    Scene { projects, sessions, ledgers, decisions: Some(decisions) }
}

const MORE_PROJECTS: [&str; 16] = ["q1", "q2", "q3", "q4", "q5", "q6", "q7", "q8", "q9", "r1", "r2", "r3", "r4", "r5", "r6", "r7"];

fn long() -> Scene {
    let mut scene = crowded();
    scene.projects.extend(MORE_PROJECTS.map(|id| project(id, id, "2026-11-25T07:10:00Z")));
    scene.ledgers.extend(MORE_PROJECTS.map(|id| (id, json!([shipped(&format!("Z{id}"), "Release notes", "2026-11-27T08:00:00Z")]))));
    scene
}

const RFC: time::format_description::well_known::Rfc3339 = time::format_description::well_known::Rfc3339;

fn moved(at: &str, by: time::Duration) -> Option<String> {
    (time::OffsetDateTime::parse(at, &RFC).ok()? + by).format(&RFC).ok()
}

fn moved_in(v: &mut serde_json::Value, by: time::Duration) {
    match v {
        serde_json::Value::String(at) => *at = moved(at, by).unwrap_or_else(|| std::mem::take(at)),
        serde_json::Value::Array(all) => all.iter_mut().for_each(|v| moved_in(v, by)),
        serde_json::Value::Object(all) => all.values_mut().for_each(|v| moved_in(v, by)),
        _ => {}
    }
}

fn as_of_now(mut scene: Scene) -> Scene {
    let by = time::OffsetDateTime::now_utc() - time::OffsetDateTime::parse(&at(1), &RFC).unwrap();
    scene.projects.iter_mut().chain(scene.ledgers.iter_mut().map(|(_, items)| items)).chain(scene.decisions.iter_mut().flatten()).for_each(|v| moved_in(v, by));
    for x in &mut scene.sessions {
        x.last_active = moved(&x.last_active, by).unwrap();
    }
    scene
}

#[derive(Clone, Copy)]
enum State {
    Busy,
    Crowded,
    Long,
    Nothing,
    NoProjects,
    FirstLoad,
    LastSeen,
    Failed,
    Offline,
}

const STATES: [(State, &str); 8] = [
    (State::Busy, "busy"),
    (State::Crowded, "crowded"),
    (State::Nothing, "nothing"),
    (State::NoProjects, "no-projects"),
    (State::FirstLoad, "first-load"),
    (State::LastSeen, "last-seen"),
    (State::Failed, "failed"),
    (State::Offline, "offline"),
];

fn state(dir: &Dir, screen: Screen, dark: bool, which: State) -> Runtime<App> {
    let none = || Scene { projects: Vec::new(), sessions: Vec::new(), ledgers: Vec::new(), decisions: None };
    let mut scene = match which {
        State::Busy => day(),
        State::Crowded => crowded(),
        State::Long => long(),
        State::Nothing => Scene { decisions: Some(Vec::new()), ..day() },
        State::NoProjects => Scene { decisions: Some(Vec::new()), ..none() },
        State::FirstLoad => none(),
        State::Failed => Scene { decisions: None, ..day() },
        State::LastSeen => as_of_now(Scene { decisions: None, ..day() }),
        State::Offline => as_of_now(day()),
    };
    let names: HashMap<String, String> = scene.projects.iter().map(|p| (p["id"].as_str().unwrap().to_string(), p["displayName"].as_str().unwrap().to_string())).collect();
    for p in scene.sessions.iter_mut().filter_map(|x| x.project.as_mut()) {
        p.name = names[&p.id].clone();
    }
    let mut raw = records(&mut scene);
    if matches!(which, State::LastSeen | State::Offline) {
        raw.updated_at = time::OffsetDateTime::now_utc().format(&RFC).unwrap();
    }
    let ov = if matches!(which, State::LastSeen) { Overview::last_seen(raw, None, HashMap::new()) } else { Overview::recorded(raw) };
    let mut rt = placed(opened_with(dir, screen.size(), dark, ov, scene.decisions), screen);
    rt.update(|s, _| s.ov.needs = s.ov.d.needs_with(s.ov.inbox.inbox.as_ref()));
    match which {
        State::FirstLoad | State::LastSeen => rt.update(|s, _| {
            s.fixtures = None;
            s.hosts.connected(super::super::answering("{}"));
            std::mem::forget(crate::over::inbox::asking(s));
        }),
        State::Failed => rt.update(|s, _| s.ov.inbox.unreached = true),
        State::Offline => daemon_down(&mut rt),
        _ => {}
    }
    frames(&mut rt);
    rt
}

fn typing(rt: &mut Runtime<App>, screen: Screen) -> (String, f32) {
    let key = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.key).find(|k| k.starts_with("other-")).expect("a question takes an answer in your own words");
    tap(rt, &key);
    let keyboard = match screen {
        Screen::Cover | Screen::Sideways => 300.0,
        Screen::Phone => 335.0,
        Screen::Upright => 380.0,
    };
    rt.set_keyboard_inset(keyboard);
    frames(rt);
    (key, keyboard)
}

fn bend(rt: &mut Runtime<App>, size: (f32, f32), across: bool) {
    use rune::{DisplayFeature, DisplayFeatureOrientation, DisplayFeatureState};
    let from = if across { size.1 } else { size.0 } / 2.0 - 10.0;
    let (bounds, way) = if across { ([0.0, from, size.0, 20.0], DisplayFeatureOrientation::Horizontal) } else { ([from, 0.0, 20.0, size.1], DisplayFeatureOrientation::Vertical) };
    rt.set_display_features([DisplayFeature::fold(bounds, way, DisplayFeatureState::HalfOpened)]);
    frames(rt);
}

fn shots_on(test: &str, screen: Screen) {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated(test) {
        return;
    }
    on_a_phone();
    let Some(mut shots) = Shots::new() else { return };
    let dir = Dir::new(&format!("phone-home-{}", screen.name()));
    for (look, dark) in [("dark", true), ("light", false)] {
        let mut take = |rt: &mut Runtime<App>, tag: &str| shots.take(rt, screen.size(), &format!("home-{tag}-{}-{look}", screen.name()));
        for (which, tag) in STATES {
            let mut rt = state(&dir, screen, dark, which);
            take(&mut rt, tag);
            if matches!(which, State::Busy | State::Crowded | State::Offline) {
                rt.update(|_, tx| tx.scroll_into_view("home-projects".to_string()));
                frames(&mut rt);
                take(&mut rt, &format!("{tag}-projects"));
            }
        }
        for (large, tag) in [(false, "open"), (true, "largest-text-open")] {
            if large {
                crate::look::hold_text_scale(Some(1.6));
            }
            let mut rt = state(&dir, screen, dark, State::Busy);
            open_first(&mut rt);
            take(&mut rt, tag);
            typing(&mut rt, screen);
            take(&mut rt, &format!("{tag}-keyboard"));
            let (mut rt, _) = not_sent(&dir, screen, dark);
            take(&mut rt, &format!("{tag}-not-sent"));
            if focus(&mut rt).is_none() {
                rt.set_keyboard_inset(0.0);
                frames(&mut rt);
                take(&mut rt, &format!("{tag}-not-sent-after"));
            }
            if large {
                crate::look::hold_text_scale(Some(1.0));
                crate::look::release_text_scale();
            }
        }
        for (which, tag) in [(State::Busy, "largest-text"), (State::Offline, "largest-text-offline")] {
            crate::look::hold_text_scale(Some(1.6));
            let mut rt = state(&dir, screen, dark, which);
            take(&mut rt, tag);
            rt.update(|_, tx| tx.scroll_into_view("home-projects".to_string()));
            frames(&mut rt);
            take(&mut rt, &format!("{tag}-projects"));
            crate::look::hold_text_scale(Some(1.0));
            crate::look::release_text_scale();
        }
        let mut rt = unreachable_answer(&dir, screen, dark);
        take(&mut rt, "offline-answered");
    }
}

#[test]
fn shot_cover() {
    shots_on("home::phone::shot_cover", Screen::Cover);
}

#[test]
fn shot_phone() {
    shots_on("home::phone::shot_phone", Screen::Phone);
}

#[test]
fn shot_upright() {
    shots_on("home::phone::shot_upright", Screen::Upright);
}

#[test]
fn shot_sideways() {
    shots_on("home::phone::shot_sideways", Screen::Sideways);
}

#[test]
fn shot_folds() {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated("home::phone::shot_folds") {
        return;
    }
    on_a_phone();
    let Some(mut shots) = Shots::new() else { return };
    let dir = Dir::new("phone-home-folds");
    for (look, dark) in [("dark", true), ("light", false)] {
        for (from, to) in FOLDS {
            let mut rt = state(&dir, from, dark, State::Crowded);
            rt.update(|_, tx| tx.scroll_to_y("home-page", 400.0));
            frames(&mut rt);
            let tag = format!("home-fold-{}-to-{}", from.name(), to.name());
            shots.take(&mut rt, from.size(), &format!("{tag}-1-before-{look}"));
            reshape(&mut rt, to);
            shots.take(&mut rt, to.size(), &format!("{tag}-2-after-{look}"));
        }
        for (screen, across, tag) in [(Screen::Sideways, false, "book"), (Screen::Upright, true, "laptop")] {
            let mut rt = state(&dir, screen, dark, State::Busy);
            bend(&mut rt, screen.size(), across);
            shots.take(&mut rt, screen.size(), &format!("home-half-open-{tag}-{look}"));
        }
    }
}

const FOLDS: [(Screen, Screen); 4] = [(Screen::Upright, Screen::Cover), (Screen::Cover, Screen::Upright), (Screen::Upright, Screen::Sideways), (Screen::Sideways, Screen::Upright)];

fn tap(rt: &mut Runtime<App>, key: &str) {
    rt.update({
        let key = key.to_string();
        move |_, tx| tx.scroll_into_view(key)
    });
    frames(rt);
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen: {:?}", texts(rt)));
    rt.touch(3, rune::TouchPhase::Started, x, y, 1.0);
    rt.touch(3, rune::TouchPhase::Ended, x, y, 1.05);
    frames(rt);
}

fn asks(rt: &Runtime<App>) -> Vec<String> {
    let mut rows: Vec<(f32, String)> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| Some((e.rect[1], e.key?.strip_prefix("home-ask-")?.to_string()))).collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, id)| id).collect()
}

fn focus(rt: &mut Runtime<App>) -> Option<String> {
    let at = std::rc::Rc::new(std::cell::RefCell::new(None));
    let to = at.clone();
    rt.update(move |_, tx| *to.borrow_mut() = tx.focused().map(str::to_string));
    at.take()
}

fn view(rt: &Runtime<App>, screen: Screen, keyboard: f32) -> (f32, f32) {
    let [_, y, _, h] = rt.presented("home-page").unwrap().0;
    (y, (y + h).min(screen.size().1 - keyboard))
}

fn at_largest(large: bool, f: impl FnOnce()) {
    if large {
        crate::look::hold_text_scale(Some(1.6));
    }
    f();
    crate::look::hold_text_scale(Some(1.0));
    crate::look::release_text_scale();
}

fn open_first(rt: &mut Runtime<App>) {
    let first = asks(rt).remove(0);
    tap(rt, &format!("home-ask-{first}"));
}

fn goes_away(rt: &mut Runtime<App>) {
    rt.update(|s, _| {
        let sent = std::mem::take(&mut s.ov.inbox.inbox.as_mut().unwrap().decisions);
        let heard = Read::Part(Part::of("", "", "", Ok(Page { decisions: sent, ..Default::default() })));
        s.ov.inbox.inbox = Some(Inbox::merged(None, heard, std::time::Instant::now()));
        s.hosts.connected(feed::catalog::Client::new("http://127.0.0.1:1", "t"));
    });
}

fn not_sent(dir: &Dir, screen: Screen, dark: bool) -> (Runtime<App>, f32) {
    not_sent_to(dir, screen, dark, feed::catalog::Client::new("http://127.0.0.1:1", "t"))
}

/// A server that refuses at once what it's asked to do, and what's read of it only when it's let go.
fn reads_late() -> (feed::catalog::Client, std::sync::Arc<std::sync::atomic::AtomicBool>) {
    use std::io::{BufRead, Read, Write};
    use std::sync::atomic::{AtomicBool, Ordering};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let client = feed::catalog::Client::new(&format!("http://{}", listener.local_addr().unwrap()), "t");
    let go = std::sync::Arc::new(AtomicBool::new(false));
    let theirs = go.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let go = theirs.clone();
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
                let _ = reader.read_exact(&mut vec![0; length]);
                while !first.contains("/actions") && !go.load(Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                let body = r#"{"error":{"code":"invalid_request","message":"no"}}"#;
                let _ = write!(stream, "HTTP/1.1 400 X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
        }
    });
    (client, go)
}

fn not_sent_to(dir: &Dir, screen: Screen, dark: bool, client: feed::catalog::Client) -> (Runtime<App>, f32) {
    let mut rt = state(dir, screen, dark, State::Busy);
    goes_away(&mut rt);
    rt.update(|s, _| s.hosts.connected(client));
    open_first(&mut rt);
    let (_, keyboard) = typing(&mut rt, screen);
    rt.ime(rune::Ime::Commit("At three".into()));
    frames(&mut rt);
    tap(&mut rt, "pick-submit");
    for _ in 0..200 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
        if texts(&rt).iter().any(|t| t.starts_with("Not sent")) {
            break;
        }
    }
    frames(&mut rt);
    (rt, keyboard)
}

fn unreachable_answer(dir: &Dir, screen: Screen, dark: bool) -> Runtime<App> {
    let mut rt = state(dir, screen, dark, State::Offline);
    goes_away(&mut rt);
    frames(&mut rt);
    open_first(&mut rt);
    let option = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.key).find(|k| k.starts_with("pick-ask")).expect("the question has options");
    tap(&mut rt, &option);
    tap(&mut rt, "pick-submit");
    for _ in 0..100 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        rt.frame(DT);
        if rt.state.ov.inbox.acting.is_empty() {
            break;
        }
    }
    frames(&mut rt);
    rt
}

fn cards_open(rt: &Runtime<App>) -> Vec<String> {
    rt.elements().into_iter().filter(|e| !e.exiting && e.path.ends_with(e.key.as_deref().unwrap_or("?"))).filter_map(|e| e.key).filter(|k| ["ask-card-ask:ask-1", "ask-card-ask:ask-2", "ask-card-ask:ask-3", "ask-card-ask:ask-4", "ask-card-review:p1:W6"].contains(&k.as_str())).map(|k| k.trim_start_matches("ask-card-").to_string()).collect()
}

fn waiting(rt: &mut Runtime<App>, decisions: Vec<serde_json::Value>) {
    let decisions: Vec<feed::decisions::Decision> = serde_json::from_value(serde_json::Value::Array(decisions)).unwrap();
    rt.update(move |s, _| {
        s.ov.inbox.inbox = Some(Inbox { decisions, ..Default::default() });
        s.ov.needs = s.ov.d.needs_with(s.ov.inbox.inbox.as_ref());
    });
    frames(rt);
}

fn home_with(dir: &Dir, screen: Screen, decisions: Vec<serde_json::Value>) -> Runtime<App> {
    let mut rt = placed(opened(dir, screen.size(), false, Scene { decisions: Some(decisions), ..day() }), screen);
    rt.update(|s, _| s.ov.needs = s.ov.d.needs_with(s.ov.inbox.inbox.as_ref()));
    frames(&mut rt);
    rt
}

fn go(rt: &mut Runtime<App>, route: agenthail_ui::nav::Route) {
    rt.update(move |s, _| crate::over::nav::go(s, route));
    frames(rt);
}

fn chats(rt: &Runtime<App>) -> Vec<String> {
    let mut rows: Vec<(f32, String)> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| Some((e.rect[1], e.key?.strip_prefix("home-chat-")?.to_string()))).collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, id)| id).collect()
}

fn top(rt: &Runtime<App>, key: &str) -> f32 {
    rt.presented(key).unwrap_or_else(|| panic!("{key} is drawn")).0[1]
}

#[test]
fn questions_are_rows_in_the_order_they_wait_and_one_opens_at_a_time() {
    if !isolated("home::phone::questions_are_rows_in_the_order_they_wait_and_one_opens_at_a_time") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-rows");
    for screen in Screen::ALL {
        let mut rt = home_with(&dir, screen, decisions());
        let order: Vec<String> = crate::over::home::moves(&rt.state).iter().map(|m| if let crate::over::home::Move::Decision(d) = m { d.id() } else { String::new() }).collect();
        assert_eq!(asks(&rt), order[..3], "{}: the first three, in the order Home already uses", screen.name());
        assert!(cards_open(&rt).is_empty() && says(&rt, "Show 2 more"));
        tap(&mut rt, &format!("home-ask-{}", order[1]));
        assert_eq!(cards_open(&rt), [order[1].clone()], "{}: a tap opens the card in the row's place", screen.name());
        assert_eq!(asks(&rt), [order[0].clone(), order[2].clone()]);
        assert!(rt.find("compound-scroll").is_none(), "the question scrolls with the page, not inside it");
        tap(&mut rt, &format!("home-ask-{}", order[0]));
        assert_eq!(cards_open(&rt), [order[0].clone()], "{}: opening another closes the first", screen.name());
        tap(&mut rt, "home-close");
        assert!(cards_open(&rt).is_empty() && asks(&rt) == order[..3]);
    }
}

#[test]
fn a_question_opens_by_itself_only_when_it_is_the_only_one_on_arriving() {
    if !isolated("home::phone::a_question_opens_by_itself_only_when_it_is_the_only_one_on_arriving") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-only");
    let all = decisions();
    let mut rt = home_with(&dir, Screen::Phone, vec![all[0].clone()]);
    assert_eq!(cards_open(&rt), ["ask:ask-1"], "a single question is open on arriving");
    waiting(&mut rt, vec![all[0].clone(), all[2].clone()]);
    assert_eq!(cards_open(&rt), ["ask:ask-1"], "and stays open when a second one arrives");
    waiting(&mut rt, vec![all[2].clone()]);
    assert!(cards_open(&rt).is_empty() && asks(&rt) == ["ask:ask-2"], "answering it leaves the other as a row");
    waiting(&mut rt, Vec::new());
    waiting(&mut rt, vec![all[3].clone()]);
    assert!(cards_open(&rt).is_empty() && asks(&rt) == ["ask:ask-3"], "one that arrives while Home is open is a row");
    go(&mut rt, agenthail_ui::nav::Route::project("p1"));
    go(&mut rt, agenthail_ui::nav::Route::home());
    assert_eq!(cards_open(&rt), ["ask:ask-3"], "arriving again opens it");
}

fn heard(rt: &mut Runtime<App>, host: &str, sent: &[serde_json::Value]) {
    let decisions = serde_json::from_value(serde_json::Value::Array(sent.to_vec())).unwrap();
    let read = Read::Part(Part::of(host, host, "", Ok(Page { decisions, ..Default::default() })));
    merge(rt, read);
}

fn merge(rt: &mut Runtime<App>, read: Read) {
    rt.update(move |s, _| {
        s.ov.inbox.inbox = Some(Inbox::merged(s.ov.inbox.inbox.as_ref(), read, std::time::Instant::now()));
        s.ov.needs = s.ov.d.needs_with(s.ov.inbox.inbox.as_ref());
    });
    frames(rt);
}

#[test]
fn a_question_opens_by_itself_only_once_every_computer_has_answered() {
    if !isolated("home::phone::a_question_opens_by_itself_only_once_every_computer_has_answered") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-late");
    let all = decisions();
    for own in [&all[..0], &all[..1]] {
        let mut rt = home_with(&dir, Screen::Phone, Vec::new());
        rt.update(|s, _| s.ov.inbox.inbox = None);
        go(&mut rt, agenthail_ui::nav::Route::project("p1"));
        merge(&mut rt, Read::Paired(Some(vec!["h2".into()])));
        heard(&mut rt, "", own);
        go(&mut rt, agenthail_ui::nav::Route::home());
        assert!(cards_open(&rt).is_empty(), "nothing opens while h2 is still being read");
        heard(&mut rt, "h2", &all[2..3]);
        assert_eq!(cards_open(&rt).len(), usize::from(own.is_empty()), "{} here and one on h2: {:?}", own.len(), texts(&rt));
        assert_eq!(asks(&rt).len(), if own.is_empty() { 0 } else { 2 });
    }
}

fn waiting_on_h2(dir: &Dir, screen: Screen) -> Runtime<App> {
    let mut rt = state(dir, screen, false, State::Long);
    rt.update(|s, _| s.ov.inbox.inbox = None);
    go(&mut rt, agenthail_ui::nav::Route::project("p1"));
    merge(&mut rt, Read::Paired(Some(vec!["h2".into()])));
    heard(&mut rt, "", &[]);
    go(&mut rt, agenthail_ui::nav::Route::home());
    rt
}

fn drag_up(rt: &mut Runtime<App>, (x, from): (f32, f32), by: f32) {
    rt.touch(6, rune::TouchPhase::Started, x, from, 20.0);
    for i in 1..=10 {
        rt.touch(6, rune::TouchPhase::Moved, x, from - by * i as f32 / 10.0, 20.0 + 0.03 * i as f64);
        rt.frame(DT);
    }
    rt.touch(6, rune::TouchPhase::Ended, x, from - by, 20.8);
    frames(rt);
}

#[test]
fn a_late_lone_question_stays_a_row_once_home_was_touched_or_scrolled() {
    if !isolated("home::phone::a_late_lone_question_stays_a_row_once_home_was_touched_or_scrolled") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-late-touch");
    let late = &decisions()[2..3];
    let offset = |rt: &Runtime<App>| rt.scroll_offset_f64("home-page").unwrap().1;
    for screen in Screen::ALL {
        let heading = waiting_on_h2(&dir, screen).find("home-working").expect("the Working heading shows");
        let mut ways = vec![("left alone", None), ("touched", Some((heading, 0.0))), ("scrolled", Some((heading, 80.0)))];
        if matches!(screen, Screen::Cover) {
            ways.push(("scrolled beside the clock", Some(((screen.size().0 - CLOCK / 2.0, 160.0), 80.0))));
        }
        for (way, finger) in ways {
            let mut rt = waiting_on_h2(&dir, screen);
            if let Some((at, by)) = finger {
                drag_up(&mut rt, at, by);
                assert_eq!(offset(&rt) > 1.0, by > 0.0, "{} {way}: at {}", screen.name(), offset(&rt));
            }
            let before = offset(&rt);
            heard(&mut rt, "h2", late);
            assert_eq!((cards_open(&rt).len(), asks(&rt).len()), if finger.is_none() { (1, 0) } else { (0, 1) }, "{} {way}", screen.name());
            rt.update(|_, tx| tx.scroll_to_y("home-page", 0.0));
            frames(&mut rt);
            assert_eq!(cards_open(&rt).len(), usize::from(finger.is_none()), "{} {way}: nothing opens after that, from {before}", screen.name());
            go(&mut rt, agenthail_ui::nav::Route::project("p1"));
            go(&mut rt, agenthail_ui::nav::Route::home());
            assert_eq!(cards_open(&rt).len(), 1, "{} {way}: the next visit opens it", screen.name());
        }
    }
}

#[test]
fn a_working_title_is_cut_by_the_row_and_not_before() {
    if !isolated("home::phone::a_working_title_is_cut_by_the_row_and_not_before") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-titles");
    for screen in Screen::ALL {
        let rt = state(&dir, screen, false, State::Crowded);
        assert!(says(&rt, "Keep the sidebar width when the window is resized below its minimum 1"), "{}: {:?}", screen.name(), texts(&rt));
    }
}

#[test]
fn an_open_question_keeps_the_space_between_groups_below_it() {
    if !isolated("home::phone::an_open_question_keeps_the_space_between_groups_below_it") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-gap");
    for screen in Screen::ALL {
        let mut rt = state(&dir, screen, false, State::Busy);
        let next = asks(&rt)[1].clone();
        open_first(&mut rt);
        let card = rt.presented(&format!("ask-card-{}", cards_open(&rt)[0])).unwrap().0;
        assert!(top(&rt, &format!("home-ask-{next}")) - (card[1] + card[3]) >= 16.0, "{}", screen.name());
    }
}

fn slide(rt: &mut Runtime<App>, end: rune::TouchPhase, mut during: impl FnMut(&Runtime<App>)) {
    let y = 400.0;
    rt.touch(5, rune::TouchPhase::Started, 4.0, y, 10.0);
    for i in 1..=20 {
        rt.touch(5, rune::TouchPhase::Moved, 4.0 + 12.0 * i as f32, y, 10.0 + 0.02 * i as f64);
        rt.frame(DT);
        during(rt);
    }
    rt.touch(5, end, 244.0, y, 10.42);
    landed(rt);
}

#[test]
fn a_swipe_lands_by_itself_whether_or_not_the_page_is_still_moving() {
    if !isolated("home::phone::a_swipe_lands_by_itself_whether_or_not_the_page_is_still_moving") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-lands");
    let (home, project) = (agenthail_ui::nav::Route::home(), agenthail_ui::nav::Route::project("p1"));
    let wide = Screen::Phone.size().0;
    // Held where it ends, the page has no way left to go, and nothing moves once the finger lifts.
    for (path, still, at) in [(vec![4.0, 244.0], false, &home), (vec![0.0, wide, wide, wide], true, &home), (vec![4.0, 124.0, 4.0, 4.0, 4.0], true, &project)] {
        // With nobody working there's no dot blinking, whose frames would do as well.
        let mut rt = placed(opened(&dir, Screen::Phone.size(), false, Scene { sessions: Vec::new(), decisions: Some(Vec::new()), ..day() }), Screen::Phone);
        go(&mut rt, project.clone());
        let mut clock = 10.0;
        rt.touch(5, rune::TouchPhase::Started, path[0], 400.0, clock);
        for to in path.windows(2) {
            for i in 1..=20 {
                clock += 0.02;
                rt.touch(5, rune::TouchPhase::Moved, to[0] + (to[1] - to[0]) * i as f32 / 20.0, 400.0, clock);
                rt.frame(DT);
            }
        }
        assert!(crate::shell::swipe::sliding(&rt.state), "{path:?}");
        rt.touch(5, rune::TouchPhase::Ended, path[path.len() - 1], 400.0, clock + 0.02);
        rt.frame(DT);
        assert_eq!(rt.animating(), !still, "{path:?}");
        left_alone(&mut rt, &agenthail_ui::wake::MAIN, &format!("{path:?}"), |rt| !crate::shell::swipe::sliding(&rt.state));
        assert_eq!(rt.state.route(), Some(at), "{path:?}");
    }
}

#[test]
fn an_open_question_is_still_open_after_the_back_button_or_a_swipe_back() {
    if !isolated("home::phone::an_open_question_is_still_open_after_the_back_button_or_a_swipe_back") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-back");
    for swiped in [false, true] {
        let all = decisions();
        let mut rt = home_with(&dir, Screen::Phone, vec![all[0].clone()]);
        tap(&mut rt, "home-close");
        go(&mut rt, agenthail_ui::nav::Route::project("p1"));
        if swiped {
            slide(&mut rt, rune::TouchPhase::Ended, |_| {});
        } else {
            tap(&mut rt, "page-back");
        }
        assert_eq!(rt.state.route(), Some(&agenthail_ui::nav::Route::home()));
        assert!(cards_open(&rt).is_empty() && asks(&rt) == ["ask:ask-1"], "swiped {swiped}: the question you closed stays closed");
        tap(&mut rt, "home-ask-ask:ask-1");
        go(&mut rt, agenthail_ui::nav::Route::project("p1"));
        if swiped {
            slide(&mut rt, rune::TouchPhase::Ended, |_| {});
        } else {
            tap(&mut rt, "page-back");
        }
        assert_eq!(cards_open(&rt), ["ask:ask-1"], "swiped {swiped}: the one you opened stays open");
    }
}

#[test]
fn looking_under_the_page_or_cancelling_a_swipe_changes_nothing_on_home() {
    if !isolated("home::phone::looking_under_the_page_or_cancelling_a_swipe_changes_nothing_on_home") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-peek");
    let all = decisions();
    let mut rt = home_with(&dir, Screen::Phone, all.clone());
    let second = format!("home-ask-{}", asks(&rt)[1]);
    tap(&mut rt, &second);
    let open = cards_open(&rt);
    go(&mut rt, agenthail_ui::nav::Route::project("p1"));
    let before = rt.state.ov.home.clone();
    let mut looked = 0;
    slide(&mut rt, rune::TouchPhase::Cancelled, |rt| {
        assert_eq!(rt.state.ov.home, before, "showing Home underneath decides nothing");
        looked += usize::from(rt.presented(&format!("ask-card-{}", open[0])).is_some());
    });
    assert!(looked > 0, "Home shows underneath with the same question open");
    assert_eq!((rt.state.route(), &rt.state.ov.home), (Some(&agenthail_ui::nav::Route::project("p1")), &before), "a cancelled swipe stays on the project and leaves Home as it was");
}

#[test]
fn working_lists_the_newest_turns_first_and_a_row_keeps_its_height() {
    if !isolated("home::phone::working_lists_the_newest_turns_first_and_a_row_keeps_its_height") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-working");
    for screen in Screen::ALL {
        let mut rt = state(&dir, screen, false, State::Crowded);
        let shown = chats(&rt);
        assert_eq!(shown, ["s0", "s1", "s2"], "{}", screen.name());
        assert!(says(&rt, "All 14 working chats"), "{}", screen.name());
        let key = "home-chat-s2";
        rt.update(|_, tx| tx.scroll_into_view(key.to_string()));
        frames(&mut rt);
        let tall = |rt: &Runtime<App>| rt.presented(key).unwrap().0[3];
        let before = tall(&rt);
        assert!(before >= form::TARGET);
        for doing in ["Tests", &"Reading every file in the project before starting on the change ".repeat(4), ""] {
            let doing = doing.to_string();
            rt.update(move |s, _| {
                let mut all = s.ov.d.sessions.to_vec();
                all.iter_mut().find(|x| x.id == "s2").unwrap().display.detail = doing;
                s.ov.d.sessions = all.into();
            });
            frames(&mut rt);
            assert_eq!(tall(&rt), before, "{}: what it is doing never changes the row's height", screen.name());
        }
        rt.update(|s, _| {
            let mut all = s.ov.d.sessions.to_vec();
            all.iter_mut().find(|x| x.id == "s1").unwrap().last_active = "2026-11-27T10:00:00Z".into();
            let x = all.iter_mut().find(|x| x.id == "s0").unwrap();
            x.activity = None;
            s.ov.d.sessions = all.into();
        });
        frames(&mut rt);
        assert_eq!(chats(&rt), ["s1", "s2", "s3"], "{}: a chat with no known turn goes last, and activity alone moves nothing", screen.name());
    }
}

#[test]
fn a_project_keeps_its_row_through_a_turn_and_when_the_sidebar_shows() {
    if !isolated("home::phone::a_project_keeps_its_row_through_a_turn_and_when_the_sidebar_shows") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-projects");
    let row = "home-project-p4";
    let place = |rt: &Runtime<App>| top(rt, row) - top(rt, "home-page");
    for (from, to) in FOLDS {
        for arrives in [Arrives::Together, Arrives::SizeFirst, Arrives::SizeLast] {
            for which in [State::Long, State::Crowded] {
                let long = matches!(which, State::Long);
                let mut rt = state(&dir, from, false, which);
                rt.update(|_, tx| tx.scroll_key_to(row.to_string(), 200.0));
                frames(&mut rt);
                let before = place(&rt);
                reshape_as(&mut rt, to, arrives);
                let after = place(&rt);
                assert_eq!(says(&rt, "What happened"), matches!(to, Screen::Sideways), "the heading follows the sidebar");
                rt.update(|_, tx| tx.scroll_to_bottom("home-page".to_string()));
                frames(&mut rt);
                let highest = place(&rt);
                assert!(!long || highest < before - 60.0, "{}: the long page has room to scroll past the row", to.name());
                assert!((after - before.max(highest)).abs() < 60.0, "{} to {} {arrives:?} long {long}: from {before} to {after}, and the end of the page puts it at {highest}", from.name(), to.name());
            }
        }
    }
    let mut rt = state(&dir, Screen::Sideways, false, State::Long);
    rt.update(|_, tx| tx.scroll_key_to(row.to_string(), 200.0));
    frames(&mut rt);
    let before = top(&rt, row);
    for shown in [false, true] {
        rt.update(|s, _| s.ov.sidebar.toggle());
        frames(&mut rt);
        assert_eq!(says(&rt, "What happened"), shown);
        assert!((top(&rt, row) - before).abs() < 60.0, "sidebar shown {shown}: from {before} to {}", top(&rt, row));
    }
}

#[test]
fn a_project_without_news_shows_its_name_and_age_only() {
    if !isolated("home::phone::a_project_without_news_shows_its_name_and_age_only") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-news");
    let words = |rt: &Runtime<App>, id: &str| -> Vec<String> { rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(&format!("home-project-{id}/"))).filter_map(|e| e.text).filter(|t| t.chars().count() > 1).collect() };
    let rt = state(&dir, Screen::Upright, false, State::Nothing);
    assert_eq!(words(&rt, "p5"), ["dotfiles", "6d"]);
    assert_eq!(words(&rt, "p3"), ["merchantry", "Store lead said \u{201c}The live keys are in place\u{201d}", "1h"]);
    let rt = state(&dir, Screen::Sideways, false, State::Nothing);
    assert!(words(&rt, "p5").is_empty(), "What happened leaves out a project where nothing did");
}

#[test]
fn everything_you_can_tap_on_home_is_big_enough_and_no_words_leave_the_screen_or_sit_under_the_clock() {
    if !isolated("home::phone::everything_you_can_tap_on_home_is_big_enough_and_no_words_leave_the_screen_or_sit_under_the_clock") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-fits");
    for screen in Screen::ALL {
        for (which, tag) in STATES {
            for large in [false, true] {
                if large {
                    crate::look::hold_text_scale(Some(1.6));
                }
                let rt = state(&dir, screen, false, which);
                let (wide, _) = screen.size();
                for e in rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("/home-rows/")) {
                    let [x, y, w, h] = e.rect;
                    let key = e.key.clone().unwrap_or_default();
                    let at = format!("{} {tag} large {large}: {key} {:?} {:?}", screen.name(), e.text, e.rect);
                    if ["home-ask-", "home-chat-", "home-project-", "home-quiet", "home-more-moves", "home-all-working", "home-close"].iter().any(|k| key.starts_with(k)) {
                        assert!(h >= form::TARGET, "{at}");
                    }
                    assert!(x >= 0.0 && x + w <= wide + 0.5, "{at}");
                    if matches!(screen, Screen::Cover) && e.text.is_some() {
                        assert!(y >= 174.0 || x + w <= wide - CLOCK + 0.5, "{at}");
                    }
                }
                crate::look::hold_text_scale(Some(1.0));
                crate::look::release_text_scale();
            }
        }
    }
}

#[test]
fn a_failed_read_names_the_computer_once() {
    if !isolated("home::phone::a_failed_read_names_the_computer_once") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-failed");
    let rt = state(&dir, Screen::Cover, false, State::Failed);
    let said: Vec<String> = texts(&rt).into_iter().filter(|t| t.starts_with("Couldn't read")).collect();
    assert_eq!(said, ["Couldn't read what needs you on Studio."]);
}

#[test]
fn a_question_opens_while_the_computer_is_away_and_an_answer_that_fails_says_so() {
    if !isolated("home::phone::a_question_opens_while_the_computer_is_away_and_an_answer_that_fails_says_so") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-away");
    let rt = unreachable_answer(&dir, Screen::Phone, false);
    assert_eq!(cards_open(&rt).len(), 1, "the card stays open");
    assert!(says(&rt, "Working when last seen"));
    let said = texts(&rt);
    assert!(said.iter().any(|t| t.starts_with("Not sent: ")), "{said:?}");
    assert!(!said.iter().any(|t| t.contains("didn't answer") || t.contains("paired computers")), "the connection bar already says it is away: {said:?}");
}

#[test]
fn a_computer_that_misses_one_read_is_named_and_its_questions_stay() {
    if !isolated("home::phone::a_computer_that_misses_one_read_is_named_and_its_questions_stay") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-missed");
    let mut rt = state(&dir, Screen::Cover, false, State::Busy);
    let before = asks(&rt);
    rt.update(|s, _| {
        let sent = std::mem::take(&mut s.ov.inbox.inbox.as_mut().unwrap().decisions);
        let now = std::time::Instant::now();
        let heard = Inbox::merged(None, Read::Part(Part::of("", "", "", Ok(Page { decisions: sent, ..Default::default() }))), now);
        s.ov.inbox.inbox = Some(Inbox::merged(Some(&heard), Read::Part(Part::of("", "", "", Err(Unread::Failed))), now));
    });
    frames(&mut rt);
    assert_eq!(asks(&rt), before);
    assert!(says(&rt, "Studio didn't answer this time, so what it last sent is shown."), "{:?}", texts(&rt));
}

#[test]
fn the_field_you_type_in_is_above_the_keyboard() {
    if !isolated("home::phone::the_field_you_type_in_is_above_the_keyboard") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-keyboard");
    for screen in Screen::ALL {
        for large in [false, true] {
            if large {
                crate::look::hold_text_scale(Some(1.6));
            }
            let mut rt = state(&dir, screen, false, State::Busy);
            open_first(&mut rt);
            let (field, keyboard) = typing(&mut rt, screen);
            let [_, y, _, h] = rt.presented(&field).unwrap().0;
            let [_, page, ..] = rt.presented("home-page").unwrap().0;
            assert!(y >= page && y + h <= screen.size().1 - keyboard, "{} large {large}: the field is at {y} and {h} tall, above a keyboard of {keyboard}", screen.name());
            crate::look::hold_text_scale(Some(1.0));
            crate::look::release_text_scale();
        }
    }
}

fn first_row(rt: &Runtime<App>) -> String {
    let from = top(rt, "home-page");
    let mut rows: Vec<(f32, String)> = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("/home-page/")).filter_map(|e| Some((e.rect[1], e.key.filter(|k| ["home-ask-", "home-chat-", "home-project-"].iter().any(|p| k.starts_with(p)))?))).filter(|(y, _)| *y >= from).collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, key)| key).next().expect("a row is in view")
}

fn scroll_by_hand(rt: &mut Runtime<App>, to: &str) {
    let mut at = 30.0;
    for _ in 0..12 {
        let far = rt.presented(to).map_or(250.0, |(r, _)| r[1] - top(rt, "home-page") - 40.0);
        if far < 20.0 {
            break;
        }
        let by = far.min(250.0);
        rt.touch(9, rune::TouchPhase::Started, 200.0, 500.0, at);
        for i in 1..=10 {
            rt.touch(9, rune::TouchPhase::Moved, 200.0, 500.0 - by * i as f32 / 10.0, at + 0.03 * i as f64);
            rt.frame(DT);
        }
        rt.touch(9, rune::TouchPhase::Moved, 200.0, 500.0 - by, at + 0.8);
        rt.touch(9, rune::TouchPhase::Ended, 200.0, 500.0 - by, at + 0.81);
        frames(rt);
        at += 2.0;
    }
    assert!(rt.scroll_offset_f64("home-page").unwrap().1 > 100.0, "the finger scrolled the page");
}

#[test]
fn home_comes_back_to_the_same_row_after_unfolding_to_a_shape_that_reaches_its_end() {
    if !isolated("home::phone::home_comes_back_to_the_same_row_after_unfolding_to_a_shape_that_reaches_its_end") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-refold");
    let mut lost = Vec::new();
    for through in [Screen::Sideways, Screen::Upright] {
        for arrives in [Arrives::Together, Arrives::SizeFirst, Arrives::SizeLast] {
            for which in [State::Busy, State::Crowded, State::Long] {
                let name = format!("through {} {arrives:?} {}", through.name(), STATES.iter().find(|(s, _)| std::mem::discriminant(s) == std::mem::discriminant(&which)).map_or("long", |(_, tag)| tag));
                let mut rt = state(&dir, Screen::Cover, false, which);
                scroll_by_hand(&mut rt, "home-project-p3");
                let (row, before) = (first_row(&rt), rt.scroll_offset_f64("home-page").unwrap().1);
                for fold in 1..=2 {
                    reshape_as(&mut rt, through, arrives);
                    let open = rt.scroll_offset_f64("home-page").unwrap().1;
                    reshape_as(&mut rt, Screen::Cover, arrives);
                    let (now, after) = (first_row(&rt), rt.scroll_offset_f64("home-page").unwrap().1);
                    if now != row {
                        lost.push(format!("{name}, fold {fold}: {row} at {before}, unfolded {open}, back {now} at {after}"));
                    }
                }
            }
        }
    }
    assert!(lost.is_empty(), "{}", lost.join("\n"));
}

fn three_in_one(id: &str, session: &str) -> serde_json::Value {
    let mut d = ask(id, session, "p1", "Which account should the app use?", ["The live account", "The test account"]);
    let first = d["requests"][0].clone();
    let more = (2..=3).map(|n| {
        let mut r = first.clone();
        r["id"] = json!(format!("{id}-{n}"));
        r["questions"][0]["question"] = json!(format!("Question {n}: ship the price change today, or wait for the Monday batch with the rest?"));
        r
    });
    let all: Vec<_> = std::iter::once(first.clone()).chain(more).collect();
    d["requests"] = json!(all);
    d
}

#[test]
fn the_next_question_after_sending_starts_at_the_top_of_the_page() {
    if !isolated("home::phone::the_next_question_after_sending_starts_at_the_top_of_the_page") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-next");
    for screen in Screen::ALL {
        for large in [false, true] {
            for second in [false, true] {
                at_largest(large, || {
                    let all = decisions();
                    let three = three_in_one("ask-9", "a");
                    let sent = if second { vec![all[0].clone(), three.clone()] } else { vec![three.clone(), all[0].clone()] };
                    let mut rt = home_with(&dir, screen, sent);
                    tap(&mut rt, "home-ask-ask:ask-9");
                    rt.update(|_, tx| tx.scroll_into_view("pick-submit"));
                    frames(&mut rt);
                    let hidden = top(&rt, "home-open") < view(&rt, screen, 0.0).0;
                    let was = top(&rt, "home-open");
                    let mut left = three.clone();
                    left["requests"].as_array_mut().unwrap().remove(0);
                    waiting(&mut rt, if second { vec![all[0].clone(), left] } else { vec![left, all[0].clone()] });
                    let name = format!("{} large {large} second {second} hidden {hidden}", screen.name());
                    assert!(texts(&rt).iter().any(|t| t.starts_with("Question 2")), "{name}: {:?}", texts(&rt));
                    let [x, y, w, _] = rt.presented("home-open").unwrap().0;
                    let (from, to) = view(&rt, screen, 0.0);
                    let clear = if matches!(screen, Screen::Cover) && x + w > screen.size().0 - CLOCK { 174.0 } else { from };
                    assert!(y >= clear - 0.5 && y < to - 100.0, "{name}: the question starts at {y}, in {clear} to {to}");
                    assert!(hidden || was < clear || (y - was).abs() < 0.5, "{name}: a card whose top shows stays put: {was} to {y}");
                });
            }
        }
    }
}

#[test]
fn an_answer_that_was_not_sent_says_so_above_the_keyboard() {
    if !isolated("home::phone::an_answer_that_was_not_sent_says_so_above_the_keyboard") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-unsent");
    for screen in Screen::ALL {
        for large in [false, true] {
            at_largest(large, || {
                let (mut rt, keyboard) = not_sent(&dir, screen, false);
                let name = format!("{} large {large}", screen.name());
                let line = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.starts_with("Not sent"))).unwrap_or_else(|| panic!("{name}: {:?}", texts(&rt)));
                let (from, to) = view(&rt, screen, keyboard);
                assert!(line.rect[1] >= from && line.rect[1] + line.rect[3] <= to, "{name}: the line is at {:?}, in {from} to {to}", line.rect);
                let at = focus(&mut rt).unwrap_or_default();
                assert!(!at.contains("|note"), "{name}: the caret went to the note: {at}");
                assert_eq!(at.is_empty(), large && matches!(screen, Screen::Cover), "{name}: the keyboard goes away only when the line and the field can't both show: {at}");
            });
        }
    }
}

#[test]
fn what_wasnt_sent_stays_above_the_keyboard_when_more_is_said_over_it() {
    if !isolated("home::phone::what_wasnt_sent_stays_above_the_keyboard_when_more_is_said_over_it") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-said-over");
    let went = std::cell::Cell::new(0);
    let line = |rt: &Runtime<App>| rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.starts_with("Not sent"))).unwrap().rect;
    for screen in Screen::ALL {
        for large in [false, true] {
            for by_hand in [false, true] {
                at_largest(large, || {
                    let (client, go) = reads_late();
                    let (mut rt, keyboard) = not_sent_to(&dir, screen, false, client);
                    let name = format!("{} large {large} by hand {by_hand}", screen.name());
                    let over = |rt: &Runtime<App>| texts(rt).iter().any(|t| t.starts_with("Studio didn't answer"));
                    assert!(!over(&rt), "{name}");
                    let shows = |rt: &Runtime<App>| {
                        let ([_, y, _, h], (from, to)) = (line(rt), view(rt, screen, keyboard));
                        y >= from && y + h <= to
                    };
                    assert!(shows(&rt), "{name}: {:?}", line(&rt));
                    let offset = |rt: &Runtime<App>| rt.scroll_offset_f64("home-page").map_or(0.0, |o| o.1);
                    if by_hand {
                        // Back up to the question, which leaves the line behind the keyboard where the page had moved for it.
                        let from = view(&rt, screen, keyboard).0 + 20.0;
                        rt.touch(9, rune::TouchPhase::Started, 200.0, from, 30.0);
                        for i in 1..=10 {
                            rt.touch(9, rune::TouchPhase::Moved, 200.0, from + 20.0 * i as f32, 30.0 + 0.03 * i as f64);
                            rt.frame(DT);
                        }
                        rt.touch(9, rune::TouchPhase::Moved, 200.0, from + 200.0, 30.8);
                        rt.touch(9, rune::TouchPhase::Ended, 200.0, from + 200.0, 30.81);
                        frames(&mut rt);
                        if shows(&rt) {
                            return;
                        }
                        went.set(went.get() + 1);
                    }
                    let at = offset(&rt);
                    // What the lists couldn't be read of comes well after the answer was refused.
                    go.store(true, std::sync::atomic::Ordering::SeqCst);
                    for _ in 0..400 {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                        rt.frame(DT);
                        if over(&rt) {
                            break;
                        }
                    }
                    frames(&mut rt);
                    assert!(over(&rt), "{name}: {:?}", texts(&rt));
                    if by_hand {
                        assert!(!shows(&rt), "{name}: someone who scrolled away isn't taken back, from {at} to {}", offset(&rt));
                    } else {
                        assert!(shows(&rt), "{name}: the line is at {:?}, in {:?}", line(&rt), view(&rt, screen, keyboard));
                    }
                });
            }
        }
    }
    assert!(went.get() > 0, "on some screen the page had moved for the line");
}

fn turn(rt: &mut Runtime<App>, sideways: bool, arrives: Arrives) {
    let (w, h) = Screen::Phone.size();
    let size = if sideways { (h, w) } else { (w, h) };
    let shape = |rt: &mut Runtime<App>| if sideways { rt.set_safe_area([0.0, 59.0, 21.0, 59.0]) } else { Screen::Phone.shape(rt) };
    if arrives == Arrives::SizeLast {
        shape(rt);
        rt.frame(DT);
        rt.set_viewport(size, 1.0);
    } else {
        rt.set_viewport(size, 1.0);
        if arrives == Arrives::SizeFirst {
            rt.frame(DT);
        }
        shape(rt);
    }
    frames(rt);
}

#[test]
fn a_phone_turned_sideways_and_back_comes_back_to_where_you_last_scrolled() {
    if !isolated("home::phone::a_phone_turned_sideways_and_back_comes_back_to_where_you_last_scrolled") {
        return;
    }
    on_a_phone();
    let dir = Dir::new("phone-home-turns");
    for arrives in [Arrives::Together, Arrives::SizeFirst, Arrives::SizeLast] {
        for which in [State::Crowded, State::Long] {
            let long = matches!(which, State::Long);
            let mut rt = state(&dir, Screen::Phone, false, which);
            for to in ["home-chat-s1", "home-project-p1", "home-project-p3"] {
                scroll_by_hand(&mut rt, to);
                let row = first_row(&rt);
                turn(&mut rt, true, arrives);
                turn(&mut rt, false, arrives);
                assert_eq!(first_row(&rt), row, "{arrives:?} long {long}: scrolled to {to}");
            }
        }
    }
}
