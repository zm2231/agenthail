use agenthail_ui::form;
use agenthail_ui::nav::Route;
use rune::{DisplayFeature, DisplayFeatureOrientation, DisplayFeatureState};

use super::*;

const COVER: (f32, f32) = (466.0, 678.0);
const PHONE: (f32, f32) = (402.0, 874.0);
const UPRIGHT: (f32, f32) = (669.0, 951.0);
const SIDEWAYS: (f32, f32) = (951.0, 669.0);
const CLOCK: f32 = 84.0;

#[derive(Clone, Copy)]
enum Screen {
    Cover,
    Phone,
    Upright,
    Sideways,
}

impl Screen {
    const ALL: [Screen; 4] = [Screen::Cover, Screen::Phone, Screen::Upright, Screen::Sideways];

    fn name(self) -> &'static str {
        match self {
            Screen::Cover => "cover",
            Screen::Phone => "phone",
            Screen::Upright => "upright",
            Screen::Sideways => "sideways",
        }
    }

    fn size(self) -> (f32, f32) {
        match self {
            Screen::Cover => COVER,
            Screen::Phone => PHONE,
            Screen::Upright => UPRIGHT,
            Screen::Sideways => SIDEWAYS,
        }
    }

    fn shape<S: 'static>(self, rt: &mut Runtime<S>) {
        let covered = |bounds| DisplayFeature::fold(bounds, DisplayFeatureOrientation::Vertical, DisplayFeatureState::Flat).with_occlusion(rune::DisplayFeatureOcclusion::Full);
        match self {
            Screen::Cover => {
                rt.set_safe_area([0.0, CLOCK, 34.0, 0.0]);
                rt.set_display_features([covered([400.0, 29.0, 37.0, 37.0]), covered([COVER.0 - CLOCK, 0.0, CLOCK, 174.0])]);
            }
            Screen::Phone => {
                rt.set_safe_area([62.0, 0.0, 34.0, 0.0]);
                rt.set_display_features([]);
            }
            Screen::Upright => {
                rt.set_safe_area([24.0, 0.0, 20.0, 0.0]);
                rt.set_display_features([]);
            }
            Screen::Sideways => {
                rt.set_safe_area([20.0, 0.0, 20.0, 0.0]);
                rt.set_display_features([covered([SIDEWAYS.0 - CLOCK, 0.0, CLOCK, 174.0])]);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Data {
    Busy,
    Empty,
    LeadWorking,
    LeadIdle,
    NoLead,
    Loading,
    Failed,
    LongName,
    FourCards,
    ManyChats,
    Fresh,
}

#[derive(Clone, Copy, PartialEq)]
enum Then {
    Nothing,
    CatchUp,
    Written,
    Unanswered,
    Changes,
    Keyboard,
}

fn items(data: Data) -> serde_json::Value {
    let at = |m: u32| format!("2026-11-27T{:02}:{:02}:00Z", 9 - (m / 60).min(9), 59 - m % 60);
    let building = [
        ("Keep the sidebar width when the window is resized below the minimum width", "build"),
        ("Show the decision count in the dock badge and on the phone's home screen icon", "review"),
        ("Retry a failed ledger read after the daemon restarts", "verify"),
        ("Move the usage meters into the status menu", "build"),
        ("Let the composer keep a separate draft for every chat, across a quit and a computer switch", "scope"),
    ];
    let mut out = Vec::new();
    for (i, (text, phase)) in building.iter().enumerate() {
        out.push(json!({"id": format!("p1-W{}", 10 + i), "text": text, "type": "task", "priority": "P1", "state": "in_progress", "phase": phase, "assignee": if i % 2 == 0 { "a" } else { "b" }, "timeline": [{"at": at(i as u32 * 17), "actor": "a", "kind": "state", "state": "in_progress", "text": "started"}]}));
    }
    if data != Data::LeadIdle {
        out.push(json!({"id": "p1-W20", "text": "Answer a lone question from the phone, including one that asks for a password", "type": "bug", "priority": "P1", "state": "in_review", "phase": "check", "assignee": "a"}));
    }
    if data == Data::FourCards {
        out.push(json!({"id": "p1-W21", "text": "Keep a half-typed answer when the app switches to another computer", "type": "bug", "priority": "P1", "state": "in_review", "phase": "check", "assignee": "b"}));
        out.push(json!({"id": "p1-W22", "text": "Hide the switcher picture of a secret answer", "type": "bug", "priority": "P1", "state": "in_review", "phase": "check", "assignee": "a"}));
    }
    for i in 0..12 {
        let taken = if i == 1 { json!("b") } else { json!(null) };
        out.push(json!({"id": format!("p1-W{}", 30 + i), "text": format!("Queued follow-up {} from the visual audit of the installed app on the folding phone", i + 1), "type": if i % 3 == 0 { "bug" } else { "task" }, "priority": format!("P{}", 1 + i % 3), "state": "open", "assignee": taken}));
    }
    for i in 0..4 {
        out.push(json!({"id": format!("p1-W{}", 60 + i), "text": format!("Shipped change {} for the phone layout", i + 1), "type": "task", "priority": "P2", "state": "done", "phase": "ship", "timeline": [{"at": at(60 + i * 40), "actor": "a", "kind": "state", "state": "done", "text": "done"}]}));
    }
    serde_json::Value::Array(out)
}

const CATCH_UP: &str = "The sidebar width fix is in build and the dock badge is in review.\n\n- Two answers from the phone wait on you\n- Nothing is blocked\n- The usage meters move next";

const LONG_NAME: &str = "The phone and folding phone layout audit for the installed app";

fn opened(dir: &Dir, size: (f32, f32), shape: impl FnOnce(&mut Runtime<App>), data: Data, dark: bool) -> Runtime<App> {
    opened_from(dir, size, shape, data, dark, false)
}

fn opened_from(dir: &Dir, size: (f32, f32), shape: impl FnOnce(&mut Runtime<App>), data: Data, dark: bool, saved: bool) -> Runtime<App> {
    let lead_extra = match data {
        Data::LeadWorking => json!({"name": "Product lead", "status": "busy", "display": {"kind": "working", "label": "Working"}, "endTurn": {"headline": "Moving the usage meters into the status menu, then checking the folded cover, the unfolded phone and the phone on its side before the release"}}),
        Data::LeadIdle => json!({"name": "Product lead"}),
        _ => json!({"name": "Product lead", "attention": {"kind": "question", "reason": "Which layout should the folded cover use?"}}),
    };
    let place = json!({"id": "p1", "name": "Agenthail Phone"});
    let worker = if data == Data::LongName { "phone-layout-audit-of-the-installed-app-on-the-folding-phone" } else { "fe-project-page" };
    let crew = || vec![session("a", 2, json!({"name": worker, "status": "busy", "display": {"kind": "working", "label": "Working"}, "project": place})), session("b", 9, json!({"name": "phone-swipe-back", "project": place}))];
    let sessions = match data {
        Data::Empty | Data::Loading | Data::Failed => vec![session("x", 0, json!({"name": "Product lead"}))],
        Data::NoLead => crew(),
        Data::Fresh => Vec::new(),
        Data::ManyChats => [vec![session("x", 0, lead_extra)], crew(), (0..14).map(|i| session(&format!("c{i}"), 20 + i, json!({"name": format!("phone-check-{}", i + 1), "status": "busy", "display": {"kind": "working", "label": "Working"}, "project": place}))).collect()].concat(),
        _ => [vec![session("x", 0, lead_extra)], crew()].concat(),
    };
    let mut raw = recorded(1, sessions);
    raw.projects[0].display_name = if data == Data::LongName { LONG_NAME.into() } else { "Agenthail Phone".into() };
    raw.projects[0].ledger_key = "shared:p1".into();
    if !matches!(data, Data::NoLead | Data::Fresh) {
        raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "x", "sessionId": "x", "surface": "claude"}])).unwrap();
    }
    if !matches!(data, Data::Empty | Data::Loading | Data::Failed | Data::Fresh) {
        raw.ledgers.insert("p1".into(), serde_json::from_value(items(data)).unwrap());
    }
    let ov = if saved { Overview::last_seen(raw, None, HashMap::new()) } else { Overview::recorded(raw) };
    let mut app = crate::empty(ov, false);
    app.sessions = app.ov.d.sessions.clone();
    app.now = app.ov.d.now;
    app.fixtures = Some(Fixtures { dir: dir.path(), streams: HashMap::new(), speed: 1.0 });
    app.status = "fixtures".into();
    let mut rt = runtime(app, size);
    rt.set_system_dark(dark);
    shape(&mut rt);
    if form::follows_width() {
        rt.update(|s, _| crate::shell::narrow::launched(s));
    }
    rt.update(|s, _| crate::over::nav::go(s, Route::project("p1")));
    let rows = match data {
        Data::Loading => Some(feed::derive::Rows::Loading),
        Data::Failed => Some(feed::derive::Rows::Unavailable),
        _ => None,
    };
    for _ in 0..90 {
        if let Some(r) = rows {
            rt.update(move |s, _| {
                s.ov.d.rows.insert("p1".into(), r);
            });
        }
        rt.frame(DT);
    }
    rt
}

fn then(rt: &mut Runtime<App>, then: Then, keyboard: f32) {
    match then {
        Then::Nothing => {}
        Then::CatchUp | Then::Written | Then::Unanswered => rt.update(move |s, _| {
            let mut b = crate::over::inbox::BriefState::default();
            match then {
                Then::Written => {
                    b.asked = Some(feed::derive::brief_reply::Asked { session: "x".into(), who: "Product lead".into(), at: "2026-11-27T09:55:00Z".into(), notice: String::new(), queued: false, found: None, prior: None, stamp: None });
                    b.replied = Some(feed::derive::brief_reply::Reply::Replied { who: "Product lead".into(), text: CATCH_UP.into() });
                }
                Then::Unanswered => {
                    b.failed = true;
                    b.notice = Some(format!("{}The lead's chat can't be reached.", crate::over::inbox::COULDNT_ASK));
                }
                _ => b.asking = true,
            }
            s.ov.inbox.briefs.insert("p1".into(), b);
        }),
        Then::Changes => {
            rt.update(|s, _| {
                s.ov.open_lanes.insert("p1/digest-all".into());
            });
            rt.frame(DT);
            rt.update(|_, tx| tx.scroll_into_view(crate::over::overview::catchup::DIGEST.to_string()));
        }
        Then::Keyboard => {
            rt.set_keyboard_inset(keyboard);
            rt.update(|s, _| crate::ui::paste::set_composer(s, "Can you move the usage meters into the status menu before the release, and check the sideways layout on the folded cover too?"));
        }
    }
    for _ in 0..30 {
        rt.frame(DT);
    }
}

struct Shots {
    gpu: rune::render::Gpu,
    renderer: rune::render::Renderer,
    out: std::path::PathBuf,
}

impl Shots {
    fn new() -> Option<Shots> {
        let out = std::path::PathBuf::from(std::env::var_os("AGENTHAIL_SHOT_DIR")?);
        let gpu = rune::render::Gpu::headless();
        let renderer = rune::render::Renderer::new(&gpu.device, rune::render::OFFSCREEN_FORMAT);
        Some(Shots { gpu, renderer, out })
    }

