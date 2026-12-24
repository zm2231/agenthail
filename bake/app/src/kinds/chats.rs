use super::*;

pub struct Chats;

impl Kind for Chats {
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
        s.ov.sessions_query.focused = false;
    }
}
