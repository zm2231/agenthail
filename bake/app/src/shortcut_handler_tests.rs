use agenthail_ui::nav::{ProjectView, Route};
use feed::derive::Recorded;
use feed::derive::live::Overview;
use feed::derive::needs::{Group as NeedGroup, Need, NeedKind, Target};
use feed::shortcuts::{COMMANDS, FIXED, Group, NOW};
use rune::{Key, KeyEvent, Mods};
use serde_json::json;

use super::{App, Dir, at, isolated, runtime, session};

const SYSTEM: [&str; 9] = ["mod+q", "mod+h", "mod+m", "mod+c", "mod+x", "mod+v", "mod+a", "mod+z", "shift+mod+z"];
const SETTINGS: &str = "mod+comma";
const PROJECTS: u8 = 9;

fn event(spec: &str) -> KeyEvent {
    let mut mods = Mods::default();
    let mut key = None;
    for part in spec.split('+') {
        match part {
            "mod" => mods.cmd = true,
            "shift" => mods.shift = true,
            "ctrl" => mods.ctrl = true,
            "alt" => mods.alt = true,
            "comma" => key = Some(Key::Command(',')),
            "period" => key = Some(Key::Command('.')),
            "equal" => key = Some(Key::Command('=')),
            "minus" => key = Some(Key::Command('-')),
            "bracketleft" => key = Some(Key::Command('[')),
            "bracketright" => key = Some(Key::Command(']')),
            "tab" => key = Some(Key::Tab),
            "enter" => key = Some(Key::Enter),
            "left" => key = Some(Key::Left),
            "right" => key = Some(Key::Right),
            "up" => key = Some(Key::Up),
            "down" => key = Some(Key::Down),
            one if one.chars().count() == 1 => key = one.chars().next().map(Key::Command),
            other => panic!("{spec}: no key for {other}"),
        }
    }
    KeyEvent { key: key.unwrap_or_else(|| panic!("{spec} names a key")), mods }
}

fn chat(n: u8) -> String {
    format!("c{n}")
}

fn project(n: u8) -> String {
    format!("p{n}")
}

fn app(dir: &Dir) -> App {
    let projects: Vec<serde_json::Value> = (1..=PROJECTS).map(|n| json!({"id": project(n), "displayName": format!("Project {n}"), "lastActive": at(1)})).collect();
    let mut raw: Recorded = serde_json::from_value(json!({"updatedAt": at(1), "hostEpoch": super::EPOCH, "catalogSeq": 1, "projects": projects})).unwrap();
    raw.sessions = (1..=PROJECTS).map(|n| session(&chat(n), u64::from(n), json!({"project": {"id": project(n), "name": format!("Project {n}")}}))).collect();
    let mut app = crate::empty(Overview::recorded(raw), false);
    app.sessions = app.ov.d.sessions.clone();
    app.now = app.ov.d.now;
    app.fixtures = Some(crate::Fixtures { dir: dir.path(), streams: std::collections::HashMap::new(), speed: 1.0 });
    app.status = "fixtures".into();
    app
}

fn ready(s: &mut App, from: &Route) {
    let listed: std::collections::HashSet<String> = s.ov.d.projects.iter().map(|p| p.key.clone()).collect();
    for n in 1..=PROJECTS {
        s.ov.projects.keys.set(&project(n), n, |p| listed.contains(p));
    }
    s.ov.hands_on = (1..=5).map(chat).collect();
    s.ov.needs = vec![Need { kind: NeedKind::Question, group: NeedGroup::Waiting, project: "Project 7".into(), project_key: project(7), title: "Which way?".into(), who: chat(7), at: at(1), target: Target::Session(chat(7)), host: String::new(), label: None, questions: 1, full: String::new() }];
    crate::over::nav::go(s, from.clone());
}

fn lands(spec: &str) -> (Route, Route) {
    let home = Route::Home;
    let second = Route::session(chat(2));
    match spec {
        "shift+mod+s" => (home, crate::over::sessions::route()),
        "shift+mod+e" => (second, Route::Project { key: project(2), view: ProjectView::Decisions }),
        "mod+j" => (home, Route::session(chat(7))),
        "ctrl+tab" => (second, Route::session(chat(3))),
        "ctrl+shift+tab" => (second, Route::session(chat(1))),
        _ if spec == NOW => (second, home),
        _ => {
            let digit = |prefix: &str| spec.strip_prefix(prefix).and_then(|n| n.parse::<u8>().ok());
            if let Some(n) = digit("mod+").filter(|n| (1..=5).contains(n)) {
                return (home, Route::session(chat(n)));
            }
            if let Some(n) = digit("ctrl+").filter(|n| (1..=PROJECTS).contains(n)) {
                return (home, Route::project(project(n)));
            }
            panic!("{spec} is listed, so this test needs to say where it lands");
        }
    }
}

#[test]
fn every_rebindable_command_is_bound_to_its_own_action() {
    for c in COMMANDS.iter().filter(|c| c.group != Group::Composer || crate::ui::keys::APP.iter().any(|b| b.id == c.id)) {
        let binding = crate::ui::keys::APP.iter().find(|b| b.id == c.id).unwrap_or_else(|| panic!("{} \"{}\" is listed but no key binding acts on it", c.id, c.title));
        let Some(spec) = c.default else { continue };
        let ev = event(spec);
        assert_eq!(crate::ui::keys::find(|chord| chord.matches(&ev)), Some(binding.act), "{spec} runs \"{}\"", c.title);
    }
}

#[test]
fn every_fixed_shortcut_lands_where_its_name_says() {
    if !isolated("shortcut_handlers::every_fixed_shortcut_lands_where_its_name_says") {
        return;
    }
    let dir = Dir::new("shortcut-handlers");
    for (spec, title) in FIXED.iter().filter(|(spec, _)| !SYSTEM.contains(spec)) {
        let mut rt = runtime(app(&dir), (1440.0, 900.0));
        let ev = event(spec);
        if *spec == SETTINGS {
            let mut handled = false;
            rt.update(|s, tx| handled = crate::on_key(s, &ev, tx));
            assert!(handled, "{spec} \"{title}\" opens the settings window");
            continue;
        }
        let (from, to) = lands(spec);
        rt.update(|s, _| ready(s, &from));
        assert_eq!(rt.state.route(), Some(&from), "{spec} starts from {from:?}");
        let mut handled = false;
        rt.update(|s, tx| handled = crate::on_key(s, &ev, tx));
        assert!(handled, "{spec} \"{title}\" is handled");
        assert_eq!(rt.state.route(), Some(&to), "{spec} \"{title}\" lands on its page");
    }
}