    fn scrolled_to(&mut self, rt: &mut Runtime<App>, size: (f32, f32), y: f32) {
        let target = rune::render::Offscreen::new(&self.gpu.device, size.0 as u32, size.1 as u32);
        let mut frame = |rt: &mut Runtime<App>| {
            rt.frame(DT);
            self.renderer.render_runtime_to_offscreen(&self.gpu.device, &self.gpu.queue, &target, rt);
        };
        let mut at = 100.0;
        for _ in 0..20 {
            let by = (offset(rt) - y).clamp(-280.0, 280.0);
            if by.abs() < 2.0 {
                break;
            }
            let (from, to) = if by > 0.0 { (220.0, 220.0 + by) } else { (520.0, 520.0 + by) };
            rt.touch(9, rune::TouchPhase::Started, 200.0, from, at);
            for i in 1..=20 {
                rt.touch(9, rune::TouchPhase::Moved, 200.0, from + (to - from) * i as f32 / 20.0, at + 0.05 * i as f64);
                frame(rt);
            }
            for _ in 0..10 {
                frame(rt);
            }
            rt.touch(9, rune::TouchPhase::Ended, 200.0, to, at + 2.0);
            for _ in 0..30 {
                frame(rt);
            }
            at += 5.0;
        }
    }

    fn take(&mut self, rt: &mut Runtime<App>, size: (f32, f32), name: &str) {
        rt.settle_all();
        self.take_as_is(rt, size, name);
    }

    fn take_as_is(&mut self, rt: &mut Runtime<App>, size: (f32, f32), name: &str) {
        let target = rune::render::Offscreen::new(&self.gpu.device, size.0 as u32, size.1 as u32);
        for _ in 0..3 {
            rt.frame(DT);
            self.renderer.render_runtime_to_offscreen(&self.gpu.device, &self.gpu.queue, &target, rt);
        }
        rune::render::write_png(&self.out.join(format!("{name}.png")), size.0 as u32, size.1 as u32, &target.read(&self.gpu.device)).unwrap();
    }
}

fn phone(shots: &mut Shots, screens: &[Screen], data: Data, after: Then, tag: &str) {
    for (look, dark) in [("dark", true), ("light", false)] {
        for &screen in screens {
            let dir = Dir::new("phone-pages");
            let mut rt = opened(&dir, screen.size(), |rt| screen.shape(rt), data, dark);
            let keyboard = if matches!(screen, Screen::Cover) { 300.0 } else { 335.0 };
            then(&mut rt, after, keyboard);
            shots.take(&mut rt, screen.size(), &format!("project-{tag}-{}-{look}", screen.name()));
            if data == Data::Busy && after == Then::Nothing {
                rt.update(|_, tx| tx.scroll_into_view("overview-side".to_string()));
                shots.take(&mut rt, screen.size(), &format!("project-{tag}-{}-{look}-end", screen.name()));
            }
        }
    }
}

#[test]
fn shot() {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated("phone_pages::shot") {
        return;
    }
    let Some(mut shots) = Shots::new() else { return };
    form::follow_width();
    as_phone();
    let small = [Screen::Cover, Screen::Phone];
    phone(&mut shots, &Screen::ALL, Data::Busy, Then::Nothing, "busy");
    phone(&mut shots, &Screen::ALL, Data::Empty, Then::Nothing, "empty");
    for (data, tag) in [(Data::Fresh, "fresh"), (Data::LeadWorking, "lead-working"), (Data::LeadIdle, "lead-idle"), (Data::NoLead, "no-lead"), (Data::Loading, "loading"), (Data::Failed, "failed"), (Data::LongName, "long-name")] {
        phone(&mut shots, &small, data, Then::Nothing, tag);
    }
    for (after, tag) in [(Then::CatchUp, "catch-me-up-asking"), (Then::Written, "catch-me-up-written"), (Then::Unanswered, "catch-me-up-failed")] {
        phone(&mut shots, &[Screen::Cover], Data::FourCards, after, tag);
    }
    for (data, tag) in [(Data::LeadWorking, "saved-lead-working"), (Data::Empty, "saved-empty")] {
        for (look, dark) in [("dark", true), ("light", false)] {
            for screen in small {
                let dir = Dir::new("phone-pages");
                let mut rt = opened_from(&dir, screen.size(), |rt| screen.shape(rt), data, dark, true);
                shots.take(&mut rt, screen.size(), &format!("project-{tag}-{}-{look}", screen.name()));
            }
        }
    }
    phone(&mut shots, &small, Data::Busy, Then::Changes, "changes-open");
    phone(&mut shots, &small, Data::Busy, Then::Keyboard, "keyboard");
    crate::look::hold_text_scale(Some(1.6));
    phone(&mut shots, &small, Data::LongName, Then::Nothing, "largest-text");
    crate::look::release_text_scale();
}

#[test]
fn mac_shot() {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated("phone_pages::mac_shot") {
        return;
    }
    let Some(mut shots) = Shots::new() else { return };
    for (look, dark) in [("dark", true), ("light", false)] {
        for (size, name) in [((1440.0, 900.0), "wide"), (crate::shell::onscreen::MIN_SIZE, "narrowest")] {
            for (data, tag) in [(Data::Busy, "busy"), (Data::Empty, "empty")] {
                let dir = Dir::new("mac-pages");
                let mut rt = opened(&dir, size, |_| {}, data, dark);
                shots.take(&mut rt, size, &format!("mac-{tag}-{name}-{look}"));
            }
            for (after, tag) in [(Then::CatchUp, "catch-me-up-asking"), (Then::Unanswered, "catch-me-up-failed")] {
                let dir = Dir::new("mac-pages");
                let mut rt = opened(&dir, size, |_| {}, Data::Busy, dark);
                then(&mut rt, after, 0.0);
                shots.take(&mut rt, size, &format!("mac-{tag}-{name}-{look}"));
            }
        }
    }
}

#[test]
fn mac_chat_shot() {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated("phone_pages::mac_chat_shot") {
        return;
    }
    let Some(mut shots) = Shots::new() else { return };
    for (look, dark) in [("dark", true), ("light", false)] {
        for (size, name) in [((1440.0, 900.0), "wide"), (crate::shell::onscreen::MIN_SIZE, "narrowest")] {
            for (kind, tag) in [(Chat::Long, "long"), (Chat::FailedSend, "failed-send"), (Chat::Photo, "photo"), (Chat::Agents, "agents"), (Chat::File, "file")] {
                let dir = Dir::new("mac-chat");
                let mut rt = chat_open_at(&dir, size, |_| {}, 0.0, Data::Busy, dark, "a", kind);
                shots.take(&mut rt, size, &format!("mac-chat-{tag}-{name}-{look}"));
            }
        }
    }
}

#[test]
fn a_phone_page_drawn_from_saved_data_says_when_it_was_saved() {
    if !isolated("phone_pages::a_phone_page_drawn_from_saved_data_says_when_it_was_saved") {
        return;
    }
    form::follow_width();
    for data in [Data::LeadWorking, Data::Empty] {
        let dir = Dir::new("phone-saved");
        let rt = opened_from(&dir, COVER, |rt| Screen::Cover.shape(rt), data, false, true);
        let at = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("overview-saved-at")).expect("a saved page says when it was saved");
        assert!(at.text.as_deref().is_some_and(|t| t.starts_with("as of ")), "{:?}", at.text);
        assert!(at.rect[2] > 0.0 && at.rect[0] + at.rect[2] < COVER.0 - CLOCK - 16.0, "drawn whole at its own width, clear of the clock: {:?}", at.rect);
        if let Some(line) = rt.presented("overview-sentence") {
            assert!(line.0[3] > 30.0, "the lead's line fills two lines in this test: {:?}", line.0);
            assert!(at.rect[1] >= line.0[1] + line.0[3] - 0.5, "the time sits under the lead's line, which can't push it out: {:?} {:?}", at.rect, line.0);
        }
        let dir = Dir::new("phone-live");
        let rt = opened(&dir, COVER, |rt| Screen::Cover.shape(rt), data, false);
        assert!(rt.presented("overview-saved-at").is_none(), "a live page has no time");
    }
}

#[test]
fn catch_me_up_answers_above_your_move_on_a_phone() {
    if !isolated("phone_pages::catch_me_up_answers_above_your_move_on_a_phone") {
        return;
    }
    form::follow_width();
    for (after, key) in [(Then::CatchUp, "catchup-asking"), (Then::Written, "catchup-written"), (Then::Unanswered, "catchup-failed")] {
        let dir = Dir::new("phone-catchup");
        let mut rt = opened(&dir, COVER, |rt| Screen::Cover.shape(rt), Data::FourCards, false);
        then(&mut rt, after, 0.0);
        let (answer, buttons, cards) = (rt.presented(key).expect(key).0, rt.presented("overview-actions").unwrap().0, rt.presented("overview-your-move").unwrap().0);
        assert!(answer[1] > buttons[1] && answer[1] + answer[3] <= cards[1], "{key} {answer:?} sits between the buttons {buttons:?} and Your move {cards:?}");
        let inside = |r: [f32; 4]| r[1] >= answer[1] - 0.5 && r[1] + r[3] <= answer[1] + answer[3] + 0.5;
        let named: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting && inside(e.rect)).filter_map(|e| e.text).filter(|t| t.contains("Product lead")).collect();
        assert!(named.len() <= 1, "{key} names the lead once: {named:?}");
        let words: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting && inside(e.rect)).filter_map(|e| e.text).collect();
        assert!(!words.iter().any(|t| t.contains(": Couldn't")), "{key} doesn't glue one error onto another: {words:?}");
        if after == Then::Unanswered {
            assert!(words.iter().any(|t| t == "Couldn't ask Product lead for a catch-up: the lead's chat can't be reached."), "one plain sentence: {words:?}");
        }
    }
}

#[test]
fn a_project_with_nothing_in_it_offers_new_chat_and_set_lead_once_on_a_phone() {
    if !isolated("phone_pages::a_project_with_nothing_in_it_offers_new_chat_and_set_lead_once_on_a_phone") {
        return;
    }
    form::follow_width();
    for screen in [Screen::Cover, Screen::Phone] {
        let dir = Dir::new("phone-fresh");
        let rt = opened(&dir, screen.size(), |rt| screen.shape(rt), Data::Fresh, false);
        assert!(rt.presented("overview-fresh").is_some(), "the project shows as new");
        let texts: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).collect();
        for label in ["New chat", "Set lead…"] {
            assert_eq!(texts.iter().filter(|t| *t == label).count(), 1, "{label} once on {}: {texts:?}", screen.name());
        }
    }
}

#[test]
fn a_review_waiting_on_you_shows_once_even_while_the_ledger_still_says_it_is_in_build() {
    if !isolated("phone_pages::a_review_waiting_on_you_shows_once_even_while_the_ledger_still_says_it_is_in_build") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("phone-once");
    let mut rt = opened(&dir, PHONE, |rt| Screen::Phone.shape(rt), Data::Busy, false);
    let review = feed::decisions::Decision { key: "review:shared:p1:p1-W10".into(), group: "review".into(), work_item: "p1-W10".into(), work_title: "Keep the sidebar width".into(), ledger_key: "shared:p1".into(), project_id: "p1".into(), since: "2026-11-27T10:00:00Z".into(), ..Default::default() };
    rt.update(move |s, _| s.ov.inbox.inbox = Some(feed::decisions::Inbox { decisions: vec![review], read: vec![String::new()], decided: vec![String::new()], ..Default::default() }));
    crate::rebuild(&mut rt.state);
    for _ in 0..30 {
        rt.frame(DT);
    }
    let w10 = feed::derive::WorkKey::new("shared:p1", "p1-W10");
    assert!(rt.state.ov.needs.iter().any(|n| n.target == feed::derive::needs::Target::Work(w10.clone())), "the review is a need");
    let rows: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.key).filter(|k| k.starts_with("work-row-") && k.ends_with("-p1-W10")).collect();
    assert!(rows.is_empty(), "under Your move only, not again as a work row: {rows:?}");
}

