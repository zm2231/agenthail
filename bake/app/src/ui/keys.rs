use feed::search::Command;
use rune::{Chord, KeyEvent, MenuItem, Tx};

use super::bindings;
use rune_kit::shell::DockEdge;

use crate::shell::splits;
use crate::over::{self, search};
use crate::App;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    NewSession,
    GoToSession,
    Stop,
    Refresh,
    PreviousSession,
    NextSession,
    JumpToLatest,
    Find,
    Talk,
    TextBigger,
    TextSmaller,
    TextActual,
    NewTab,
    CloseTab,
    NextTab,
    PreviousTab,
    OpenInNewWindow,
    ToggleInspector,
    TogglePin,
    Back,
    Forward,
    SplitRight,
    SplitDown,
    ZoomPane,
    PaneLeft,
    PaneRight,
    PaneUp,
    PaneDown,
}

pub struct Binding {
    pub act: Act,
    pub id: &'static str,
    pub menu: Option<(&'static str, &'static str)>,
}

pub const APP: [Binding; 28] = [
    Binding { act: Act::NewSession, id: "newSession", menu: Some(("File", "New Chat")) },
    Binding { act: Act::GoToSession, id: "goToSession", menu: Some(("Chat", "Go to Chat…")) },
    Binding { act: Act::Stop, id: "stop", menu: Some(("Chat", "Stop")) },
    Binding { act: Act::Refresh, id: "refresh", menu: Some(("View", "Refresh")) },
    Binding { act: Act::PreviousSession, id: "previousSession", menu: None },
    Binding { act: Act::NextSession, id: "nextSession", menu: None },
    Binding { act: Act::JumpToLatest, id: "jumpToLatest", menu: None },
    Binding { act: Act::Find, id: "findSession", menu: None },
    Binding { act: Act::Talk, id: "talk", menu: Some(("Chat", "Talk to Orchestrator…")) },
    Binding { act: Act::ToggleInspector, id: "toggleInspector", menu: Some(("View", "Show Inspector")) },
    Binding { act: Act::TogglePin, id: "togglePin", menu: Some(("View", "Pin or Unpin Project")) },
    Binding { act: Act::TextBigger, id: "textBigger", menu: Some(("View", "Make Text Bigger")) },
    Binding { act: Act::TextSmaller, id: "textSmaller", menu: Some(("View", "Make Text Smaller")) },
    Binding { act: Act::TextActual, id: "textActual", menu: Some(("View", "Actual Text Size")) },
    Binding { act: Act::NewTab, id: "newTab", menu: Some(("File", "New Tab")) },
    Binding { act: Act::CloseTab, id: "closeTab", menu: None },
    Binding { act: Act::OpenInNewWindow, id: "openInNewWindow", menu: Some(("Chat", "Open in New Window")) },
    Binding { act: Act::NextTab, id: "nextTab", menu: Some(("Chat", "Next Tab")) },
    Binding { act: Act::PreviousTab, id: "previousTab", menu: Some(("Chat", "Previous Tab")) },
    Binding { act: Act::Back, id: "goBack", menu: Some(("View", "Back")) },
    Binding { act: Act::Forward, id: "goForward", menu: Some(("View", "Forward")) },
    Binding { act: Act::SplitRight, id: "splitRight", menu: Some(("View", "Split Right")) },
    Binding { act: Act::SplitDown, id: "splitDown", menu: Some(("View", "Split Down")) },
    Binding { act: Act::ZoomPane, id: "zoomPane", menu: Some(("View", "Zoom Pane")) },
    Binding { act: Act::PaneLeft, id: "paneLeft", menu: None },
    Binding { act: Act::PaneRight, id: "paneRight", menu: None },
    Binding { act: Act::PaneUp, id: "paneUp", menu: None },
    Binding { act: Act::PaneDown, id: "paneDown", menu: None },
];

pub fn find(matches: impl Fn(&Chord) -> bool) -> Option<Act> {
    APP.iter().find(|b| bindings::chord(b.id).is_some_and(|c| matches(&c))).map(|b| b.act)
}

fn chord_of(act: Act) -> Option<Chord> {
    APP.iter().find(|b| b.act == act).and_then(|b| bindings::chord(b.id))
}

pub fn is(act: Act, ev: &KeyEvent, tx: &Tx) -> bool {
    chord_of(act).is_some_and(|c| c.matches_tx(ev, tx))
}

pub fn pressed(act: Act, ev: &KeyEvent) -> bool {
    chord_of(act).is_some_and(|c| c.matches(ev))
}

const CLOSE_WINDOW: &str = "mod+w";

