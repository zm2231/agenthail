use std::collections::HashMap;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use feed::agents::{self, Change, Loaded, Request};
use feed::role::SessionRole;
use feed::wake::Sender;
use rune::El;
use agenthail_ui::menu::{Menu, MenuItem};
use super::spot::Spot;
use rune_kit::{Kit, Placement};

use crate::App;
use agenthail_ui::wake::channel;

type Read = (String, u64, Result<Option<SessionRole>, String>);
type Listed = (u64, Result<Loaded, String>);
type Wrote = (String, Result<(), String>);

const RETRY: Duration = Duration::from_secs(30);

pub struct Roles {
    shown: HashMap<String, SessionRole>,
    seq: u64,
    newest: HashMap<String, u64>,
    failed: HashMap<String, Instant>,
    tx: Sender<Read>,
    rx: Receiver<Read>,
    menu: Option<String>,
    list: Option<Result<Loaded, String>>,
    list_seq: u64,
    writing: Option<String>,
    listed: (Sender<Listed>, Receiver<Listed>),
    wrote: (Sender<Wrote>, Receiver<Wrote>),
}

impl Roles {
    pub fn new() -> Roles {
        let (tx, rx) = channel();
        Roles { shown: HashMap::new(), seq: 0, newest: HashMap::new(), failed: HashMap::new(), tx, rx, menu: None, list: None, list_seq: 0, writing: None, listed: channel(), wrote: channel() }
    }
}

pub const MENU: &str = "session-role-menu";

pub fn open_menu(s: &mut App, id: &str) {
    open_menu_at(s, Spot::Panel, id);
}

pub fn open_menu_at(s: &mut App, at: Spot, id: &str) {
    if s.roles.writing.is_some() {
        return;
    }
    let here = s.windows.current();
    let id = feed::composer::current(&s.rekeyed, id).to_string();
    let id = id.as_str();
    if let Some(open) = s.roles.menu.clone() {
        s.roles.menu = Some(feed::composer::current(&s.rekeyed, &open).to_string());
    }
    let shown_here = s.roles.menu.as_deref().is_some_and(|m| s.menus.at.chat(s) == Some(feed::composer::current(&s.rekeyed, m)));
    let same_place = std::mem::replace(&mut s.menus.at, at) == at;
    if s.roles.menu.is_some() && !shown_here && super::window::owner(s, super::window::Kind::RoleMenu).is_none_or(|w| w == here) {
        s.roles.menu = None;
    }
    if s.roles.menu.as_deref() == Some(id) {
        match super::window::owner(s, super::window::Kind::RoleMenu) {
            Some(w) if w != here => super::window::give(s, super::window::Kind::RoleMenu, here),
            _ if same_place => s.roles.menu = None,
            _ => {}
        }
        return;
    }
    let Some(client) = s.hosts.client().cloned() else {
        s.ov.notice = Some("Fixture mode: not sent".into());
        return;
    };
    s.roles.menu = Some(id.to_string());
    super::window::give(s, super::window::Kind::RoleMenu, here);
    s.roles.list = None;
    s.roles.list_seq += 1;
    let (seq, tx) = (s.roles.list_seq, s.roles.listed.0.clone());
    std::thread::spawn(move || {
        let _ = tx.send((seq, client.agent_roles().map_err(|f| f.message)));
    });
}

pub fn writing(s: &App, id: &str) -> bool {
    s.roles.writing.as_deref() == Some(id)
}

pub fn busy(s: &App) -> bool {
    s.roles.writing.is_some()
}

fn choose(s: &mut App, id: &str, request: Request) {
    s.roles.menu = None;
    if s.roles.writing.is_some() {
        return;
    }
    let Some(client) = s.hosts.client().cloned() else { return };
    s.roles.writing = Some(id.to_string());
    let (id, tx) = (id.to_string(), s.roles.wrote.0.clone());
    std::thread::spawn(move || {
        let done = client.change_agent_role(&request).map(drop).map_err(|e| match e {
            Change::ReadOnly => agents::READ_ONLY.to_string(),
            Change::Failed(f) if f.uncertain => format!("The role may have changed: {}", f.message),
            Change::Failed(f) => format!("Couldn't change the role: {}", f.message),
        });
        let _ = tx.send((id, done));
    });
}

#[cfg(test)]
pub fn set_menu(s: &mut App, id: &str) {
    s.roles.menu = Some(id.to_string());
}

pub fn menu_session(s: &App) -> Option<String> {
    s.roles.menu.clone()
}

pub fn close_menu(s: &mut App) {
    s.roles.menu = None;
}