#[test]
fn your_move_on_a_phone_counts_what_the_sidebar_counts() {
    if !isolated("phone_pages::your_move_on_a_phone_counts_what_the_sidebar_counts") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("phone-count");
    let mut rt = opened(&dir, PHONE, |rt| Screen::Phone.shape(rt), Data::Busy, false);
    let review = feed::decisions::Decision { key: "review:shared:p1:p1-W10".into(), group: "review".into(), work_item: "p1-W10".into(), work_title: "Keep the sidebar width".into(), ledger_key: "shared:p1".into(), project_id: "p1".into(), since: "2026-11-27T10:00:00Z".into(), ..Default::default() };
    rt.update(move |s, _| s.ov.inbox.inbox = Some(feed::decisions::Inbox { decisions: vec![review], read: vec![String::new()], decided: vec![String::new()], ..Default::default() }));
    crate::rebuild(&mut rt.state);
    for _ in 0..30 {
        rt.frame(DT);
    }
    let w20 = rt.state.ov.d.board("p1").lanes[0].iter().any(|w| w.id == "p1-W20");
    assert!(w20, "the ledger alone would put p1-W20 on you, with no decision from the computer");
    let counted = rt.state.ov.needs_in("p1").expect("the computer's decisions are in");
    let shown = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("your-move-count")).and_then(|e| e.text);
    assert_eq!(shown, Some(counted.to_string()), "Your move counts what the sidebar and Home count");
    let row = rt.presented("work-row-shared:p1-p1-W20").expect("p1-W20 still shows with the work").0;
    let labels: Vec<[f32; 4]> = rt.elements().into_iter().filter(|e| !e.exiting && e.text.as_deref() == Some("Your move")).map(|e| e.rect).collect();
    assert_eq!(labels.len(), 1, "only the heading says Your move: {labels:?}");
    assert!(labels[0][1] + labels[0][3] <= row[1], "{labels:?} {row:?}");
    let named = rt.elements().into_iter().any(|e| !e.exiting && e.text.as_deref() == Some("fe-project-page") && e.rect[1] >= row[1] && e.rect[1] + e.rect[3] <= row[1] + row[3] + 0.5);
    assert!(named, "the row names the agent it's assigned to");
}

fn offline(rt: &mut Runtime<App>, rows: feed::derive::Rows) {
    rt.update(|s, _| {
        s.fixtures = None;
        s.snapshots = 3;
        crate::ui::connect::down(s, feed::connect::Problem::NotRunning("http://127.0.0.1:7412".into()));
    });
    for _ in 0..10 {
        rt.update(|s, _| {
            s.ov.d.rows.insert("p1".into(), rows);
        });
        rt.frame(DT);
    }
}

#[test]
fn work_that_never_loaded_says_so_beside_retry_while_the_bar_says_the_computer_is_offline() {
    if !isolated("phone_pages::work_that_never_loaded_says_so_beside_retry_while_the_bar_says_the_computer_is_offline") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("phone-offline");
    let mut rt = opened(&dir, PHONE, |rt| Screen::Phone.shape(rt), Data::Failed, false);
    offline(&mut rt, feed::derive::Rows::Unavailable);
    assert!(rt.presented("connect-bar").is_some(), "the bar says the computer can't be reached");
    let row = rt.presented("work-failed").expect("the work section still offers Retry").0;
    let words: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting && e.rect[1] >= row[1] - 0.5 && e.rect[1] + e.rect[3] <= row[1] + row[3] + 0.5).filter_map(|e| e.text).collect();
    assert!(words.iter().any(|t| t == "This project's work hasn't loaded."), "Retry says what it retries: {words:?}");
    assert!(words.iter().any(|t| t == "Retry"), "{words:?}");
    assert!(!words.iter().any(|t| t.starts_with("Couldn't")), "the bar already says why: {words:?}");
}

#[test]
fn older_work_on_screen_leaves_retry_to_the_bar_while_the_computer_is_offline() {
    if !isolated("phone_pages::older_work_on_screen_leaves_retry_to_the_bar_while_the_computer_is_offline") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("phone-offline-older");
    let mut rt = opened(&dir, PHONE, |rt| Screen::Phone.shape(rt), Data::Busy, false);
    offline(&mut rt, feed::derive::Rows::Stale);
    assert!(rt.presented("connect-retry").is_some(), "the bar offers Try again");
    assert!(rt.presented("lane-1").is_some(), "the older work stays on screen");
    assert!(rt.presented("work-failed").is_none() && rt.presented("work-retry").is_none(), "no second Retry under the bar's");
}


fn chat_items() -> Vec<feed::Item> {
    let long = "The cover keeps a column free beside the clock, so the page runs narrower at the top and widens below it. ".repeat(4);
    let reply = format!("Here is where the sidebar width goes wrong.\n\n```rust\nfn clamp(width: f32, least: f32) -> f32 {{\n    width.max(least)\n}}\n```\n\n| Screen | Width | Fits |\n|---|---|---|\n| Cover | 466 | yes |\n| Phone | 402 | yes |\n| Unfolded | 669 | two columns |\n\n{long}");
    let mut out = Vec::new();
    for i in 0..6 {
        out.push(json!({"id": format!("u{i}"), "kind": "message", "role": "user", "text": format!("Question {i}: can you check the folded cover layout and tell me what still breaks?")}));
        out.push(json!({"id": format!("a{i}"), "kind": "message", "role": "assistant", "text": if i == 5 { reply.clone() } else { format!("Checked step {i}. The project page fits; the chat header still shows the name twice.") }}));
    }
    serde_json::from_value(serde_json::Value::Array(out)).unwrap()
}

#[derive(Clone, Copy, PartialEq)]
enum Chat {
    Long,
    Short,
    Waiting,
    Keyboard,
    Photo,
    Agents,
    FailedSend,
    One,
    Draft,
    Offline,
    Wide,
    File,
}

fn chat(kind: Chat) -> Vec<feed::Item> {
    let items = match kind {
        Chat::Long | Chat::Keyboard | Chat::FailedSend | Chat::Draft | Chat::Offline => return chat_items(),
        Chat::Wide => json!([
            {"id": "u1", "kind": "message", "role": "user", "text": "Show me the widths on every screen."},
            {"id": "a1", "kind": "message", "role": "assistant", "text": "Here are the widths.\n\n| Screen | Width | Height | Clock | Fold | Columns | Keyboard | Fits |\n|---|---|---|---|---|---|---|---|\n| Cover | 466 | 678 | 84 | no | one | 300 | yes |\n| Phone | 402 | 874 | none | no | one | 335 | yes |\n| Unfolded | 669 | 951 | none | yes | two | 335 | two columns |\n\nAnd the line that sets it:\n\n```rust\nlet width = form::column().min(shape.size.0 - shape.safe[1] - shape.safe[3]).max(form::TARGET * 4.0); // keeps the column inside the safe area\n```\n\nThat's all three [screens](https://example.com/screens)."},
        ]),
        Chat::File => json!([
            {"id": "u1", "kind": "message", "role": "user", "text": "Here's the cover layout spec."},
            {"id": "f1", "kind": "file", "role": "user", "title": "cover-spec.pdf", "files": [{"name": "cover-spec.pdf", "path": "/specs/cover-spec.pdf", "bytes": 48000}], "attachment": {"id": "att-1", "mediaType": "application/pdf", "bytes": 48000, "name": "cover-spec.pdf"}},
            {"id": "f2", "kind": "file", "role": "assistant", "title": "widths.csv", "text": "The widths I measured", "files": [{"name": "widths.csv", "path": "/w/widths.csv", "bytes": 900}], "attachment": {"id": "att-2", "mediaType": "text/csv", "bytes": 900, "name": "widths.csv"}},
            {"id": "a1", "kind": "message", "role": "assistant", "text": "Read it; the widths are in the file above."},
        ]),
        Chat::One => json!([{"id": "u1", "kind": "message", "role": "user", "text": "Can you check the folded cover?"}]),
        Chat::Short | Chat::Waiting => json!([
            {"id": "u1", "kind": "message", "role": "user", "text": "Which layout should the folded cover use?"},
            {"id": "a1", "kind": "message", "role": "assistant", "text": "Two options: keep the page beside the clock all the way down, or only at the top. Which do you want?"},
        ]),
        Chat::Photo => json!([
            {"id": "u1", "kind": "message", "role": "user", "text": "Here's what the cover looks like now."},
            {"id": "i1", "kind": "attachment", "role": "user", "attachment": {"id": "pic", "mediaType": "image/png", "width": 393, "height": 852}},
            {"id": "a1", "kind": "message", "role": "assistant", "text": "The page stays in the narrow column all the way down; only the top needs to avoid the clock."},
        ]),
        Chat::Agents => json!([
            {"id": "u1", "kind": "message", "role": "user", "text": "Check in with the swipe-back session."},
            {"id": "in1", "kind": "message", "role": "user", "text": "Swipe back holds the release; your Duo run comes right after.", "agent": {"direction": "in", "kind": "peer", "peer": "forge-agents::@rune-phone", "summary": "Swipe back holds the release; your Duo run comes right after."}},
            {"id": "s1", "kind": "toolCall", "title": "mcp__agenthail__agenthail_send", "callId": "k1", "text": "{\"message\":\"Thanks, I'll wait.\"}", "agent": {"direction": "out", "kind": "send", "peer": "forge-agents::@rune-phone", "summary": "Thanks, I'll wait."}},
            {"id": "a1", "kind": "message", "role": "assistant", "text": "The swipe-back session will run the folding check after its release."},
        ]),
    };
    serde_json::from_value(items).unwrap()
}

fn chat_open(dir: &Dir, screen: Screen, data: Data, dark: bool, id: &'static str, kind: Chat) -> Runtime<App> {
    let keyboard = if matches!(screen, Screen::Cover) { 300.0 } else { 335.0 };
    chat_open_at(dir, screen.size(), |rt| screen.shape(rt), keyboard, data, dark, id, kind)
}

#[allow(clippy::too_many_arguments)]
fn chat_open_at(dir: &Dir, size: (f32, f32), shape: impl FnOnce(&mut Runtime<App>), keyboard: f32, data: Data, dark: bool, id: &'static str, kind: Chat) -> Runtime<App> {
    let mut rt = opened(dir, size, shape, data, dark);
    rt.update(move |s, _| {
        crate::over::nav::go(s, Route::session(id));
        crate::load_pane(s, id);
        if let Some(pane) = s.panes.get_mut(id) {
            pane.transcript.prepend(chat(kind));
            pane.rebuild(&mut 0);
        }
        if kind == Chat::Photo {
            crate::ui::attach::setup(s, std::sync::Arc::new(|| {}));
            crate::ui::attach::adopt(s);
            if let Some(cache) = &s.attach.cache {
                let picture = crate::ui::attach::Picture::Ready(cache.load_scaled(screenshot_png(), 520.0, 2.0));
                s.attach.pictures.insert("pic".into(), picture);
            }
        }
        match kind {
            Chat::Keyboard => crate::ui::paste::set_composer(s, "Can you also check the sideways layout on the folded cover before the release?"),
            Chat::Draft => crate::ui::paste::set_composer(s, &(0..12).map(|i| format!("Line {i} of a long draft about the folded cover.")).collect::<Vec<_>>().join("\n")),
            Chat::Offline => {
                s.fixtures = None;
                s.snapshots = 3;
                crate::ui::connect::down(s, feed::connect::Problem::NotRunning("http://127.0.0.1:7412".into()));
            }
            Chat::FailedSend => s.unsent.add(id, feed::composer::Unsent { session: id.into(), text: "Can you also check the sideways layout?".into(), key: "k1".into(), maybe_delivered: false, tries: 3, error: "the computer didn't answer".into(), ..Default::default() }),
            _ => {}
        }
    });
    if kind == Chat::Keyboard {
        rt.set_keyboard_inset(keyboard);
    }
    for _ in 0..60 {
        rt.frame(DT);
    }
    while kind == Chat::Photo && !matches!(rt.state.attach.pictures.get("pic"), Some(crate::ui::attach::Picture::Ready(image)) if image.size().is_some()) {
        std::thread::sleep(std::time::Duration::from_millis(10));
        rt.frame(DT);
    }
    rt
}

