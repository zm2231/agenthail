use super::Feature;
use crate::kinds::*;
use crate::views::{Key, Place};

/// A web view an agent made, on a page of its own, at `view/<chat>/<name>`.
pub struct View;

pub const FEATURE: Feature = Feature { pages: &[&View], ..Feature::NONE };

fn parts<'a>(s: &'a App, at: &'a Route) -> Option<(&'a str, &'a str)> {
    let [chat, name] = at.parts() else { return None };
    Some((feed::composer::current(&s.rekeyed, chat), name))
}

fn covered(s: &App) -> bool {
    s.chats.layout.maximized().is_some_and(|id| *id != s.chat().id)
}

impl Kind for View {
    fn name(&self) -> &'static str {
        agenthail_ui::nav::VIEW
    }

    fn opens(&self, at: &Route) -> bool {
        at.parts().len() == 2
    }

    fn title(&self, s: &App, at: &Route) -> String {
        let Some((chat, name)) = parts(s, at) else { return String::new() };
        crate::views::title(s, chat, name)
    }

    fn mark(&self, _: &App, _: &Route) -> Mark {
        Mark::Glyph(Glyph(&agenthail_ui::icons::VIEW))
    }

    fn draw(&self, s: &App, cx: &mut Cx<App>, at: &Route, d: &mut Drawing) -> El {
        let Some((chat, name)) = parts(s, at) else { return rune::col() };
        let main_kit = rune_kit::KitCx::kit(cx);
        rune_kit::KitCx::with_kit(cx, d.chrome, |cx| {
            let k = rune_kit::KitCx::kit(cx);
            let title = crate::over::ui::crumb(&[(&crate::ui::tabs::session_title(s, chat), false), (&crate::views::title(s, chat, name), true)], &k);
            // One for each tab: the name of its element is the pane's and the tab's too.
            let place = Place::here(s);
            let view = crate::ui::panel::frame(s, &Key::new(chat, name, place), None, &k);
            let body = rune::col().w_full().h_full().padding(6.0).child(view.grow(1.0).min_h(0.0));
            let page = agenthail_ui::page::Page::new(body).title(crate::over::nav::title(s, &k, title)).actions(crate::over::ui::needs_button(s, &k));
            crate::over::ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, None, None, &k)), page, &main_kit)
        })
    }

    fn arrive(&self, s: &mut App, at: &Route) {
        if let Some(chat) = parts(s, at).map(|(chat, _)| chat.to_string()) {
            crate::load_pane(s, &chat);
        }
    }

    fn refresh(&self, s: &mut App, at: &Route) {
        if !covered(s) {
            self.arrive(s, at);
        }
    }

    fn poll(&self, s: &mut App) -> bool {
        let chat = s.route().filter(|at| at.is(self.name()) && !covered(s)).and_then(|at| parts(s, at)).map(|(chat, _)| chat.to_string());
        if let Some(chat) = chat.filter(|chat| !s.panes.contains_key(chat)) {
            crate::load_pane(s, &chat);
        }
        false
    }

    /// The chat, as a new version of the view comes with its conversation.
    fn reads(&self, s: &App, at: &Route) -> Option<String> {
        parts(s, at).map(|(chat, _)| chat.to_string())
    }

    fn project(&self, s: &App, at: &Route) -> Option<String> {
        crate::session(s, parts(s, at)?.0).filter(|x| x.project.is_some()).map(feed::catalog::Session::project_key)
    }

    fn row(&self, s: &App, at: &Route) -> Option<String> {
        let (chat, _) = parts(s, at)?;
        s.ov.d.session(chat).is_some().then(|| crate::shell::rows::chat_key(chat))
    }

    fn scrolls(&self, s: &App, at: &Route) -> Option<Under> {
        let (chat, name) = parts(s, at)?;
        Some(Under::Web(crate::shell::beside::Web::View(Key::new(chat, name, Place::here(s)))))
    }
}
