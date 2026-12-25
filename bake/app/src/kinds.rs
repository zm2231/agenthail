//! Every kind of page a pane can show, each defined once, by the feature it belongs to. Tabs, panes, the sidebar and navigation ask a
//! page these questions and never which kind it is. To add one, list it in a feature.
use std::sync::LazyLock;

pub use agenthail_ui::nav::Route;
pub use rune::{Cx, El, Icon, KeyEvent, Tx};
use rune_kit::KitTheme;

pub use crate::App;
pub use crate::shell::beside::Under;

/// What a tab shows before its title.
#[derive(Clone, Hash)]
pub enum Mark {
    Glyph(Glyph),
    /// A project's initial.
    Avatar(String),
    /// The agent behind a chat.
    Agent(String),
}

#[derive(Clone, Copy)]
pub struct Glyph(pub &'static Icon);

impl std::hash::Hash for Glyph {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::ptr::from_ref(self.0).hash(state);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Status {
    #[default]
    Quiet,
    Working,
    NeedsYou,
}

/// A page's row at the top of the sidebar.
pub struct Listed {
    /// Lower comes first.
    pub place: u8,
    /// The page it opens.
    pub at: Route,
    pub icon: &'static Icon,
    pub words: String,
    /// Said at the end of the row.
    pub hint: Option<String>,
    pub working: bool,
}

/// The keys that open a page, for the end of its row. A phone has none.
pub fn hint(command: &str) -> Option<String> {
    if agenthail_ui::form::touch() { None } else { crate::commands::shown_keys(command) }
}

/// What a page draws with.
pub struct Drawing<'a> {
    pub chrome: &'a KitTheme,
    /// Dialogs and menus that lie over the window.
    pub layer: &'a mut Vec<El>,
}

/// One kind of page. `at` is always an address of this kind.
pub trait Kind: Sync {
    /// What its addresses and links start with. Saved tabs hold it, so it can't change.
    fn name(&self) -> &'static str;

    /// Whether an address read from a link or a saved tab names one of these pages.
    fn opens(&self, at: &Route) -> bool {
        at.parts().is_empty()
    }

    fn title(&self, s: &App, at: &Route) -> String;
    fn mark(&self, s: &App, at: &Route) -> Mark;
    fn draw(&self, s: &App, cx: &mut Cx<App>, at: &Route, d: &mut Drawing) -> El;

    fn status(&self, _: &App, _: &Route) -> Status {
        Status::Quiet
    }

    /// A tab turned to this page.
    fn arrive(&self, _: &mut App, _: &Route) {}

    /// The tab showing it turned to another page or closed.
    fn leave(&self, _: &mut App, _: &Route) {}

    /// What the page shows may have changed while the app wasn't connected.
    fn refresh(&self, _: &mut App, _: &Route) {}

    /// The chat whose conversation it shows a part of, which is kept up to date with it without counting as looked at.
    fn reads(&self, _: &App, _: &Route) -> Option<String> {
        None
    }

    /// The chat it shows, and what of it besides the conversation, kept up to date the same way.
    fn follows(&self, _: &App, _: &Route) -> Option<(String, crate::ui::follow::Follows)> {
        None
    }

    /// The project it's about.
    fn project(&self, _: &App, _: &Route) -> Option<String> {
        None
    }

    /// Its row in the sidebar.
    fn row(&self, _: &App, _: &Route) -> Option<String> {
        None
    }

    /// The ledger its work is read from, by the ledger's own key.
    fn ledger(&self, s: &App, at: &Route) -> Option<String> {
        self.project(s, at)
    }

    /// What's above it: beside the tabs, and at the end. Kept when a plugin draws the page instead.
    fn toolbar(&self, _: &App, _: &rune_kit::Kit) -> Option<(El, El)> {
        None
    }

    /// Its rows at the top of the sidebar.
    fn listed(&self, _: &App) -> Vec<Listed> {
        Vec::new()
    }

    /// Whether every project is on this page, so all their work is read.
    fn shows_every_project(&self) -> bool {
        false
    }

    /// What scrolls under a finger beside it.
    fn scrolls(&self, _: &App, _: &Route) -> Option<Under> {
        None
    }

    /// A key nothing else took.
    fn key(&self, _: &mut App, _: &Route, _: &KeyEvent, _: &mut Tx) -> bool {
        false
    }

    /// Runs for every pane between frames, to take in what was read. Whether anything on screen changed.
    fn poll(&self, _: &mut App) -> bool {
        false
    }

    /// What the page keeps in each pane: its search, filters and what it has read. Reached by its type, with
    /// `ChatPane::page`, so the type is this kind's own.
    fn state(&self) -> Option<Box<dyn std::any::Any>> {
        None
    }

    /// Whether a menu of the page's is open in this pane, so window-wide shortcuts wait.
    fn menu_open(&self, _: &App) -> bool {
        false
    }

    /// This pane doesn't have the keyboard any more.
    fn put_down(&self, _: &mut App) {}

    /// Whether a split can show the same page in both panes.
    fn copies(&self) -> bool {
        true
    }

    /// Whether a tab of it that was closed is offered back.
    fn reopens(&self) -> bool {
        true
    }

    /// A tab with it was closed and is gone, its pane too if it was the last. If it was on show, `leave` ran first.
    fn closed(&self, _: &mut App, _: &Route) {}
}

pub fn all() -> &'static [&'static dyn Kind] {
    static ALL: LazyLock<Vec<&'static dyn Kind>> = LazyLock::new(|| crate::features::all().iter().flat_map(|f| f.pages).copied().collect());
    &ALL
}

