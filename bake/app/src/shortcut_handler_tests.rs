use feed::shortcuts::{COMMANDS, FIXED, Group};
use rune::{Key, KeyEvent, Mods};

use super::{Dir, app, isolated, runtime, session};

const SYSTEM: [&str; 9] = ["mod+q", "mod+h", "mod+m", "mod+c", "mod+x", "mod+v", "mod+a", "mod+z", "shift+mod+z"];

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
            "up" => key = Some(Key::Up),
            "down" => key = Some(Key::Down),
            one if one.chars().count() == 1 => key = one.chars().next().map(Key::Command),
            other => panic!("{spec}: no key for {other}"),
        }
    }
    KeyEvent { key: key.unwrap_or_else(|| panic!("{spec} names a key")), mods }
}

#[test]
fn every_listed_shortcut_does_something() {
    if !isolated("shortcut_handlers::every_listed_shortcut_does_something") {
        return;
    }
    let dir = Dir::new("shortcut-handlers");
    let listed = COMMANDS.iter().filter(|c| c.group != Group::Composer || crate::ui::keys::APP.iter().any(|b| b.id == c.id)).filter_map(|c| c.default.map(|spec| (spec, c.title)));
    let fixed = FIXED.iter().filter(|(spec, _)| !SYSTEM.contains(spec)).map(|(spec, title)| (*spec, *title));
    let mut silent = Vec::new();
    for (spec, title) in listed.chain(fixed) {
        let mut rt = runtime(app(vec![session("a", 0, serde_json::json!({}))], &dir), (1440.0, 900.0));
        let ev = event(spec);
        let mut handled = false;
        rt.update(|s, tx| handled = crate::on_key(s, &ev, tx));
        if !handled {
            silent.push(format!("{spec} {title}"));
        }
    }
    assert!(silent.is_empty(), "the shortcuts list keys nothing handles: {silent:?}");
}
