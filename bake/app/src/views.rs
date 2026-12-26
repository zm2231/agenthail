use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Receiver;

use feed::blocks::Kind;
use feed::views::Message;
use feed::wake::Sender;
use rune::NativeView;

use crate::App;
use feed::catalog::OpenRequest;

const INLINE: usize = 6;
const KEPT: usize = 16;
const ASKED: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Inline,
    Tab,
    Pinned(u64),
    /// A page in one tab of a pane.
    Page(crate::ui::chat_pane::Id, agenthail_ui::nav::TabId),
}

/// Which drawing of a view it is, as it can be in several places at once and each needs a page of its own.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct At {
    window: crate::ui::window::Id,
    /// The pane and tab it's in, unless it's in the window's panel.
    page: Option<(crate::ui::chat_pane::Id, agenthail_ui::nav::TabId)>,
    /// The question whose card it's on.
    card: String,
    /// How many of the same are drawn before it.
    nth: usize,
}

impl At {
    pub fn nth(&self) -> usize {
        self.nth
    }
}

impl Place {
    /// The page on show in this pane.
    pub fn here(s: &App) -> Place {
        let nav = &s.chat().nav;
        Place::Page(s.chat().id, nav.ids()[nav.active()])
    }

}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub session: String,
    pub name: String,
    pub place: Place,
    pub at: At,
}

impl Key {
    pub fn new(session: &str, name: &str, place: Place) -> Key {
        Key { session: session.to_string(), name: name.to_string(), place, at: At::default() }
    }

    #[cfg(test)]
    pub fn is_on_card(&self) -> bool {
        !self.at.card.is_empty()
    }

    #[cfg(test)]
    pub fn is_in(&self, pane: crate::ui::chat_pane::Id) -> bool {
        self.at.page.is_some_and(|(at, _)| at == pane)
    }

    /// The same in this window. Each window's panel has its own.
    pub fn in_window(mut self, window: crate::ui::window::Id) -> Key {
        self.at.window = window;
        self
    }

    /// The version a question rests on, as its card is being drawn here. A panel is drawn while it's closed too, and for each
    /// pane, and what nobody sees takes no room.
    pub fn on_card(s: &App, session: &str, name: &str, version: u64, card: &str) -> Key {
        // A lead's chat has its crew's cards in the conversation too.
        let in_panel = s.views.in_panel.get();
        let nav = &s.chat().nav;
        let page = (!in_panel).then(|| (s.chat().id, nav.ids()[nav.active()]));
        let window = s.windows.current();
        let mut key = Key { at: At { window, page, card: card.to_string(), nth: 0 }, ..Key::new(session, name, Place::Pinned(version)) };
        if in_panel && !(s.ov.inspector.is_open() && s.chat().id == s.chats.active()) {
            return key;
        }
        let mut drawn = s.views.drawn.borrow_mut();
        let here = drawn.entry(window).or_default();
        while here.contains(&key) {
            key.at.nth += 1;
        }
        here.push(key.clone());
        if !s.views.is_live(&key) && !s.views.parked.contains(&key) {
            agenthail_ui::wake::poke();
        }
        key
    }

    /// Whether both are drawings of one version, which never changes.
    fn same_pinned(&self, other: &Key) -> bool {
        matches!(self.place, Place::Pinned(_)) && self.place == other.place && self.session == other.session && self.name == other.name
    }

    /// Whether what it's in is still there.
    fn stands(&self, s: &App) -> bool {
        let within = |window, pane, tab| crate::ui::window::panes_of(s, window).and_then(|panes| panes.get(pane)).is_some_and(|pane| pane.nav.ids().contains(&tab));
        if let Place::Page(pane, tab) = self.place {
            return within(crate::ui::window::MAIN, pane, tab);
        }
        crate::ui::window::alive(s, self.at.window) && self.at.page.is_none_or(|(pane, tab)| within(self.at.window, pane, tab))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Loading,
    Ready,
    Failed(String),
}

struct Page {
    slot: NativeView,
    #[cfg(target_vendor = "apple")]
    view: Option<wry::WebView>,
    #[cfg(target_vendor = "apple")]
    edges: std::sync::Arc<crate::edges::Edges>,
    loaded: Option<feed::views::Page>,
    wanted: u64,
    fetching: Option<u64>,
    /// The version wanted when it was last asked for.
    tried: u64,
    shown_version: u64,
    height: Option<f32>,
    #[cfg(target_vendor = "apple")]
    theme: u64,
    generation: u64,
    state: State,
    messages: (Sender<String>, Receiver<String>),
}

impl Page {
    fn new() -> Page {
        Page {
            slot: NativeView::new(),
            #[cfg(target_vendor = "apple")]
            view: None,
            #[cfg(target_vendor = "apple")]
            edges: Default::default(),
            loaded: None,
            wanted: 0,
            fetching: None,
            tried: 0,
            shown_version: 0,
            height: None,
            #[cfg(target_vendor = "apple")]
            theme: 0,
            generation: 0,
            state: State::Loading,
            messages: agenthail_ui::wake::channel(),
        }
    }
}

enum Done {
    Html(Key, u64, Result<feed::views::Page, String>),
    Reply(Key, u64, u64, Result<String, String>),
    Saved(Save, Result<String, String>),
}

#[derive(Clone, Debug)]
struct Save {
    key: Key,
    waiters: Vec<(Key, u64, u64)>,
    body: String,
    state: String,
}

#[derive(Default)]
struct Saves {
    saving: bool,
    queued: Option<Save>,
    saved: Option<(i64, String)>,
}

pub struct Views {
    pages: HashMap<Key, Page>,
    recent: Vec<Key>,
    live: HashSet<Key>,
    /// Whether what's being drawn now is in the panel.
    in_panel: std::cell::Cell<bool>,
    /// What the cards each window drew last show.
    drawn: RefCell<HashMap<crate::ui::window::Id, Vec<Key>>>,
    /// Those there was no room for.
    parked: HashSet<Key>,
    done: (Sender<Done>, Receiver<Done>),
    saves: HashMap<(String, String), Saves>,
    issued: u64,
    asked: Vec<Key>,
    pub rev: u64,
}

impl Default for Views {
    fn default() -> Views {
        Views { pages: HashMap::new(), recent: Vec::new(), live: HashSet::new(), in_panel: Default::default(), drawn: RefCell::default(), parked: HashSet::new(), done: agenthail_ui::wake::channel(), saves: HashMap::new(), issued: 0, asked: Vec::new(), rev: 0 }
    }
}

impl Views {
    fn issue(&mut self) -> u64 {
        self.issued += 1;
        self.issued
    }

