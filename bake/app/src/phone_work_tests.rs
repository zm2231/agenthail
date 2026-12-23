use agenthail_ui::nav::ProjectView;
use feed::derive::{Rows, WorkKey};

use super::*;

const LEDGER: &str = "shared:p1";
const REVIEW: &str = "p1-W20";

fn when(minutes_ago: u32) -> String {
    let at = 10 * 60 - minutes_ago.min(599);
    format!("2026-11-27T{:02}:{:02}:00Z", at / 60, at % 60)
}

fn entry(minutes_ago: u32, actor: &str, kind: &str, state: Option<&str>, text: &str) -> serde_json::Value {
    let mut e = json!({"at": when(minutes_ago), "actor": actor, "kind": kind, "text": text});
    if let Some(state) = state {
        e["state"] = json!(state);
    }
    e
}

fn history(last: &[serde_json::Value]) -> serde_json::Value {
    let mut all = vec![
        entry(540, "x", "created", Some("open"), "filed"),
        entry(520, "x", "edit", None, "priority P1; acceptance"),
        entry(480, "a", "state", Some("in_progress"), "started"),
        entry(400, "a", "log", None, "The answer sheet only reads the first question of a request, so a lone one from another computer never matched. Reading them by their own id fixes both."),
        entry(260, "b", "comment", None, "The password field also needs to stay out of the app switcher's picture."),
        entry(120, "a", "log", None, "Opened PR #1481 at 4be19c07d2 with the answer sheet and the password field."),
    ];
    all.extend_from_slice(last);
    json!(all)
}

fn proof() -> serde_json::Value {
    json!([
        {"id": "s1", "title": "A lone question from another computer opens and can be answered", "expected": "The question opens with its choices and the answer reaches the chat", "observed": "Answered from the folded cover; the chat moved on within a second", "outcome": "pass", "revision": "4be19c07d2"},
        {"id": "s2", "title": "A password never shows in the app switcher", "expected": "The switcher shows a blank page", "observed": "Blank on the cover and unfolded", "outcome": "pass", "revision": "4be19c07d2"},
        {"id": "s3", "title": "A half-typed answer is still there after folding the phone", "expected": "The words stay in the field", "observed": "The field was empty after unfolding", "outcome": "fail", "revision": "4be19c07d2"},
        {"id": "s4", "title": "The largest text size keeps every choice on screen", "expected": "No choice is cut off", "outcome": ""}
    ])
}

const TITLE: &str = "Answer a lone question from the phone, including one that asks for a password";