/// The pages the sidebar lists, in order.
pub fn listed(s: &App) -> Vec<Listed> {
    let mut listed: Vec<_> = all().iter().flat_map(|k| k.listed(s)).collect();
    listed.sort_by_key(|row| row.place);
    listed
}

pub fn of(at: &Route) -> &'static dyn Kind {
    all().iter().find(|k| at.is(k.name())).copied().unwrap_or(&Missing)
}

pub fn opens(at: &Route) -> bool {
    all().iter().any(|k| at.is(k.name()) && k.opens(at))
}

/// Stands in for a page whose kind isn't in this build.
struct Missing;

impl Kind for Missing {
    fn name(&self) -> &'static str {
        ""
    }

    fn title(&self, _: &App, at: &Route) -> String {
        at.kind().to_string()
    }

    fn mark(&self, _: &App, _: &Route) -> Mark {
        Mark::Glyph(Glyph(&rune_theme_opencode::icons::EXTENSIONS))
    }

    fn draw(&self, s: &App, cx: &mut Cx<App>, _: &Route, d: &mut Drawing) -> El {
        missing(s, cx, d, "Agenthail can't open this page.")
    }
}

/// A page that says why there's nothing on it.
pub fn missing(s: &App, cx: &mut Cx<App>, d: &Drawing, why: &str) -> El {
    let main_kit = rune_kit::KitCx::kit(cx);
    rune_kit::KitCx::with_kit(cx, d.chrome, |cx| {
        let k = rune_kit::KitCx::kit(cx);
        let body = rune::col().w_full().h_full().center().child(rune::text(why.to_string()).font(k.text(agenthail_ui::theme::BODY)).color(agenthail_ui::theme::ink2()));
        let page = agenthail_ui::page::Page::new(body).title(crate::over::nav::title(s, &k, rune::el()));
        crate::over::ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, None, None, &k)), page, &main_kit)
    })
}

/// Draws a page, by a plugin that replaces it if there's one.
pub fn draw(s: &App, cx: &mut Cx<App>, at: &Route, d: &mut Drawing) -> El {
    match crate::plugins::instead(s, cx, at, d) {
        Some(page) => page,
        None => of(at).draw(s, cx, at, d),
    }
}

pub fn poll(s: &mut App) -> bool {
    let mut changed = false;
    crate::ui::window::within(s, crate::ui::window::MAIN, |s| {
        crate::ui::chat_pane::each(s, |s| {
            for kind in all() {
                changed |= kind.poll(s);
            }
        });
    });
    changed
}

/// Whether the page in this pane has a menu open.
pub fn menu_open(s: &App) -> bool {
    crate::plugins::menu_open(s) || s.route().is_some_and(|at| of(at).menu_open(s))
}

/// The page this pane draws: the one it's showing, or a removed chat's, which has a page of its own.
pub fn drawn(nav: &agenthail_ui::nav::Nav) -> Option<&Route> {
    use agenthail_ui::nav::{GoneWhy, State};
    match nav.state() {
        State::Showing { route, .. } | State::Gone { route, why: GoneWhy::SessionRemoved, .. } => Some(route),
        State::Gone { .. } | State::Resolving { .. } => None,
    }
}

/// The project the page in this pane is about.
pub fn project_of(s: &App) -> Option<String> {
    s.route().and_then(|at| of(at).project(s, at))
}
