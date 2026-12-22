use agenthail_ui::nav::{Event, ProjectView, Route};
use rune::{PointerPress, Tx};

use crate::App;
use crate::over;
use crate::over::nav;
use crate::shell::rows::View;

pub fn home(s: &mut App, _: &mut Tx) {
    nav::go(s, Route::Home);
}

pub fn jump(s: &mut App, tx: &mut Tx) {
    over::open_jump(s, tx);
}

pub fn chats(s: &mut App, _: &mut Tx) {
    nav::go(s, over::sessions::route());
}

pub fn apps(s: &mut App, _: &mut Tx) {
    nav::go(s, Route::Apps);
}

pub fn project(s: &mut App, key: &str) {
    nav::send(s, Event::ProjectRow(key.to_string()));
}

pub fn view_route(key: &str, view: View) -> Route {
    let view = match view {
        View::Decisions => ProjectView::Decisions,
        View::Work => ProjectView::Work,
    };
    Route::Project { key: key.to_string(), view }
}

pub fn view(s: &mut App, key: &str, view: View) {
    nav::go(s, view_route(key, view));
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

pub fn chat(s: &mut App, id: &str) {
    nav::go(s, Route::session(id));
}

pub fn chat_menu(s: &mut App, id: &str, at: PointerPress) {
    nav::keep_listed(s, id);
    crate::ui::session_menu::open_at(s, id, at);
}

pub fn more_chats(s: &mut App, key: Option<&str>) {
    s.ov.sessions_project = key.map(str::to_string);
    nav::go(s, over::sessions::route());
}
