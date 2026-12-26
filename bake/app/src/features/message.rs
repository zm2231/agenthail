use super::Feature;
use crate::commands::Command;
use crate::ui::composer_keys::{self as message, Edit};

pub const FEATURE: Feature = Feature { commands: COMMANDS, ..Feature::NONE };

const COMMANDS: &[Command] = &[
    Command::message("composerSendNow", "Send now, steering a running turn", "ctrl+enter", |s, x, tx| message::run(s, x, Edit::SendNow, tx)),
    Command::message("composerInterrupt", "Stop the running turn (twice clears the draft)", "escape", |s, x, tx| message::run(s, x, Edit::Interrupt, tx)),
    Command::message("composerCycleMode", "Change mode", "shift+tab", |s, x, tx| message::run(s, x, Edit::CycleMode, tx)),
    Command::message("composerStash", "Stash the draft, or bring it back", "ctrl+s", |s, x, tx| message::run(s, x, Edit::Stash, tx)),
    Command::message("composerSearchHistory", "Search what you sent", "ctrl+r", |s, x, tx| message::run(s, x, Edit::SearchHistory, tx)),
    Command::message("composerNewline", "New line", "ctrl+j", |s, x, tx| message::run(s, x, Edit::Newline, tx)),
    Command::message("composerDeleteToLineStart", "Delete to start of line", "ctrl+u", |s, x, tx| message::run(s, x, Edit::DeleteToLineStart, tx)),
    Command::message("composerDeleteWordBackward", "Delete previous word", "ctrl+w", |s, x, tx| message::run(s, x, Edit::DeleteWordBackward, tx)),
    Command::message("composerPaste", "Paste (also ⌘V)", "ctrl+v", |s, x, tx| message::run(s, x, Edit::Paste, tx)),
];