fn close(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if is(Act::CloseTab, ev, tx) && close_tab(s) {
        return true;
    }
    if !super::tabs::closes_tab(s) && CLOSE_WINDOW.parse::<Chord>().is_ok_and(|c| c.matches_tx(ev, tx)) {
        close_window(s, tx);
        return true;
    }
    false
}

fn close_window(s: &mut App, tx: &mut Tx) {
    if matches!(s.route(), Some(agenthail_ui::nav::Route::NewSession { .. })) && s.new_session.is_some() {
        super::new_session::cancel(s);
    } else {
        tx.close_window();
    }
}

pub fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if close(s, ev, tx) {
        return true;
    }
    match find(|c| c.matches_tx(ev, tx)) {
        Some(act @ (Act::PreviousSession | Act::NextSession)) => {
            step(s, if act == Act::NextSession { 1 } else { -1 });
            true
        }
        Some(Act::CloseTab) => false,
        Some(act) => {
            run(s, act, tx);
            true
        }
        None => false,
    }
}

pub fn in_field(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if super::composer_keys::find(|c| c.matches_tx(ev, tx)).is_none() && close(s, ev, tx) {
        return true;
    }
    match find(|c| c.matches_tx(ev, tx)) {
        Some(Act::PreviousSession) => step(s, -1),
        Some(Act::NextSession) => step(s, 1),
        Some(Act::Back) => over::nav::back(s),
        Some(Act::Forward) => over::nav::forward(s),
        Some(act @ (Act::SplitRight | Act::SplitDown | Act::ZoomPane | Act::PaneLeft | Act::PaneRight | Act::PaneUp | Act::PaneDown)) => {
            run(s, act, tx);
            true
        }
        _ => false,
    }
}

pub fn run(s: &mut App, act: Act, tx: &mut Tx) {
    match act {
        Act::NewSession => search::run(s, Command::NewSession, tx),
        Act::GoToSession => {
            if s.windows.current() != super::window::MAIN || s.ov.jump.take().is_none() {
                over::open_jump(s, tx);
            }
        }
        Act::Stop => search::run(s, Command::Stop, tx),
        Act::Refresh => search::run(s, Command::Refresh, tx),
        Act::PreviousSession => {
            step(s, -1);
        }
        Act::NextSession => {
            step(s, 1);
        }
        Act::JumpToLatest => {
            if let Some(id) = search::selected(s) {
                crate::transcript::to_latest(s, &id, tx);
            }
        }
        Act::Find => {
            crate::over::nav::go(s, crate::over::sessions::route());
            s.chat_mut().composer.focused = false;
            s.ov.sessions_query.focused = true;
            tx.focus("sessions-search", false);
        }
        Act::Talk => crate::voice::open("", ""),
        Act::TextBigger => super::text_size::step(s, Some(1)),
        Act::TextSmaller => super::text_size::step(s, Some(-1)),
        Act::TextActual => super::text_size::step(s, None),
        Act::NewTab if super::tabs::strip_on(s) => over::nav::send(s, agenthail_ui::nav::Event::NewTab(agenthail_ui::nav::Route::Home)),
        Act::NewTab => search::run(s, Command::NewSession, tx),
        Act::CloseTab => {
            if !close_tab(s) {
                close_window(s, tx);
            }
        }
        Act::NextTab => super::tabs::step(s, 1),
        Act::PreviousTab => super::tabs::step(s, -1),
        Act::OpenInNewWindow => {
            if let Some(id) = search::selected(s) {
                super::window::show(s, &id);
            }
        }
        Act::ToggleInspector => over::panel::toggle(s),
        Act::TogglePin => {
            if let Some(key) = current_project(s) {
                over::projects::toggle_pin(s, &key);
            }
        }
        Act::Back => {
            over::nav::back(s);
        }
        Act::Forward => {
            over::nav::forward(s);
        }
        Act::SplitRight => splits::split(s, DockEdge::Right),
        Act::SplitDown => splits::split(s, DockEdge::Bottom),
        Act::ZoomPane => splits::zoom(s),
        Act::PaneLeft => splits::go(s, DockEdge::Left),
        Act::PaneRight => splits::go(s, DockEdge::Right),
        Act::PaneUp => splits::go(s, DockEdge::Top),
        Act::PaneDown => splits::go(s, DockEdge::Bottom),
    }
}

fn close_tab(s: &mut App) -> bool {
    if !super::tabs::closes_tab(s) {
        return false;
    }
    super::tabs::close_active(s);
    true
}

