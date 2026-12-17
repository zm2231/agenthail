use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Receiver;

use feed::blocks::Kind;
use feed::views::Message;
use feed::wake::Sender;
use rune::NativeView;

use crate::App;

const INLINE: usize = 6;
const KEPT: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Inline,
    Tab,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub session: String,
    pub name: String,
    pub place: Place,
}

impl Key {
    pub fn new(session: &str, name: &str, place: Place) -> Key {
        Key { session: session.to_string(), name: name.to_string(), place }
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
    #[cfg(target_os = "macos")]
    view: Option<wry::WebView>,
    loaded: Option<feed::views::Page>,
    wanted: u64,
    fetching: Option<u64>,
    shown_version: u64,
    height: Option<f32>,
    theme: u64,
    generation: u64,
    state: State,
    messages: (Sender<String>, Receiver<String>),
}

impl Page {
    fn new() -> Page {
        Page {
            slot: NativeView::new(),
            #[cfg(target_os = "macos")]
            view: None,
            loaded: None,
            wanted: 0,
            fetching: None,
            shown_version: 0,
            height: None,
            theme: 0,
            generation: 0,
            state: State::Loading,
            messages: crate::wake::channel(),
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
    generation: u64,
    id: u64,
    body: String,
    state: String,
}

#[derive(Default)]
struct Saves {
    saving: bool,
    queued: Option<Save>,
    saved: Option<String>,
}

pub struct Views {
    pages: HashMap<Key, Page>,
    recent: Vec<Key>,
    live: HashSet<Key>,
    done: (Sender<Done>, Receiver<Done>),
    saves: HashMap<(String, String), Saves>,
    issued: u64,
    pub rev: u64,
}

impl Default for Views {
    fn default() -> Views {
        Views { pages: HashMap::new(), recent: Vec::new(), live: HashSet::new(), done: crate::wake::channel(), saves: HashMap::new(), issued: 0, rev: 0 }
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
                    Ok(mut loaded) => {
                        if let Some(saved) = self.saves.get(&(key.session.clone(), key.name.clone())).and_then(|v| v.saved.clone()) {
                            loaded.state = saved;
                        }
                        page.state = State::Ready;
                        page.loaded = Some(loaded);
                    }
                    Err(error) => page.state = State::Failed(error),
                }
                None
            }
            Done::Reply(key, generation, id, result) => self.pages.get(&key).is_some_and(|p| p.generation == generation).then_some((key, id, result)),
            Done::Saved(save, result) => {
                let view = self.saves.entry((save.key.session.clone(), save.key.name.clone())).or_default();
                view.saving = false;
                if result.is_ok() {
                    view.saved = Some(save.state.clone());
                }
                self.pages.get(&save.key).is_some_and(|p| p.generation == save.generation).then_some((save.key, save.id, result))
            }
        }
    }

    pub fn is_live(&self, key: &Key) -> bool {
        self.live.contains(key)
    }

    pub fn pages(&self) -> usize {
        self.pages.len()
    }

    pub fn slot(&self, key: &Key) -> Option<&NativeView> {
        let page = self.pages.get(key)?;
        (self.state(key) == State::Ready).then_some(&page.slot)
    }

    pub fn state(&self, key: &Key) -> State {
        let Some(page) = self.pages.get(key) else { return State::Loading };
        #[cfg(target_os = "macos")]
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
        if let Some(page) = self.pages.get_mut(key) {
            page.loaded = None;
            page.state = State::Loading;
            page.fetching = None;
            self.rev += 1;
        }
    }
}

pub fn wanted(s: &App) -> Vec<(Key, u64)> {
    let mut out = Vec::new();
    for (session, tab) in crate::ui::window::panels(s) {
        if let Some(name) = crate::ui::panel::view_name(&tab) {
            let version = latest_version(s, &session, name).unwrap_or(0);
            out.push((Key::new(&session, name, Place::Tab), version));
        }
    }
    for (_, session) in crate::ui::window::shown(s) {
        let Some(pane) = s.panes.get(&session).filter(|_| crate::session(s, &session).is_some_and(|x| !x.archived)) else { continue };
        let newest = pane.blocks.iter().rev().filter_map(|b| match &b.kind {
            Kind::View { view, latest: true } => Some((Key::new(&session, &view.name, Place::Inline), view.version)),
            _ => None,
        });
        out.extend(newest.take(INLINE));
    }
    out.truncate(KEPT);
    out
}

pub fn latest_version(s: &App, session: &str, name: &str) -> Option<u64> {
    s.panes.get(session)?.blocks.iter().rev().find_map(|b| match &b.kind {
        Kind::View { view, .. } if view.name == name => Some(view.version),
        _ => None,
    })
}

