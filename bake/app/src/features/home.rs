use super::Feature;
use crate::kinds::*;
use crate::over::nav;
use crate::commands::Command;

pub struct Home;

pub const FEATURE: Feature = Feature { pages: &[&Home], commands: COMMANDS, ..Feature::NONE };

const COMMANDS: &[Command] = &[
    Command::new("goHome", "Home", |s, _| {
        nav::go(s, Route::home());
        true
    })
    .fixed_keys("shift+mod+n"),
    Command::new("nextNeed", "Next chat that needs you", |s, tx| {
        crate::over::next_need(s, tx);
        true
    })
    .fixed_keys("mod+j"),
];

impl Kind for Home {
    fn name(&self) -> &'static str {
        agenthail_ui::nav::HOME
    }

    fn listed(&self, _: &App) -> Vec<Listed> {
        vec![Listed { at: Route::home(), place: 0, icon: &agenthail_ui::icons::HOME, words: "Home".into(), hint: hint("goHome"), working: false }]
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

    fn toolbar(&self, s: &App, k: &rune_kit::Kit) -> Option<(El, El)> {
        Some(crate::over::home::toolbar(s, k))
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