pub fn stepped<'a>(order: &'a [String], current: Option<&str>, by: isize) -> Option<&'a str> {
    let last = order.len().checked_sub(1)?;
    let at = current.and_then(|id| order.iter().position(|x| x == id));
    let next = at.map_or(0, |i| i.saturating_add_signed(by).min(last));
    (at != Some(next)).then(|| order[next].as_str())
}

fn current_project(s: &App) -> Option<String> {
    match (s.route(), search::selected(s)) {
        (_, Some(id)) => crate::ui::gone::shown(s, &id).and_then(|x| over::ui::project_for(s, x)),
        (Some(agenthail_ui::nav::Route::Project { key, .. }), None) => Some(key.clone()),
        (Some(agenthail_ui::nav::Route::Work { key }), None) => s.ov.d.work.get(key).map(|w| w.project.clone()),
        _ => None,
    }
}

fn step(s: &mut App, by: isize) -> bool {
    let selected = search::selected(s);
    let project = current_project(s);
    let order = crate::shell::rows::order(s, project.as_deref(), selected.as_deref());
    let Some(next) = stepped(&order, selected.as_deref(), by).map(str::to_string) else { return false };
    crate::over::nav::go(s, agenthail_ui::nav::Route::session(&next));
    true
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MenuState {
    stop: bool,
    focus: bool,
    inspector: bool,
    tab: bool,
    back: bool,
    forward: bool,
    keys: u64,
}

pub fn menu_state(s: &App) -> MenuState {
    MenuState { stop: search::selected(s).is_some_and(|id| search::can_stop(s, &id)), focus: crate::transcript::focused(), inspector: over::panel::is_open(s), tab: super::tabs::closes_tab(s), back: over::nav::can_back(s), forward: over::nav::can_forward(s), keys: bindings::generation() }
}

pub fn menu_items(state: MenuState) -> Vec<MenuItem<App>> {
    APP.iter()
        .filter_map(|b| {
            let (menu, title) = b.menu?;
            let act = b.act;
            let enabled = match act {
                Act::Stop => state.stop,
                Act::Back => state.back,
                Act::Forward => state.forward,
                _ => true,
            };
            let title = if act == Act::ToggleInspector && state.inspector { "Hide Inspector" } else { title };
            let item = MenuItem::with_action(title, move |s: &mut App, tx| super::window::menu_act(s, act, tx)).id(format!("key-{act:?}")).menu(menu).keys_first().enabled(enabled);
            Some(match bindings::shortcut(b.id) {
                Some(shortcut) => item.key_equivalent(shortcut),
                None => item,
            })
        })
        .chain([close_item(state), MenuItem::with_action("Focus", |s: &mut App, _| crate::transcript::set_focus(s, !crate::transcript::focused())).id("key-Focus").menu("View").checked(state.focus)])
        .collect()
}

fn close_title(state: MenuState) -> &'static str {
    if state.tab { "Close Tab" } else { "Close Window" }
}

fn close_shortcut(state: MenuState) -> Option<rune::Shortcut> {
    if state.tab { bindings::shortcut("closeTab") } else { CLOSE_WINDOW.parse().ok() }
}

fn close_item(state: MenuState) -> MenuItem<App> {
    let item = MenuItem::with_action(close_title(state), |s: &mut App, tx| super::window::menu_act(s, Act::CloseTab, tx)).id("key-Close").menu("File").keys_first();
    match close_shortcut(state) {
        Some(shortcut) => item.key_equivalent(shortcut),
        None => item,
    }
}

#[cfg(test)]
mod tests {
    use rune::{Key, KeyPlatform, Mods};

    use super::*;

    fn press(key: Key, mods: Mods) -> Option<Act> {
        let ev = KeyEvent { key, mods };
        find(|c| c.matches_on(&ev, KeyPlatform::Mac))
    }

    const CMD: Mods = Mods { shift: false, cmd: true, alt: false, ctrl: false, logo: false };

    #[test]
    fn the_mac_apps_shortcuts_reach_their_commands() {
        assert_eq!(press(Key::Command('n'), CMD), Some(Act::NewSession));
        assert_eq!(press(Key::Command('k'), CMD), Some(Act::GoToSession));
        assert_eq!(press(Key::Command('.'), CMD), Some(Act::Stop));
        assert_eq!(press(Key::Command('r'), CMD), Some(Act::Refresh));
        assert_eq!(press(Key::Up, CMD), Some(Act::PreviousSession));
        assert_eq!(press(Key::Down, CMD), Some(Act::NextSession));
        assert_eq!(press(Key::Command('l'), CMD), Some(Act::JumpToLatest));
        assert_eq!(press(Key::Command('f'), CMD), Some(Act::Find));
        assert_eq!(press(Key::Command('t'), Mods { alt: true, ..CMD }), Some(Act::Talk));
        assert_eq!(press(Key::Command('='), CMD), Some(Act::TextBigger));
        assert_eq!(press(Key::Command('-'), CMD), Some(Act::TextSmaller));
        assert_eq!(press(Key::Command('0'), CMD), Some(Act::TextActual), "⌘0 is Actual Text Size, as in the Mac app's View menu");
        assert_eq!(press(Key::Command('['), CMD), Some(Act::Back));
        assert_eq!(press(Key::Command(']'), CMD), Some(Act::Forward));
        assert_eq!(press(Key::Command('p'), Mods { shift: true, ..CMD }), Some(Act::TogglePin));
    }