    fn settle(&mut self, done: Done) -> Option<(Key, u64, Result<String, String>)> {
        match done {
            Done::Html(key, fetch, result) => {
                let page = self.pages.get_mut(&key).filter(|p| p.fetching == Some(fetch))?;
                page.fetching = None;
                match result {
                    Ok(loaded) if page.loaded.as_ref().is_some_and(|old| old.version > loaded.version) => {}
                    Ok(loaded) if matches!(key.place, Place::Pinned(_)) => {
                        page.state = State::Ready;
                        page.loaded = Some(loaded);
                    }
                    Ok(mut loaded) => {
                        let view = self.saves.entry((key.session.clone(), key.name.clone())).or_default();
                        match &view.saved {
                            Some((rev, state)) if *rev > loaded.rev => (loaded.rev, loaded.state) = (*rev, state.clone()),
                            _ => view.saved = Some((loaded.rev, loaded.state.clone())),
                        }
                        page.state = State::Ready;
                        page.loaded = Some(loaded);
                    }
                    Err(error) => {
                        page.state = State::Failed(error.clone());
                        for (_, page) in self.pages.iter_mut().filter(|(k, p)| k.same_pinned(&key) && p.loaded.is_none()) {
                            (page.state, page.tried) = (State::Failed(error.clone()), page.wanted);
                        }
                    }
                }
                None
            }
            Done::Reply(key, generation, id, result) => self.pages.get(&key).is_some_and(|p| p.generation == generation).then_some((key, id, result)),
            Done::Saved(..) => None,
        }
    }

    /// Draws what's in the panel.
    pub fn for_panel<T>(&self, draw: impl FnOnce() -> T) -> T {
        let was = self.in_panel.replace(true);
        let out = draw();
        self.in_panel.set(was);
        out
    }

    /// A window is being drawn again, and its cards say anew what they show.
    pub fn drawing(&self, window: crate::ui::window::Id) {
        self.drawn.borrow_mut().remove(&window);
    }

    /// Whether there was no room for it, so it has to be asked for.
    pub fn is_parked(&self, key: &Key) -> bool {
        self.parked.contains(key)
    }

    pub fn is_live(&self, key: &Key) -> bool {
        self.live.contains(key)
    }

    pub fn ask(&mut self, key: &Key) {
        self.asked.retain(|k| k != key);
        self.asked.insert(0, key.clone());
        self.asked.truncate(ASKED);
        self.rev += 1;
    }

    #[cfg(test)]
    pub fn has(&self, key: &Key) -> bool {
        self.pages.contains_key(key)
    }

    pub fn pages(&self) -> usize {
        self.pages.len()
    }

    pub fn slot(&self, key: &Key) -> Option<&NativeView> {
        let page = self.pages.get(key)?;
        (page.loaded.is_some() && page.state == State::Ready).then_some(&page.slot)
    }

    pub fn slide(&self, key: &Key, by: crate::shell::beside::Slide) {
        #[cfg(target_vendor = "apple")]
        if let Some(view) = self.pages.get(key).and_then(|p| p.view.as_ref()) {
            crate::web::slide(view, by);
        }
        #[cfg(not(target_vendor = "apple"))]
        let _ = (key, by);
    }

    pub fn state(&self, key: &Key) -> State {
        let Some(page) = self.pages.get(key) else { return State::Loading };
        #[cfg(target_vendor = "apple")]
        if page.view.is_none() && page.state == State::Ready {
            return State::Loading;
        }
        page.state.clone()
    }

