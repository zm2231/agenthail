use rune::El;
use rune_kit::Kit;

use crate::ui::bindings;
use crate::App;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Inspector,
}

pub fn shown(s: &App) -> Option<Panel> {
    let id = s.selected()?;
    crate::ui::gone::shown(s, id).map(|_| Panel::Inspector)
}

pub fn is_open(s: &App) -> bool {
    match shown(s) {
        Some(Panel::Inspector) => s.ov.inspector.is_open(),
        None => false,
    }
}

pub fn toggle(s: &mut App) {
    match shown(s) {
        Some(Panel::Inspector) => s.ov.inspector.toggle(),
        None => {}
    }
}

pub fn button(s: &App, k: &Kit) -> El {
    let open = is_open(s);
    let shortcut = bindings::shortcut("toggleInspector").map(|keys| crate::hotkey::keycaps(&keys));
    rune_kit::IconButton::new(&agenthail_ui::icons::PANEL_RIGHT)
        .label(if open { "Hide inspector" } else { "Show inspector" })
        .help(match &shortcut {
            Some(keys) => format!("Inspector ({keys})"),
            None => "Inspector".into(),
        })
        .expanded(open)
        .on_press(toggle)
        .build(k)
        .key("inspector-toggle")
}
