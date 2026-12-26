//! Where a view of a chat is drawn: the window's panel, or a page of its own. The same view can be in several at once.
use std::cell::Cell;
use std::rc::Rc;

use agenthail_ui::nav::TabId;

use crate::App;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Spot {
    Panel,
    /// A page in one tab of a pane.
    Page(super::chat_pane::Id, TabId),
}

/// Puts `list` in `around` back to where it was left, when its tab is turned to again.
pub fn returns(around: rune::El, list: String, at: Rc<Cell<f32>>) -> rune::El {
    let left = at.get();
    around.on_mount(move |_: &mut App, tx: &mut rune::Tx| {
        if left > 0.0 {
            tx.scroll_to_y(list.clone(), left);
        }
    })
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

    /// Lays out what `list` says of a chat: across the panel, or in a page's column.
    pub fn column(self, s: &App, list: &'static str, chat: &str, scroller: rune::El, said: rune::El) -> rune::El {
        let Some(at) = self.place(s, list, chat) else { return scroller.child(said) };
        let to = at.clone();
        let scroller = scroller.chain_scroll_offset(move |pos| at.set(pos.offset[1]));
        // Another chat in the same tab is another list, from its top.
        returns(rune::col().key(format!("{list}-of-{chat}")).w_full().h_full().child(scroller.items_center().child(said.max_w(agenthail_ui::page::metrics().column_max))), self.key(list), to)
    }

    /// How far down its list of a chat is, if it's a page.
    pub fn place(self, s: &App, list: &'static str, chat: &str) -> Option<Rc<Cell<f32>>> {
        let Spot::Page(pane, tab) = self else { return None };
        Some(s.chats.get(pane)?.place(tab, list, chat, &s.rekeyed))
    }

    /// A name for one of its elements, as it may be drawn in several places at once.
    pub fn key(self, name: &str) -> String {
        match self {
            Spot::Panel => name.to_string(),
            Spot::Page(pane, tab) => format!("{name}-page-{pane}-{tab}"),
        }
    }
}
