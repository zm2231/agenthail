use super::Feature;
use crate::kinds::*;
use crate::ui::session::{self, Edits};
use crate::ui::spot::Spot;

/// A chat's edits on a page of their own, at `changes/<chat>`.
pub struct Changes;

pub const FEATURE: Feature = Feature { pages: &[&Changes], ..Feature::NONE };

fn chat<'a>(s: &'a App, at: &'a Route) -> &'a str {
    feed::composer::current(&s.rekeyed, at.chat().unwrap_or_default())
}

/// Whether another pane fills the window over this one. It catches up when it's back.
fn covered(s: &App) -> bool {
    s.chats.layout.maximized().is_some_and(|id| *id != s.chat().id)
}

impl Kind for Changes {
    fn name(&self) -> &'static str {
        agenthail_ui::nav::CHANGES
    }

    fn opens(&self, at: &Route) -> bool {
        at.parts().len() == 1
    }

    fn title(&self, s: &App, at: &Route) -> String {
        let id = chat(s, at);
        let saved = if crate::ui::tabs::names(s, id) { None } else { crate::ui::tabs::saved_title(s, at) };
        saved.unwrap_or_else(|| format!("Changes · {}", crate::ui::tabs::session_title(s, id)))
    }

    fn mark(&self, _: &App, _: &Route) -> Mark {
        Mark::Glyph(Glyph(&agenthail_ui::icons::FILE_TEXT))
    }

    fn draw(&self, s: &App, cx: &mut Cx<App>, at: &Route, d: &mut Drawing) -> El {
        let id = chat(s, at);
        let main_kit = rune_kit::KitCx::kit(cx);
        rune_kit::KitCx::with_kit(cx, d.chrome, |cx| {
            let k = rune_kit::KitCx::kit(cx);
            let title = crate::over::ui::crumb(&[(&crate::ui::tabs::session_title(s, id), false), ("Changes", true)], &k);
            let body = rune::col().w_full().h_full().child(session::changes_in(s, Spot::here(s), id, &k));
            let page = agenthail_ui::page::Page::new(body).title(crate::over::nav::title(s, &k, title)).actions(crate::over::ui::needs_button(s, &k));
            crate::over::ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, None, None, &k)), page, &main_kit)
        })
    }

    fn arrive(&self, s: &mut App, at: &Route) {
        let id = chat(s, at).to_string();
        crate::load_pane(s, &id);
        session::follow_edits(s, &id);
    }

    fn refresh(&self, s: &mut App, at: &Route) {
        if !covered(s) {
            self.arrive(s, at);
        }
    }

    fn poll(&self, s: &mut App) -> bool {
        session::drop_closed(s);
        let Some(id) = s.route().filter(|at| at.is(self.name()) && !covered(s)).map(|at| chat(s, at).to_string()) else { return false };
        if !s.panes.contains_key(&id) {
            crate::load_pane(s, &id);
        }
        // Enough to know whether there's more, once its latest part is in.
        if s.panes.get(&id).is_some_and(|p| p.caught_up && p.earlier.next.is_none()) {
            crate::history::load_older(s, &id);
        }
        session::follow_edits(s, &id)
    }

    fn reads(&self, s: &App, at: &Route) -> Option<String> {
        Some(chat(s, at).to_string())
    }

    fn project(&self, s: &App, at: &Route) -> Option<String> {
        crate::session(s, chat(s, at)).filter(|x| x.project.is_some()).map(feed::catalog::Session::project_key)
    }

    fn row(&self, s: &App, at: &Route) -> Option<String> {
        let id = chat(s, at);
        s.ov.d.session(id).is_some().then(|| crate::shell::rows::chat_key(id))
    }

    fn scrolls(&self, s: &App, _: &Route) -> Option<Under> {
        Under::list(session::diff_scroll(Spot::here(s)))
    }

    fn state(&self) -> Option<Box<dyn std::any::Any>> {
        Some(Box::new(Edits::default()))
    }
}