fn screenshot_png() -> Vec<u8> {
    let (w, h) = (393u32, 852u32);
    let mut pixels = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let card = (24..369).contains(&x) && (y % 160) > 40 && (y % 160) < 140;
            let [r, g, b] = if y < 120 { [30, 34, 44] } else if card { [236, 238, 242] } else { [200 - (y / 8) as u8 % 40, 210, 228] };
            pixels.extend([r, g, b]);
        }
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, w, h);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header().unwrap().write_image_data(&pixels).unwrap();
    out
}

struct TestPhone;

impl feed::platform::Platform for TestPhone {
    fn read_picked(&self, path: &std::path::Path, most: u64) -> Result<Vec<u8>, feed::platform::Picked> {
        feed::platform::read_file(path, most)
    }
    fn convert_image(&self, input: &std::path::Path, to: feed::platform::Convert) -> Result<Vec<u8>, String> {
        feed::platform::desktop::Desktop.convert_image(input, to)
    }
    fn device_class(&self) -> &'static str {
        "phone"
    }
    fn device_name(&self) -> String {
        "Test phone".into()
    }
    fn local_socket(&self) -> Option<std::path::PathBuf> {
        None
    }
    fn restart_daemon(&self) -> Result<(), feed::connect::Problem> {
        Err(feed::connect::Problem::StartFailed("a phone doesn't start Agenthail".into()))
    }
    fn starts_daemon(&self) -> bool {
        false
    }
    fn sign_in_return(&self) -> Result<Box<dyn feed::platform::SignInReturn>, String> {
        Err("no sign-in on a test phone".into())
    }
}

fn as_phone() {
    let _ = feed::platform::install(Box::new(TestPhone));
}

#[test]
fn chat_shot() {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated("phone_pages::chat_shot") {
        return;
    }
    let Some(mut shots) = Shots::new() else { return };
    form::follow_width();
    as_phone();
    let small = [Screen::Cover, Screen::Phone];
    let cases: [(&str, Data, &'static str, Chat, &[Screen]); 13] = [
        ("one-message", Data::Busy, "a", Chat::One, &small),
        ("long-draft", Data::Busy, "a", Chat::Draft, &small),
        ("offline", Data::Busy, "a", Chat::Offline, &small),
        ("long", Data::Busy, "a", Chat::Long, &Screen::ALL),
        ("short", Data::Busy, "a", Chat::Short, &small),
        ("waiting", Data::Busy, "x", Chat::Waiting, &small),
        ("keyboard", Data::Busy, "a", Chat::Keyboard, &small),
        ("long-name", Data::LongName, "a", Chat::Short, &small),
        ("photo", Data::Busy, "a", Chat::Photo, &small),
        ("agents", Data::Busy, "a", Chat::Agents, &small),
        ("failed-send", Data::Busy, "a", Chat::FailedSend, &small),
        ("file", Data::Busy, "a", Chat::File, &small),
        ("largest-text", Data::LongName, "a", Chat::Long, &small),
    ];
    for (tag, data, id, kind, screens) in cases {
        if tag == "largest-text" {
            crate::look::hold_text_scale(Some(1.6));
        }
        for (look, dark) in [("dark", true), ("light", false)] {
            for &screen in screens {
                let dir = Dir::new("phone-chat");
                let mut rt = chat_open(&dir, screen, data, dark, id, kind);
                shots.take(&mut rt, screen.size(), &format!("chat-{tag}-{}-{look}", screen.name()));
            }
        }
    }
    crate::look::release_text_scale();
}

#[test]
fn a_chat_on_the_folded_cover_uses_the_full_width_and_never_leaves_a_word_under_the_clock() {
    if !isolated("phone_pages::a_chat_on_the_folded_cover_uses_the_full_width_and_never_leaves_a_word_under_the_clock") {
        return;
    }
    form::follow_width();
    let clock_left = COVER.0 - CLOCK;
    let under_clock = |r: [f32; 4], bottom: f32| r[0] + r[2] > clock_left + 0.5 && r[1] < bottom - 0.5 && r[1] + r[3] > 0.5;
    let words = |rt: &Runtime<App>| rt.elements().into_iter().filter(|e| !e.exiting && e.text.is_some() && e.path.contains("/rows-a/")).map(|e| (e.text.unwrap_or_default(), e.rect)).collect::<Vec<_>>();
    let dir = Dir::new("cover-chat-short");
    let rt = chat_open(&dir, Screen::Cover, Data::Busy, false, "a", Chat::Short);
    let bottom = form::clock_bottom();
    assert!(bottom > 100.0, "the cover has its clock column");
    let hidden: Vec<_> = words(&rt).into_iter().filter(|(_, r)| under_clock(*r, bottom)).collect();
    assert!(hidden.is_empty(), "a short chat never puts a word beside the clock: {hidden:?}");
    let dir = Dir::new("cover-chat-long");
    let mut rt = chat_open(&dir, Screen::Cover, Data::Busy, false, "a", Chat::Long);
    let covered = |rt: &Runtime<App>, when: &str| {
        let bottom = form::clock_bottom();
        let all = rt.elements();
        let band = all.iter().position(|e| !e.exiting && e.key.as_deref() == Some("clock-band")).unwrap_or_else(|| panic!("{when}: the clock column is covered"));
        let r = all[band].rect;
        assert!((r[0] - clock_left).abs() < 0.5 && r[1].abs() < 0.5 && (r[0] + r[2] - COVER.0).abs() < 0.5 && (r[1] + r[3] - bottom).abs() < 0.5, "{when}: the cover fills the clock column down to the clock: {r:?}");
        let over = all.iter().enumerate().filter(|(_, e)| !e.exiting && e.text.is_some() && e.path.contains("/rows-a/") && under_clock(e.rect, bottom)).map(|(i, e)| (i, e.text.clone())).filter(|(i, _)| *i > band).collect::<Vec<_>>();
        assert!(over.is_empty(), "{when}: words in the clock column are drawn under its cover: {over:?}");
        let fade = all.iter().position(|e| !e.exiting && e.key.as_deref() == Some("clock-band-fade")).unwrap_or_else(|| panic!("{when}: the cover's bottom edge fades"));
        let f = all[fade].rect;
        assert!((f[1] - bottom).abs() < 0.5 && f[3] >= 20.0 && (f[0] - clock_left).abs() < 0.5 && fade > band, "{when}: a soft edge runs below the cover: {f:?}");
    };
    covered(&rt, "at rest");
    assert!(words(&rt).iter().any(|(_, r)| under_clock(*r, bottom)), "a long chat slides under the cover");
    assert!(words(&rt).iter().any(|(_, r)| r[1] > bottom && r[0] + r[2] > clock_left + 0.5), "below the clock, messages use the full width");
    rt.update(|_, tx| tx.scroll_to_y("transcript-a", 0.0));
    for _ in 0..60 {
        rt.frame(DT);
    }
    let first = top_of(&rt, "Question 0").expect("scrolled to its start, the first message is in view");
    assert!(first >= bottom - 0.5, "the first message starts below the clock, so every word can be scrolled clear of it: {first}");
    rt.update(|s, _| {
        s.fixtures = None;
        s.snapshots = 3;
        crate::ui::connect::down(s, feed::connect::Problem::NotRunning("http://127.0.0.1:7412".into()));
    });
    for _ in 0..10 {
        rt.frame(DT);
    }
    assert!(rt.presented("page-link").is_some() && rt.presented("transcript-a").is_some(), "the connection bar sits above the chat");
    rt.update(|s, _| crate::ui::connect::up(s));
    rt.frame(DT);
    assert!(rt.presented("page-link").is_none(), "the connection bar is gone");
    covered(&rt, "the first frame after the connection bar goes");
    for from in [Screen::Phone, Screen::Upright] {
        let dir = Dir::new("cover-chat-refold");
        let mut rt = chat_open(&dir, from, Data::Busy, false, "a", Chat::Long);
        assert!(rt.presented("clock-band").is_none(), "{} has no clock column to cover", from.name());
        rt.set_viewport(COVER, 1.0);
        Screen::Cover.shape(&mut rt);
        rt.frame(DT);
        covered(&rt, &format!("the first frame on the cover after {}", from.name()));
    }
}

fn top_of(rt: &Runtime<App>, words: &str) -> Option<f32> {
    rt.elements().into_iter().filter(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.starts_with(words))).map(|e| e.rect[1]).reduce(f32::min)
}

fn offset(rt: &Runtime<App>) -> f32 {
    rt.scroll_offset_f64("transcript-a").expect("the transcript scrolls").1 as f32
}

#[test]
fn cover_chat_shot() {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated("phone_pages::cover_chat_shot") {
        return;
    }
    let Some(mut shots) = Shots::new() else { return };
    form::follow_width();
    as_phone();
    for (look, dark) in [("dark", true), ("light", false)] {
        let dir = Dir::new("cover-chat");
        let mut rt = chat_open(&dir, Screen::Cover, Data::Busy, dark, "a", Chat::Long);
        shots.take(&mut rt, COVER, &format!("chat-long-end-cover-{look}"));
        let end = offset(&rt);
        shots.scrolled_to(&mut rt, COVER, end - 200.0);
        let view = rt.state.cover.view.map_or(0.0, |v| v[1]);
        for (words, tag) in [("Question 5", "bubble"), ("fn clamp", "code")] {
            let top = top_of(&rt, words).unwrap_or_else(|| panic!("{words} is in view"));
            let at = offset(&rt) + top - view - 50.0;
            shots.scrolled_to(&mut rt, COVER, at);
            shots.take_as_is(&mut rt, COVER, &format!("chat-long-middle-{tag}-cover-{look}"));
        }
        shots.scrolled_to(&mut rt, COVER, 0.0);
        shots.take_as_is(&mut rt, COVER, &format!("chat-long-start-cover-{look}"));
        let dir = Dir::new("cover-chat-keyboard");
        let mut rt = chat_open(&dir, Screen::Cover, Data::Busy, dark, "a", Chat::Keyboard);
        let end = offset(&rt);
        shots.scrolled_to(&mut rt, COVER, end - 400.0);
        shots.take_as_is(&mut rt, COVER, &format!("chat-keyboard-middle-cover-{look}"));
    }
}

