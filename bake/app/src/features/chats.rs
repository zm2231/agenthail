use super::Feature;
use crate::kinds::*;
use crate::over::nav;
use crate::commands::{Command, Group};
use crate::over::listing;

pub struct Chats;

pub const FEATURE: Feature = Feature { pages: &[&Chats], commands: COMMANDS, ..Feature::NONE };

const COMMANDS: &[Command] = &[
    Command::new("showChats", "Chats", |s, _| {
        nav::go(s, Route::chats());
        true
    })
    .fixed_keys("shift+mod+s"),
    Command::new("findSession", "Find chat", |s, tx| {
        crate::over::sessions::open(s, |list| list.query.focused = true);
        s.chat_mut().composer.focused = false;
        tx.focus(s.chat().key("sessions-search"), false);
        true
    })
    .keys("mod+f")
    .group(Group::Sessions),
    Command::new("showWorking", "Chats that are working", |s, _| {
        crate::over::sessions::open(s, |list| list.status = Some("working".into()));
        true
    }),
];

impl Kind for Chats {
    fn name(&self) -> &'static str {
        agenthail_ui::nav::CHATS
    }

    fn listed(&self, s: &App) -> Vec<Listed> {
        let working = s.ov.d.working(&feed::derive::needs::needy(&s.ov.needs, None));
        let hint = if working > 0 { Some(format!("{working} working")) } else { hint("showChats") };
        vec![Listed { at: Route::chats(), place: 1, icon: &agenthail_ui::icons::MESSAGE, words: "Chats".into(), hint, working: working > 0 }]
    }

    fn title(&self, _: &App, _: &Route) -> String {
        "Chats".into()
    }

    fn mark(&self, _: &App, _: &Route) -> Mark {
        Mark::Glyph(Glyph(&agenthail_ui::icons::MESSAGE))
    }

    fn draw(&self, s: &App, cx: &mut Cx<App>, _: &Route, d: &mut Drawing) -> El {
        let k = rune_kit::KitCx::kit(cx);
        rune_kit::KitCx::with_kit(cx, d.chrome, |cx| crate::over::sessions::view(s, cx, d.layer, &k))
    }

    fn scrolls(&self, _: &App, _: &Route) -> Option<Under> {
        Under::list("sessions")
    }

    fn put_down(&self, s: &mut App) {
        let list = listing::state_mut(s);
        list.query.focused = false;
        list.close_menus();
    }

    fn state(&self) -> Option<Box<dyn std::any::Any>> {
        Some(Box::new(listing::State::default()))
    }

    fn poll(&self, s: &mut App) -> bool {
        listing::poll(s)
    }

    fn menu_open(&self, s: &App) -> bool {
        listing::state(s).menu_open()
    }
}