    #[test]
    fn other_modifiers_leave_the_keys_alone() {
        assert_eq!(press(Key::Command('.'), Mods { ctrl: true, ..CMD }), None);
        assert_eq!(press(Key::Command('r'), Mods { alt: true, ..CMD }), None);
        assert_eq!(press(Key::Up, Mods::default()), None);
        assert_eq!(press(Key::Text(".".into()), Mods::default()), None);
        assert_eq!(press(Key::Command('s'), Mods { shift: true, ..CMD }), None, "⇧⌘S stays the Sessions screen's");
        assert_eq!(press(Key::Command('n'), Mods { shift: true, ..CMD }), None, "⇧⌘N stays Home");
        assert_eq!(press(Key::Command('j'), CMD), None, "⌘J stays next need");
        assert_eq!(press(Key::Command('t'), CMD), Some(Act::NewTab), "⌘T opens a new tab, as the Mac app does");
        assert_eq!(press(Key::Command('b'), Mods { alt: true, ..CMD }), None, "⌥⌘B stays the project overview toggle");
    }

    #[test]
    fn every_binding_is_distinct_and_menu_keys_parse() {
        for (i, a) in APP.iter().enumerate() {
            assert!(feed::shortcuts::command(a.id).is_some(), "{} is listed in Settings", a.id);
            let Some(x) = bindings::chord(a.id) else {
                assert_eq!(a.act, Act::OpenInNewWindow, "{} has no shortcut", a.id);
                continue;
            };
            assert!(bindings::shortcut(a.id).is_some(), "{}", a.id);
            for b in &APP[i + 1..] {
                let Some(y) = bindings::chord(b.id) else { continue };
                assert!(!x.same_keys(&y, KeyPlatform::Mac), "{} and {} clash", a.id, b.id);
            }
        }
        let menus: Vec<_> = APP.iter().filter_map(|b| b.menu).collect();
        assert_eq!(menus, vec![("File", "New Chat"), ("Chat", "Go to Chat…"), ("Chat", "Stop"), ("View", "Refresh"), ("Chat", "Talk to Orchestrator…"), ("View", "Show Inspector"), ("View", "Pin or Unpin Project"), ("View", "Make Text Bigger"), ("View", "Make Text Smaller"), ("View", "Actual Text Size"), ("File", "New Tab"), ("Chat", "Open in New Window"), ("Chat", "Next Tab"), ("Chat", "Previous Tab"), ("View", "Back"), ("View", "Forward"), ("View", "Split Right"), ("View", "Split Down"), ("View", "Zoom Pane")]);
    }

    #[test]
    fn the_file_menu_closes_the_tab_shown_or_else_the_window() {
        assert_eq!(close_title(MenuState { tab: true, ..MenuState::default() }), "Close Tab");
        assert_eq!(close_title(MenuState::default()), "Close Window");
        assert_eq!(press(Key::Command('w'), CMD), Some(Act::CloseTab));
        assert_eq!(close_shortcut(MenuState::default()).map(|k| k.to_string()), "mod+w".parse::<rune::Shortcut>().ok().map(|k| k.to_string()), "Close Window keeps the standard key whatever Close Tab is set to");
        assert_eq!(close_shortcut(MenuState { tab: true, ..MenuState::default() }).map(|k| k.to_string()), bindings::shortcut("closeTab").map(|k| k.to_string()));
    }

    #[test]
    fn stepping_stops_at_either_end_and_starts_from_the_top() {
        let order: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        assert_eq!(stepped(&order, Some("b"), 1), Some("c"));
        assert_eq!(stepped(&order, Some("b"), -1), Some("a"));
        assert_eq!(stepped(&order, Some("c"), 1), None);
        assert_eq!(stepped(&order, Some("a"), -1), None);
        assert_eq!(stepped(&order, Some("gone"), 1), Some("a"));
        assert_eq!(stepped(&order, None, -1), Some("a"));
        assert_eq!(stepped(&[], Some("a"), 1), None);
    }
}
