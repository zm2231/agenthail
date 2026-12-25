//! Where a view of a chat is drawn: the window's panel, or a page of its own. The same view can be in several at once.
use agenthail_ui::nav::TabId;

use crate::App;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Spot {
    Panel,
    /// A page in one tab of a pane.
    Page(super::chat_pane::Id, TabId),
}

impl Spot {
    /// The page on show in this pane.
    pub fn here(s: &App) -> Spot {
        let nav = &s.chat().nav;
        Spot::Page(s.chat().id, nav.ids()[nav.active()])
    }

    /// Where what this pane draws of a chat is: its page, or the panel when it shows the chat itself.
    pub fn drawn(s: &App) -> Spot {
        if s.route().is_some_and(|at| at.chat().is_some() && at.session_id().is_none()) { Spot::here(s) } else { Spot::Panel }
    }

    /// The chat it shows, while it's in view.
    pub fn chat(self, s: &App) -> Option<&str> {
        let Spot::Page(pane, tab) = self else { return s.selected() };
        let pane = crate::shell::splits::drawn(&s.chats).find(|p| p.id == pane)?;
        let nav = &pane.nav;
        nav.route().filter(|_| nav.ids()[nav.active()] == tab)?.chat().map(|id| feed::composer::current(&s.rekeyed, id))
    }

    /// Lays out what it says: across the panel, or in a page's column.
    pub fn column(self, scroller: rune::El, said: rune::El) -> rune::El {
        match self {
            Spot::Panel => scroller.child(said),
            Spot::Page(..) => scroller.items_center().child(said.max_w(agenthail_ui::page::metrics().column_max)),
        }
    }

    /// A name for one of its elements, as it may be drawn in several places at once.
    pub fn key(self, name: &str) -> String {
        match self {
            Spot::Panel => name.to_string(),
            Spot::Page(pane, tab) => format!("{name}-page-{pane}-{tab}"),
        }
    }
}