#[test]
fn a_chat_on_a_phone_has_one_header_that_grows_with_its_text() {
    if !isolated("phone_pages::a_chat_on_a_phone_has_one_header_that_grows_with_its_text") {
        return;
    }
    form::follow_width();
    for scale in [None, Some(1.6)] {
        crate::look::hold_text_scale(scale);
        for screen in Screen::ALL {
            let dir = Dir::new("phone-chat-header");
            let mut rt = chat_open(&dir, screen, Data::Busy, false, "a", Chat::Long);
            let at = format!("{} at {scale:?}", screen.name());
            assert!(rt.presented("session-header").is_none() && rt.presented("focus-switch").is_none(), "{at}: no second header row");
            let texts: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).collect();
            assert!(!texts.iter().any(|t| t.contains("need you")), "{at}: no needs button in a chat on touch: {texts:?}");
            let title = rt.presented("chat-title").unwrap_or_else(|| panic!("{at}: the chat's name is in the header")).0;
            assert!(title[2] > 40.0, "{at}: the name is drawn: {title:?}");
            if let Some(bar) = rt.presented("page-bar") {
                assert!(title[1] >= bar.0[1] - 0.5 && title[1] + title[3] <= bar.0[1] + bar.0[3] + 0.5, "{at}: the header holds the whole name and project: {title:?} in {:?}", bar.0);
            }
            rt.update(|s, _| s.menus.open = Some(crate::ui::session_menu::Open { session: "a".into(), at: None, sub: false }));
            rt.frame(DT);
            let texts: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).collect();
            assert!(texts.iter().any(|t| t == "Focus") && texts.iter().any(|t| t == "Show work"), "{at}: Focus and Show work are in the chat's menu: {texts:?}");
        }
    }
    crate::look::release_text_scale();
}


#[test]
fn a_chat_on_the_folded_cover_stays_beside_the_clock_while_the_box_leaves_little_room_and_keeps_its_end() {
    if !isolated("phone_pages::a_chat_on_the_folded_cover_stays_beside_the_clock_while_the_box_leaves_little_room_and_keeps_its_end") {
        return;
    }
    form::follow_width();
    let clock_left = COVER.0 - CLOCK;
    let settle = |rt: &mut Runtime<App>| {
        for _ in 0..60 {
            rt.frame(DT);
        }
    };
    let words = |rt: &Runtime<App>| {
        let box_top = rt.presented("composer-box").expect("the message box is on screen").0[1];
        let view = rt.presented("transcript-a").expect("the chat is on screen").0;
        let shown = rt.elements().into_iter().filter(|e| !e.exiting && e.text.is_some() && e.path.contains("/rows-a/") && e.rect[1] + e.rect[3] > view[1] && e.rect[1] < view[1] + view[3]).map(|e| e.rect).collect::<Vec<_>>();
        (box_top, shown)
    };
    let check = |rt: &Runtime<App>, narrow: bool, when: &str| {
        let (box_top, shown) = words(rt);
        let wide = shown.iter().any(|r| r[0] + r[2] > clock_left + 0.5);
        assert_eq!(!wide, narrow, "{when}: the chat {} beside the clock (box top {box_top})", if narrow { "stays in the narrow column" } else { "uses the full width" });
        let last = shown.iter().map(|r| r[1] + r[3]).fold(0.0, f32::max);
        assert!(rt.presented("jump-to-latest").is_none() && last <= box_top + 0.5 && last >= box_top - 60.0, "{when}: the end of the chat stays at the end, just above the box: last line ends at {last}, box at {box_top}");
    };
    let dir = Dir::new("cover-chat-room");
    let mut rt = chat_open(&dir, Screen::Cover, Data::Busy, false, "a", Chat::Long);
    check(&rt, false, "at rest");
    rt.set_keyboard_inset(300.0);
    settle(&mut rt);
    check(&rt, true, "with the keyboard up");
    rt.set_keyboard_inset(0.0);
    settle(&mut rt);
    check(&rt, false, "after the keyboard goes");
    let draft = (0..12).map(|i| format!("Line {i} of a long draft about the folded cover.")).collect::<Vec<_>>().join("\n");
    rt.update(move |s, _| crate::ui::paste::set_composer(s, &draft));
    settle(&mut rt);
    check(&rt, true, "with a tall draft");
    rt.update(|s, _| crate::ui::paste::set_composer(s, ""));
    settle(&mut rt);
    check(&rt, false, "after the draft is cleared");
}

#[test]
fn nothing_from_a_chat_shows_below_its_message_box() {
    if !isolated("phone_pages::nothing_from_a_chat_shows_below_its_message_box") {
        return;
    }
    form::follow_width();
    for scale in [None, Some(1.6)] {
        crate::look::hold_text_scale(scale);
        for screen in Screen::ALL {
            let dir = Dir::new("chat-below-box");
            let mut rt = chat_open(&dir, screen, Data::Busy, false, "a", Chat::Long);
            for at in ["end", "start"] {
                if at == "start" {
                    rt.update(|_, tx| tx.scroll_to_y("transcript-a", 0.0));
                    for _ in 0..60 {
                        rt.frame(DT);
                    }
                }
                let view = rt.presented("transcript-a").expect("the chat is on screen").0;
                let boxed = rt.presented("composer-box").expect("the message box is on screen").0;
                assert!(view[1] + view[3] <= boxed[1] + boxed[3] - agenthail_ui::theme::radius::CARD + 0.5, "{} at {scale:?}, {at}: the chat ends above the box's rounded bottom corners: chat {view:?}, box {boxed:?}", screen.name());
            }
        }
    }
    crate::look::release_text_scale();
}

#[test]
fn a_chat_on_touch_fades_under_its_header_and_leaves_room_above_its_box() {
    if !isolated("phone_pages::a_chat_on_touch_fades_under_its_header_and_leaves_room_above_its_box") {
        return;
    }
    form::follow_width();
    for scale in [None, Some(1.6)] {
        crate::look::hold_text_scale(scale);
        for screen in Screen::ALL {
            let at = format!("{} at {scale:?}", screen.name());
            let dir = Dir::new("chat-edges");
            let mut rt = chat_open(&dir, screen, Data::Busy, false, "a", Chat::Long);
            let all = rt.elements();
            let view = rt.presented("transcript-a").expect("the chat is on screen").0;
            let fade = all.iter().position(|e| !e.exiting && e.key.as_deref() == Some("chat-top-fade")).unwrap_or_else(|| panic!("{at}: the chat fades under its header"));
            let f = all[fade].rect;
            assert!((f[1] - view[1]).abs() < 0.5 && f[3] >= 20.0 && f[2] >= view[2].min(f[2]) - 0.5, "{at}: the fade runs along the chat's top edge: {f:?} on {view:?}");
            let under = all.iter().enumerate().filter(|(i, e)| *i > fade && !e.exiting && e.text.is_some() && e.path.contains("/rows-a/") && e.rect[1] < f[1] + f[3]).count();
            assert_eq!(under, 0, "{at}: rows passing under the header are drawn beneath the fade");
            let boxed = rt.presented("composer-box").expect("the message box is on screen").0;
            let last = all.iter().filter(|e| !e.exiting && e.text.is_some() && e.path.contains("/rows-a/") && e.rect[1] < view[1] + view[3]).map(|e| e.rect[1] + e.rect[3]).fold(0.0, f32::max);
            assert!(last <= boxed[1] - 20.0, "{at}: the last line has room above the box: line ends {last}, box at {}", boxed[1]);
            rt.update(|_, tx| tx.scroll_to_y("transcript-a", 0.0));
            for _ in 0..60 {
                rt.frame(DT);
            }
            let first = top_of(&rt, "Question 0").expect("scrolled to its start, the first message is in view");
            assert!(first >= f[1] + f[3] - 0.5, "{at}: at the start, the first message sits below the fade: {first}");
        }
    }
    crate::look::release_text_scale();
}

#[test]
fn the_message_box_on_touch_starts_its_words_at_16_and_keeps_its_buttons_apart_at_every_text_size() {
    if !isolated("phone_pages::the_message_box_on_touch_starts_its_words_at_16_and_keeps_its_buttons_apart_at_every_text_size") {
        return;
    }
    form::follow_width();
    for scale in [None, Some(1.6)] {
        crate::look::hold_text_scale(scale);
        for screen in Screen::ALL {
            for kind in [Chat::Long, Chat::Keyboard] {
                let at = format!("{} at {scale:?}, draft {}", screen.name(), kind == Chat::Keyboard);
                let dir = Dir::new("chat-box");
                let rt = chat_open(&dir, screen, Data::LongName, false, "a", kind);
                let all = rt.elements();
                let boxed = rt.presented("composer-box").expect("the message box is on screen").0;
                let words = if kind == Chat::Keyboard { "composer" } else { "composer-hint" };
                let w = rt.presented(words).unwrap_or_else(|| panic!("{at}: {words} is shown")).0;
                assert!((w[0] - boxed[0] - agenthail_ui::theme::space::S16).abs() < 0.5, "{at}: {words} starts 16 in from the box: {w:?} in {boxed:?}");
                let disc = |name: &str| all.iter().find(|e| !e.exiting && e.path.ends_with(&format!("/{name}/#0"))).unwrap_or_else(|| panic!("{at}: {name} is shown")).rect;
                let (stop, send) = (disc("stop"), disc("send"));
                assert!(send[0] - (stop[0] + stop[2]) >= agenthail_ui::theme::space::S8, "{at}: Stop and Send stand apart: {stop:?} {send:?}");
                for d in [stop, send] {
                    assert!(d[1] >= boxed[1] + agenthail_ui::theme::space::S4 - 0.5 && d[1] + d[3] <= boxed[1] + boxed[3] - agenthail_ui::theme::space::S4 + 0.5, "{at}: the box grows around its buttons: {d:?} in {boxed:?}");
                }
            }
        }
    }
    crate::look::release_text_scale();
}

#[test]
fn a_lead_chat_on_the_folded_cover_measures_its_room_to_the_message_box_not_the_crew_line() {
    if !isolated("phone_pages::a_lead_chat_on_the_folded_cover_measures_its_room_to_the_message_box_not_the_crew_line") {
        return;
    }
    form::follow_width();
    let clock_left = COVER.0 - CLOCK;
    let dir = Dir::new("cover-lead-room");
    let mut rt = super::lead_chat::lead_chat(&dir, json!({}), true, COVER);
    Screen::Cover.shape(&mut rt);
    rt.update(|s, _| {
        crate::load_pane(s, "lead");
        if let Some(pane) = s.panes.get_mut("lead") {
            pane.transcript.prepend(chat(Chat::Long));
            pane.rebuild(&mut 0);
        }
    });
    let settle = |rt: &mut Runtime<App>| {
        for _ in 0..60 {
            rt.frame(DT);
        }
    };
    settle(&mut rt);
    let line = rt.presented("lead-line").expect("the crew line sits over the box").0;
    let bottom = form::clock_bottom();
    let wide = |rt: &Runtime<App>| rt.elements().into_iter().any(|e| !e.exiting && e.text.is_some() && e.path.contains("/rows-lead/") && e.rect[1] + e.rect[3] > bottom && e.rect[0] + e.rect[2] > clock_left + 0.5);
    let box_top = |rt: &Runtime<App>| rt.presented("composer-box").expect("the message box is on screen").0[1];
    let mut keyboard = 0.0;
    for (room, full) in [(210.0, true), (190.0, false)] {
        for _ in 0..6 {
            keyboard += box_top(&rt) - (bottom + room);
            rt.set_keyboard_inset(keyboard);
            settle(&mut rt);
        }
        let now = box_top(&rt);
        assert!((now - bottom - room).abs() < 1.0, "the box sits {room} below the clock: {now}");
        assert!(line[3] > 0.0 && now - line[3] - bottom < 200.0 || !full, "the crew line reaches inside 200 of the clock");
        assert_eq!(wide(&rt), full, "with {room} between the clock and the box, the chat {}", if full { "uses the full width" } else { "stays beside the clock" });
    }
}