    pub fn height(&self, key: &Key, fallback: u32) -> f32 {
        let reported = self.pages.get(key).and_then(|p| p.height);
        feed::views::clamp_height(reported.unwrap_or(fallback as f32))
    }

    pub fn retry(&mut self, key: &Key) {
        for (_, page) in self.pages.iter_mut().filter(|(k, p)| *k == key || k.same_pinned(key) && matches!(p.state, State::Failed(_))) {
            page.loaded = None;
            page.state = State::Loading;
            page.fetching = None;
            self.rev += 1;
        }
    }
}

pub fn wanted(s: &App) -> Vec<(Key, u64)> {
    let mut out: Vec<(Key, u64)> = s.views.asked.iter().map(|k| (k.clone(), pinned_version(k))).collect();
    for pane in crate::shell::splits::drawn(crate::ui::window::main_panes(s)) {
        if let Some([chat, name]) = crate::kinds::drawn(&pane.nav).filter(|at| at.is(agenthail_ui::nav::VIEW)).map(|at| at.parts()) {
            let chat = feed::composer::current(&s.rekeyed, chat);
            out.push((Key::new(chat, name, Place::Page(pane.id, pane.nav.ids()[pane.nav.active()])), latest_version(s, chat, name).unwrap_or(0)));
        }
    }
    for (window, session, tab) in crate::ui::window::panels(s) {
        if let Some(name) = crate::ui::panel::view_name(&tab) {
            let version = latest_version(s, &session, name).unwrap_or(0);
            out.push((Key::new(&session, name, Place::Tab).in_window(window), version));
        }
    }
    // Where it's in several places, the one in use comes first and the others when there's room for them.
    let (first, more) = on_cards(s);
    // A card that isn't on screen any more, as in a closed panel, has what it showed until the room is needed.
    let has = |k: &Key| first.iter().any(|(f, _)| f.same_pinned(k)) || s.views.pages.iter().any(|(card, p)| !card.at.card.is_empty() && card.same_pinned(k) && p.loaded.is_some());
    let elsewhere = |all: Lists| -> Lists { all.into_iter().map(|views| views.into_iter().filter(|(k, _)| !has(k)).collect()).collect() };
    let (shown, rest) = decision_views(s);
    let (shown, rest) = (elsewhere(shown), elsewhere(rest));
    out.extend(first);
    out.extend(shown.into_iter().flatten());
    out.extend(crate::ui::window::shown(s).into_iter().flat_map(|(w, chat)| in_conversation(s, w, &chat)));
    out.extend(crate::ui::window::shown_again(s).into_iter().flat_map(|(w, chat)| in_conversation(s, w, &chat)));
    out.extend(more);
    let room = KEPT.saturating_sub(unique(&out).len()).min(KEPT / 2);
    out.extend(in_turns(rest, room));
    let mut out = unique(&out);
    out.truncate(KEPT);
    out
}

/// The newest views of a chat's conversation, as this window has them.
fn in_conversation(s: &App, window: crate::ui::window::Id, chat: &str) -> Vec<(Key, u64)> {
    let Some(pane) = s.panes.get(chat).filter(|_| crate::session(s, chat).is_some_and(|x| !x.archived)) else { return Vec::new() };
    let newest = pane.blocks.iter().rev().filter_map(|b| match &b.kind {
        Kind::View { view, latest: true } => Some((Key::new(chat, &view.name, Place::Inline).in_window(window), view.version)),
        _ => None,
    });
    newest.take(INLINE).collect()
}

/// What the cards on screen show: each version once, where it's most in use, and then its other places.
fn on_cards(s: &App) -> (Vec<(Key, u64)>, Vec<(Key, u64)>) {
    let drawn = s.views.drawn.borrow();
    let mut all: Vec<&Key> = drawn.values().flatten().filter(|k| k.stands(s)).collect();
    let in_use = |k: &Key| k.at.window == s.windows.focused() && k.at.page.is_none_or(|(pane, _)| crate::ui::window::panes_of(s, k.at.window).is_some_and(|panes| panes.active() == pane));
    all.sort_by_key(|k| (!in_use(k), k.at.window));
    let (mut first, mut more): (Vec<(Key, u64)>, Vec<(Key, u64)>) = Default::default();
    for key in all {
        let to = if first.iter().any(|(k, _)| k.same_pinned(key)) { &mut more } else { &mut first };
        to.push((key.clone(), pinned_version(key)));
    }
    (first, more)
}

fn pinned_version(key: &Key) -> u64 {
    match key.place {
        Place::Pinned(version) => version,
        _ => 0,
    }
}

fn unique(all: &[(Key, u64)]) -> Vec<(Key, u64)> {
    let mut out: Vec<(Key, u64)> = Vec::new();
    for (key, version) in all {
        match out.iter_mut().find(|(k, _)| k == key) {
            Some((_, kept)) => *kept = (*kept).max(*version),
            None => out.push((key.clone(), *version)),
        }
    }
    out
}

type Lists = Vec<Vec<(Key, u64)>>;

fn decision_views(s: &App) -> (Lists, Lists) {
    let views = |r: &OpenRequest| -> Vec<(Key, u64)> { r.basis().into_iter().flat_map(|b| b.views.iter().filter(|v| v.version > 0).map(|v| (Key::new(&v.session_id, &v.name, Place::Pinned(v.version)), v.version)).collect::<Vec<_>>()).collect() };
    let inbox = s.ov.inbox.inbox.as_ref().map(|i| i.decisions.as_slice()).unwrap_or_default();
    let mut shown: Vec<&OpenRequest> = Vec::new();
    if let Some(d) = s.ov.inbox.open.as_deref().and_then(|id| inbox.iter().find(|d| d.id() == id)) {
        shown.extend(crate::ui::answers::open_of(s, d));
    }
    for (_, id) in crate::ui::follow::chats(s, crate::ui::follow::QUESTIONS) {
        if let Some(x) = crate::session(s, &id) {
            shown.extend(crate::ui::waiting::open_request(s, x));
        }
    }
    if let Some(key) = s.route().and_then(|at| at.project_key()) {
        shown.extend(crate::over::crew_asks(s, key).into_iter().flat_map(|d| crate::ui::answers::open_of(s, d)));
    }
    let rest = inbox.iter().filter(|d| !d.requests.iter().any(|r| shown.iter().any(|x| x.id == r.id))).map(|d| crate::ui::answers::open_of(s, d).into_iter().flat_map(views).collect()).collect();
    (shown.into_iter().map(views).collect(), rest)
}

fn in_turns(rest: Lists, room: usize) -> Vec<(Key, u64)> {
    let mut out: Vec<(Key, u64)> = Vec::new();
    let longest = rest.iter().map(Vec::len).max().unwrap_or(0);
    for turn in 0..longest {
        for (key, version) in rest.iter().filter_map(|views| views.get(turn)) {
            if out.len() >= room {
                return out;
            }
            if !out.iter().any(|(k, _)| k == key) {
                out.push((key.clone(), *version));
            }
        }
    }
    out
}

pub fn latest_version(s: &App, session: &str, name: &str) -> Option<u64> {
    known(s, session).iter().find(|v| v.name == name).map(|v| v.version)
}

/// What a chat's agent called a view, or its name until that's known.
pub fn title(s: &App, session: &str, name: &str) -> String {
    let read = |k: &&Key| k.session == session && k.name == name;
    let told = known(s, session).iter().find(|v| v.name == name).map(|v| v.title.clone());
    let told = told.or_else(|| s.views.pages.iter().find(|(k, _)| read(k)).and_then(|(_, p)| Some(p.loaded.as_ref()?.title.clone())));
    let told = told.or_else(|| crate::ui::tabs::saved_title(s, &agenthail_ui::nav::Route::chat_view(session, name)));
    told.filter(|title| !title.is_empty()).unwrap_or_else(|| name.to_string())
}

pub fn listed(s: &App, session: &str) -> Vec<feed::item::ViewRef> {
    known(s, session).to_vec()
}

/// The latest of each view a chat shows, newest first.
fn known<'a>(s: &'a App, session: &str) -> &'a [feed::item::ViewRef] {
    let Some(pane) = s.panes.get(session) else { return &[] };
    pane.views.get_or_init(|| {
        let mut out: Vec<feed::item::ViewRef> = Vec::new();
        for block in pane.blocks.iter().rev() {
            if let Kind::View { view, .. } = &block.kind
                && !out.iter().any(|v| v.name == view.name)
            {
                out.push(view.clone());
            }
        }
        out.into()
    })
}

