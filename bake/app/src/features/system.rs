use super::Feature;
use crate::commands::{Command, Group};
use agenthail_ui::{form, icons};

pub const FEATURE: Feature = Feature { commands: COMMANDS, ..Feature::NONE };

const COMMANDS: &[Command] = &[
    Command::new("refresh", "Refresh", |s, _| {
        crate::over::search::refresh(s);
        true
    })
    .keys("mod+r")
    .group(Group::View)
    .menu("View", "Refresh")
    .row(&icons::ROTATE, |_| Some("Refresh".into())),
    Command::new("restartDaemon", "Restart Agenthail", |s, _| {
        crate::ui::connect::start_daemon(s);
        true
    })
    .row(&icons::ROTATE_CW, |_| (!form::touch()).then(|| "Restart Agenthail".into())),
    Command::new("showActivity", "Activity history", |s, tx| {
        crate::over::search::activity::open(s, tx);
        true
    })
    .row(&icons::ACTIVITY, |_| Some("Activity history".into())),
];
