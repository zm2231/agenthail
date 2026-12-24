use serde::{Deserialize, Serialize};

pub const DOMAIN: &str = "com.agenthail.app";
pub const KEY: &str = "keyboardShortcuts";
pub const ANY_APP_KEY: &str = "KeyboardShortcuts_openPalette";
pub const ANY_APP: &str = "Open chats from any app";
pub const ANY_APP_ID: &str = "openPalette";

pub const CMD: i64 = 0x100;
pub const SHIFT: i64 = 0x200;
const OPTION: i64 = 0x800;
pub const CONTROL: i64 = 0x1000;
const MODS: [(i64, &str); 4] = [(CONTROL, "ctrl"), (OPTION, "alt"), (SHIFT, "shift"), (CMD, "mod")];

const KEYS: &[(i64, &str)] = &[
    (0x00, "a"), (0x0B, "b"), (0x08, "c"), (0x02, "d"), (0x0E, "e"), (0x03, "f"), (0x05, "g"), (0x04, "h"), (0x22, "i"),
    (0x26, "j"), (0x28, "k"), (0x25, "l"), (0x2E, "m"), (0x2D, "n"), (0x1F, "o"), (0x23, "p"), (0x0C, "q"), (0x0F, "r"),
    (0x01, "s"), (0x11, "t"), (0x20, "u"), (0x09, "v"), (0x0D, "w"), (0x07, "x"), (0x10, "y"), (0x06, "z"),
    (0x1D, "0"), (0x12, "1"), (0x13, "2"), (0x14, "3"), (0x15, "4"), (0x17, "5"), (0x16, "6"), (0x1A, "7"), (0x1C, "8"), (0x19, "9"),
    (0x24, "enter"), (0x30, "tab"), (0x31, "space"), (0x33, "backspace"), (0x35, "escape"), (0x75, "delete"), (0x72, "insert"),
    (0x73, "home"), (0x77, "end"), (0x74, "pageup"), (0x79, "pagedown"), (0x7B, "left"), (0x7C, "right"), (0x7D, "down"), (0x7E, "up"),
    (0x1B, "minus"), (0x18, "equal"), (0x2B, "comma"), (0x2F, "period"), (0x2C, "slash"), (0x29, "semicolon"), (0x27, "quote"),
    (0x21, "bracketleft"), (0x1E, "bracketright"), (0x2A, "backslash"), (0x32, "backquote"),
    (0x7A, "f1"), (0x78, "f2"), (0x63, "f3"), (0x76, "f4"), (0x60, "f5"), (0x61, "f6"), (0x62, "f7"), (0x64, "f8"), (0x65, "f9"), (0x6D, "f10"),
    (0x67, "f11"), (0x6F, "f12"), (0x69, "f13"), (0x6B, "f14"), (0x71, "f15"), (0x6A, "f16"), (0x40, "f17"), (0x4F, "f18"), (0x50, "f19"), (0x5A, "f20"),
];

const ALIASES: &[(&str, &str)] = &[
    ("return", "enter"), ("esc", "escape"), ("del", "delete"), ("-", "minus"), ("=", "equal"), (",", "comma"), (".", "period"),
    ("/", "slash"), (";", "semicolon"), ("'", "quote"), ("[", "bracketleft"), ("]", "bracketright"), ("\\", "backslash"), ("`", "backquote"),
    ("arrowleft", "left"), ("arrowright", "right"), ("arrowup", "up"), ("arrowdown", "down"),
];

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct Stored {
    pub carbon_key_code: i64,
    pub carbon_modifiers: i64,
}

