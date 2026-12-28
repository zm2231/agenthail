use super::Feature;
use crate::commands::{Command, Group};
use crate::over::nav;
use crate::ui::{keys, new_session, tabs};
use agenthail_ui::nav::{Event, Route};

pub const FEATURE: Feature = Feature { commands: COMMANDS, ..Feature::NONE };

const COMMANDS: &[Command] = &[
    Command::new("newTab", "New tab", |s, tx| {
        if tabs::strip_on(s) {
            nav::send(s, Event::NewTab(Route::home()));
        } else {
            new_session::open_here(s, tx);
        }
        true
    })
    .keys("mod+t")
    .group(Group::Sessions)
    .menu("File", "New Tab"),
    // The menu bar's own Close item stands for this one, as it closes the window when there's no tab to close.
    Command::new(keys::CLOSE_TAB, "Close tab", |s, tx| {
        keys::close_tab_or_window(s, tx);
        true
    })
    .keys("mod+w")
    .group(Group::Sessions),
    Command::new("nextTab", "Next tab", |s, _| {
        tabs::step(s, 1);
        true
    })
    .keys("shift+mod+bracketright")
    .group(Group::Sessions)
    .menu("Chat", "Next Tab"),
    Command::new("previousTab", "Previous tab", |s, _| {
        tabs::step(s, -1);
        true
    })
    .keys("shift+mod+bracketleft")
    .group(Group::Sessions)
    .menu("Chat", "Previous Tab"),
];
