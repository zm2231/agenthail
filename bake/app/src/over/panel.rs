use rune::El;
use rune_kit::Kit;

use crate::ui::bindings;
use crate::{App, Screen};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Inspector,
    NowRail,
}

pub fn shown(s: &App) -> Option<Panel> {
    match &s.screen {
        Screen::Session => s.selected.as_deref().and_then(|id| crate::ui::gone::shown(s, id)).map(|_| Panel::Inspector),
        Screen::Project(key) => (s.ov.d.project(key).is_some() && !super::layout::board_for(s, key)).then_some(Panel::Inspector),
        Screen::Work(key) => s.ov.d.work.contains_key(key).then_some(Panel::Inspector),
        Screen::Now => (!s.ov.now_brief).then_some(Panel::NowRail),
        _ => None,
    }
}

pub fn is_open(s: &App) -> bool {
    match shown(s) {
        Some(Panel::Inspector) => s.ov.inspector.is_open(),
        Some(Panel::NowRail) => s.ov.now_rail.is_open(),
        None => false,
    }
}

pub fn toggle(s: &mut App) {
    match shown(s) {
        Some(Panel::Inspector) => s.ov.inspector.toggle(),
        Some(Panel::NowRail) => super::layout::toggle_pane(s, 2),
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