fn drag(rt: &mut Runtime<App>, from: (f32, f32), to: (f32, f32), mut frame: impl FnMut(&mut Runtime<App>)) {
    rt.touch(8, rune::TouchPhase::Started, from.0, from.1, 0.0);
    for i in 1..=20 {
        let t = i as f32 / 20.0;
        rt.touch(8, rune::TouchPhase::Moved, from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t, 0.05 * i as f64);
        frame(rt);
    }
    rt.touch(8, rune::TouchPhase::Ended, to.0, to.1, 1.1);
    for _ in 0..30 {
        frame(rt);
    }
}

fn wide_parts(rt: &Runtime<App>) -> ([f32; 4], [f32; 4], [f32; 4], [f32; 4]) {
    let all = rt.elements();
    let find = |part: &str, inner: bool| all.iter().filter(|e| !e.exiting && e.path.contains("/rows-a/") && e.path.contains(part)).find(|e| if inner { e.path.ends_with("/th") || e.text.as_deref().is_some_and(|t| t.starts_with("let width")) } else { e.path.ends_with(part) }).map(|e| e.rect).unwrap_or_else(|| panic!("{part} is on screen"));
    (find("/b1/scroll", false), find("/b1/scroll", true), find("/b3/scroll", false), find("/b3/scroll", true))
}

fn pulls_page(rt: &mut Runtime<App>, from: (f32, f32), to: f32) -> bool {
    rt.touch(6, rune::TouchPhase::Started, from.0, from.1, 0.0);
    for i in 1..=10 {
        rt.touch(6, rune::TouchPhase::Moved, from.0 + (to - from.0) * i as f32 / 10.0, from.1, 0.05 * i as f64);
        rt.frame(DT);
        rt.frame(DT);
    }
    let sliding = crate::shell::swipe::sliding(&rt.state);
    rt.touch(6, rune::TouchPhase::Ended, to, from.1, 0.6);
    for _ in 0..40 {
        rt.frame(DT);
    }
    sliding
}

#[test]
fn a_rightward_drag_on_a_wide_block_scrolls_it_and_only_the_edge_or_a_block_that_fits_goes_back() {
    if !isolated("phone_pages::a_rightward_drag_on_a_wide_block_scrolls_it_and_only_the_edge_or_a_block_that_fits_goes_back") {
        return;
    }
    form::follow_width();
    for screen in [Screen::Phone, Screen::Cover] {
        for part in ["table", "code"] {
            let dir = Dir::new("chat-wide-back");
            let mut rt = chat_open(&dir, screen, Data::Busy, false, "a", Chat::Wide);
            let (table, header, code, line) = wide_parts(&rt);
            let (block, inner) = if part == "code" { (code, line) } else { (table, header) };
            let y = block[1] + block[3] / 2.0;
            let mid = block[0] + block[2] / 2.0;
            assert!(!pulls_page(&mut rt, (mid, y), mid + 120.0), "{}: a rightward drag on the {part} at its left end does not go back", screen.name());
            let now = if part == "code" { wide_parts(&rt).3 } else { wide_parts(&rt).1 };
            assert!((now[0] - inner[0]).abs() < 1.0 && matches!(rt.state.route(), Some(Route::Session { .. })), "{}: the {part} stays at its left end in the chat", screen.name());
            assert!(!rt.state.open.iter().any(|k| k.starts_with("tools:")), "{}: a rightward drag on the {part} is not a tap, so the message's actions stay closed", screen.name());
            assert!(pulls_page(&mut rt, (10.0, y), 130.0), "{}: a drag from within 24 of the edge over the {part} goes back", screen.name());
        }
        let dir = Dir::new("chat-fits-back");
        let mut rt = chat_open(&dir, screen, Data::Busy, false, "a", Chat::Long);
        let all = rt.elements();
        let fits = all.iter().find(|e| !e.exiting && e.path.contains("/item:a5/") && e.path.ends_with("/b2/scroll")).map(|e| e.rect);
        let header = all.iter().find(|e| !e.exiting && e.path.contains("/item:a5/") && e.path.contains("/b2/scroll/") && e.path.ends_with("/th")).map(|e| e.rect);
        if let (Some(fits), Some(header)) = (fits, header) {
            assert!(header[2] <= fits[2] + 0.5, "{}: the short table fits its box: {header:?} in {fits:?}", screen.name());
            let y = fits[1] + fits[3] / 2.0;
            let mid = fits[0] + fits[2] / 2.0;
            assert!(pulls_page(&mut rt, (mid, y), mid + 120.0), "{}: a block that fits has nothing to scroll, so the drag goes back", screen.name());
        } else {
            panic!("{}: a block that fits is on screen", screen.name());
        }
    }
}

#[test]
fn a_wide_table_and_a_long_code_line_on_a_phone_scroll_sideways_instead_of_wrapping() {
    if !isolated("phone_pages::a_wide_table_and_a_long_code_line_on_a_phone_scroll_sideways_instead_of_wrapping") {
        return;
    }
    form::follow_width();
    for screen in [Screen::Phone, Screen::Cover] {
        let dir = Dir::new("chat-wide");
        let mut rt = chat_open(&dir, screen, Data::Busy, false, "a", Chat::Wide);
        let (table, header, code, line) = wide_parts(&rt);
        assert!(line[3] < 30.0 && line[2] > code[2], "{}: the code line stays on one line and runs past its block: {line:?} in {code:?}", screen.name());
        assert!(header[2] > table[2], "{}: the table keeps its columns and runs past the chat: {header:?} in {table:?}", screen.name());
        for (block, inner, name) in [(code, line, "code"), (table, header, "table")] {
            let y = block[1] + block[3] / 2.0;
            drag(&mut rt, (block[0] + block[2] - 30.0, y), (block[0] + 40.0, y), |rt| {
                rt.frame(DT);
            });
            let moved = if name == "code" { wide_parts(&rt).3 } else { wide_parts(&rt).1 };
            assert!(moved[0] < inner[0] - 60.0, "{}: a sideways drag on the {name} scrolls it: {inner:?} -> {moved:?}", screen.name());
            assert!(rt.presented("transcript-a").is_some() && matches!(rt.state.route(), Some(Route::Session { .. })), "{}: the drag stays in the chat", screen.name());
            assert!(!rt.state.open.iter().any(|k| k.starts_with("tools:")), "{}: a sideways drag on the {name} is not a tap, so the message's actions stay closed", screen.name());
        }
    }
}

fn middle_row(rt: &Runtime<App>, list: &str, rows: &str) -> Option<String> {
    let view = rt.presented(list)?.0;
    let mid = view[1] + view[3] / 2.0;
    rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(rows) && e.key.as_deref().is_some_and(|k| k.starts_with("item:")) && e.rect[1] <= mid && e.rect[1] + e.rect[3] >= mid).find_map(|e| e.key)
}

fn row_in_view(rt: &Runtime<App>, list: &str, key: &str) -> bool {
    let Some(view) = rt.presented(list).map(|v| v.0) else { return false };
    rt.elements().into_iter().any(|e| !e.exiting && e.key.as_deref() == Some(key) && e.rect[1] < view[1] + view[3] - 20.0 && e.rect[1] + e.rect[3] > view[1] + 20.0)
}

fn reshape<S: 'static>(rt: &mut Runtime<S>, to: Screen) {
    rt.set_viewport(to.size(), 1.0);
    to.shape(rt);
    for _ in 0..60 {
        rt.frame(DT);
    }
}

#[test]
fn a_chat_keeps_its_place_through_a_fold_and_a_turn() {
    if !isolated("phone_pages::a_chat_keeps_its_place_through_a_fold_and_a_turn") {
        return;
    }
    form::follow_width();
    for (from, to) in [(Screen::Upright, Screen::Cover), (Screen::Cover, Screen::Upright), (Screen::Upright, Screen::Sideways), (Screen::Phone, Screen::Upright)] {
        for back in [500.0, 0.0, -1.0] {
            let at = format!("{} -> {} -> {}, {back} up", from.name(), to.name(), from.name());
            let dir = Dir::new("chat-place");
            let mut rt = chat_open(&dir, from, Data::Busy, false, "a", Chat::Long);
            if back >= 0.0 {
                let end = offset(&rt);
                let y = if back > 0.0 { end - back } else { 60.0 };
                rt.update(move |_, tx| tx.scroll_to_y("transcript-a", y));
                for _ in 0..60 {
                    rt.frame(DT);
                }
                let row = middle_row(&rt, "transcript-a", "/rows-a/").unwrap_or_else(|| panic!("{at}: a message is in the middle of the chat"));
                rt.update(|s, _| crate::over::nav::catalog(s));
                rt.frame(DT);
                for screen in [to, from] {
                    reshape(&mut rt, screen);
                    assert!(row_in_view(&rt, "transcript-a", &row), "{at}: {row} stays in view on the {}", screen.name());
                }
            } else {
                for screen in [to, from] {
                    reshape(&mut rt, screen);
                    assert!(rt.presented("jump-to-latest").is_none() && rt.presented("item:a5").is_some(), "{at}: at the end, the chat stays at its end on the {}", screen.name());
                }
            }
        }
    }
}

#[test]
fn a_chat_scrolled_up_after_a_fold_keeps_that_place_through_the_next_fold() {
    if !isolated("phone_pages::a_chat_scrolled_up_after_a_fold_keeps_that_place_through_the_next_fold") {
        return;
    }
    form::follow_width();
    for (from, to) in [(Screen::Upright, Screen::Cover), (Screen::Phone, Screen::Upright), (Screen::Upright, Screen::Sideways)] {
        for how in ["together", "size first", "rest first", "camera late"] {
            let at = format!("{} -> {} -> {}, {how}", from.name(), to.name(), from.name());
            let dir = Dir::new("chat-refold");
            let mut rt = chat_open(&dir, from, Data::Busy, false, "a", Chat::Long);
            rt.update(|s, _| crate::over::nav::catalog(s));
            rt.frame(DT);
            let (w, h) = from.size();
            drag(&mut rt, (w / 2.0, h * 0.3), (w / 2.0, h * 0.7), |rt| {
                rt.frame(DT);
            });
            for _ in 0..60 {
                rt.frame(DT);
            }
            let held = middle_row(&rt, "transcript-a", "/rows-a/").unwrap_or_else(|| panic!("{at}: a message is in the middle of the chat"));
            for screen in [to, from] {
                match how {
                    "size first" => {
                        rt.set_viewport(screen.size(), 1.0);
                        rt.frame(DT);
                        reshape(&mut rt, screen);
                    }
                    "rest first" => {
                        screen.shape(&mut rt);
                        rt.frame(DT);
                        reshape(&mut rt, screen);
                    }
                    _ => reshape(&mut rt, screen),
                }
            }
            if how == "camera late" {
                let island = DisplayFeature::fold([from.size().0 / 2.0 - 63.0, 11.0, 126.0, 37.0], DisplayFeatureOrientation::Vertical, DisplayFeatureState::Flat).with_occlusion(rune::DisplayFeatureOcclusion::Full);
                rt.set_display_features([island]);
                for _ in 0..30 {
                    rt.frame(DT);
                }
            }
            for _ in 0..3 {
                drag(&mut rt, (w / 2.0, h * 0.3), (w / 2.0, h * 0.7), |rt| {
                    rt.frame(DT);
                });
            }
            for _ in 0..60 {
                rt.frame(DT);
            }
            assert!(rt.presented("jump-to-latest").is_some(), "{at}: scrolled up, away from the end");
            let row = middle_row(&rt, "transcript-a", "/rows-a/").unwrap_or_else(|| panic!("{at}: a message is in the middle of the chat"));
            for screen in [to, from] {
                reshape(&mut rt, screen);
                assert!(row_in_view(&rt, "transcript-a", &row), "{at}: {row} stays in view on the {}", screen.name());
                assert!(held == row || middle_row(&rt, "transcript-a", "/rows-a/").as_ref() != Some(&held), "{at}: the chat shows {row}, not {held} from the fold before, on the {}", screen.name());
            }
        }
    }
}

