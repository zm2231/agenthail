use super::*;

pub struct Apps;

pub const KIND: &dyn Kind = &Apps;

impl Kind for Apps {
    fn name(&self) -> &'static str {
        agenthail_ui::nav::APPS
    }

    fn title(&self, _: &App, _: &Route) -> String {
        "Apps".into()
    }

    fn mark(&self, _: &App, _: &Route) -> Mark {
        app_page::MARK
    }

    fn draw(&self, s: &App, cx: &mut Cx<App>, _: &Route, d: &mut Drawing) -> El {
        let k = rune_kit::KitCx::kit(cx);
        rune_kit::KitCx::with_kit(cx, d.chrome, |cx| crate::over::extensions::hub(s, cx, &k))
    }

    fn arrive(&self, s: &mut App, _: &Route) {
        crate::over::extensions::arrived(s);
    }

    fn refresh(&self, s: &mut App, at: &Route) {
        self.arrive(s, at);
    }

    fn scrolls(&self, _: &App, _: &Route) -> Option<Under> {
        Under::list("extensions")
    }
}
