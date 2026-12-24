//! Which keys run which command: each command's own, unless the person chose others.
use std::collections::BTreeMap;

use feed::shortcuts::{ANY_APP, CMD, CONTROL, SHIFT, ANY_APP_ID, FIXED, MAC_APP_ONLY, Stored};

use super::{Command, PLUGIN, all, command};
use crate::ui::keys::{CLOSE_TAB, CLOSE_WINDOW};

const MAC: bool = cfg!(target_os = "macos");

fn default_of(id: &str) -> Option<Stored> {
    command(id)?.keys.spec().and_then(Stored::parse)
}

/// The keys a shortcut is pressed with: off the Mac ⌘ is Ctrl.
fn pressed(s: Stored, mac: bool) -> Stored {
    if mac || s.carbon_modifiers & CONTROL == 0 { s } else { Stored { carbon_modifiers: s.carbon_modifiers & !CONTROL | CMD, ..s } }
}

/// The same for telling presses apart: a key that isn't a letter types something else with Shift, so ⇧⌘= can be read as ⌘=.
fn felt(s: Stored, mac: bool) -> Stored {
    let s = pressed(s, mac);
    let letter = s.spec().is_some_and(|spec| spec.rsplit('+').next().is_some_and(|key| key.len() == 1 && key.as_bytes()[0].is_ascii_alphabetic()));
    let printed = s.spec().is_some_and(|spec| spec.rsplit('+').next().is_some_and(|key| key.len() == 1 || PRINTED.contains(&key)));
    if printed && !letter { Stored { carbon_modifiers: s.carbon_modifiers & !SHIFT, ..s } } else { s }
}

