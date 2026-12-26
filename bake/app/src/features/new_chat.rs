use super::Feature;
use crate::kinds::*;
use rune_theme_opencode::icons;
use crate::commands::{Command, Group};
use crate::ui::new_session;

pub struct NewChat;

pub const FEATURE: Feature = Feature { pages: &[&NewChat], commands: COMMANDS, ..Feature::NONE };

const COMMANDS: &[Command] = &[
    Command::new("newSession", "New chat", |s, tx| {
        new_session::open_here(s, tx);
        true
    })
    .first()
    .keys("mod+n")
    .group(Group::Sessions)
    .menu("File", "New Chat")
    .row(&icons::PLUS, |_| Some("New chat".into())),
];

impl Kind for NewChat {
    fn name(&self) -> &'static str {
        agenthail_ui::nav::NEW
    }

    fn title(&self, _: &App, _: &Route) -> String {
        "New Chat".into()
    }

    fn mark(&self, _: &App, _: &Route) -> Mark {
        Mark::Glyph(Glyph(&agenthail_ui::icons::PENCIL))
    }

    fn draw(&self, s: &App, cx: &mut Cx<App>, _: &Route, d: &mut Drawing) -> El {
        crate::ui::new_session_body(s, cx, d.chrome, d.layer)
    }

    fn arrive(&self, s: &mut App, _: &Route) {
        new_session::arrived(s);
    }

    fn leave(&self, s: &mut App, _: &Route) {
        new_session::left(s);
    }

    fn scrolls(&self, _: &App, _: &Route) -> Option<Under> {
        Under::list("new-session")
    }

    fn put_down(&self, s: &mut App) {
        new_session::put_down(s);
    }

    /// There's only ever one form.
    fn copies(&self) -> bool {
        false
    }

    fn reopens(&self) -> bool {
        false
    }

    fn closed(&self, s: &mut App, _: &Route) {
        new_session::left(s);
    }
}
