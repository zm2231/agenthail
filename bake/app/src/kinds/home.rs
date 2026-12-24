use super::*;

pub struct Home;

pub const KIND: &dyn Kind = &Home;

impl Kind for Home {
    fn name(&self) -> &'static str {
        agenthail_ui::nav::HOME
    }

    fn title(&self, _: &App, _: &Route) -> String {
        "Home".into()
    }

    fn mark(&self, _: &App, _: &Route) -> Mark {
        Mark::Glyph(Glyph(&agenthail_ui::icons::HOME))
    }

    fn draw(&self, s: &App, cx: &mut Cx<App>, _: &Route, d: &mut Drawing) -> El {
        let k = rune_kit::KitCx::kit(cx);
        rune_kit::KitCx::with_kit(cx, d.chrome, |cx| crate::over::home::page(s, cx, &k))
    }

    fn leave(&self, s: &mut App, _: &Route) {
        if let Some(at) = crate::quiet::stamp(s) {
            s.ov.looked_now = Some(at);
            s.ov.arrange();
        }
    }

    fn shows_every_project(&self) -> bool {
        true
    }

    fn scrolls(&self, _: &App, _: &Route) -> Option<Under> {
        Under::list("home-page")
    }
}