pub fn pump(s: &mut App) -> bool {
    let mut changed = false;
    // One on a card goes with the card.
    let there = |k: &Key| k.stands(s) && (k.at.card.is_empty() || s.views.drawn.borrow().values().any(|keys| keys.contains(k)));
    if s.views.asked.iter().any(|k| !there(k)) {
        s.views.asked = s.views.asked.iter().filter(|k| there(k)).cloned().collect();
    }
    let wanted = wanted(s);
    for (key, version) in &wanted {
        let views = &mut s.views;
        views.recent.retain(|k| k != key);
        views.recent.push(key.clone());
        let page = views.pages.entry(key.clone()).or_insert_with(|| {
            changed = true;
            Page::new()
        });
        page.wanted = page.wanted.max(*version);
    }
    // Before any go to make room, as those may be the ones that were read.
    changed |= share(&mut s.views);
    // One whose tab was closed stops with it, whatever it was doing.
    let over: Vec<Key> = s.views.pages.keys().filter(|k| !k.stands(s)).cloned().collect();
    for key in over {
        s.views.pages.remove(&key);
        s.views.recent.retain(|k| *k != key);
        changed = true;
    }
    let live: HashSet<Key> = wanted.iter().map(|(k, _)| k.clone()).collect();
    if live != s.views.live {
        s.views.live = live;
        changed = true;
    }
    let parked: HashSet<Key> = s.views.drawn.borrow().values().flatten().filter(|k| !s.views.live.contains(*k)).cloned().collect();
    if parked != s.views.parked {
        s.views.parked = parked;
        changed = true;
    }
    let mut spare: Vec<Key> = s.views.recent.iter().filter(|k| !s.views.live.contains(*k)).cloned().collect();
    while s.views.pages.len() > KEPT && !spare.is_empty() {
        let old = spare.remove(0);
        s.views.recent.retain(|k| *k != old);
        s.views.pages.remove(&old);
        changed = true;
    }
    while let Ok(done) = s.views.done.1.try_recv() {
        changed = true;
        if let Done::Saved(save, result) = done {
            finish(s, save, result);
        } else if let Some((key, id, result)) = s.views.settle(done) {
            reply(s, &key, id, &result);
        }
    }
    // A newer one is worth another go, before anyone sees the old one's error. The same one waits to be asked for.
    for page in s.views.pages.values_mut().filter(|p| p.wanted > p.tried && p.fetching.is_none() && matches!(p.state, State::Failed(_))) {
        page.state = State::Loading;
        changed = true;
    }
    changed |= share(&mut s.views);
    let mut fetch: Vec<Key> = s
        .views
        .pages
        .iter()
        .filter(|(k, p)| p.fetching.is_none() && !matches!(p.state, State::Failed(_)) && p.loaded.as_ref().is_none_or(|l| !matches!(k.place, Place::Pinned(_)) && l.version < p.wanted))
        .map(|(k, _)| k.clone())
        .collect();
    // One read of a version does for all the places it's in.
    let under_way: Vec<Key> = s.views.pages.iter().filter(|(_, p)| p.fetching.is_some()).map(|(k, _)| k.clone()).collect();
    let mut asked: Vec<Key> = Vec::new();
    fetch.retain(|key| {
        let once = !under_way.iter().chain(&asked).any(|k| k.same_pinned(key));
        asked.extend(once.then(|| key.clone()));
        once
    });
    for key in fetch {
        let Some(client) = s.hosts.client().cloned() else { continue };
        let fetch = s.views.issue();
        if let Some(page) = s.views.pages.get_mut(&key) {
            (page.fetching, page.tried) = (Some(fetch), page.wanted);
        }
        let out = s.views.done.0.clone();
        std::thread::spawn(move || {
            let pinned = match key.place {
                Place::Pinned(version) => version,
                _ => 0,
            };
            let is_pinned = matches!(key.place, Place::Pinned(_));
            let result = client.session_view_at(&key.session, &key.name, pinned).and_then(|mut page| {
                if is_pinned {
                    return Ok(page);
                }
                let saved = client.session_view_call(&key.session, &key.name, 0, r#"{"op":"state"}"#)?;
                let saved: serde_json::Value = serde_json::from_str(&saved).map_err(|e| format!("The view's state didn't read: {e}"))?;
                (page.state, page.rev) = (saved["state"].to_string(), saved["rev"].as_i64().unwrap_or_default());
                Ok(page)
            });
            let _ = out.send(Done::Html(key, fetch, result));
        });
    }
    let keys: Vec<Key> = s.views.pages.keys().cloned().collect();
    for key in keys {
        changed |= messages(s, &key);
        changed |= show(s, &key);
    }
    if changed {
        s.views.rev += 1;
    }
    changed
}

/// Gives a version that was read to the other places it's in.
fn share(views: &mut Views) -> bool {
    let lacks: Vec<Key> = views.pages.iter().filter(|(k, p)| matches!(k.place, Place::Pinned(_)) && p.loaded.is_none() && p.state == State::Loading).map(|(k, _)| k.clone()).collect();
    let mut changed = false;
    for key in lacks {
        let Some(loaded) = views.pages.iter().find(|(k, p)| k.same_pinned(&key) && p.loaded.is_some()).and_then(|(_, p)| p.loaded.clone()) else { continue };
        if let Some(page) = views.pages.get_mut(&key) {
            (page.loaded, page.state, page.fetching) = (Some(loaded), State::Ready, None);
            changed = true;
        }
    }
    changed
}

fn messages(s: &mut App, key: &Key) -> bool {
    let Some(page) = s.views.pages.get_mut(key) else { return false };
    let raw: Vec<String> = page.messages.1.try_iter().collect();
    let generation = page.generation;
    let mut changed = false;
    for raw in raw {
        match feed::views::message(&raw, generation) {
            Some(Message::Height(h)) => {
                let Some(page) = s.views.pages.get_mut(key) else { continue };
                let h = feed::views::clamp_height(h);
                if page.height.is_none_or(|old| (old - h).abs() > 0.5) {
                    page.height = Some(h);
                    changed = true;
                }
            }
            Some(Message::Call { id, .. }) if matches!(key.place, Place::Pinned(_)) => {
                reply(s, key, id, &Err("This is the version a decision rests on; it shows what the agent showed and keeps no changes.".into()));
            }
            Some(Message::Call { id, body }) if saved_state(&body).is_some() => {
                let state = saved_state(&body).unwrap_or_default();
                let mut next = Save { key: key.clone(), waiters: vec![(key.clone(), generation, id)], body, state };
                let view = s.views.saves.entry((key.session.clone(), key.name.clone())).or_default();
                if !view.saving {
                    start(s, next);
                } else {
                    if let Some(superseded) = view.queued.take() {
                        next.waiters.splice(0..0, superseded.waiters);
                    }
                    view.queued = Some(next);
                }
            }
            Some(Message::Call { id, body }) => {
                let Some(client) = s.hosts.client().cloned() else {
                    reply(s, key, id, &Err("Not connected to Agenthail.".into()));
                    continue;
                };
                let version = s.views.pages.get(key).map(|p| p.shown_version).unwrap_or_default();
                let (out, key) = (s.views.done.0.clone(), key.clone());
                std::thread::spawn(move || {
                    let result = client.session_view_call(&key.session, &key.name, version, &body);
                    let _ = out.send(Done::Reply(key, generation, id, result));
                });
            }
            Some(Message::Link(url)) => crate::open_link(&url),
            Some(Message::FollowUp(text)) => {
                crate::put_in_composer(s, &key.session, &text);
                changed = true;
            }
            None => {}
        }
    }
    changed
}

fn saved_state(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    (value.get("op")?.as_str()? == "setState").then(|| value.get("state").cloned().unwrap_or(serde_json::Value::Null).to_string())
}

fn start(s: &mut App, save: Save) {
    let Some(client) = s.hosts.client().cloned() else {
        answer(s, &save.waiters, &Err("Not connected to Agenthail.".into()));
        return;
    };
    s.views.saves.entry((save.key.session.clone(), save.key.name.clone())).or_default().saving = true;
    let out = s.views.done.0.clone();
    std::thread::spawn(move || {
        let result = client.session_view_call(&save.key.session, &save.key.name, 0, &save.body);
        let _ = out.send(Done::Saved(save, result));
    });
}

fn answer(s: &mut App, waiters: &[(Key, u64, u64)], result: &Result<String, String>) {
    for (key, generation, id) in waiters {
        if s.views.pages.get(key).is_some_and(|p| p.generation == *generation) {
            reply(s, key, *id, result);
        }
    }
}

fn finish(s: &mut App, save: Save, result: Result<String, String>) {
    let rev = result.as_ref().ok().and_then(|body| serde_json::from_str::<serde_json::Value>(body).ok()).and_then(|v| v["rev"].as_i64());
    let view = s.views.saves.entry((save.key.session.clone(), save.key.name.clone())).or_default();
    view.saving = false;
    if let Some(rev) = rev
        && view.saved.as_ref().is_none_or(|(kept, _)| rev > *kept)
    {
        view.saved = Some((rev, save.state.clone()));
    }
    let next = view.queued.take();
    answer(s, &save.waiters, &result);
    if let Some(rev) = rev {
        keep_state(s, &save.key, rev, &save.state);
    }
    if let Some(next) = next {
        start(s, next);
    }
}

fn keep_state(s: &mut App, view: &Key, rev: i64, state: &str) {
    for (key, page) in s.views.pages.iter_mut() {
        if key.session == view.session
            && key.name == view.name
            && !matches!(key.place, Place::Pinned(_))
            && let Some(loaded) = page.loaded.as_mut().filter(|l| l.rev < rev)
        {
            (loaded.rev, loaded.state) = (rev, state.to_string());
        }
    }
}

#[cfg(any(target_vendor = "apple", test))]
pub fn style() -> String {
    let p = agenthail_ui::theme::paint();
    let charts = [p.ink2, p.pass, p.you, p.fail, rune::oklch(0.72, 0.13, 210.0), rune::oklch(0.72, 0.14, 320.0)];
    let mut vars = vec![
        ("--ah-text", p.ink.hex()),
        ("--ah-muted", p.ink2.hex()),
        ("--ah-faint", p.ink3.hex()),
        ("--ah-card", p.raised.hex()),
        ("--ah-raised", p.float.hex()),
        ("--ah-line", p.line.hex()),
        ("--ah-wash", p.hover.hex()),
        ("--ah-accent", p.accent.hex()),
        ("--ah-on-accent", p.on_accent.hex()),
        ("--ah-done", p.pass.hex()),
        ("--ah-failed", p.fail.hex()),
        ("--ah-attention", p.you.hex()),
    ];
    let names = ["--ah-chart-1", "--ah-chart-2", "--ah-chart-3", "--ah-chart-4", "--ah-chart-5", "--ah-chart-6"];
    vars.extend(names.into_iter().zip(charts.map(|c| c.hex())));
    let aliases = [
        ("--background", "--ah-card"),
        ("--foreground", "--ah-text"),
        ("--card", "--ah-raised"),
        ("--card-foreground", "--ah-text"),
        ("--popover", "--ah-raised"),
        ("--popover-foreground", "--ah-text"),
        ("--primary", "--ah-accent"),
        ("--primary-foreground", "--ah-on-accent"),
        ("--secondary", "--ah-wash"),
        ("--secondary-foreground", "--ah-text"),
        ("--muted", "--ah-wash"),
        ("--muted-foreground", "--ah-muted"),
        ("--accent", "--ah-wash"),
        ("--accent-foreground", "--ah-text"),
        ("--destructive", "--ah-failed"),
        ("--border", "--ah-line"),
        ("--input", "--ah-line"),
        ("--ring", "--ah-accent"),
        ("--green", "--ah-done"),
        ("--red", "--ah-failed"),
        ("--orange", "--ah-attention"),
        ("--blue", "--ah-chart-5"),
        ("--purple", "--ah-chart-6"),
        ("--yellow", "--ah-attention"),
    ];
    let mut declared: String = vars.iter().map(|(k, v)| format!("{k}:{v};")).collect();
    declared.extend(aliases.iter().map(|(k, v)| format!("{k}:var({v});")));
    declared.extend((1..=6).map(|n| format!("--viz-series-{n}:var(--ah-chart-{n});")));
    declared.push_str("--font-size-base:13.5px;");
    let scheme = if p.dark { "dark" } else { "light" };
    format!(
        ":root{{{declared}--ah-radius:10px;--ah-font:-apple-system,BlinkMacSystemFont,\"SF Pro Text\",sans-serif;--ah-mono:\"SF Mono\",ui-monospace,Menlo,monospace;color-scheme:{scheme}}}html,body{{margin:0;padding:0;background:var(--ah-card);color:var(--ah-text);font:13.5px/1.5 var(--ah-font)}}html{{padding:8px;box-sizing:border-box}}*{{scrollbar-width:thin}}"
    )
}

fn reply(s: &mut App, key: &Key, id: u64, result: &Result<String, String>) {
    #[cfg(target_vendor = "apple")]
    if let Some(view) = s.views.pages.get(key).and_then(|p| p.view.as_ref()) {
        let _ = view.evaluate_script(&feed::views::reply_script(id, result));
    }
    #[cfg(not(target_vendor = "apple"))]
    let _ = (s, key, id, result);
}

#[cfg(target_vendor = "apple")]
fn show(s: &mut App, key: &Key) -> bool {
    let theme = agenthail_ui::theme::paint_key();
    let Some(page) = s.views.pages.get(key) else { return false };
    let Some(loaded) = page.loaded.as_ref() else { return false };
    if !page.slot.in_window() {
        return false;
    }
    let reload = page.view.is_none() || page.shown_version != loaded.version;
    let generation = if reload { s.views.issue() } else { page.generation };
    let Some(page) = s.views.pages.get_mut(key) else { return false };
    page.generation = generation;
    #[cfg(target_vendor = "apple")]
    if reload {
        page.edges.reset(generation);
    }
    let Some(loaded) = page.loaded.as_ref() else { return false };
    let document = || feed::views::document(&loaded.html, &style(), &loaded.state, generation);
    match &page.view {
        None => match build(&page.slot, &document(), page.messages.0.clone(), page.edges.clone()) {
            Ok(view) => {
                #[cfg(target_os = "macos")]
                crate::wheel::watch(&view, &page.edges);
                page.view = Some(view);
                page.shown_version = loaded.version;
                page.theme = theme;
                page.height = None;
                true
            }
            Err(error) => {
                page.state = State::Failed(error);
                true
            }
        },
        Some(view) if page.shown_version != loaded.version => {
            let _ = view.load_html(&document());
            page.shown_version = loaded.version;
            page.theme = theme;
            page.height = None;
            true
        }
        Some(view) if page.theme != theme => {
            let _ = view.evaluate_script(&feed::views::theme_script(&style()));
            page.theme = theme;
            false
        }
        Some(_) => false,
    }
}

#[cfg(not(target_vendor = "apple"))]
fn show(s: &mut App, key: &Key) -> bool {
    let Some(page) = s.views.pages.get_mut(key) else { return false };
    if page.loaded.is_some() && page.state == State::Ready {
        page.state = State::Failed("Views show in the Mac app for now.".into());
        return true;
    }
    false
}

#[cfg(target_vendor = "apple")]
fn build(slot: &NativeView, document: &str, messages: Sender<String>, edges: std::sync::Arc<crate::edges::Edges>) -> Result<wry::WebView, String> {
    wry::WebViewBuilder::new()
        .with_focused(false)
        .with_initialization_script_for_main_only(feed::views::BRIDGE, true)
        .with_html(document)
        .with_ipc_handler(move |request| {
            match feed::views::edges(request.body(), edges.generation()) {
                Some(Some(e)) => edges.set(e),
                Some(None) => {}
                None => {
                    let _ = messages.send(request.body().clone());
                }
            }
        })
        .with_navigation_handler(|url| url.starts_with("about:") || url.starts_with("data:") || url.starts_with("blob:"))
        .with_new_window_req_handler(|url, _| {
            if url.starts_with("https://") || url.starts_with("http://") {
                crate::open_link(&url);
            }
            wry::NewWindowResponse::Deny
        })
        .build_as_child(slot)
        .map_err(|e| format!("Couldn't show the view: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(version: u64) -> feed::views::Page {
        feed::views::Page { name: "board".into(), html: format!("<p>{version}</p>"), title: String::new(), height: 320, version, state: "null".into(), rev: 0 }
    }

    #[test]
    fn background_decisions_take_turns_in_the_room_left() {
        let view = |s: &str, n: usize| (Key::new(s, &format!("v{n}"), Place::Pinned(1)), 1);
        let rest: Lists = (0..7).map(|n| vec![view(&format!("bg{n}"), 0), view(&format!("bg{n}"), 1)]).collect();
        assert_eq!(in_turns(rest.clone(), 3), vec![view("bg0", 0), view("bg1", 0), view("bg2", 0)]);
        assert_eq!(in_turns(rest, 0), Vec::new());
        assert_eq!(in_turns(vec![vec![view("a", 0), view("b", 0)], vec![view("a", 0)]], 8), vec![view("a", 0), view("b", 0)]);
        assert_eq!(unique(&[view("a", 0), view("a", 0), view("b", 0)]), vec![view("a", 0), view("b", 0)]);
        let tab = Key::new("s", "board", Place::Tab);
        assert_eq!(unique(&[(tab.clone(), 0), (tab.clone(), 3)]), vec![(tab, 3)]);
    }

    #[test]
    fn a_page_made_again_after_eviction_takes_no_fetch_or_reply_meant_for_the_old_one() {
        let mut views = Views::default();
        let key = Key::new("s", "board", Place::Inline);
        let old_fetch = views.issue();
        let old_generation = views.issue();
        let mut first = Page::new();
        first.fetching = Some(old_fetch);
        first.generation = old_generation;
        views.pages.insert(key.clone(), first);
        views.pages.remove(&key);

        let new_fetch = views.issue();
        let new_generation = views.issue();
        let mut again = Page::new();
        again.fetching = Some(new_fetch);
        again.generation = new_generation;
        views.pages.insert(key.clone(), again);

        assert!(views.settle(Done::Html(key.clone(), old_fetch, Ok(page(1)))).is_none());
        assert_eq!(views.state(&key), State::Loading);
        assert!(views.pages[&key].loaded.is_none());
        assert!(views.settle(Done::Reply(key.clone(), old_generation, 1, Ok("old".into()))).is_none());

        views.settle(Done::Html(key.clone(), new_fetch, Ok(page(2))));
        assert_eq!(views.pages[&key].loaded.as_ref().map(|p| p.version), Some(2));
        let (_, id, result) = views.settle(Done::Reply(key.clone(), new_generation, 7, Ok("new".into()))).expect("the live page's reply");
        assert_eq!((id, result), (7, Ok("new".to_string())));
    }

    #[test]
    fn a_fetch_takes_the_newest_stored_state_it_or_a_save_knows() {
        let mut views = Views::default();
        let key = Key::new("s", "board", Place::Tab);
        views.saves.entry(("s".into(), "board".into())).or_default().saved = Some((20, r#"{"n":2}"#.into()));
        let fetched = |views: &mut Views, rev: i64, state: &str| {
            let fetch = views.issue();
            let mut p = Page::new();
            p.fetching = Some(fetch);
            views.pages.insert(key.clone(), p);
            let mut loaded = page(1);
            (loaded.rev, loaded.state) = (rev, state.to_string());
            views.settle(Done::Html(key.clone(), fetch, Ok(loaded)));
            views.pages[&key].loaded.as_ref().map(|l| (l.rev, l.state.clone())).unwrap()
        };
        assert_eq!(fetched(&mut views, 10, r#"{"n":1}"#), (20, r#"{"n":2}"#.to_string()), "a fetch that read before the save");
        assert_eq!(fetched(&mut views, 30, r#"{"n":9}"#), (30, r#"{"n":9}"#.to_string()), "a later state stored elsewhere");
        assert_eq!(views.saves[&("s".to_string(), "board".to_string())].saved, Some((30, r#"{"n":9}"#.to_string())), "and is what the app now knows");
        assert_eq!(fetched(&mut views, 25, r#"{"n":5}"#), (30, r#"{"n":9}"#.to_string()), "an older read after it");
        assert_eq!(saved_state(r#"{"op":"setState","state":{"a":1}}"#).as_deref(), Some(r#"{"a":1}"#));
        assert_eq!(saved_state(r#"{"op":"setState"}"#).as_deref(), Some("null"));
        assert!(saved_state(r#"{"op":"read","tool":"x"}"#).is_none());
    }

    #[test]
    fn an_older_version_arriving_late_does_not_replace_a_newer_one() {
        let mut views = Views::default();
        let key = Key::new("s", "board", Place::Tab);
        let fetch = views.issue();
        let mut p = Page::new();
        p.loaded = Some(page(3));
        p.fetching = Some(fetch);
        views.pages.insert(key.clone(), p);
        views.settle(Done::Html(key.clone(), fetch, Ok(page(2))));
        assert_eq!(views.pages[&key].loaded.as_ref().map(|p| p.version), Some(3));
        assert_eq!(views.pages[&key].fetching, None);
    }
}
