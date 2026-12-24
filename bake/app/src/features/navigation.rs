use super::Feature;
use crate::commands::{Command, Group, Menu};
use crate::over::nav;

pub const FEATURE: Feature = Feature { commands: COMMANDS, ..Feature::NONE };

const COMMANDS: &[Command] = &[
    Command::new("goBack", "Back", |s, _| nav::back(s)).keys("mod+bracketleft").group(Group::View).while_typing().full_menu(Menu { enabled: Some(nav::can_back), ..Menu::new("View", "Back") }),
    Command::new("goForward", "Forward", |s, _| nav::forward(s)).keys("mod+bracketright").group(Group::View).while_typing().full_menu(Menu { enabled: Some(nav::can_forward), ..Menu::new("View", "Forward") }),
];