pub fn listed(s: &App, session: &str) -> Vec<feed::item::ViewRef> {
    let Some(pane) = s.panes.get(session) else { return Vec::new() };
    let mut out: Vec<feed::item::ViewRef> = Vec::new();
    for block in pane.blocks.iter().rev() {
        if let Kind::View { view, .. } = &block.kind
            && !out.iter().any(|v| v.name == view.name)
        {
            out.push(view.clone());
        }
    }
    out
}

pub fn pump(s: &mut App) -> bool {
    let mut changed = false;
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
    let live: HashSet<Key> = wanted.iter().map(|(k, _)| k.clone()).collect();
    if live != s.views.live {
        s.views.live = live;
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
        let saved = match &done {
            Done::Saved(save, Ok(_)) => Some((save.key.clone(), save.state.clone(), true)),
            Done::Saved(save, Err(_)) => Some((save.key.clone(), save.state.clone(), false)),
            _ => None,
        };
        if let Some((key, id, result)) = s.views.settle(done) {
            reply(s, &key, id, &result);
        }
        if let Some((key, state, ok)) = saved {
            let next = s.views.saves.get_mut(&(key.session.clone(), key.name.clone())).and_then(|v| v.queued.take());
            if ok {
                share_state(s, &key, &state, next.is_none());
            }
            if let Some(next) = next {
                save(s, next);
            }
        }
    }
    let fetch: Vec<Key> = s
        .views
        .pages
        .iter()
        .filter(|(_, p)| p.fetching.is_none() && !matches!(p.state, State::Failed(_)) && p.loaded.as_ref().is_none_or(|l| l.version < p.wanted))
        .map(|(k, _)| k.clone())
        .collect();
    for key in fetch {
        let Some(client) = s.client.clone() else { continue };
        let fetch = s.views.issue();
        if let Some(page) = s.views.pages.get_mut(&key) {
            page.fetching = Some(fetch);
        }
        let out = s.views.done.0.clone();
        std::thread::spawn(move || {
            let result = client.session_view(&key.session, &key.name).and_then(|mut page| {
                page.state = client.session_view_call(&key.session, &key.name, r#"{"op":"state"}"#)?;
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
            Some(Message::Call { id, body }) if saved_state(&body).is_some() => {
                let state = saved_state(&body).unwrap_or_default();
                let next = Save { key: key.clone(), generation, id, body, state };
                let view = s.views.saves.entry((key.session.clone(), key.name.clone())).or_default();
                if !view.saving {
                    save(s, next);
                } else if let Some(superseded) = view.queued.replace(next) {
                    reply_if_live(s, &superseded, &Ok(r#"{"saved":true}"#.into()));
                }
            }
            Some(Message::Call { id, body }) => {
                let Some(client) = s.client.clone() else {
                    reply(s, key, id, &Err("Not connected to Agenthail.".into()));
                    continue;
                };
                let (out, key) = (s.views.done.0.clone(), key.clone());
                std::thread::spawn(move || {
                    let result = client.session_view_call(&key.session, &key.name, &body);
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

fn save(s: &mut App, save: Save) {
    let Some(client) = s.client.clone() else {
        reply_if_live(s, &save, &Err("Not connected to Agenthail.".into()));
        return;
    };
    s.views.saves.entry((save.key.session.clone(), save.key.name.clone())).or_default().saving = true;
    let out = s.views.done.0.clone();
    std::thread::spawn(move || {
        let result = client.session_view_call(&save.key.session, &save.key.name, &save.body);
        let _ = out.send(Done::Saved(save, result));
    });
}

fn reply_if_live(s: &mut App, save: &Save, result: &Result<String, String>) {
    if s.views.pages.get(&save.key).is_some_and(|p| p.generation == save.generation) {
        reply(s, &save.key, save.id, result);
    }
}

fn share_state(s: &mut App, from: &Key, state: &str, push: bool) {
    let same: Vec<Key> = s.views.pages.keys().filter(|k| k.session == from.session && k.name == from.name).cloned().collect();
    for key in same {
        let Some(page) = s.views.pages.get_mut(&key) else { continue };
        if let Some(loaded) = page.loaded.as_mut() {
            loaded.state = state.to_string();
        }
        #[cfg(target_os = "macos")]
        if push
            && key != *from
            && let Some(view) = page.view.as_ref()
        {
            let _ = view.evaluate_script(&feed::views::state_script(state));
        }
    }
}

pub fn style() -> String {
    let p = crate::theme::paint();
    let charts = [p.accent, p.done, p.attention, p.failed, rune::oklch(0.72, 0.13, 210.0), rune::oklch(0.72, 0.14, 320.0)];
    let mut vars = vec![
        ("--ah-text", p.text.hex()),
        ("--ah-muted", p.muted.hex()),
        ("--ah-faint", p.faint.hex()),
        ("--ah-card", p.card.hex()),
        ("--ah-raised", p.raised.hex()),
        ("--ah-line", p.line.hex()),
        ("--ah-wash", p.wash.hex()),
        ("--ah-accent", p.accent.hex()),
        ("--ah-done", p.done.hex()),
        ("--ah-failed", p.failed.hex()),
        ("--ah-attention", p.attention.hex()),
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
        ("--primary-foreground", "--ah-card"),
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
    #[cfg(target_os = "macos")]
    if let Some(view) = s.views.pages.get(key).and_then(|p| p.view.as_ref()) {
        let _ = view.evaluate_script(&feed::views::reply_script(id, result));
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (s, key, id, result);
}

#[cfg(target_os = "macos")]
fn show(s: &mut App, key: &Key) -> bool {
    let theme = crate::theme::paint_key();
    let Some(page) = s.views.pages.get(key) else { return false };
    let Some(loaded) = page.loaded.as_ref() else { return false };
    if !crate::hold::in_window(&page.slot) {
        return false;
    }
    let reload = page.view.is_none() || page.shown_version != loaded.version;
    let generation = if reload { s.views.issue() } else { page.generation };
    let Some(page) = s.views.pages.get_mut(key) else { return false };
    page.generation = generation;
    let Some(loaded) = page.loaded.as_ref() else { return false };
    let document = || feed::views::document(&loaded.html, &style(), &loaded.state, generation);
    match &page.view {
        None => match build(&page.slot, &document(), page.messages.0.clone()) {
            Ok(view) => {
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

#[cfg(not(target_os = "macos"))]
fn show(s: &mut App, key: &Key) -> bool {
    let Some(page) = s.views.pages.get_mut(key) else { return false };
    if page.loaded.is_some() && page.state == State::Ready {
        page.state = State::Failed("Views show in the Mac app for now.".into());
        return true;
    }
    false
}

#[cfg(target_os = "macos")]
fn build(slot: &NativeView, document: &str, messages: Sender<String>) -> Result<wry::WebView, String> {
    wry::WebViewBuilder::new()
        .with_focused(false)
        .with_initialization_script_for_main_only(feed::views::BRIDGE, true)
        .with_html(document)
        .with_ipc_handler(move |request| {
            let _ = messages.send(request.body().clone());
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
        feed::views::Page { name: "board".into(), html: format!("<p>{version}</p>"), title: String::new(), height: 320, version, state: "null".into() }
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
    fn a_save_is_kept_for_its_view_and_wins_over_an_older_fetch() {
        let mut views = Views::default();
        let (inline, tab) = (Key::new("s", "board", Place::Inline), Key::new("s", "board", Place::Tab));
        let mut p = Page::new();
        p.generation = 5;
        views.pages.insert(inline.clone(), p);
        views.saves.entry(("s".into(), "board".into())).or_default().saving = true;
        let save = Save { key: inline.clone(), generation: 5, id: 1, body: String::new(), state: r#"{"n":2}"#.into() };
        assert_eq!(views.settle(Done::Saved(save.clone(), Ok("{}".into()))).map(|(_, id, _)| id), Some(1));
        let shared = &views.saves[&("s".to_string(), "board".to_string())];
        assert!(!shared.saving && shared.saved.as_deref() == Some(r#"{"n":2}"#));
        views.pages.remove(&inline);
        assert!(views.settle(Done::Saved(Save { id: 2, ..save.clone() }, Ok("{}".into()))).is_none(), "a closed copy's save gets no answer");

        let fetch = views.issue();
        let mut t = Page::new();
        t.fetching = Some(fetch);
        views.pages.insert(tab.clone(), t);
        let mut old = page(1);
        old.state = r#"{"n":1}"#.into();
        views.settle(Done::Html(tab.clone(), fetch, Ok(old)));
        assert_eq!(views.pages[&tab].loaded.as_ref().map(|l| l.state.as_str()), Some(r#"{"n":2}"#), "a fetch that read before the save does not bring the old state back");

        views.saves.entry(("s".into(), "board".into())).or_default().saving = true;
        views.settle(Done::Saved(Save { state: r#"{"n":3}"#.into(), ..save }, Err("too large".into())));
        assert_eq!(views.saves[&("s".to_string(), "board".to_string())].saved.as_deref(), Some(r#"{"n":2}"#), "a refused save is not taken as saved");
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