fn item(state: &str, phase: &str, assignee: Option<&str>, last: &[serde_json::Value]) -> serde_json::Value {
    json!({
        "id": REVIEW, "text": TITLE, "type": "bug", "priority": "P1", "state": state, "phase": phase, "assignee": assignee,
        "description": "When an agent asks one question from another computer, the phone shows the notification but the page behind it is empty. Open the question itself, with its choices, and let it be answered there.\n\nA question that asks for a password must hide what is typed and leave nothing behind once it is sent.",
        "acceptance": "Tapping the notification opens the question. Answering it moves the chat on. A password is never shown, kept or pictured.",
        "proof": proof(),
        "timeline": history(last)
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Item {
    Review,
    ReviewBare,
    LeadFirst,
    SentBack,
    Building,
    Queued,
    Done,
    Closed,
    Parked,
}

const HOLDER: Option<&str> = Some("a");

fn shown(which: Item) -> serde_json::Value {
    let submitted = entry(35, "a", "state", Some("in_review"), "Submitted for review");
    match which {
        Item::Review | Item::LeadFirst => {
            let mut w = item("in_review", "check", HOLDER, &[submitted, entry(12, "b", "comment", None, "The field also empties when a call comes in, not only when the phone folds.")]);
            w["brief"] = json!({"changed": "A question from another computer opens on the phone with its choices, and you can answer it there.", "see": "Ask a question from the desktop, then tap the notification on the phone.", "checked": "Answered three questions on the installed app, folded and unfolded, one of them a password."});
            w
        }
        Item::ReviewBare => json!({"id": REVIEW, "text": TITLE, "type": "bug", "priority": "P1", "state": "in_review", "phase": "check", "assignee": "a", "timeline": [submitted]}),
        Item::SentBack => item("in_progress", "build", HOLDER, &[submitted, entry(9, "agenthail", "state", Some("in_progress"), "The half-typed answer still disappears when the phone folds; try a call too; reviewed by x")]),
        Item::Building => item("in_progress", "build", HOLDER, &[]),
        Item::Queued => json!({"id": REVIEW, "text": TITLE, "type": "bug", "priority": "P2", "state": "open", "timeline": [entry(300, "x", "created", Some("open"), "filed")]}),
        Item::Done => item("done", "ship", HOLDER, &[submitted, entry(5, "agenthail", "state", Some("done"), "Approved")]),
        Item::Closed => item("closed", "build", HOLDER, &[entry(5, "x", "state", Some("closed"), "Covered by the new answer sheet")]),
        Item::Parked => item("parked", "build", None, &[entry(5, "x", "state", Some("parked"), "parked (later): waits for the new answer sheet")]),
    }
}

fn is_review(which: Item) -> bool {
    matches!(which, Item::Review | Item::ReviewBare)
}

fn worker() -> Session {
    session("a", 2, json!({
        "name": "phone-answers", "status": "busy", "display": {"kind": "working", "label": "Working"},
        "project": {"id": "p1", "name": "Agenthail Phone"},
        "prs": [{"number": 1481, "title": "Answer a lone question from the phone", "url": "https://github.com/example/app/pull/1481", "state": "open", "checks": "failing", "item": REVIEW, "itemLedger": LEDGER}],
        "heldWork": [
            {"itemId": REVIEW, "text": TITLE, "state": "in_progress", "projectKey": LEDGER},
            {"itemId": "p1-W10", "text": "Keep the sidebar width", "state": "in_progress", "projectKey": LEDGER},
            {"itemId": "p1-W12", "text": "Retry a failed read", "state": "in_progress", "projectKey": LEDGER}
        ]
    }))
}

fn queue(n: usize) -> Vec<serde_json::Value> {
    let texts = [
        "Say which computer a chat runs on when two have the same name",
        "The unread dot stays after the chat is opened from a notification",
        "Let a photo be pinched larger in the chat, and saved to the phone from there without opening the share sheet first",
        "Search finds a project by its folder name",
        "Swiping back from a file lands on the top of the chat instead of the message it came from",
        "Show when a computer was last reachable",
    ];
    (0..n).map(|i| json!({"id": format!("p1-W{}", 100 + i), "text": texts[i % texts.len()], "type": if i % 3 == 0 { "bug" } else { "task" }, "priority": format!("P{}", 1 + i % 3), "state": "open", "timeline": [entry(60 + i as u32 * 11, "x", "created", Some("open"), "filed")]})).collect()
}

fn listed(which: Item, waiting: usize) -> Vec<serde_json::Value> {
    let serde_json::Value::Array(rest) = items(Data::LeadIdle) else { unreachable!() };
    rest.into_iter().filter(|w| w["state"] != "open").chain([shown(which)]).chain(queue(waiting)).collect()
}

fn inbox(which: Item) -> feed::decisions::Inbox {
    let decisions = if is_review(which) {
        vec![serde_json::from_value(json!({"key": format!("review:{LEDGER}:{REVIEW}"), "group": "review", "workItem": REVIEW, "workTitle": TITLE, "ledgerKey": LEDGER, "sessionId": "a", "projectId": "p1", "since": when(35), "submit": 1})).unwrap()]
    } else {
        Vec::new()
    };
    let lead_handling = if which == Item::LeadFirst { serde_json::from_value(json!([{"workItem": REVIEW, "ledgerKey": LEDGER, "heldBy": "x"}])).unwrap() } else { Vec::new() };
    feed::decisions::Inbox { decisions, lead_handling, read: vec![String::new()], decided: vec![String::new()], ..Default::default() }
}

fn started(dir: &Dir, size: (f32, f32), shape: impl FnOnce(&mut Runtime<App>), dark: bool, which: Item, work: Option<Vec<serde_json::Value>>) -> Runtime<App> {
    let mut raw = recorded(1, vec![session("x", 0, json!({"name": "Product lead", "project": {"id": "p1", "name": "Agenthail Phone"}})), worker(), session("b", 9, json!({"name": "phone-swipe-back", "project": {"id": "p1", "name": "Agenthail Phone"}}))]);
    raw.projects[0].display_name = "Agenthail Phone".into();
    raw.projects[0].ledger_key = LEDGER.into();
    raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "x", "sessionId": "x", "surface": "claude"}])).unwrap();
    if let Some(work) = work {
        raw.ledgers.insert("p1".into(), serde_json::from_value(json!(work)).unwrap());
    }
    let mut app = crate::empty(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    app.now = app.ov.d.now;
    app.fixtures = Some(Fixtures { dir: dir.path(), streams: HashMap::new(), speed: 1.0 });
    app.status = "fixtures".into();
    app.ov.inbox.inbox = Some(inbox(which));
    let mut rt = runtime(app, size);
    rt.set_system_dark(dark);
    shape(&mut rt);
    if form::follows_width() {
        rt.update(|s, _| crate::shell::narrow::launched(s));
    }
    rt.update(|s, _| crate::over::nav::go(s, Route::project("p1")));
    frames(&mut rt);
    rt
}

