use super::Feature;
use crate::kinds::*;

pub struct Apps;

pub const FEATURE: Feature = Feature { pages: &[&Apps], ..Feature::NONE };

impl Kind for Apps {
    fn name(&self) -> &'static str {
        agenthail_ui::nav::APPS
    }

    fn listed(&self, _: &App) -> Vec<Listed> {
        vec![Listed { at: Route::apps(), place: 2, icon: &rune_theme_opencode::icons::EXTENSIONS, words: "Apps".into(), hint: None, working: false }]
    }

    fn title(&self, _: &App, _: &Route) -> String {
        "Apps".into()
    }

    fn mark(&self, _: &App, _: &Route) -> Mark {
        super::app_page::MARK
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
