use std::cell::Cell;

use feed::composer::Cover;
use rune::{KeyEvent, TextEdit, Tx};

use crate::App;

pub type Id = u32;
pub const FIRST: Id = 0;

pub struct Recall {
    pub look: feed::complete::Look,
    pub shown: String,
    pub unsent: String,
    /// Changed since, so the box holds a draft again even if it reads the same as `shown`.
    pub edited: bool,
}

/// What one chat on screen owns. Two panes never share any of it.
pub struct ChatPane {
    pub id: Id,
    /// None follows the window's page.
    pub chat: Option<String>,
    pub composer: TextEdit,
    pub composer_for: Option<String>,
    /// The draft this pane and the saved one last agreed on. Anything else in the box was typed since.
    pub agreed: String,
    /// An older prompt shown in place of the unsent words. It never becomes the saved draft unless it's changed.
    pub recall: Option<Recall>,
    pub paste: Option<super::paste::Editing>,
    pub cover: Cover,
    pub popup: super::complete::Popup,
    pub attach_menu: Option<super::attach::Open>,
    pub holder_menu: Option<String>,
    pub dropping: bool,
}

impl ChatPane {
    fn new(id: Id, chat: Option<String>) -> ChatPane {
        ChatPane {
            id,
            chat,
            composer: TextEdit::new(""),
            composer_for: None,
            agreed: String::new(),
            recall: None,
            paste: None,
            cover: Cover::default(),
            popup: Default::default(),
            attach_menu: None,
            holder_menu: None,
            dropping: false,
        }
    }

    /// The name of one of this pane's elements. The first pane's names stay bare.
    pub fn key(&self, name: &str) -> String {
        if self.id == FIRST { name.to_string() } else { format!("{name}@{}", self.id) }
    }
}

/// A window's chat panes, never empty.
pub struct Chats {
    panes: Vec<ChatPane>,
    active: Id,
    at: Cell<Option<Id>>,
    next: Id,
    spare: TextEdit,
}

impl Default for Chats {
    fn default() -> Chats {
        Chats { panes: vec![ChatPane::new(FIRST, None)], active: FIRST, at: Cell::new(None), next: FIRST + 1, spare: TextEdit::new("") }
    }
}

impl Chats {
    fn now(&self) -> Id {
        self.at.get().unwrap_or(self.active)
    }

    pub fn get(&self, id: Id) -> Option<&ChatPane> {
        self.panes.iter().find(|p| p.id == id)
    }

    pub fn active_first(&self) -> Vec<Id> {
        let mut ids: Vec<Id> = self.panes.iter().map(|p| p.id).collect();
        ids.sort_by_key(|id| *id != self.active);
        ids
    }

    pub fn iter(&self) -> impl Iterator<Item = &ChatPane> {
        self.panes.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut ChatPane> {
        self.panes.iter_mut()
    }

    pub fn rekeyed(&mut self, old: &str, new: &str) {
        for p in &mut self.panes {
            for id in [&mut p.chat, &mut p.composer_for].into_iter().flatten().filter(|id| *id == old) {
                *id = new.to_string();
            }
        }
    }

    pub fn current(&self) -> &ChatPane {
        self.get(self.now()).unwrap_or(&self.panes[0])
    }

    pub fn current_mut(&mut self) -> &mut ChatPane {
        let id = self.now();
        let at = self.panes.iter().position(|p| p.id == id).unwrap_or(0);
        &mut self.panes[at]
    }
}

impl Chats {
    /// Text `pick` finds in pane `id`. Words typed after it closed go nowhere, never to another chat.
    pub fn edit(&mut self, id: Id, pick: impl Fn(&mut ChatPane) -> Option<&mut TextEdit>) -> &mut TextEdit {
        match self.panes.iter().position(|p| p.id == id) {
            Some(at) if pick(&mut self.panes[at]).is_some() => pick(&mut self.panes[at]).expect("the text is there"),
            _ => {
                self.spare = TextEdit::new("");
                &mut self.spare
            }
        }
    }

    pub fn composer(&mut self, id: Id) -> &mut TextEdit {
        self.edit(id, |p| Some(&mut p.composer))
    }
}

impl App {
    /// The pane being drawn or acted on, else the active one.
    pub fn chat(&self) -> &ChatPane {
        self.chats.current()
    }