fn item_open(dir: &Dir, screen: Screen, dark: bool, which: Item) -> Runtime<App> {
    item_at(dir, screen.size(), |rt| screen.shape(rt), dark, which)
}

fn item_at(dir: &Dir, size: (f32, f32), shape: impl FnOnce(&mut Runtime<App>), dark: bool, which: Item) -> Runtime<App> {
    let mut rt = started(dir, size, shape, dark, which, Some(listed(which, 8)));
    rt.update(|s, _| crate::over::nav::go(s, Route::Work { key: WorkKey::new(LEDGER, REVIEW) }));
    frames(&mut rt);
    rt
}

fn page_open(dir: &Dir, size: (f32, f32), shape: impl FnOnce(&mut Runtime<App>), dark: bool, work: Option<Vec<serde_json::Value>>, lane: Option<usize>) -> Runtime<App> {
    let mut rt = started(dir, size, shape, dark, Item::Review, work);
    rt.update(move |s, _| crate::over::lanes::open(s, "p1", lane));
    frames(&mut rt);
    assert!(matches!(rt.state.route(), Some(Route::Project { view: ProjectView::Work, .. })));
    rt
}

fn rows(rt: &mut Runtime<App>, rows: Rows) {
    for _ in 0..10 {
        rt.update(move |s, _| {
            s.ov.d.rows.insert("p1".into(), rows);
        });
        rt.frame(DT);
    }
}

fn not_found() -> feed::catalog::Client {
    answering("404 Not Found", r#"{"error":{"code":"not_found","message":"p1-W404 is not a work item or an ask in this project."}}"#)
}

fn answering(status: &'static str, body: &'static str) -> feed::catalog::Client {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.read(&mut [0; 4096]);
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    feed::catalog::Client::new(&base, "t")
}

fn unread_item(dir: &Dir, screen: Screen, dark: bool, found: bool) -> (Runtime<App>, Option<std::net::TcpListener>) {
    let mut rt = started(dir, screen.size(), |rt| screen.shape(rt), dark, Item::Building, Some(listed(Item::Building, 8)));
    let silent = found.then(|| std::net::TcpListener::bind("127.0.0.1:0").unwrap());
    let client = match &silent {
        Some(l) => feed::catalog::Client::new(&format!("http://{}", l.local_addr().unwrap()), "t"),
        None => not_found(),
    };
    rt.update(move |s, _| s.hosts.connected(client));
    rt.update(|s, _| crate::over::nav::go(s, Route::Work { key: WorkKey::new(LEDGER, "p1-W404") }));
    for _ in 0..60 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
    }
    (rt, silent)
}

fn list_of(rt: &Runtime<App>) -> String {
    match crate::shell::beside::page(&rt.state) {
        Some(crate::shell::beside::Under::List(list)) => list,
        other => panic!("a page that scrolls: {other:?}"),
    }
}

