//! Everything a person can tell the app to do. A feature lists its commands, each written once: its name, its keys, where
//! it's offered and what it does. Settings, the menu bar, Jump to and the keyboard all read them from here.
mod shortcuts;

use std::sync::{LazyLock, Mutex, RwLock};

use feed::catalog::Session;
use rune::{Icon, Tx};

pub use shortcuts::Shortcuts;

use crate::App;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Sessions,
    View,
    Composer,
    Plugins,
}

impl Group {
    pub const ALL: [Group; 4] = [Group::Sessions, Group::View, Group::Composer, Group::Plugins];

    pub fn title(self) -> &'static str {
        match self {
            Group::Sessions => "Chats",
            Group::View => "View",
            Group::Composer => "Message box",
            Group::Plugins => "Plugins",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keys {
    None,
    /// Until the person chooses others in Settings.
    Usual(&'static str),
    Fixed(&'static str),
}

impl Keys {
    pub fn spec(self) -> Option<&'static str> {
        match self {
            Keys::None => None,
            Keys::Usual(spec) | Keys::Fixed(spec) => Some(spec),
        }
    }
}

/// Whether the command did something, so the key that ran it goes no further.
#[derive(Clone, Copy)]
pub enum Run {
    App(fn(&mut App, &mut Tx) -> bool),
    /// Only while typing a message, with the chat it's for.
    Message(fn(&mut App, &Session, &mut Tx) -> bool),
    /// A function of a plugin's, by the plugin's name and its own.
    Plugin(&'static str, &'static str),
}

/// Its item in the menu bar.
#[derive(Clone, Copy)]
pub struct Menu {
    pub of: &'static str,
    pub title: &'static str,
    /// Another title, while this holds.
    pub or: Option<(fn(&App) -> bool, &'static str)>,
    pub enabled: Option<fn(&App) -> bool>,
    pub checked: Option<fn(&App) -> bool>,
}

/// Its row in Jump to.
#[derive(Clone, Copy)]
pub enum Row {
    /// What it's called now, or nothing while it doesn't apply.
    Named(&'static Icon, fn(&App) -> Option<String>),
    /// By its title.
    Always(&'static Icon),
}

#[derive(Clone, Copy)]
pub struct Command {
    /// Saved shortcuts are kept by this, so it can't change.
    pub id: &'static str,
    pub title: &'static str,
    pub keys: Keys,
    /// Where Settings lists it. Without one it isn't listed.
    pub group: Option<Group>,
    menu: Option<Menu>,
    row: Option<Row>,
    /// Its keys also work while typing a message.
    pub while_typing: bool,
    /// Ahead of other features' commands wherever they're listed.
    pub first: bool,
    run: Run,
}

impl std::fmt::Debug for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.id)
    }
}

impl PartialEq for Command {
    fn eq(&self, other: &Command) -> bool {
        self.id == other.id
    }
}

impl Menu {
    pub const fn new(of: &'static str, title: &'static str) -> Menu {
        Menu { of, title, or: None, enabled: None, checked: None }
    }
}

impl Command {
    /// One of a plugin's, run by calling its function.
    pub fn plugin(id: &'static str, title: &'static str, keys: Keys, plugin: &'static str, function: &'static str) -> Command {
        Command { id, title, keys, group: Some(Group::Plugins), menu: Some(Menu::new("View", title)), row: Some(Row::Always(&rune_theme_opencode::icons::EXTENSIONS)), while_typing: false, first: false, run: Run::Plugin(plugin, function) }
    }

    /// Whether it's the same command of a plugin's in every way.
    fn same_as(&self, other: &Command) -> bool {
        let function = |c: &Command| if let Run::Plugin(plugin, function) = c.run { Some((plugin, function)) } else { None };
        (self.id, self.title, self.keys, function(self)) == (other.id, other.title, other.keys, function(other))
    }

    pub fn menu_item(&self) -> Option<Menu> {
        self.menu
    }

    pub fn jump_row(&self) -> Option<Row> {
        self.row
    }

    pub fn what(&self) -> Run {
        self.run
    }

    /// Whether it needs no message being typed.
    pub const fn works_anywhere(&self) -> bool {
        !matches!(self.run, Run::Message(_))
    }

    pub const fn new(id: &'static str, title: &'static str, run: fn(&mut App, &mut Tx) -> bool) -> Command {
        Command { id, title, keys: Keys::None, group: None, menu: None, row: None, while_typing: false, first: false, run: Run::App(run) }
    }

    /// One that works on the message being typed.
    pub const fn message(id: &'static str, title: &'static str, spec: &'static str, run: fn(&mut App, &Session, &mut Tx) -> bool) -> Command {
        Command { id, title, keys: Keys::Usual(spec), group: Some(Group::Composer), menu: None, row: None, while_typing: true, first: false, run: Run::Message(run) }
    }

    pub const fn keys(self, spec: &'static str) -> Command {
        Command { keys: Keys::Usual(spec), ..self }
    }

    pub const fn fixed_keys(self, spec: &'static str) -> Command {
        Command { keys: Keys::Fixed(spec), ..self }
    }

    pub const fn group(self, group: Group) -> Command {
        Command { group: Some(group), ..self }
    }

    pub const fn first(self) -> Command {
        Command { first: true, ..self }
    }

    pub const fn while_typing(self) -> Command {
        Command { while_typing: true, ..self }
    }

    /// Stops the build when a message box's command is offered where there's no message.
    const fn anywhere(&self) {
        assert!(self.works_anywhere(), "only a command that works anywhere can have a menu item or a Jump to row");
    }

    pub const fn menu(self, of: &'static str, title: &'static str) -> Command {
        self.anywhere();
        Command { menu: Some(Menu::new(of, title)), ..self }
    }

    pub const fn full_menu(self, menu: Menu) -> Command {
        self.anywhere();
        Command { menu: Some(menu), ..self }
    }

    pub const fn row(self, icon: &'static Icon, title: fn(&App) -> Option<String>) -> Command {
        self.anywhere();
        Command { row: Some(Row::Named(icon, title)), ..self }
    }
}

type List = &'static [&'static Command];

/// The app's own commands, and then plugins'.
static ALL: LazyLock<RwLock<List>> = LazyLock::new(|| RwLock::new(Box::leak(own().into_boxed_slice())));

fn own() -> Vec<&'static Command> {
    let mut own: Vec<_> = crate::features::all().iter().flat_map(|f| f.commands).collect();
    own.sort_by_key(|c| !c.first);
    own
}

pub fn all() -> List {
    *ALL.read().unwrap_or_else(|e| e.into_inner())
}

/// What a plugin's command's id starts with.
pub const PLUGIN: &str = "plugin.";

/// Puts plugins' commands after the app's own. Commands and lists are leaked, each once however often it comes back.
pub fn set_added(added: Vec<Command>) {
    static MADE: Mutex<(Vec<&'static Command>, Vec<List>)> = Mutex::new((Vec::new(), Vec::new()));
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = own();
    for new in added {
        let known = made.0.iter().copied().find(|c| c.same_as(&new)).unwrap_or_else(|| Box::leak(Box::new(new)));
        if !made.0.iter().any(|c| std::ptr::eq(*c, known)) {
            made.0.push(known);
        }
        all.push(known);
    }
    let same = |list: &List| list.len() == all.len() && list.iter().zip(&all).all(|(a, b)| std::ptr::eq(*a, *b));
    if same(&self::all()) {
        return;
    }
    let list = made.1.iter().copied().find(same).unwrap_or_else(|| Box::leak(all.into_boxed_slice()));
    if !made.1.iter().any(|l| std::ptr::eq(*l, list)) {
        made.1.push(list);
    }
    *ALL.write().unwrap_or_else(|e| e.into_inner()) = list;
    drop(made);
    crate::ui::bindings::commands_changed();
}

pub fn command(id: &str) -> Option<&'static Command> {
    all().iter().find(|c| c.id == id).copied()
}

pub fn run(s: &mut App, id: &str, tx: &mut Tx) -> bool {
    match command(id).map(|c| c.run) {
        Some(Run::App(run)) => run(s, tx),
        Some(Run::Plugin(plugin, function)) => crate::plugins::call(s, plugin, function),
        Some(Run::Message(_)) | None => false,
    }
}

/// The keys that run a command now, as they're shown.
pub fn shown_keys(id: &str) -> Option<String> {
    crate::ui::bindings::shortcut(id).map(|keys| crate::ui::bindings::keycaps(&keys))
}