pub fn menu_open(s: &App) -> bool {
    s.roles.menu.is_some()
}

pub fn overlays(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let Some(id) = s.roles.menu.clone().filter(|id| super::window::shows(s, super::window::Kind::RoleMenu) && s.menus.at.chat(s) == Some(feed::composer::current(&s.rekeyed, id))) else { return };
    let id = feed::composer::current(&s.rekeyed, &id).to_string();
    let mut m = Menu::new(s.menus.at.key(MENU)).open(true).min_width(220.0).placement(Placement::BottomEnd).group_label("Role").on_close(|s: &mut App| s.roles.menu = None);
    match &s.roles.list {
        None => m = m.item(MenuItem::new("Reading roles…").disabled(true)),
        Some(Err(why)) => m = m.item(MenuItem::new("Couldn't read the roles").description(why.clone()).disabled(true)),
        Some(Ok(loaded)) => {
            let locked = loaded.read_only.clone();
            for choice in agents::session_role_choices(&loaded.roles, &id) {
                let mut item = MenuItem::new(choice.label.clone()).key(format!("session-role-{}", choice.label)).checked(choice.checked).disabled(locked.is_some());
                if let Some(why) = &locked {
                    item = item.description(why.clone());
                }
                let id = id.clone();
                item = match choice.request {
                    Some(request) => item.on_select(move |s: &mut App| choose(s, &id, request.clone())),
                    None => item.on_select(|s: &mut App| s.roles.menu = None),
                };
                m = m.item(item);
            }
        }
    }
    m.build(k, layer);
}

pub fn load(s: &mut App, id: &str) {
    let keep: Vec<String> = super::follow::ids(s, super::follow::FACTS).into_iter().chain(std::iter::once(id.to_string())).collect();
    s.roles.shown.retain(|k, _| keep.contains(k));
    s.roles.newest.retain(|k, _| keep.contains(k));
    s.roles.failed.retain(|k, _| keep.contains(k) && k != id);
    refresh(s, id);
}

pub fn refresh(s: &mut App, id: &str) {
    let Some(client) = s.hosts.client().cloned() else { return };
    s.roles.seq += 1;
    let (id, seq, tx) = (id.to_string(), s.roles.seq, s.roles.tx.clone());
    s.roles.newest.insert(id.clone(), seq);
    std::thread::spawn(move || {
        let read = client.session_role(&id).map_err(|e| e.to_string());
        let _ = tx.send((id, seq, read));
    });
}

#[cfg(test)]
pub fn failed_a_while_ago(s: &mut App, id: &str) {
    s.roles.failed.insert(id.to_string(), Instant::now() - RETRY);
}

#[cfg(test)]
pub fn forget(s: &mut App) {
    s.roles.newest.clear();
}

#[cfg(test)]
pub fn asked(s: &App, id: &str) -> bool {
    s.roles.newest.contains_key(id)
}

pub fn drain(s: &mut App) -> bool {
    let mut changed = false;
    while let Ok((seq, list)) = s.roles.listed.1.try_recv() {
        if seq == s.roles.list_seq {
            s.roles.list = Some(list);
            changed = true;
        }
    }
    while let Ok((id, done)) = s.roles.wrote.1.try_recv() {
        if s.roles.writing.as_deref() == Some(id.as_str()) {
            s.roles.writing = None;
        }
        if let Err(why) = done {
            crate::over::say_on(s, &id, why);
        }
        refresh(s, &id);
        changed = true;
    }
    while let Ok((id, seq, read)) = s.roles.rx.try_recv() {
        if s.roles.newest.get(&id) != Some(&seq) {
            continue;
        }
        match read {
            Ok(role) => {
                s.roles.failed.remove(&id);
                changed |= match role {
                    Some(role) => crate::differs::put(&mut s.roles.shown, id, role),
                    None => s.roles.shown.remove(&id).is_some(),
                };
            }
            Err(_) => {
                s.roles.failed.insert(id, Instant::now());
            }
        }
    }
    let shown = super::follow::ids(s, super::follow::FACTS);
    let due: Vec<String> = s.roles.failed.iter().filter(|(id, at)| shown.contains(id) && agenthail_ui::wake::due_after(**at, RETRY)).map(|(id, _)| id.clone()).collect();
    for id in due {
        s.roles.failed.remove(&id);
        refresh(s, &id);
    }
    changed
}

pub fn shown<'a>(s: &'a App, id: &str) -> Option<(&'a str, &'a str)> {
    s.roles.shown.get(id).and_then(SessionRole::shown)
}