fn whole_page(shots: &mut Shots, rt: &mut Runtime<App>, size: (f32, f32), name: &str) {
    let list = list_of(rt);
    let step = rt.presented(&list).map_or(size.1, |v| v.0[3]) - 60.0;
    let mut last = -1.0;
    for part in 1..=8 {
        let y = step * (part - 1) as f32;
        let to = list.clone();
        rt.update(move |_, tx| tx.scroll_to_y(to, y));
        frames(rt);
        let at = rt.scroll_offset_f64(&list).map_or(0.0, |o| o.1);
        if at <= last {
            break;
        }
        last = at;
        shots.take(rt, size, &format!("{name}-{part}"));
    }
}

fn shoot(test: &str, draw: impl FnOnce(&mut Shots) + Send + 'static) {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated(&format!("phone_pages::work::{test}")) {
        return;
    }
    let roomy = std::thread::Builder::new().stack_size(64 << 20);
    roomy.spawn(move || draw(&mut Shots::new().expect("the picture folder is set"))).unwrap().join().unwrap();
}

#[test]
fn cover_shot() {
    shoot("cover_shot", |shots| on(shots, Screen::Cover));
}

#[test]
fn phone_shot() {
    shoot("phone_shot", |shots| on(shots, Screen::Phone));
}

#[test]
fn upright_shot() {
    shoot("upright_shot", |shots| on(shots, Screen::Upright));
}

#[test]
fn sideways_shot() {
    shoot("sideways_shot", |shots| on(shots, Screen::Sideways));
}

fn on(shots: &mut Shots, screen: Screen) {
    form::follow_width();
    as_phone();
    let dir = Dir::new("phone-work");
    for (look, dark) in [("dark", true), ("light", false)] {
        let size = screen.size();
        let tag = |state: &str| format!("{state}-{}-{look}", screen.name());
        let page = |work, lane| page_open(&dir, size, |rt| screen.shape(rt), dark, work, lane);
        whole_page(shots, &mut page(Some(listed(Item::Review, 8)), None), size, &tag("page-normal"));
        whole_page(shots, &mut page(Some(listed(Item::Review, 40)), None), size, &tag("page-lots"));
        shots.take(&mut page(Some(listed(Item::Review, 40)), Some(2)), size, &tag("page-up-next"));
        shots.take(&mut page(Some(listed(Item::Building, 8)), Some(0)), size, &tag("page-nothing-on-you"));
        shots.take(&mut page(Some(Vec::new()), None), size, &tag("page-empty"));
        for (state, name) in [(Rows::Loading, "page-loading"), (Rows::Unavailable, "page-failed")] {
            let mut rt = page(None, None);
            rows(&mut rt, state);
            shots.take(&mut rt, size, &tag(name));
        }
        let mut rt = page(Some(listed(Item::Review, 8)), None);
        offline(&mut rt, Rows::Stale);
        shots.take(&mut rt, size, &tag("page-offline"));

        for (which, name) in [(Item::Review, "item-review"), (Item::ReviewBare, "item-review-bare"), (Item::LeadFirst, "item-review-lead-first"), (Item::SentBack, "item-sent-back"), (Item::Building, "item-building"), (Item::Queued, "item-queued"), (Item::Done, "item-done"), (Item::Closed, "item-closed"), (Item::Parked, "item-parked")] {
            let mut rt = item_open(&dir, screen, dark, which);
            whole_page(shots, &mut rt, size, &tag(name));
        }
        for (found, name) in [(true, "item-loading"), (false, "item-not-found")] {
            let (mut rt, _silent) = unread_item(&dir, screen, dark, found);
            shots.take(&mut rt, size, &tag(name));
        }
        let mut rt = item_open(&dir, screen, dark, Item::Review);
        offline(&mut rt, Rows::Stale);
        shots.take(&mut rt, size, &tag("item-offline"));

        let keyboard = if matches!(screen, Screen::Cover) { 300.0 } else { 335.0 };
        let mut rt = item_open(&dir, screen, dark, Item::Building);
        rt.update(|s, _| crate::over::work::start(s, &WorkKey::new(LEDGER, REVIEW), feed::ledger::Move::Comment));
        rt.set_keyboard_inset(keyboard);
        frames(&mut rt);
        shots.take(&mut rt, size, &tag("item-comment-keyboard"));
        let mut rt = item_open(&dir, screen, dark, Item::Review);
        rt.update(|s, _| {
            let d = crate::over::work_review(s, &WorkKey::new(LEDGER, REVIEW)).expect("the review is listed");
            crate::over::inbox::ask_changes(s, &d);
        });
        rt.set_keyboard_inset(keyboard);
        frames(&mut rt);
        shots.take(&mut rt, size, &tag("item-changes-keyboard"));

        crate::look::hold_text_scale(Some(1.6));
        whole_page(shots, &mut page(Some(listed(Item::Review, 8)), None), size, &tag("page-largest-text"));
        let mut rt = item_open(&dir, screen, dark, Item::Review);
        whole_page(shots, &mut rt, size, &tag("item-largest-text"));
        crate::look::hold_text_scale(Some(1.0));
        crate::look::release_text_scale();
    }
}

