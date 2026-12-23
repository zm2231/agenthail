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

    fn shape(self, rt: &mut Runtime<App>) {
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
}

#[derive(Clone, Copy, PartialEq)]
enum Then {
    Nothing,
    CatchUp,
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
    for i in 0..12 {
        let taken = if i == 1 { json!("b") } else { json!(null) };
        out.push(json!({"id": format!("p1-W{}", 30 + i), "text": format!("Queued follow-up {} from the visual audit of the installed app on the folding phone", i + 1), "type": if i % 3 == 0 { "bug" } else { "task" }, "priority": format!("P{}", 1 + i % 3), "state": "open", "assignee": taken}));
    }
    for i in 0..4 {
        out.push(json!({"id": format!("p1-W{}", 60 + i), "text": format!("Shipped change {} for the phone layout", i + 1), "type": "task", "priority": "P2", "state": "done", "phase": "ship", "timeline": [{"at": at(60 + i * 40), "actor": "a", "kind": "state", "state": "done", "text": "done"}]}));
    }
    serde_json::Value::Array(out)
}

const LONG_NAME: &str = "The phone and folding phone layout audit for the installed app";

fn opened(dir: &Dir, size: (f32, f32), shape: impl FnOnce(&mut Runtime<App>), data: Data, dark: bool) -> Runtime<App> {
    let lead_extra = match data {
        Data::LeadWorking => json!({"name": "Product lead", "status": "busy", "display": {"kind": "working", "label": "Working"}, "endTurn": {"headline": "Moving the usage meters into the status menu, then checking the folded cover"}}),
        Data::LeadIdle => json!({"name": "Product lead"}),
        _ => json!({"name": "Product lead", "attention": {"kind": "question", "reason": "Which layout should the folded cover use?"}}),
    };
    let crew = || vec![session("a", 2, json!({"name": "fe-project-page", "status": "busy", "display": {"kind": "working", "label": "Working"}})), session("b", 9, json!({"name": "phone-swipe-back"}))];
    let sessions = match data {
        Data::Empty | Data::Loading | Data::Failed => vec![session("x", 0, json!({"name": "Product lead"}))],
        Data::NoLead => crew(),
        _ => [vec![session("x", 0, lead_extra)], crew()].concat(),
    };
    let mut raw = recorded(1, sessions);
    raw.projects[0].display_name = if data == Data::LongName { LONG_NAME.into() } else { "Agenthail Phone".into() };
    raw.projects[0].ledger_key = "shared:p1".into();
    if data != Data::NoLead {
        raw.projects[0].coordinators = serde_json::from_value(json!([{"name": "x", "sessionId": "x", "surface": "claude"}])).unwrap();
    }
    if !matches!(data, Data::Empty | Data::Loading | Data::Failed) {
        raw.ledgers.insert("p1".into(), serde_json::from_value(items(data)).unwrap());
    }
    let mut app = crate::empty(Overview::recorded(raw), false);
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
            rt.update(move |s, _| drop(s.ov.d.rows.insert("p1".into(), r)));
        }
        rt.frame(DT);
    }
    rt
}

fn then(rt: &mut Runtime<App>, then: Then, keyboard: f32) {
    match then {
        Then::Nothing => {}
        Then::CatchUp => rt.update(|s, _| {
            let mut b = crate::over::inbox::BriefState::default();
            b.asking = true;
            s.ov.inbox.briefs.insert("p1".into(), b);
        }),
        Then::Changes => {
            rt.update(|s, _| drop(s.ov.open_lanes.insert("p1/digest-all".into())));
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

    fn take(&mut self, rt: &mut Runtime<App>, size: (f32, f32), name: &str) {
        let target = rune::render::Offscreen::new(&self.gpu.device, size.0 as u32, size.1 as u32);
        rt.settle_all();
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
    let small = [Screen::Cover, Screen::Phone];
    phone(&mut shots, &Screen::ALL, Data::Busy, Then::Nothing, "busy");
    phone(&mut shots, &Screen::ALL, Data::Empty, Then::Nothing, "empty");
    for (data, tag) in [(Data::LeadWorking, "lead-working"), (Data::LeadIdle, "lead-idle"), (Data::NoLead, "no-lead"), (Data::Loading, "loading"), (Data::Failed, "failed"), (Data::LongName, "long-name")] {
        phone(&mut shots, &small, data, Then::Nothing, tag);
    }
    phone(&mut shots, &small, Data::Busy, Then::CatchUp, "catch-me-up");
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
        }
    }
}