impl Stored {
    pub fn parse(spec: &str) -> Option<Stored> {
        let mut mods = 0;
        let mut key = None;
        for part in spec.split('+').map(|p| p.trim().to_ascii_lowercase()) {
            let bit = match part.as_str() {
                "mod" | "cmd" | "command" | "super" | "primary" => CMD,
                "ctrl" | "control" => CONTROL,
                "alt" | "option" | "opt" => OPTION,
                "shift" => SHIFT,
                _ => 0,
            };
            if bit != 0 {
                if key.is_some() || mods & bit != 0 {
                    return None;
                }
                mods |= bit;
                continue;
            }
            if key.is_some() {
                return None;
            }
            let name = ALIASES.iter().find(|(a, _)| *a == part).map_or(part.as_str(), |(_, n)| n);
            key = Some(KEYS.iter().find(|(_, n)| *n == name)?.0);
        }
        Some(Stored { carbon_key_code: key?, carbon_modifiers: mods })
    }

    pub fn spec(&self) -> Option<String> {
        self.spec_with("mod")
    }

    pub fn global_spec(&self) -> Option<String> {
        self.spec_with("super")
    }

    pub fn in_app_twins(self, mac: bool) -> Vec<Stored> {
        if mac {
            return vec![self];
        }
        if self.carbon_modifiers & CMD != 0 {
            return Vec::new();
        }
        let mut out = vec![self];
        if self.carbon_modifiers & CONTROL != 0 {
            out.push(Stored { carbon_modifiers: self.carbon_modifiers & !CONTROL | CMD, ..self });
            out.push(Stored { carbon_modifiers: self.carbon_modifiers | CMD, ..self });
        }
        out
    }

    fn spec_with(&self, command: &str) -> Option<String> {
        let (_, key) = KEYS.iter().find(|(code, _)| *code == self.carbon_key_code)?;
        if self.carbon_modifiers & !(CMD | SHIFT | OPTION | CONTROL) != 0 {
            return None;
        }
        let mut out = String::new();
        for (bit, name) in MODS {
            if self.carbon_modifiers & bit != 0 {
                out.push_str(if bit == CMD { command } else { name });
                out.push('+');
            }
        }
        out.push_str(key);
        Some(out)
    }

    pub fn types(&self) -> bool {
        if self.carbon_modifiers & (CMD | CONTROL | OPTION) != 0 {
            return false;
        }
        let Some((_, key)) = KEYS.iter().find(|(code, _)| *code == self.carbon_key_code) else { return false };
        let edits = matches!(*key, "space" | "enter" | "backspace" | "delete" | "left" | "right" | "up" | "down" | "home" | "end" | "pageup" | "pagedown");
        let punctuation = matches!(*key, "minus" | "equal" | "comma" | "period" | "slash" | "semicolon" | "quote" | "bracketleft" | "bracketright" | "backslash" | "backquote");
        let completes = *key == "tab" && self.carbon_modifiers & SHIFT == 0;
        key.len() == 1 || edits || punctuation || completes
    }
}

/// Keys nothing can take, for things that aren't commands of a feature.
pub const FIXED: &[(&str, &str)] = &[
    ("mod+comma", "Settings"),
    ("mod+1", "Your recent chat 1"),
    ("mod+2", "Your recent chat 2"),
    ("mod+3", "Your recent chat 3"),
    ("mod+4", "Your recent chat 4"),
    ("mod+5", "Your recent chat 5"),
    ("ctrl+1", "Project shortcut 1"),
    ("ctrl+2", "Project shortcut 2"),
    ("ctrl+3", "Project shortcut 3"),
    ("ctrl+4", "Project shortcut 4"),
    ("ctrl+5", "Project shortcut 5"),
    ("ctrl+6", "Project shortcut 6"),
    ("ctrl+7", "Project shortcut 7"),
    ("ctrl+8", "Project shortcut 8"),
    ("ctrl+9", "Project shortcut 9"),
    ("ctrl+tab", "Next of your recent chats"),
    ("ctrl+shift+tab", "Previous of your recent chats"),
    ("mod+q", "Quit Agenthail"),
    ("mod+h", "Hide Agenthail"),
    ("mod+m", "Minimize"),
    ("mod+c", "Copy"),
    ("mod+x", "Cut"),
    ("mod+v", "Paste"),
    ("mod+a", "Select all"),
    ("mod+z", "Undo"),
    ("shift+mod+z", "Redo"),
];

