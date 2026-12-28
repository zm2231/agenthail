use agenthail_ui::nav::SlotId;

use super::Feature;
use crate::kinds::*;
use crate::over::nav::entry_of;
use crate::shell::beside::Web;

pub struct AppPage;

pub const FEATURE: Feature = Feature { pages: &[&AppPage], ..Feature::NONE };

pub(super) const MARK: Mark = Mark::Glyph(Glyph(&rune_theme_opencode::icons::EXTENSIONS));

pub(super) fn name(s: &App, slot: &SlotId) -> String {
    crate::over::extensions::label(s, &entry_of(&slot))
}

impl Kind for AppPage {
    fn name(&self) -> &'static str {
        agenthail_ui::nav::PAGE
    }

    fn opens(&self, at: &Route) -> bool {
        at.page().is_some()
    }

    fn title(&self, s: &App, at: &Route) -> String {
        at.page().map(|slot| name(s, &slot)).unwrap_or_default()
    }

    fn mark(&self, _: &App, _: &Route) -> Mark {
        MARK
    }

    fn draw(&self, s: &App, cx: &mut Cx<App>, at: &Route, d: &mut Drawing) -> El {
        let Some(slot) = at.page() else { return rune::col() };
        let k = rune_kit::KitCx::kit(cx);
        rune_kit::KitCx::with_kit(cx, d.chrome, |cx| crate::over::extension_page::page(s, cx, &entry_of(&slot), &k))
    }

    fn arrive(&self, s: &mut App, _: &Route) {
        crate::over::extensions::arrived(s);
    }

    fn refresh(&self, s: &mut App, at: &Route) {
        self.arrive(s, at);
    }

    fn scrolls(&self, _: &App, _: &Route) -> Option<Under> {
        Some(Under::Web(Web::Page))
    }
}
