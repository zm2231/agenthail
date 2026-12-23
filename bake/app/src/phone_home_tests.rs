use agenthail_ui::form;

use super::super::phone::*;
use super::*;

fn placed(mut rt: Runtime<App>, screen: Screen) -> Runtime<App> {
    screen.shape(&mut rt);
    rt.update(|s, _| crate::shell::narrow::launched(s));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Home));
    for _ in 0..60 {
        rt.frame(DT);
    }
    rt
}

struct Handset;

impl feed::platform::Platform for Handset {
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

fn on_a_phone() {
    form::follow_width();
    let _ = feed::platform::install(Box::new(Handset));
}

fn chat(id: &str, project: &str, name: &str, minutes: u64, doing: Option<&str>, last: &str) -> Session {
    let mut row = json!({"name": name, "status": "idle", "project": {"id": project, "name": project}, "endTurn": {"headline": last}});
    if let Some(doing) = doing {
        row["status"] = json!("busy");
        row["display"] = json!({"kind": "working", "label": "Working", "detail": doing});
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
    let scene = match which {
        State::Busy => day(),
        State::Crowded => crowded(),
        State::Nothing => Scene { decisions: Some(Vec::new()), ..day() },
        State::NoProjects => Scene { decisions: Some(Vec::new()), ..none() },
        State::FirstLoad => none(),
        State::Failed => Scene { decisions: None, ..day() },
        State::LastSeen => as_of_now(Scene { decisions: None, ..day() }),
        State::Offline => as_of_now(day()),
    };
    let mut scene = scene;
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

fn typing(rt: &mut Runtime<App>, screen: Screen) {
    let key = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.key).find(|k| k.starts_with("other-")).expect("a question takes an answer in your own words");
    let (x, y) = rt.find(&key).unwrap();
    rt.touch(3, rune::TouchPhase::Started, x, y, 1.0);
    rt.touch(3, rune::TouchPhase::Ended, x, y, 1.05);
    rt.frame(DT);
    rt.set_keyboard_inset(match screen {
        Screen::Cover | Screen::Sideways => 300.0,
        Screen::Phone => 335.0,
        Screen::Upright => 380.0,
    });
    frames(rt);
}

fn bend(rt: &mut Runtime<App>, size: (f32, f32), across: bool) {
    use rune::{DisplayFeature, DisplayFeatureOrientation, DisplayFeatureState};
    let from = if across { size.1 } else { size.0 } / 2.0 - 10.0;
    let (bounds, way) = if across { ([0.0, from, size.0, 20.0], DisplayFeatureOrientation::Horizontal) } else { ([from, 0.0, 20.0, size.1], DisplayFeatureOrientation::Vertical) };
    rt.set_display_features([DisplayFeature::fold(bounds, way, DisplayFeatureState::HalfOpened)]);
    frames(rt);
}

#[test]
fn phone_home_shot() {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated("home::phone::phone_home_shot") {
        return;
    }
    on_a_phone();
    let Some(mut shots) = Shots::new() else { return };
    let dir = Dir::new("phone-home-shot");
    for (look, dark) in [("dark", true), ("light", false)] {
        for screen in Screen::ALL {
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
            let mut rt = state(&dir, screen, dark, State::Busy);
            typing(&mut rt, screen);
            take(&mut rt, "keyboard");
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
        }
        for (from, to) in [(Screen::Upright, Screen::Cover), (Screen::Cover, Screen::Upright), (Screen::Upright, Screen::Sideways), (Screen::Sideways, Screen::Upright)] {
            let mut rt = state(&dir, from, dark, State::Busy);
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
