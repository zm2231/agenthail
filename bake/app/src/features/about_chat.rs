use super::Feature;
use crate::kinds::*;
use crate::ui::follow::Follows;
use crate::ui::gone::{self, Look};
use crate::ui::spot::Spot;
use agenthail_ui::theme::{BODY_STRONG, META, ink2, ink3, space};
use feed::catalog::Session;
use feed::gone::{Gone, Why};
use rune::{col, text};
use rune_kit::Kit as Ui;

/// What the panel says of a chat on a page of its own: `overview/<chat>`, what it is and does, and `decisions/<chat>`, what
/// it waits on.
struct About {
    name: &'static str,
    title: &'static str,
    mark: &'static rune::Icon,
    list: &'static str,
    follows: Follows,
    archived: &'static str,
    body: fn(&App, &Session, &Ui) -> El,
}

pub const FEATURE: Feature = Feature { pages: &[&OVERVIEW, &DECISIONS], ..Feature::NONE };

static OVERVIEW: About = About {
    name: agenthail_ui::nav::OVERVIEW,
    title: "Overview",
    mark: &agenthail_ui::icons::ACTIVITY,
    list: "rail",
    follows: Follows::Facts,
    archived: "This chat is archived",
    body: crate::ui::rail::rail,
};

static DECISIONS: About = About {
    name: agenthail_ui::nav::DECISIONS,
    title: "Decisions",
    mark: &agenthail_ui::icons::INBOX,
    list: "panel-decisions",
    follows: Follows::Questions,
    archived: "This chat is archived, so nothing here is waiting.",
    body: |s, x, k| crate::ui::panel_decisions::body(s, x, "", k),
};

fn chat<'a>(s: &'a App, at: &'a Route) -> &'a str {
    feed::composer::current(&s.rekeyed, at.chat().unwrap_or_default())
}

/// Whether another pane fills the window over this one. It catches up when it's back.
fn covered(s: &App) -> bool {
    s.chats.layout.maximized().is_some_and(|id| *id != s.chat().id)
}

fn said(words: &str, k: &Ui) -> El {
    col().w_full().h_full().center().gap(space::S12).padding(space::S24).child(text(words.to_string()).font(k.text(BODY_STRONG)).color(ink2()).wrap())
}

impl About {
    /// Why its chat isn't among those there are.
    fn why(&self, g: &Gone) -> String {
        if g.row.archived || g.why == Why::Archived {
            return self.archived.to_string();
        }
        // What the chat last had is on its own page, not here.
        g.note().replace(" You're reading what it last had.", "")
    }

    fn under(&self, words: String, body: El, k: &Ui) -> El {
        let note = col().w_full().px(space::S16).pt(space::S12).child(text(words).font(k.text(BODY_STRONG)).color(ink2()).wrap());
        col().w_full().h_full().child(note).child(col().w_full().grow(1.0).min_h(0.0).child(body))
    }

    fn shown(&self, s: &App, id: &str, k: &Ui) -> El {
        if let Some(x) = crate::session(s, id).filter(|x| !x.archived) {
            // An empty list of what it waits on says so itself.
            let away = feed::gone::away(x).filter(|_| self.follows == Follows::Facts || crate::ui::panel_decisions::count(s, x) > 0);
            return match away {
                Some((words, _)) => self.under(words, (self.body)(s, x, k), k),
                None => (self.body)(s, x, k),
            };
        }
        match s.missing.get(id).map(|m| &m.look) {
            Some(Look::Found(g)) if self.follows == Follows::Facts => {
                self.under(self.why(g), (self.body)(s, &g.row, k), k)
            }
            Some(Look::Found(g)) => said(&self.why(g), k),
            Some(Look::Deleted(_)) => said("This chat has been removed", k),
            Some(Look::Failed(why)) => {
                let id = id.to_string();
                let again = rune_kit::Button::new("Try again").variant(rune_kit::ButtonVariant::Neutral).on_press(move |s: &mut App| gone::recheck(s, &id)).build(k).key("about-again");
                said("Couldn't read this chat", k).child(text(why.clone()).font(k.text(META)).color(ink3()).wrap()).child(again)
            }
            Some(Look::Pending) | None => said("Looking for this chat…", k),
        }
    }
}

impl Kind for About {
    fn name(&self) -> &'static str {
        self.name
    }

    fn opens(&self, at: &Route) -> bool {
        at.parts().len() == 1
    }

    fn title(&self, s: &App, at: &Route) -> String {
        format!("{} · {}", self.title, crate::ui::tabs::session_title(s, chat(s, at)))
    }

    fn mark(&self, _: &App, _: &Route) -> Mark {
        Mark::Glyph(Glyph(self.mark))
    }

    fn draw(&self, s: &App, cx: &mut Cx<App>, at: &Route, d: &mut Drawing) -> El {
        let id = chat(s, at);
        let main_kit = rune_kit::KitCx::kit(cx);
        rune_kit::KitCx::with_kit(cx, d.chrome, |cx| {
            let k = rune_kit::KitCx::kit(cx);
            let title = crate::over::ui::crumb(&[(&crate::ui::tabs::session_title(s, id), false), (self.title, true)], &k);
            let body = col().key(Spot::here(s).key(self.name)).w_full().h_full().child(self.shown(s, id, &k));
            let page = agenthail_ui::page::Page::new(body).title(crate::over::nav::title(s, &k, title)).actions(crate::over::ui::needs_button(s, &k));
            crate::over::ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, None, None, &k)), page, &main_kit)
        })
    }

    fn arrive(&self, s: &mut App, at: &Route) {
        let id = chat(s, at).to_string();
        crate::load_pane(s, &id);
    }

    fn refresh(&self, s: &mut App, at: &Route) {
        if !covered(s) {
            self.arrive(s, at);
        }
    }

    fn poll(&self, s: &mut App) -> bool {
        let Some(id) = s.route().filter(|at| at.is(self.name) && !covered(s)).map(|at| chat(s, at).to_string()) else { return false };
        if !s.panes.contains_key(&id) {
            crate::load_pane(s, &id);
        }
        false
    }

    fn reads(&self, s: &App, at: &Route) -> Option<String> {
        Some(chat(s, at).to_string())
    }

    fn follows(&self, s: &App, at: &Route) -> Option<(String, Follows)> {
        Some((chat(s, at).to_string(), self.follows))
    }

    fn project(&self, s: &App, at: &Route) -> Option<String> {
        crate::session(s, chat(s, at)).filter(|x| x.project.is_some()).map(feed::catalog::Session::project_key)
    }

    fn ledger(&self, s: &App, at: &Route) -> Option<String> {
        crate::over::lead::project_led_by(s, chat(s, at)).map(str::to_string).or_else(|| self.project(s, at))
    }

    fn row(&self, s: &App, at: &Route) -> Option<String> {
        let id = chat(s, at);
        s.ov.d.session(id).is_some().then(|| crate::shell::rows::chat_key(id))
    }

    fn scrolls(&self, s: &App, _: &Route) -> Option<Under> {
        Under::list(Spot::here(s).key(self.list))
    }
}