#[test]
fn fold_shot() {
    shoot("fold_shot", folds);
}

fn folds(shots: &mut Shots) {
    form::follow_width();
    as_phone();
    let dir = Dir::new("phone-work-fold");
    for (look, dark) in [("dark", true), ("light", false)] {
        for (from, to) in [(Screen::Upright, Screen::Cover), (Screen::Cover, Screen::Upright), (Screen::Upright, Screen::Sideways)] {
            for (what, y) in [("page", 500.0), ("item", 500.0)] {
                let mut rt = if what == "page" { page_open(&dir, from.size(), |rt| from.shape(rt), dark, Some(listed(Item::Review, 40)), None) } else { item_open(&dir, from, dark, Item::Review) };
                let list = list_of(&rt);
                rt.update(move |_, tx| tx.scroll_to_y(list, y));
                frames(&mut rt);
                let name = format!("fold-{what}-{}-to-{}", from.name(), to.name());
                shots.take(&mut rt, from.size(), &format!("{name}-1-{look}"));
                reshape(&mut rt, to);
                shots.take(&mut rt, to.size(), &format!("{name}-2-{look}"));
            }
        }
    }
}

#[test]
fn project_shot() {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated("phone_pages::work::project_shot") {
        return;
    }
    let Some(mut shots) = Shots::new() else { return };
    form::follow_width();
    as_phone();
    let dir = Dir::new("phone-work-project");
    for (look, dark) in [("dark", true), ("light", false)] {
        for screen in Screen::ALL {
            let mut rt = started(&dir, screen.size(), |rt| screen.shape(rt), dark, Item::Review, Some(listed(Item::Review, 8)));
            whole_page(&mut shots, &mut rt, screen.size(), &format!("project-{}-{look}", screen.name()));
        }
    }
}

#[test]
fn mac_shot() {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated("phone_pages::work::mac_shot") {
        return;
    }
    let Some(mut shots) = Shots::new() else { return };
    let dir = Dir::new("mac-work");
    for (look, dark) in [("dark", true), ("light", false)] {
        for (size, name) in [((1440.0, 900.0), "wide"), (crate::shell::onscreen::MIN_SIZE, "narrowest")] {
            shots.take(&mut page_open(&dir, size, |_| {}, dark, Some(listed(Item::Review, 8)), None), size, &format!("mac-page-{name}-{look}"));
            for (state, tag) in [(Rows::Loading, "loading"), (Rows::Unavailable, "failed")] {
                let mut rt = page_open(&dir, size, |_| {}, dark, None, None);
                rows(&mut rt, state);
                shots.take(&mut rt, size, &format!("mac-page-{tag}-{name}-{look}"));
            }
            for (which, tag) in [(Item::Review, "review"), (Item::Building, "building"), (Item::Queued, "queued"), (Item::Done, "done")] {
                let mut rt = item_at(&dir, size, |_| {}, dark, which);
                shots.take(&mut rt, size, &format!("mac-item-{tag}-{name}-{look}"));
            }
        }
    }
}

#[path = "phone_work_state_tests.rs"]
mod states;
