use super::*;
use crate::over::listing;

pub struct Chats;

pub const KIND: &dyn Kind = &Chats;

impl Kind for Chats {
    fn name(&self) -> &'static str {
        agenthail_ui::nav::CHATS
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
