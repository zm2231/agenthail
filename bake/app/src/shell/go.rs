use rune::{PointerPress, Tx};

use crate::over;
use crate::shell::rows::View;
use crate::{App, Screen};

pub fn home(s: &mut App, _: &mut Tx) {
    over::go(s, Screen::Now);
}

pub fn jump(s: &mut App, tx: &mut Tx) {
    over::open_jump(s, tx);
}

pub fn chats(s: &mut App, _: &mut Tx) {
    over::go(s, Screen::Sessions);
}

pub fn apps(s: &mut App, _: &mut Tx) {
    over::go(s, Screen::Extensions);
}

pub fn project(s: &mut App, key: &str) {
    over::go(s, Screen::Project(key.to_string()));
}

pub fn view(s: &mut App, key: &str, view: View) {
    s.ov.boards.insert(key.to_string(), view == View::Work);
    over::go(s, Screen::Project(key.to_string()));
}

pub fn toggle(s: &mut App, key: &str, open_now: bool) {
    s.ov.groups.insert(key.to_string(), !open_now);
}

pub fn new_chat(s: &mut App, key: &str, tx: &mut Tx) {
    let prefill = crate::ui::new_session::project_prefill(s, key);
    crate::ui::new_session::open(s, prefill, tx);
}

pub fn project_menu(s: &mut App, key: &str, at: Option<PointerPress>) {
    over::projects::open_menu(s, key, at);
}

pub fn add_project(s: &mut App) {
    over::projects::add(s);
}

fn listed(s: &mut App, id: &str) {
    if s.ov.d.session(id).is_none()
        && let Some(row) = s.ov.list.listing.as_ref().and_then(|l| l.rows.get(id)).cloned()
    {
        over::search::pin_read(s, row);
    }
}

pub fn chat(s: &mut App, id: &str) {
    listed(s, id);
    over::open_session(s, id);
}

pub fn chat_in_tab(s: &mut App, id: &str) {
    listed(s, id);
    crate::ui::tabs::add(s, id);
}

pub fn chat_menu(s: &mut App, id: &str, at: PointerPress) {
    listed(s, id);
    crate::ui::session_menu::open_at(s, id, at);
}

pub fn more_chats(s: &mut App, key: Option<&str>) {
    s.ov.sessions_project = key.map(str::to_string);
    over::go(s, Screen::Sessions);
}