const PRINTED: [&str; 11] = ["minus", "equal", "comma", "period", "slash", "semicolon", "quote", "bracketleft", "bracketright", "backslash", "backquote"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shortcuts {
    overrides: BTreeMap<String, Option<Stored>>,
    any_app: Option<Stored>,
}

impl Shortcuts {
    pub fn load(data: Option<&[u8]>, any_app: Option<&str>) -> Shortcuts {
        let overrides = data.and_then(|d| serde_json::from_slice(d).ok()).unwrap_or_default();
        Shortcuts { overrides, any_app: any_app.and_then(|s| serde_json::from_str(s).ok()) }
    }

    pub fn data(&self) -> Option<Vec<u8>> {
        if self.overrides.is_empty() { None } else { serde_json::to_vec(&self.overrides).ok() }
    }

    pub fn get(&self, id: &str) -> Option<Stored> {
        self.get_on(id, MAC)
    }

    fn get_on(&self, id: &str, mac: bool) -> Option<Stored> {
        if id.starts_with(PLUGIN) {
            return self.plugins_on(mac).find(|(c, _)| *c == id)?.1;
        }
        self.wanted(id, mac)
    }

    fn wanted(&self, id: &str, mac: bool) -> Option<Stored> {
        match self.overrides.get(id) {
            Some(chosen) => *chosen,
            None => default_of(id).filter(|d| !self.chosen_elsewhere(*d, id, mac)),
        }
    }

    /// The keys each plugin's command has. Nobody checked them when the plugin came, so it gets only what's free: not
    /// the app's, not an earlier plugin's, and nothing that types.
    fn plugins_on(&self, mac: bool) -> impl Iterator<Item = (&'static str, Option<Stored>)> {
        let (plugins, own): (Vec<&'static Command>, Vec<_>) = all().iter().copied().partition(|c| c.id.starts_with(PLUGIN));
        let mut taken: Vec<Stored> = own.iter().filter_map(|c| self.wanted(c.id, mac)).map(|s| felt(s, mac)).collect();
        plugins.into_iter().map(move |c| {
            let free = self.wanted(c.id, mac).filter(|s| !s.types() && !taken.contains(&felt(*s, mac)) && self.reserved_on(*s, c.id, mac).is_none());
            taken.extend(free.map(|s| felt(s, mac)));
            (c.id, free)
        })
    }

    pub fn command_on(&self, spec: &str) -> Option<&'static str> {
        let shortcut = Stored::parse(spec)?;
        all().iter().find(|c| self.get(c.id) == Some(shortcut)).map(|c| c.title)
    }

    fn chosen_elsewhere(&self, shortcut: Stored, id: &str, mac: bool) -> bool {
        // A plugin's choice doesn't take the app's own defaults, and one that's gone takes nothing.
        let counts = |other: &str| !other.starts_with(PLUGIN) || id.starts_with(PLUGIN) && command(other).is_some();
        let chosen = self.overrides.iter().any(|(other, chosen)| other != id && counts(other) && *chosen == Some(shortcut));
        chosen || self.any_app.is_some_and(|a| a.in_app_twins(mac).contains(&shortcut))
    }

    pub fn spec(&self, id: &str) -> Option<String> {
        self.get(id).and_then(|s| s.spec())
    }

    pub fn customized(&self, id: &str) -> bool {
        self.overrides.contains_key(id)
    }

    pub fn any_customized(&self) -> bool {
        self.any_app.is_some() || all().iter().any(|c| self.customized(c.id))
    }

    pub fn any_app(&self) -> Option<Stored> {
        self.any_app
    }

    pub fn any_app_json(&self) -> Option<String> {
        self.any_app.and_then(|s| serde_json::to_string(&s).ok())
    }

    pub fn set_any_app(&mut self, shortcut: Option<Stored>) -> Result<(), &'static str> {
        self.set_any_app_on(shortcut, MAC)
    }

    pub fn any_app_owner(&self, shortcut: Stored) -> Option<&'static str> {
        self.any_app_owner_on(shortcut, MAC)
    }

    fn any_app_owner_on(&self, shortcut: Stored, mac: bool) -> Option<&'static str> {
        shortcut.in_app_twins(mac).into_iter().find_map(|s| self.owner_on(s, ANY_APP_ID, mac))
    }

    fn set_any_app_on(&mut self, shortcut: Option<Stored>, mac: bool) -> Result<(), &'static str> {
        if let Some(owner) = shortcut.and_then(|s| self.any_app_owner_on(s, mac)) {
            return Err(owner);
        }
        self.any_app = shortcut;
        Ok(())
    }

    pub fn owner(&self, shortcut: Stored, except: &str) -> Option<&'static str> {
        self.owner_on(shortcut, except, MAC)
    }

    fn owner_on(&self, shortcut: Stored, except: &str, mac: bool) -> Option<&'static str> {
        // A plugin's own keys give way to anything a person chooses, and what they chose for it to all but the app's defaults.
        let gives_way = |c: &Command| c.id.starts_with(PLUGIN) && !except.starts_with(PLUGIN) && (!self.customized(c.id) || Some(shortcut) == default_of(except));
        if let Some(c) = all().iter().find(|c| c.id != except && !gives_way(c) && self.get_on(c.id, mac) == Some(shortcut)) {
            return Some(c.title);
        }
        self.reserved_on(shortcut, except, mac)
    }

    /// What has a shortcut that isn't a command's.
    fn reserved_on(&self, shortcut: Stored, except: &str, mac: bool) -> Option<&'static str> {
        if except != ANY_APP_ID && self.any_app.is_some_and(|a| a.in_app_twins(mac).contains(&shortcut)) {
            return Some(ANY_APP);
        }
        let plugin = except.starts_with(PLUGIN);
        let same = |s: Option<Stored>| s.is_some_and(|s| s == shortcut || plugin && felt(s, mac) == felt(shortcut, mac));
        let mac_app = |(id, _, default): &&(&str, &str, Option<&str>)| match self.overrides.get(*id) {
            Some(chosen) => same(*chosen),
            None => same(default.and_then(Stored::parse)),
        };
        if let Some((_, title)) = FIXED.iter().find(|(spec, _)| same(Stored::parse(spec))) {
            return Some(title);
        }
        // Off the Mac ⌘ is Ctrl, and what works on the message being typed may share these keys, as it comes first there.
        let shares = except == CLOSE_TAB || command(except).is_some_and(|c| !c.works_anywhere());
        if !shares && Stored::parse(CLOSE_WINDOW) == Some(pressed(shortcut, mac)) {
            return Some("Close window");
        }
        MAC_APP_ONLY.iter().find(mac_app).map(|(_, title, _)| *title)
    }

    pub fn set(&mut self, id: &str, shortcut: Option<Stored>) -> Result<(), &'static str> {
        if let Some(owner) = shortcut.and_then(|s| self.owner(s, id)) {
            return Err(owner);
        }
        if shortcut == default_of(id) {
            self.overrides.remove(id);
        } else {
            self.overrides.insert(id.into(), shortcut);
        }
        Ok(())
    }

    pub fn default_blocker(&self, id: &str) -> Option<&'static str> {
        default_of(id).and_then(|d| self.owner(d, id))
    }

    pub fn reset(&mut self, id: &str) -> Result<(), &'static str> {
        if let Some(owner) = self.default_blocker(id) {
            return Err(owner);
        }
        self.overrides.remove(id);
        Ok(())
    }

    pub fn reset_all(&mut self) -> Vec<(&'static str, &'static str)> {
        let before = self.overrides.clone();
        self.any_app = None;
        for c in all() {
            self.overrides.remove(c.id);
        }
        self.overrides.retain(|id, _| !id.starts_with(PLUGIN));
        loop {
            let blocked: Vec<&str> = all().iter().filter(|c| !self.customized(c.id) && before.contains_key(c.id) && self.default_blocker(c.id).is_some()).map(|c| c.id).collect();
            if blocked.is_empty() {
                break;
            }
            for id in blocked {
                self.overrides.insert(id.into(), before[id]);
            }
        }
        all().iter().filter(|c| self.customized(c.id)).filter_map(|c| Some((c.title, self.default_blocker(c.id)?))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Keys;

    fn s(spec: &str) -> Stored {
        Stored::parse(spec).unwrap()
    }

    #[test]
    fn off_macos_the_shortcut_from_any_app_clashes_by_the_keys_it_presses() {
        let mut sc = Shortcuts::default();
        assert_eq!(sc.set_any_app_on(Some(s("super+k")), false), Ok(()), "Super+K isn't Go to chat's Ctrl+K");
        assert_eq!(sc.owner_on(s("mod+k"), "goToSession", false), None);
        assert_eq!(sc.set_any_app_on(Some(s("ctrl+k")), false), Err("Go to chat"), "Ctrl+K is Go to chat off macOS");
        assert_eq!(sc.set_any_app_on(Some(s("ctrl+s")), false), Err("Stash the draft, or bring it back"));
        assert_eq!(sc.set_any_app_on(Some(s("ctrl+alt+g")), false), Ok(()));
        assert_eq!(sc.owner_on(s("alt+mod+g"), "refresh", false), Some(ANY_APP), "an in-app Ctrl+Alt+G would clash");
        assert_eq!(sc.owner_on(s("ctrl+alt+g"), "refresh", false), Some(ANY_APP));
        assert_eq!(sc.owner_on(s("ctrl+alt+mod+g"), "refresh", false), Some(ANY_APP), "Ctrl+⌘ folds to Ctrl off macOS");
        let mut folded = Shortcuts::load(Some(br#"{"refresh":{"carbonKeyCode":5,"carbonModifiers":4352}}"#), None);
        assert_eq!(folded.set_any_app_on(Some(s("ctrl+g")), false), Err("Refresh"));
        let mut mac = Shortcuts::default();
        assert_eq!(mac.set_any_app_on(Some(s("super+k")), true), Err("Go to chat"), "on macOS Super is ⌘");
        assert_eq!(mac.set_any_app_on(Some(s("ctrl+k")), true), Ok(()));
    }

    #[test]
    fn every_default_parses_and_none_clash() {
        let sc = Shortcuts::default();
        for c in all().iter().filter(|c| c.keys.spec().is_some()) {
            let mine = sc.get(c.id).unwrap_or_else(|| panic!("{} parses", c.id));
            assert_eq!(sc.owner(mine, c.id), None, "{} clashes", c.id);
        }
        for (spec, _) in FIXED {
            assert!(Stored::parse(spec).is_some(), "{spec}");
        }
        for (id, _, spec) in MAC_APP_ONLY {
            assert!(spec.is_none_or(|x| Stored::parse(x).is_some()), "{id}");
            assert!(command(id).is_none(), "{id} is listed twice");
        }
    }

    #[test]
    fn the_mac_apps_saved_overrides_read_and_unknown_commands_survive_a_save() {
        let native = br#"{"goToSession":{"carbonKeyCode":37,"carbonModifiers":256},"jumpToLatest":null,"showRunning":{"carbonKeyCode":18,"carbonModifiers":4352}}"#;
        let mut sc = Shortcuts::load(Some(native), None);
        assert_eq!(sc.spec("goToSession").as_deref(), Some("mod+l"));
        assert_eq!(sc.get("jumpToLatest"), None, "null clears the shortcut");
        assert!(sc.customized("jumpToLatest"));
        assert_eq!(sc.spec("newSession").as_deref(), Some("mod+n"));
        sc.set("refresh", Some(s("shift+mod+r"))).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&sc.data().unwrap()).unwrap();
        assert_eq!(saved["showRunning"], serde_json::json!({"carbonKeyCode": 18, "carbonModifiers": 4352}));
        assert_eq!(saved["refresh"], serde_json::json!({"carbonKeyCode": 15, "carbonModifiers": 768}));
        assert_eq!(saved["jumpToLatest"], serde_json::Value::Null);
        assert_eq!(Shortcuts::load(Some(b"not json"), Some("false")), Shortcuts::default());
        assert_eq!(Shortcuts::default().data(), None, "no overrides removes the key");
    }

    #[test]
    fn a_default_yields_to_a_shortcut_chosen_for_another_command() {
        let sc = Shortcuts::load(Some(br#"{"newTab":{"carbonKeyCode":29,"carbonModifiers":256},"refresh":{"carbonKeyCode":45,"carbonModifiers":768}}"#), None);
        assert_eq!(sc.spec("newTab").as_deref(), Some("mod+0"));
        assert_eq!(sc.get("textActual"), None, "the Mac app's saved ⌘0 keeps it");
        assert_eq!(sc.default_blocker("textActual"), Some("New tab"));
        assert_eq!(sc.spec("refresh").as_deref(), Some("shift+mod+n"));
        assert_eq!(sc.command_on("shift+mod+n"), Some("Refresh"), "the Mac app's saved ⇧⌘N takes Home's keys");
        assert_eq!(Shortcuts::default().command_on("shift+mod+n"), Some("Home"));
        assert_eq!(sc.spec("textBigger").as_deref(), Some("mod+equal"), "untaken defaults stay");
        let mut freed = sc.clone();
        freed.set("newTab", None).unwrap();
        assert_eq!(freed.spec("textActual").as_deref(), Some("mod+0"), "freeing ⌘0 gives the default back");
    }

    #[test]
    fn a_taken_shortcut_is_refused_with_its_owner() {
        let mut sc = Shortcuts::default();
        assert_eq!(sc.set("refresh", Some(s("mod+k"))), Err("Go to chat"));
        assert_eq!(sc.set("refresh", Some(s("mod+j"))), Err("Next chat that needs you"));
        assert_eq!(sc.set("refresh", Some(s("mod+r"))), Ok(()), "a command's own shortcut is not a clash");
        assert!(!sc.customized("refresh"), "choosing the default stores nothing");
        assert_eq!(sc.set("goToSession", Some(s("mod+g"))), Ok(()));
        assert_eq!(sc.set("refresh", Some(s("mod+k"))), Ok(()), "a freed shortcut can be taken");
        assert_eq!(sc.default_blocker("goToSession"), Some("Refresh"));
        assert_eq!(sc.reset("goToSession"), Err("Refresh"));
        assert_eq!(sc.set("refresh", None), Ok(()));
        assert_eq!(sc.get("refresh"), None);
        assert_eq!(sc.reset("goToSession"), Ok(()));
        assert_eq!(sc.spec("goToSession").as_deref(), Some("mod+k"));
        sc.reset_all();
        assert!(!sc.any_customized());
        assert_eq!(sc.spec("refresh").as_deref(), Some("mod+r"));
    }

    #[test]
    fn the_keys_that_close_the_window_go_to_nothing_but_close_tab() {
        let mut sc = Shortcuts::default();
        assert_eq!(sc.set("closeTab", None), Ok(()));
        assert_eq!(sc.set("refresh", Some(s("mod+w"))), Err("Close window"));
        assert_eq!(sc.set_any_app_on(Some(s("mod+w")), true), Err("Close window"));
        assert_eq!(sc.set("closeTab", Some(s("mod+w"))), Ok(()));
        sc.set("composerDeleteWordBackward", None).unwrap();
        assert_eq!(sc.owner_on(s("ctrl+w"), "refresh", false), Some("Close window"), "Ctrl+W is the same key off macOS");
        assert_eq!(sc.owner_on(s("ctrl+w"), "refresh", true), None);
        assert_eq!(sc.owner_on(s("ctrl+w"), "composerDeleteWordBackward", false), None);
    }

    #[test]
    fn restoring_defaults_keeps_what_only_the_mac_app_shows() {
        let native = br#"{"refresh":{"carbonKeyCode":15,"carbonModifiers":768},"toggleSidebar":null}"#;
        let mut sc = Shortcuts::load(Some(native), None);
        assert!(sc.any_customized());
        sc.reset_all();
        assert!(!sc.any_customized());
        let saved: serde_json::Value = serde_json::from_slice(&sc.data().unwrap()).unwrap();
        assert_eq!(saved, serde_json::json!({"toggleSidebar": null}));
    }

    #[test]
    fn the_mac_apps_own_commands_are_taken() {
        let mut sc = Shortcuts::default();
        assert_eq!(sc.set("refresh", Some(s("mod+enter"))), Err("Send"));
        let mut moved = Shortcuts::load(Some(br#"{"send":{"carbonKeyCode":36,"carbonModifiers":4352},"toggleSidebar":null}"#), None);
        assert_eq!(moved.set("refresh", Some(s("mod+enter"))), Ok(()), "the Mac app moved Send elsewhere");
        assert_eq!(moved.set("stop", Some(s("ctrl+mod+enter"))), Err("Send"));
        assert_eq!(moved.set("stop", Some(s("ctrl+mod+s"))), Ok(()), "the Mac app cleared its sidebar shortcut");
        assert_eq!(sc.set("refresh", Some(s("mod+t"))), Err("New tab"));
        assert_eq!(sc.set("refresh", Some(s("alt+mod+2"))), Ok(()), "the app has no panes to toggle");
    }

    #[test]
    fn restoring_defaults_keeps_a_shortcut_whose_default_the_mac_app_took() {
        let native = br#"{"goToSession":{"carbonKeyCode":5,"carbonModifiers":256},"rename":{"carbonKeyCode":40,"carbonModifiers":256},"refresh":{"carbonKeyCode":15,"carbonModifiers":768}}"#;
        let mut sc = Shortcuts::load(Some(native), None);
        assert_eq!(sc.reset_all(), vec![("Go to chat", "Rename chat")]);
        assert_eq!(sc.spec("goToSession").as_deref(), Some("mod+g"));
        assert_eq!(sc.spec("refresh").as_deref(), Some("mod+r"));
        let mut chained = Shortcuts::load(Some(br#"{"goToSession":{"carbonKeyCode":15,"carbonModifiers":256},"refresh":{"carbonKeyCode":5,"carbonModifiers":256},"rename":{"carbonKeyCode":40,"carbonModifiers":256}}"#), None);
        chained.reset_all();
        assert_eq!(chained.spec("goToSession").as_deref(), Some("mod+r"), "kept, its default is Rename's");
        assert_eq!(chained.spec("refresh").as_deref(), Some("mod+g"), "kept, its default is Go to chat's kept shortcut");
        for c in all() {
            if let Some(mine) = chained.get(c.id) {
                assert_eq!(chained.owner(mine, c.id), None, "{} clashes after restoring", c.id);
            }
        }
    }

    #[test]
    fn the_mac_apps_shortcut_from_any_app_is_taken() {
        let sc = Shortcuts::load(None, Some(r#"{"carbonKeyCode":40,"carbonModifiers":2304}"#));
        assert_eq!(sc.owner_on(s("alt+mod+k"), "refresh", true), Some(ANY_APP));
        assert_eq!(sc.owner_on(s("alt+mod+k"), "refresh", false), None, "off macOS it is Super+Alt+K, not Ctrl+Alt+K");
        assert_eq!(Shortcuts::load(None, Some("false")).owner_on(s("alt+mod+k"), "refresh", true), None);
    }

    #[test]
    fn the_shortcut_from_any_app_is_chosen_like_a_command_and_saved_as_the_mac_app_does() {
        let mut sc = Shortcuts::default();
        assert_eq!(sc.any_app(), None, "the Mac app ships it unset");
        assert!(!sc.any_customized());
        assert_eq!(sc.set_any_app_on(Some(s("mod+k")), true), Err("Go to chat"));
        assert_eq!(sc.set_any_app_on(Some(s("mod+q")), true), Err("Quit Agenthail"));
        assert_eq!(sc.set_any_app_on(Some(s("alt+mod+k")), true), Ok(()));
        assert_eq!(sc.set_any_app_on(Some(s("alt+mod+k")), true), Ok(()), "its own shortcut is not a clash");
        assert_eq!(sc.any_app_json().as_deref(), Some(r#"{"carbonKeyCode":40,"carbonModifiers":2304}"#));
        assert_eq!(Shortcuts::load(None, sc.any_app_json().as_deref()).any_app(), Some(s("alt+mod+k")));
        assert!(sc.any_customized(), "Restore Defaults clears it");
        sc.reset_all();
        assert_eq!(sc.any_app(), None);
        assert_eq!(sc.any_app_json(), None);
        assert_eq!(sc.set_any_app(None), Ok(()));
    }

    fn swift_fixed() -> Vec<(Stored, String)> {
        let source = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../native/macOS/SharedAppShortcuts.swift")).unwrap();
        let list = source.split("static let fixed").nth(1).and_then(|rest| rest.split("\n    ]").next()).expect("the Mac app lists the fixed shortcuts");
        list.lines()
            .filter_map(|line| line.trim().strip_prefix("(StoredShortcut(carbonKeyCode: "))
            .map(|entry| {
                let (code, rest) = entry.split_once(", carbonModifiers: ").unwrap();
                let (mods, rest) = rest.split_once("), \"").unwrap();
                let title = rest.split_once('"').unwrap().0.to_string();
                let key = code.strip_prefix("kVK_ANSI_").or_else(|| code.strip_prefix("kVK_")).unwrap().to_lowercase();
                let mut spec: Vec<&str> = mods
                    .split(" | ")
                    .map(|m| match m {
                        "cmdKey" => "mod",
                        "shiftKey" => "shift",
                        "controlKey" => "ctrl",
                        "optionKey" => "alt",
                        other => panic!("unknown modifier {other}"),
                    })
                    .collect();
                spec.push(&key);
                (s(&spec.join("+")), title)
            })
            .collect()
    }

    #[test]
    fn the_mac_app_reserves_the_same_fixed_keys() {
        let fixed = all().iter().filter_map(|c| if let Keys::Fixed(spec) = c.keys { Some((spec, c.title)) } else { None });
        let mut rust: Vec<(Stored, String)> = FIXED.iter().copied().chain(fixed).map(|(spec, title)| (s(spec), title.to_string())).collect();
        let mut swift = swift_fixed();
        for list in [&mut rust, &mut swift] {
            list.sort_by_key(|(at, _)| (at.carbon_key_code, at.carbon_modifiers));
        }
        assert_eq!(swift, rust);
    }
}