#[test]
fn turning_a_chat_scrolled_up_never_shows_a_frame_of_its_end() {
    if !isolated("phone_pages::turning_a_chat_scrolled_up_never_shows_a_frame_of_its_end") {
        return;
    }
    form::follow_width();
    for (from, to) in [(Screen::Phone, Screen::Sideways), (Screen::Upright, Screen::Sideways), (Screen::Upright, Screen::Cover)] {
        let dir = Dir::new("chat-turn-frames");
        let mut rt = chat_open(&dir, from, Data::Busy, false, "a", Chat::Long);
        rt.update(|s, _| crate::over::nav::catalog(s));
        rt.frame(DT);
        let (w, h) = from.size();
        for _ in 0..3 {
            drag(&mut rt, (w / 2.0, h * 0.3), (w / 2.0, h * 0.7), |rt| {
                rt.frame(DT);
            });
        }
        for _ in 0..60 {
            rt.frame(DT);
        }
        let row = middle_row(&rt, "transcript-a", "/rows-a/").expect("a message is in the middle of the chat");
        for screen in [to, from] {
            rt.set_viewport(screen.size(), 1.0);
            screen.shape(&mut rt);
            for frame in 0..30 {
                rt.frame(DT);
                let end = rt.elements().into_iter().any(|e| !e.exiting && e.key.as_deref() == Some("item:a5") && rt.presented("transcript-a").is_some_and(|v| e.rect[1] < v.0[1] + v.0[3]));
                assert!(!end || row_in_view(&rt, "transcript-a", &row), "{} -> {}: frame {frame} shows the chat's end instead of {row}", from.name(), screen.name());
            }
            assert!(row_in_view(&rt, "transcript-a", &row), "{} -> {}: {row} is in view", from.name(), screen.name());
        }
    }
}

#[test]
fn box_corner_shot() {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated("phone_pages::box_corner_shot") {
        return;
    }
    let Some(mut shots) = Shots::new() else { return };
    form::follow_width();
    as_phone();
    for (look, dark) in [("dark", true), ("light", false)] {
        for screen in Screen::ALL {
            let dir = Dir::new("box-corner");
            let mut rt = chat_open(&dir, screen, Data::Busy, dark, "a", Chat::Long);
            rt.set_keyboard_inset(0.0);
            for _ in 0..60 {
                rt.frame(DT);
            }
            let end = offset(&rt);
            for d in [8.0, 16.0, 24.0] {
                rt.update(move |_, tx| tx.scroll_to_y("transcript-a", end - d));
                for _ in 0..30 {
                    rt.frame(DT);
                }
                shots.take(&mut rt, screen.size(), &format!("corner-{}-{look}-{d}", screen.name()));
            }
        }
    }
}

fn keyed_at_middle(rt: &Runtime<App>, list: &str) -> Option<String> {
    let view = rt.presented(list)?.0;
    let mid = view[1] + view[3] / 2.0;
    let inside = format!("/{list}/");
    rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(&inside) && e.key.is_some() && e.rect[3] > 0.0 && e.rect[1] <= mid && e.rect[1] + e.rect[3] >= mid).min_by(|a, b| a.rect[3].total_cmp(&b.rect[3])).and_then(|e| e.key)
}

#[test]
fn a_project_page_keeps_its_place_after_going_back_and_through_a_fold() {
    if !isolated("phone_pages::a_project_page_keeps_its_place_after_going_back_and_through_a_fold") {
        return;
    }
    form::follow_width();
    let settle = |rt: &mut Runtime<App>| {
        for _ in 0..60 {
            rt.frame(DT);
        }
    };
    for screen in [Screen::Cover, Screen::Upright] {
        let dir = Dir::new("page-place");
        let mut rt = opened(&dir, screen.size(), |rt| screen.shape(rt), Data::Busy, false);
        rt.update(|_, tx| tx.scroll_to_y("board", 300.0));
        settle(&mut rt);
        let row = keyed_at_middle(&rt, "board").unwrap_or_else(|| panic!("{}: a row is in the middle of the page", screen.name()));
        let y = |rt: &Runtime<App>, row: &str| rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(row) && e.path.contains("/board/")).map(|e| e.rect[1]);
        let before = y(&rt, &row).expect("the row is on screen");
        assert!(rt.scroll_offset_f64("board").is_some_and(|o| o.1 > 200.0), "{}: the page scrolled down", screen.name());
        rt.update(|s, _| crate::over::nav::go(s, Route::session("a")));
        settle(&mut rt);
        rt.update(|s, _| {
            crate::over::nav::back(s);
        });
        settle(&mut rt);
        let after = y(&rt, &row);
        assert!(after.is_some_and(|after| (after - before).abs() < 2.0), "{}: after going back from a chat, {row} is where it was: {before} -> {after:?}", screen.name());
        let other = if matches!(screen, Screen::Cover) { Screen::Upright } else { Screen::Cover };
        for to in [other, screen] {
            reshape(&mut rt, to);
            assert!(row_in_view(&rt, "board", &row), "{} -> {}: {row} stays on screen", screen.name(), to.name());
        }
        rt.update(|s, _| crate::over::nav::go(s, Route::session("a")));
        settle(&mut rt);
        rt.update(|s, _| crate::over::nav::go(s, Route::project("p1")));
        settle(&mut rt);
        assert!(rt.scroll_offset_f64("board").is_some_and(|o| o.1 < 1.0), "{}: opened again rather than gone back to, the page starts at its top", screen.name());
    }
}

fn fling(rt: &mut Runtime<App>, from: (f32, f32), by: f32) {
    rt.touch(9, rune::TouchPhase::Started, from.0, from.1, 0.0);
    for i in 1..=6 {
        rt.touch(9, rune::TouchPhase::Moved, from.0, from.1 + by * i as f32 / 6.0, 0.012 * i as f64);
        rt.frame(DT);
    }
    rt.touch(9, rune::TouchPhase::Ended, from.0, from.1 + by, 0.08);
    for _ in 0..3 {
        rt.frame(DT);
    }
}

fn shape_arrives(rt: &mut Runtime<App>, screen: Screen, how: &str) {
    match how {
        "size first" => {
            rt.set_viewport(screen.size(), 1.0);
            rt.frame(DT);
            screen.shape(rt);
        }
        "clock first" => {
            screen.shape(rt);
            rt.frame(DT);
            rt.set_viewport(screen.size(), 1.0);
        }
        _ => {
            rt.set_viewport(screen.size(), 1.0);
            screen.shape(rt);
        }
    }
    for _ in 0..60 {
        rt.frame(DT);
    }
}

#[test]
fn folding_or_turning_while_a_flicked_list_still_glides_keeps_the_row_on_screen_then() {
    if !isolated("phone_pages::folding_or_turning_while_a_flicked_list_still_glides_keeps_the_row_on_screen_then") {
        return;
    }
    form::follow_width();
    let work = Route::Project { key: "p1".into(), view: agenthail_ui::nav::ProjectView::Work };
    for (from, to) in [(Screen::Upright, Screen::Cover), (Screen::Cover, Screen::Upright), (Screen::Phone, Screen::Sideways)] {
        for how in ["together", "size first", "clock first"] {
            for page in ["chat", "work"] {
                let at = format!("{page} {} -> {}, {how}", from.name(), to.name());
                let dir = Dir::new("fling-fold");
                let (w, h) = from.size();
                let (mut rt, list, by) = if page == "chat" {
                    let mut rt = chat_open(&dir, from, Data::Busy, false, "a", Chat::Long);
                    rt.update(|s, _| crate::over::nav::catalog(s));
                    rt.frame(DT);
                    (rt, "transcript-a", h * 0.4)
                } else {
                    let mut rt = opened(&dir, from.size(), |rt| from.shape(rt), Data::Busy, false);
                    let go = work.clone();
                    rt.update(move |s, _| crate::over::nav::go(s, go));
                    for _ in 0..60 {
                        rt.frame(DT);
                    }
                    (rt, "lanes", -h * 0.4)
                };
                if page == "chat" {
                    drag(&mut rt, (w / 2.0, h * 0.3), (w / 2.0, h * 0.7), |rt| {
                        rt.frame(DT);
                    });
                }
                fling(&mut rt, (w / 2.0, h * 0.5 - by / 2.0), by);
                let before = rt.scroll_offset_f64(list).map(|o| o.1);
                rt.frame(DT);
                assert!(rt.scroll_offset_f64(list).map(|o| o.1) != before, "{at}: the list still glides when the shape changes");
                let row = if page == "chat" { middle_row(&rt, list, "/rows-a/") } else { keyed_at_middle(&rt, list) }.unwrap_or_else(|| panic!("{at}: a row is on screen"));
                shape_arrives(&mut rt, to, how);
                assert!(row_in_view(&rt, list, &row), "{at}: {row}, on screen when the shape changed, stays on screen");
            }
        }
    }
}

#[test]
fn a_page_cut_short_by_another_shape_comes_back_to_where_it_was_last_scrolled() {
    if !isolated("phone_pages::a_page_cut_short_by_another_shape_comes_back_to_where_it_was_last_scrolled") {
        return;
    }
    form::follow_width();
    let work = Route::Project { key: "p1".into(), view: agenthail_ui::nav::ProjectView::Work };
    let (from, to) = (Screen::Upright, Screen::Cover);
    for how in ["together", "size first", "clock first"] {
        let at = format!("{} -> {} -> {}, {how}", from.name(), to.name(), from.name());
        let dir = Dir::new("cut-short");
        let mut rt = opened(&dir, from.size(), |rt| from.shape(rt), Data::Busy, false);
        let go = work.clone();
        rt.update(move |s, _| crate::over::nav::go(s, go));
        for _ in 0..60 {
            rt.frame(DT);
        }
        let (w, h) = from.size();
        for _ in 0..6 {
            drag(&mut rt, (w * 0.4, h * 0.8), (w * 0.4, h * 0.3), |rt| {
                rt.frame(DT);
            });
        }
        for _ in 0..60 {
            rt.frame(DT);
        }
        let left = rt.scroll_offset_f64("lanes").expect("the page scrolls").1;
        shape_arrives(&mut rt, to, how);
        let there = rt.scroll_offset_f64("lanes").expect("the page scrolls").1;
        assert!(there < left - 1.0, "{at}: the page ends sooner on the {}: {there} vs {left}", to.name());
        shape_arrives(&mut rt, from, how);
        let back = rt.scroll_offset_f64("lanes").expect("the page scrolls").1;
        assert!((back - left).abs() < 1.0, "{at}: the page comes back where it was left: {left} -> {back}");
        drag(&mut rt, (w * 0.4, h * 0.3), (w * 0.4, h * 0.6), |rt| {
            rt.frame(DT);
        });
        for _ in 0..60 {
            rt.frame(DT);
        }
        let later = rt.scroll_offset_f64("lanes").expect("the page scrolls").1;
        assert!(later < left - 100.0, "{at}: scrolled up by hand: {left} -> {later}");
        shape_arrives(&mut rt, to, how);
        shape_arrives(&mut rt, from, how);
        let again = rt.scroll_offset_f64("lanes").expect("the page scrolls").1;
        assert!((again - later).abs() < 1.0, "{at}: the page comes back where it was last scrolled to, not where it was before: {later} -> {again}");
    }
}

