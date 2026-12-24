use super::Feature;
use crate::commands::{Command, Group};
use crate::shell::splits;
use rune_kit::shell::DockEdge;

pub const FEATURE: Feature = Feature { commands: COMMANDS, ..Feature::NONE };

const COMMANDS: &[Command] = &[
    Command::new("splitRight", "Split right", |s, _| {
        splits::split(s, DockEdge::Right);
        true
    })
    .keys("mod+d")
    .group(Group::View)
    .while_typing()
    .menu("View", "Split Right"),
    Command::new("splitDown", "Split down", |s, _| {
        splits::split(s, DockEdge::Bottom);
        true
    })
    .keys("shift+mod+d")
    .group(Group::View)
    .while_typing()
    .menu("View", "Split Down"),
    Command::new("zoomPane", "Fill the window with this pane", |s, _| {
        splits::zoom(s);
        true
    })
    .keys("shift+mod+enter")
    .group(Group::View)
    .while_typing()
    .menu("View", "Zoom Pane"),
    Command::new("paneLeft", "Go to the pane on the left", |s, _| {
        splits::go(s, DockEdge::Left);
        true
    })
    .keys("alt+mod+left")
    .group(Group::View)
    .while_typing(),
    Command::new("paneRight", "Go to the pane on the right", |s, _| {
        splits::go(s, DockEdge::Right);
        true
    })
    .keys("alt+mod+right")
    .group(Group::View)
    .while_typing(),
    Command::new("paneUp", "Go to the pane above", |s, _| {
        splits::go(s, DockEdge::Top);
        true
    })
    .keys("alt+mod+up")
    .group(Group::View)
    .while_typing(),
    Command::new("paneDown", "Go to the pane below", |s, _| {
        splits::go(s, DockEdge::Bottom);
        true
    })
    .keys("alt+mod+down")
    .group(Group::View)
    .while_typing(),
];
