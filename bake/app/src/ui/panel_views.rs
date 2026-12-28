use std::collections::{BTreeMap, HashMap};

use feed::catalog::Session;
use feed::item::ViewRef;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::panel::{Entry, OVERVIEW};
use crate::App;

pub const VIEW: &str = "view:";
const KEPT: usize = 100;

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Chat {
    selected: String,
    closed: BTreeMap<String, u64>,
    seen: BTreeMap<String, u64>,
    since: i64,
    at: i64,
}

#[derive(Default)]
pub struct Memory {
    chats: HashMap<String, Chat>,
    shown: HashMap<crate::ui::window::Id, String>,
}

impl Memory {
    pub fn to_json(&self) -> Value {
        serde_json::to_value(&self.chats).unwrap_or(Value::Null)
    }

    pub fn from_json(v: &Value) -> Memory {
        let mut chats: HashMap<String, Chat> = serde_json::from_value(v.clone()).unwrap_or_default();
        prune(&mut chats);
        Memory { chats, shown: HashMap::new() }
    }

    fn chat(&mut self, id: &str) -> &mut Chat {
        if !self.chats.contains_key(id) {
            prune(&mut self.chats);
        }
        let chat = self.chats.entry(id.to_string()).or_default();
        chat.at = feed::composer::now_ms();
        chat
    }
}

fn prune(chats: &mut HashMap<String, Chat>) {
    while chats.len() >= KEPT {
        let Some(oldest) = chats.iter().min_by_key(|(id, c)| (c.at, (*id).clone())).map(|(id, _)| id.clone()) else { return };
        chats.remove(&oldest);
    }
}

fn key(s: &App, id: &str) -> String {
    feed::composer::current(&s.rekeyed, id).to_string()
}

fn closed_at(s: &App, chat: &str, name: &str) -> Option<u64> {
    s.panel.chats.chats.get(&key(s, chat)).and_then(|c| c.closed.get(name).copied())
}

fn tabbed(s: &App, chat: &str, v: &ViewRef) -> bool {
    closed_at(s, chat, &v.name).is_none_or(|at| v.version > at)
}

pub fn name(tab: &str) -> Option<&str> {
    tab.strip_prefix(VIEW)
}

pub fn entries(s: &App, x: &Session) -> Vec<Entry> {
    crate::views::listed(s, &x.id)
        .into_iter()
        .filter(|v| tabbed(s, &x.id, v))
        .map(|v| Entry { id: format!("{VIEW}{}", v.name), title: if v.title.is_empty() { v.name.clone() } else { v.title.clone() }, closes: true })
        .collect()
}

pub fn closed(s: &App, x: &Session) -> Vec<ViewRef> {
    crate::views::listed(s, &x.id).into_iter().filter(|v| !tabbed(s, &x.id, v)).collect()
}

fn shown_at(s: &App, session: &str, name: &str) -> Option<i64> {
    let pane = s.panes.get(session)?;
    let block = pane.blocks.iter().rev().find(|b| matches!(&b.kind, feed::blocks::Kind::View { view, .. } if view.name == name))?;
    let at = time::OffsetDateTime::parse(block.timestamp.as_deref()?, &time::format_description::well_known::Rfc3339).ok()?;
    i64::try_from(at.unix_timestamp_nanos() / 1_000_000).ok()
}

pub fn unseen(s: &App, x: &Session, tab: &str) -> bool {
    let Some(name) = name(tab) else { return false };
    let Some(chat) = s.panel.chats.chats.get(&key(s, &x.id)).filter(|c| c.since > 0) else { return false };
    let Some(view) = crate::views::listed(s, &x.id).into_iter().find(|v| v.name == name) else { return false };
    chat.seen.get(name).is_none_or(|at| view.version > *at) && shown_at(s, &x.id, name).is_some_and(|at| at > chat.since)
}

pub fn close(s: &mut App, session: &str, tab: &str) {
    let Some(name) = name(tab).map(str::to_string) else { return };
    let version = crate::views::listed(s, session).iter().find(|v| v.name == name).map_or(0, |v| v.version);
    let chat = key(s, session);
    s.panel.chats.chat(&chat).closed.insert(name, version);
    if s.tab == tab {
        super::panel::select(s, OVERVIEW);
    }
}

pub fn open(s: &mut App, name: &str) {
    if let Some(chat) = s.selected().map(|id| key(s, id)) {
        s.panel.chats.chat(&chat).closed.remove(name);
    }
    super::panel::select(s, &format!("{VIEW}{name}"));
}

pub fn rekey(s: &mut App, old: &str, new: &str) {
    let memory = &mut s.panel.chats;
    if let Some(chat) = memory.chats.remove(old) {
        memory.chats.entry(new.to_string()).or_insert(chat);
    }
    for shown in memory.shown.values_mut().filter(|c| c.as_str() == old) {
        *shown = new.to_string();
    }
}

pub fn remembered(s: &App, session: &str) -> Option<String> {
    let chat = key(s, session);
    if s.panel.chats.shown.get(&s.windows.current()) == Some(&chat) {
        return Some(s.tab.clone());
    }
    s.panel.chats.chats.get(&chat).map(|c| c.selected.clone()).filter(|t| !t.is_empty())
}

/// The tab a chat's panel opens on next time.
pub fn remember(s: &mut App, session: &str, tab: &str) {
    let chat = key(s, session);
    s.panel.chats.chat(&chat).selected = tab.to_string();
}

pub fn selected_now(s: &mut App) {
    let Some(chat) = s.selected().map(|id| key(s, id)) else { return };
    let tab = s.tab.clone();
    s.panel.chats.chat(&chat).selected = tab;
    let window = s.windows.current();
    s.panel.chats.shown.insert(window, chat);
}

pub fn pump(s: &mut App) -> bool {
    let Some(id) = s.selected().map(str::to_string) else { return false };
    let chat = key(s, &id);
    let window = s.windows.current();
    let mut changed = false;
    if s.panel.chats.shown.get(&window) != Some(&chat) {
        let tab = s.panel.chats.chats.get(&chat).map(|c| c.selected.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| OVERVIEW.to_string());
        changed = s.tab != tab;
        s.tab = tab;
        s.panel.chats.shown.insert(window, chat.clone());
    } else if s.panel.chats.chats.get(&chat).is_none_or(|c| c.selected != s.tab) {
        let tab = s.tab.clone();
        s.panel.chats.chat(&chat).selected = tab;
        crate::over::layout::touched();
    }
    if s.panel.chats.chats.get(&chat).is_none_or(|c| c.since == 0) {
        s.panel.chats.chat(&chat).since = feed::composer::now_ms();
        changed = true;
    }
    let looking = name(&s.tab).map(str::to_string).filter(|_| crate::over::panel::is_open(s));
    if let Some(view) = looking.and_then(|n| crate::views::listed(s, &id).into_iter().find(|v| v.name == n))
        && s.panel.chats.chats.get(&chat).is_some_and(|c| c.seen.get(&view.name).is_none_or(|at| *at < view.version))
    {
        s.panel.chats.chat(&chat).seen.insert(view.name, view.version);
        changed = true;
    }
    changed
}