pub const MAC_APP_ONLY: &[(&str, &str, Option<&str>)] = &[
    ("showRunning", "Show Working", Some("mod+1")),
    ("showRecent", "Show Recent", Some("mod+2")),
    ("showAll", "Show All", Some("mod+3")),
    ("showArchived", "Show Archived", Some("mod+4")),
    ("toggleSidebar", "Show or hide sidebar", Some("ctrl+mod+s")),
    ("expandAgentMessages", "Expand agent messages", Some("alt+mod+e")),
    ("send", "Send", Some("mod+enter")),
    ("sendAlternate", "Send the other way (queue or steer)", Some("alt+mod+enter")),
    ("rename", "Rename chat", None),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn s(spec: &str) -> Stored {
        Stored::parse(spec).unwrap()
    }

    #[test]
    fn specs_use_the_mac_apps_key_codes_and_modifiers() {
        assert_eq!(s("mod+k"), Stored { carbon_key_code: 40, carbon_modifiers: 256 });
        assert_eq!(s("ctrl+enter"), Stored { carbon_key_code: 36, carbon_modifiers: 4096 });
        assert_eq!(s("shift+tab"), Stored { carbon_key_code: 48, carbon_modifiers: 512 });
        assert_eq!(s("escape"), Stored { carbon_key_code: 53, carbon_modifiers: 0 });
        assert_eq!(s("alt+mod+t"), Stored { carbon_key_code: 17, carbon_modifiers: 256 | 2048 });
        assert_eq!(s("mod+up"), Stored { carbon_key_code: 126, carbon_modifiers: 256 });
        assert_eq!(s("super+shift+bracketright"), Stored { carbon_key_code: 30, carbon_modifiers: 256 | 512 });
        assert_eq!(s("cmd+."), s("mod+period"));
        assert_eq!(s("mod+="), s("mod+equal"));
        for bad in ["", "mod", "mod+k+j", "mod+mod+k", "k+mod", "hyper+k", "f25"] {
            assert_eq!(Stored::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn specs_round_trip_in_one_order() {
        for spec in ["ctrl+alt+shift+mod+f12", "mod+period", "escape", "shift+tab", "ctrl+backquote", "alt+mod+bracketleft"] {
            assert_eq!(s(spec).spec().as_deref(), Some(spec));
        }
        assert_eq!(s("cmd+shift+ctrl+a").spec().as_deref(), Some("ctrl+shift+mod+a"));
        assert_eq!(Stored { carbon_key_code: 0x7F, carbon_modifiers: 256 }.spec(), None, "an unknown key binds nothing here");
        assert_eq!(Stored { carbon_key_code: 0, carbon_modifiers: 0x8000 }.spec(), None, "an unknown modifier binds nothing here");
    }

    #[test]
    fn the_shortcut_from_any_app_names_the_super_key_on_every_desktop() {
        assert_eq!(s("super+alt+k").global_spec().as_deref(), Some("alt+super+k"));
        assert_eq!(s("ctrl+super+k").global_spec().as_deref(), Some("ctrl+super+k"));
        assert_eq!(s("ctrl+alt+space").global_spec().as_deref(), Some("ctrl+alt+space"));
        assert_eq!(s("mod+k").spec().as_deref(), Some("mod+k"), "in-app shortcuts keep the platform's primary key");
    }

    #[test]
    fn keys_that_type_are_told_apart() {
        for typing in ["a", "shift+a", "space", "enter", "shift+enter", "tab", "backspace", "up", "minus", "shift+period"] {
            assert!(s(typing).types(), "{typing}");
        }
        for not in ["escape", "shift+tab", "shift+f5", "ctrl+a", "alt+left", "mod+enter", "f1"] {
            assert!(!s(not).types(), "{not}");
        }
    }
}