    pub fn chat_mut(&mut self) -> &mut ChatPane {
        self.chats.current_mut()
    }
}

pub fn draw<T>(s: &App, id: Id, f: impl FnOnce() -> T) -> T {
    let was = s.chats.at.replace(Some(id));
    let out = f();
    s.chats.at.set(was);
    out
}

/// Runs `f` for pane `id`. A pane that has closed since is left alone.
pub fn within<T>(s: &mut App, id: Id, f: impl FnOnce(&mut App) -> T) -> Option<T> {
    s.chats.get(id)?;
    let was = s.chats.at.replace(Some(id));
    let out = f(s);
    s.chats.at.set(was);
    Some(out)
}

pub fn each(s: &mut App, mut f: impl FnMut(&mut App)) {
    let ids: Vec<Id> = s.chats.iter().map(|p| p.id).collect();
    for id in ids {
        within(s, id, &mut f);
    }
}

pub fn activate(s: &mut App, id: Id) {
    if s.chats.get(id).is_none() || s.chats.active == id {
        return;
    }
    super::window::keep_drafts(s);
    for p in s.chats.iter_mut().filter(|p| p.id != id) {
        p.composer.focused = false;
    }
    s.chats.active = id;
}

/// Runs `f` for the pane that follows the window's page.
pub fn on_page(s: &mut App, f: impl FnOnce(&mut App)) {
    let page = s.chats.iter().find(|p| p.chat.is_none()).map(|p| p.id);
    if let Some(id) = page {
        within(s, id, f);
    }
}

pub fn open(s: &mut App, chat: &str) -> Id {
    let chat = feed::composer::current(&s.rekeyed, chat).to_string();
    let id = s.chats.next;
    s.chats.next += 1;
    s.chats.panes.push(ChatPane::new(id, Some(chat.clone())));
    within(s, id, |s| {
        crate::select(s, &chat);
        s.chat_mut().composer.focused = false;
    });
    id
}

/// The pane whose message box is for `chat`, this one first.
pub fn holding(s: &App, chat: &str) -> Option<Id> {
    let holds = |p: &&ChatPane| p.composer_for.as_deref() == Some(chat);
    Some(s.chat()).filter(holds).or_else(|| s.chats.iter().find(holds)).map(|p| p.id)
}

/// Runs `f` for the pane writing to `chat`, or right here when none does.
pub fn at_chat<T>(s: &mut App, chat: &str, f: impl FnOnce(&mut App) -> T) -> T {
    let was = s.chats.at.replace(Some(holding(s, chat).unwrap_or_else(|| s.chat().id)));
    let out = f(s);
    s.chats.at.set(was);
    out
}

/// Puts `draft` in every message box for `chat`, false when none is open. Only the active pane takes the cursor.
pub fn fill(s: &mut App, chat: &str, draft: &str, focus: bool) -> bool {
    let mut any = false;
    each(s, |s| {
        if s.chat().composer_for.as_deref() != Some(chat) {
            return;
        }
        any = true;
        super::paste::set_composer(s, draft);
        if focus && s.chat().popup.search.is_none() {
            take_cursor(s);
        }
    });
    any
}

/// Puts words that came back in front of the unsent words for `chat`.
pub fn hand_back(s: &mut App, chat: &str, words: &str, focus: bool) {
    let merged = feed::composer::put_back(&crate::unsent_text(s, chat), words);
    if !fill(s, chat, &merged, focus) {
        s.drafts.set(chat, &merged);
    }
}

/// Ends the look back in every pane on `chat` that is showing `text`, once it has gone out.
pub fn end_recall_of(s: &mut App, chat: &str, text: &str) {
    each(s, |s| {
        if s.chat().composer_for.as_deref() == Some(chat) && super::paste::recalling(s) && super::paste::expand(&super::paste::draft(s)).trim() == text {
            super::paste::end_recall(s);
        }
    });
}

/// Puts the cursor in this pane's message box if this is the active pane.
pub fn take_cursor(s: &mut App) {
    if s.chats.active == s.chat().id {
        s.chat_mut().composer.focused = true;
    }
}

pub fn act(id: Id, f: impl Fn(&mut App, &mut Tx) + 'static) -> impl Fn(&mut App, &mut Tx) + 'static {
    move |s, tx| {
        activate(s, id);
        within(s, id, |s| f(s, tx));
    }
}

pub fn keyed(id: Id, f: impl Fn(&mut App, &KeyEvent, &mut Tx) -> bool + 'static) -> impl Fn(&mut App, &KeyEvent, &mut Tx) -> bool + 'static {
    move |s, ev, tx| {
        activate(s, id);
        within(s, id, |s| f(s, ev, tx)).unwrap_or(false)
    }
}

pub fn focused(id: Id) -> impl Fn(&mut App, bool, &mut Tx) + 'static {
    move |s, on, _| {
        if on {
            activate(s, id);
        }
    }
}