fn page_at(dir: &Dir, screen: Screen, route: &Route) -> Runtime<App> {
    let mut rt = opened(dir, screen.size(), |rt| screen.shape(rt), Data::Busy, false);
    let go = route.clone();
    rt.update(move |s, _| crate::over::nav::go(s, go));
    for _ in 0..60 {
        rt.frame(DT);
    }
    rt
}

#[test]
fn folding_and_unfolding_five_times_without_a_touch_leaves_a_page_exactly_where_it_was() {
    if !isolated("phone_pages::folding_and_unfolding_five_times_without_a_touch_leaves_a_page_exactly_where_it_was") {
        return;
    }
    form::follow_width();
    let pages = [(Route::project("p1"), "board"), (Route::Project { key: "p1".into(), view: agenthail_ui::nav::ProjectView::Work }, "lanes")];
    for (route, list) in pages {
        for (from, to) in [(Screen::Upright, Screen::Cover), (Screen::Cover, Screen::Upright)] {
            for how in ["together", "size first", "clock first"] {
                let at = format!("{list} {} <-> {}, {how}", from.name(), to.name());
                let dir = Dir::new("no-drift");
                let mut rt = page_at(&dir, from, &route);
                let (w, h) = from.size();
                drag(&mut rt, (w * 0.4, h * 0.75), (w * 0.4, h * 0.45), |rt| {
                    rt.frame(DT);
                });
                for _ in 0..60 {
                    rt.frame(DT);
                }
                let left = rt.scroll_offset_f64(list).expect("the page scrolls").1;
                assert!(left > 50.0, "{at}: scrolled part way down: {left}");
                for _ in 0..5 {
                    shape_arrives(&mut rt, to, how);
                    shape_arrives(&mut rt, from, how);
                }
                let back = rt.scroll_offset_f64(list).expect("the page scrolls").1;
                assert!((back - left).abs() < 0.5, "{at}: five folds later the page is where it was: {left} -> {back}");
            }
        }
    }
}

#[test]
fn a_finger_scroll_while_a_fold_settles_wins_over_the_kept_place() {
    if !isolated("phone_pages::a_finger_scroll_while_a_fold_settles_wins_over_the_kept_place") {
        return;
    }
    form::follow_width();
    let work = Route::Project { key: "p1".into(), view: agenthail_ui::nav::ProjectView::Work };
    for (from, to) in [(Screen::Upright, Screen::Cover), (Screen::Cover, Screen::Upright)] {
        let at = format!("{} -> {}", from.name(), to.name());
        let dir = Dir::new("settling-scroll");
        let mut rt = page_at(&dir, from, &work);
        let (w, h) = from.size();
        drag(&mut rt, (w * 0.4, h * 0.75), (w * 0.4, h * 0.45), |rt| {
            rt.frame(DT);
        });
        for _ in 0..60 {
            rt.frame(DT);
        }
        let kept = rt.scroll_offset_f64("lanes").expect("the page scrolls").1;
        rt.set_viewport(to.size(), 1.0);
        rt.frame(DT);
        rt.frame(DT);
        let (w, h) = to.size();
        let (x, top, bottom) = (w * 0.4, h * 0.35, h * 0.8);
        rt.touch(8, rune::TouchPhase::Started, x, bottom, 5.0);
        for i in 1..=20 {
            let y = bottom + (top - bottom) * i as f32 / 20.0;
            rt.touch(8, rune::TouchPhase::Moved, x, y, 5.0 + 0.05 * i as f64);
            rt.frame(DT);
            if i == 8 {
                to.shape(&mut rt);
                rt.frame(DT);
                rt.frame(DT);
            }
        }
        let held = rt.scroll_offset_f64("lanes").expect("the page scrolls").1;
        rt.touch(8, rune::TouchPhase::Ended, x, top, 6.1);
        for _ in 0..60 {
            rt.frame(DT);
        }
        let now = rt.scroll_offset_f64("lanes").expect("the page scrolls").1;
        assert!(held > kept + 100.0, "{at}: the finger moved the page on from its kept place: {kept} -> {held}");
        assert!(now > held - 1.0, "{at}: the page stays where the finger took it, not pulled back to {kept}: {held} -> {now}");
    }
}

fn settings_over(size: (f32, f32), screen: Screen) -> Runtime<crate::settings::Prefs> {
    let mut prefs = rune::App::new(crate::settings::app()).headless_runtime(size, rune::Env { system_dark: false, scale: 1.0 });
    screen.shape(&mut prefs);
    prefs.update(|s, _| crate::settings::touch::opened(s, None));
    for _ in 0..60 {
        prefs.frame(DT);
    }
    prefs
}

#[test]
fn settings_open_over_a_chat_through_a_turn_leaves_the_chat_on_its_row() {
    if !isolated("phone_pages::settings_open_over_a_chat_through_a_turn_leaves_the_chat_on_its_row") {
        return;
    }
    form::follow_width();
    for (from, to) in [(Screen::Phone, Screen::Sideways), (Screen::Upright, Screen::Cover)] {
        let at = format!("{} -> {}", from.name(), to.name());
        let dir = Dir::new("settings-over");
        let mut rt = chat_open(&dir, from, Data::Busy, false, "a", Chat::Long);
        rt.update(|s, _| crate::over::nav::catalog(s));
        rt.frame(DT);
        let (w, h) = from.size();
        for _ in 0..3 {
            drag(&mut rt, (w / 2.0, h * 0.3), (w / 2.0, h * 0.7), |rt| {
                rt.frame(DT);
            });
        }
        for _ in 0..60 {
            rt.frame(DT);
        }
        let row = middle_row(&rt, "transcript-a", "/rows-a/").unwrap_or_else(|| panic!("{at}: a message is in the middle of the chat"));
        let mut prefs = settings_over(from.size(), from);
        for screen in [to, from] {
            reshape(&mut rt, screen);
            reshape(&mut prefs, screen);
            for _ in 0..10 {
                prefs.frame(DT);
                rt.frame(DT);
            }
            assert!(row_in_view(&rt, "transcript-a", &row), "{at}: with Settings open, the chat keeps {row} in view on the {}", screen.name());
        }
    }
}

fn swipe_back(rt: &mut Runtime<App>, size: (f32, f32), to: f32, mid: impl FnOnce(&Runtime<App>)) {
    let y = size.1 * 0.55;
    rt.touch(4, rune::TouchPhase::Started, 4.0, y, 0.0);
    for i in 1..=20 {
        rt.touch(4, rune::TouchPhase::Moved, 4.0 + (to - 4.0) * i as f32 / 20.0, y, 0.03 * i as f64);
        rt.frame(DT);
    }
    for _ in 0..10 {
        rt.frame(DT);
    }
    mid(rt);
    rt.touch(4, rune::TouchPhase::Ended, to, y, 1.5);
    let started = std::time::Instant::now();
    while crate::shell::swipe::sliding(&rt.state) && started.elapsed() < WAIT {
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    for _ in 0..60 {
        rt.frame(DT);
    }
}

#[test]
fn a_swipe_back_shows_and_lands_on_the_place_the_page_was_left_at() {
    if !isolated("phone_pages::a_swipe_back_shows_and_lands_on_the_place_the_page_was_left_at") {
        return;
    }
    form::follow_width();
    let frames = |rt: &mut Runtime<App>| {
        for _ in 0..60 {
            rt.frame(DT);
        }
    };
    let pages = [
        ("home", Route::Home, "home-page", Some(1.6)),
        ("project", Route::project("p1"), "board", None),
        ("work", Route::Project { key: "p1".into(), view: agenthail_ui::nav::ProjectView::Work }, "lanes", None),
        ("chats", Route::Sessions { filter: Default::default(), project: None }, "sessions", None),
    ];
    for screen in [Screen::Cover, Screen::Phone, Screen::Upright] {
        for (name, route, list, scale) in pages.clone() {
            if name == "home" && matches!(screen, Screen::Upright) {
                continue;
            }
            let at = format!("{} {name}", screen.name());
            match scale {
                Some(scale) => crate::look::hold_text_scale(Some(scale)),
                None => crate::look::release_text_scale(),
            }
            let dir = Dir::new("swipe-place");
            let mut rt = opened(&dir, screen.size(), |rt| screen.shape(rt), if name == "chats" { Data::ManyChats } else { Data::Busy }, false);
            let go = route.clone();
            rt.update(move |s, _| crate::over::nav::go(s, go));
            if name == "chats" {
                rt.update(|s, _| {
                    let ids: Vec<String> = s.ov.d.sessions.iter().map(|x| x.id.clone()).collect();
                    let families: Vec<serde_json::Value> = ids.iter().map(|id| json!({"id": id, "rootId": id, "projectId": "p1", "members": [{"id": id}]})).collect();
                    let view = serde_json::from_value(json!({"projects": [{"id": "p1", "name": "Agenthail Phone", "counts": {"families": ids.len(), "sessions": ids.len()}, "collapsedFamilyIds": ids}], "families": families})).unwrap();
                    let page = feed::listing::Page { sessions: s.ov.d.sessions.to_vec(), view, next: None };
                    crate::over::listing::show(s, feed::listing::Listing::first(page));
                });
            }
            frames(&mut rt);
            let (w, h) = screen.size();
            drag(&mut rt, (w * 0.4, h * 0.75), (w * 0.4, h * 0.45), |rt| {
                rt.frame(DT);
            });
            frames(&mut rt);
            assert!(rt.scroll_offset_f64(list).is_some_and(|o| o.1 > 40.0), "{at}: the page scrolled down");
            let row = keyed_at_middle(&rt, list).unwrap_or_else(|| panic!("{at}: a row is in the middle of the page"));
            let inside = format!("/{list}/");
            let y = move |rt: &Runtime<App>, row: &str| rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(row) && e.path.contains(&inside)).map(|e| e.rect[1]);
            let before = y(&rt, &row).expect("the row is on screen");
            for cancelled in [true, false] {
                rt.update(|s, _| crate::over::nav::go(s, Route::session("a")));
                frames(&mut rt);
                let reach = if cancelled { 40.0 } else { screen.size().0 * 0.8 };
                let (row_mid, y_mid) = (row.clone(), y.clone());
                let at_mid = at.clone();
                swipe_back(&mut rt, screen.size(), reach, move |rt| {
                    if !cancelled {
                        let under = y_mid(rt, &row_mid);
                        assert!(under.is_some_and(|u| (u - before).abs() < 2.0), "{at_mid}: during the swipe the page underneath shows {row_mid} where it was: {before} -> {under:?}");
                    }
                });
                if cancelled {
                    assert!(matches!(rt.state.route(), Some(Route::Session { .. })), "{at}: a swipe let go early stays in the chat");
                    rt.update(|s, _| {
                        crate::over::nav::back(s);
                    });
                    frames(&mut rt);
                }
                assert!(rt.state.route() == Some(&route), "{at} cancelled {cancelled}: back on the page: {:?}", rt.state.route());
                let after = y(&rt, &row);
                assert!(after.is_some_and(|after| (after - before).abs() < 2.0), "{at}: after {}, {row} is where it was: {before} -> {after:?}", if cancelled { "a cancelled swipe and Back" } else { "a swipe back" });
            }
        }
    }
}

#[path = "phone_chat_tests.rs"]
mod chat;
