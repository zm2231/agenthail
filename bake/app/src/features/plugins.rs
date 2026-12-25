use super::Feature;
use crate::kinds::*;
use crate::plugins;

/// The pages plugins add, each at `plugin/<name>`.
pub struct Plugins;

pub const FEATURE: Feature = Feature { pages: &[&Plugins], ..Feature::NONE };

const NAME: &str = "plugin";
const ICON: &Icon = &rune_theme_opencode::icons::EXTENSIONS;

/// The plugin whose own page is at an address.
pub fn plugin<'a>(s: &'a App, at: &Route) -> Option<&'a plugins::Plugin> {
    if !at.is(NAME) {
        return None;
    }
    plugins::get(s, at.parts().first()?).filter(|p| p.manifest.page)
}

impl Kind for Plugins {
    fn name(&self) -> &'static str {
        NAME
    }

    fn opens(&self, at: &Route) -> bool {
        at.parts().len() == 1
    }

    fn listed(&self, s: &App) -> Vec<Listed> {
        let pages = s.plugins.plugins.iter().filter(|p| p.manifest.page);
        pages.map(|p| Listed { place: 10, at: Route::at(NAME, vec![p.name.to_string()]), icon: ICON, words: p.manifest.title.clone(), hint: None, working: false }).collect()
    }

    fn put_down(&self, s: &mut App) {
        plugins::put_down(s);
    }

    fn title(&self, s: &App, at: &Route) -> String {
        plugin(s, at).map_or_else(|| at.parts().concat(), |p| p.manifest.title.clone())
    }

    fn mark(&self, _: &App, _: &Route) -> Mark {
        Mark::Glyph(Glyph(ICON))
    }

    fn draw(&self, s: &App, cx: &mut Cx<App>, at: &Route, d: &mut Drawing) -> El {
        match plugin(s, at) {
            Some(plugin) => plugins::draw(s, cx, plugin, d.chrome),
            None if at.parts().first().is_some_and(|name| plugins::is_off(s, name)) => missing(s, cx, d, "This plugin is off. You can turn it on in Settings, under General."),
            None if at.parts().first().is_some_and(|name| plugins::is_refused(s, name)) => missing(s, cx, d, "This plugin isn't running, as its files couldn't be loaded."),
            None => missing(s, cx, d, "This plugin isn't installed."),
        }
    }
}
