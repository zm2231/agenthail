use super::Feature;
use crate::commands::{Command, Group, Menu};
use crate::over::panel;
use agenthail_ui::icons;

pub const FEATURE: Feature = Feature { commands: COMMANDS, ..Feature::NONE };

const COMMANDS: &[Command] = &[
    Command::new("toggleInspector", "Show or hide inspector", |s, _| {
        panel::toggle(s);
        true
    })
    .keys("alt+mod+i")
    .group(Group::View)
    .full_menu(Menu { or: Some((panel::is_open, "Hide Inspector")), ..Menu::new("View", "Show Inspector") })
    .row(&icons::PANEL_RIGHT, |s| panel::shown(s).map(|_| if panel::is_open(s) { "Hide inspector" } else { "Show inspector" }.into())),
    Command::new("panelBeside", "Open the panel's view beside the chat", |s, tx| {
        crate::ui::panel::open_beside(s, tx);
        true
    })
    .row(&icons::SPLIT_RIGHT, |s| crate::ui::panel::page(s).map(|at| crate::ui::panel::beside_words(s, &at))),
];
