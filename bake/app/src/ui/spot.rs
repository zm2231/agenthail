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

    /// A name for one of its elements, as it may be drawn in several places at once.
    pub fn key(self, name: &str) -> String {
        match self {
            Spot::Panel => name.to_string(),
            Spot::Page(pane, tab) => format!("{name}-page-{pane}-{tab}"),
        }
    }
}
