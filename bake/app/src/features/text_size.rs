use super::Feature;
use crate::commands::{Command, Group};
use crate::ui::text_size;

pub const FEATURE: Feature = Feature { commands: COMMANDS, ..Feature::NONE };

const COMMANDS: &[Command] = &[
    Command::new("textBigger", "Make text bigger", |s, _| {
        text_size::step(s, Some(1));
        true
    })
    .keys("mod+equal")
    .group(Group::View)
    .menu("View", "Make Text Bigger"),
    Command::new("textSmaller", "Make text smaller", |s, _| {
        text_size::step(s, Some(-1));
        true
    })
    .keys("mod+minus")
    .group(Group::View)
    .menu("View", "Make Text Smaller"),
    Command::new("textActual", "Actual text size", |s, _| {
        text_size::step(s, None);
        true
    })
    .keys("mod+0")
    .group(Group::View)
    .menu("View", "Actual Text Size"),
];
