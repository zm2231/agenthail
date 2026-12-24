//! Every kind of page a pane can show, each defined once in its own file. Tabs, panes, the sidebar and navigation ask a
//! page these questions and never which kind it is.
mod app_page;
mod apps;
mod chat;
mod chats;
mod home;
mod new_chat;
mod project;
mod work;

use agenthail_ui::nav::Route;
use rune::{Cx, El, Icon, KeyEvent, Tx};
use rune_kit::KitTheme;

use crate::App;
use crate::shell::beside::Under;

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

/// What a page draws with.
pub struct Drawing<'a> {
    pub chrome: &'a KitTheme,
    /// Dialogs and menus that lie over the window.
    pub layer: &'a mut Vec<El>,
}

/// One kind of page. `at` is always an address of this kind.
pub trait Kind: Sync {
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

    /// Another pane has the keyboard now.
    fn put_down(&self, _: &mut App) {}

    /// Whether two panes can have the same page.
    fn copies(&self) -> bool {
        true
    }
}

pub fn of(at: &Route) -> &'static dyn Kind {
    match at {
        Route::Home => &home::Home,
        Route::Project { .. } => &project::Project,
        Route::Session { .. } => &chat::Chat,
        Route::Work { .. } => &work::Work,
        Route::Sessions { .. } => &chats::Chats,
        Route::Apps => &apps::Apps,
        Route::Page { .. } => &app_page::AppPage,
        Route::NewSession { .. } => &new_chat::NewChat,
    }
}

pub fn all() -> [&'static dyn Kind; 8] {
    [&home::Home, &project::Project, &chat::Chat, &work::Work, &chats::Chats, &apps::Apps, &app_page::AppPage, &new_chat::NewChat]
}

/// The project the page in this pane is about.
pub fn project_of(s: &App) -> Option<String> {
    s.route().and_then(|at| of(at).project(s, at))
}
