use feed::catalog::Session;
use rune::{Chord, KeyEvent, MenuItem, Tx};

use super::bindings;
use crate::App;
use crate::commands::{self, Command, Run};
use crate::over::{self, search};

/// The command these keys run, of those that work anywhere.
pub fn find(matches: impl Fn(&Chord) -> bool) -> Option<&'static Command> {
    first(commands::all().iter().copied().filter(|c| c.works_anywhere()), matches)
}

/// The command whose keys match with the most held down, as ⇧⌘] can also be read as ⌘]. Off the Mac ⌘ is Ctrl, so two can
/// match alike: then the message box's own comes first. A plugin's comes
/// last, whatever it holds down.
pub fn first(among: impl Iterator<Item = &'static Command>, matches: impl Fn(&Chord) -> bool) -> Option<&'static Command> {
    let hit = among.filter_map(|c| Some((bindings::chord(c.id).filter(&matches)?, c)));
    hit.min_by_key(|(keys, c)| (c.id.starts_with(commands::PLUGIN), std::cmp::Reverse(keys.to_string().matches('+').count()), c.works_anywhere())).map(|(_, c)| c)
}

pub fn is(id: &str, ev: &KeyEvent, tx: &Tx) -> bool {
    find(|c| c.matches_tx(ev, tx)).is_some_and(|c| c.id == id)
}

pub fn pressed(id: &str, ev: &KeyEvent) -> bool {
    find(|c| c.matches(ev)).is_some_and(|c| c.id == id)
}

pub const CLOSE_TAB: &str = "closeTab";
/// Closes the window when it has no tab to close, whatever Close Tab's own keys are.
pub const CLOSE_WINDOW: &str = "mod+w";

/// Closes the tab, or the window when that's all there is, if `hit` leaves these keys to it.
fn close(s: &mut App, hit: Option<&Command>, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match hit {
        Some(c) if c.id != CLOSE_TAB => return false,
        Some(_) if close_tab(s) => return true,
        _ => {}
    }
    if !super::tabs::closes_tab(s) && CLOSE_WINDOW.parse::<Chord>().is_ok_and(|c| c.matches_tx(ev, tx)) {
        close_window(s, tx);
        return true;
    }
    false
}

fn close_window(s: &mut App, tx: &mut Tx) {
    if s.route().is_some_and(|r| r.is(agenthail_ui::nav::NEW)) && s.new_session.is_some() {
        super::new_session::cancel(s);
    } else {
        tx.close_window();
    }
}

pub fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let hit = find(|c| c.matches_tx(ev, tx));
    if close(s, hit, ev, tx) {
        return true;
    }
    match hit {
        Some(c) if c.id == CLOSE_TAB => false,
        Some(c) => {
            commands::run(s, c.id, tx);
            true
        }
        None => false,
    }
}

/// The same while typing a message to `x`, when the message box's own commands count too.
pub fn typing(s: &mut App, x: &Session, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let hit = first(commands::all().iter().copied(), |c| c.matches_tx(ev, tx));
    if close(s, hit, ev, tx) {
        return true;
    }
    match hit.map(|c| (c, c.what())) {
        Some((_, Run::Message(run))) => run(s, x, tx),
        Some((c, _)) if c.while_typing => commands::run(s, c.id, tx),
        _ => false,
    }
}

pub fn close_tab_or_window(s: &mut App, tx: &mut Tx) {
    if !close_tab(s) {
        close_window(s, tx);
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

pub fn current_project(s: &App) -> Option<String> {
    match (s.route(), search::selected(s)) {
        (_, Some(id)) => crate::ui::gone::shown(s, &id).and_then(|x| over::ui::project_for(s, x)),
        (Some(at), None) => crate::kinds::of(at).project(s, at),
        _ => None,
    }
}

pub fn step(s: &mut App, by: isize) -> bool {
    let selected = search::selected(s);
    let project = current_project(s);
    let order = crate::shell::rows::order(s, project.as_deref(), selected.as_deref());
    let Some(next) = stepped(&order, selected.as_deref(), by).map(str::to_string) else { return false };
    crate::over::nav::go(s, agenthail_ui::nav::Route::session(&next));
    true
}

/// What changes about the menu bar's items.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuState {
    /// For each item: whether its other title holds, and whether it's enabled and checked.
    items: Vec<(bool, bool, bool)>,
    tab: bool,
    keys: u64,
}

fn in_menus() -> impl Iterator<Item = (&'static Command, commands::Menu)> {
    commands::all().iter().filter_map(|c| Some((*c, c.menu_item()?)))
}

pub fn menu_state(s: &App) -> MenuState {
    let items = in_menus().map(|(_, m)| (m.or.is_some_and(|(on, _)| on(s)), m.enabled.is_none_or(|on| on(s)), m.checked.is_some_and(|on| on(s)))).collect();
    MenuState { items, tab: super::tabs::closes_tab(s), keys: bindings::generation() }
}

pub fn menu_items(state: &MenuState) -> Vec<MenuItem<App>> {
    in_menus()
        .enumerate()
        .map(|(i, (c, m))| {
            let (other, enabled, checked) = state.items.get(i).copied().unwrap_or((false, m.enabled.is_none(), false));
            let title = m.or.filter(|_| other).map_or(m.title, |(_, title)| title);
            let item = MenuItem::with_action(title, move |s: &mut App, tx| super::window::menu_act(s, c.id, tx)).id(format!("key-{}", c.id)).menu(m.of).keys_first().enabled(enabled);
            let item = if m.checked.is_some() { item.checked(checked) } else { item };
            match bindings::shortcut(c.id) {
                Some(shortcut) => item.key_equivalent(shortcut),
                None => item,
            }
        })
        .chain([close_item(state)])
        .collect()
}

fn close_title(state: &MenuState) -> &'static str {
    if state.tab { "Close Tab" } else { "Close Window" }
}

fn close_shortcut(state: &MenuState) -> Option<rune::Shortcut> {
    if state.tab {
        return bindings::shortcut(CLOSE_TAB);
    }
    // Shortcuts saved before Settings kept these keys back may have given them to another command.
    let window: rune::Shortcut = CLOSE_WINDOW.parse().ok()?;
    let taken = commands::all().iter().any(|c| c.id != CLOSE_TAB && bindings::shortcut(c.id).is_some_and(|keys| keys.to_string() == window.to_string()));
    (!taken).then_some(window)
}

fn close_item(state: &MenuState) -> MenuItem<App> {
    let item = MenuItem::with_action(close_title(state), |s: &mut App, tx| super::window::menu_act(s, CLOSE_TAB, tx)).id("key-Close").menu("File").keys_first();
    match close_shortcut(state) {
        Some(shortcut) => item.key_equivalent(shortcut),
        None => item,
    }
}

#[cfg(test)]
mod tests {
    use rune::{Key, KeyPlatform, Mods};

    use super::*;

    fn press(key: Key, mods: Mods) -> Option<&'static str> {
        let ev = KeyEvent { key, mods };
        find(|c| c.matches_on(&ev, KeyPlatform::Mac)).map(|c| c.id)
    }

    const CMD: Mods = Mods { shift: false, cmd: true, alt: false, ctrl: false, logo: false };

    #[test]
    fn the_mac_apps_shortcuts_reach_their_commands() {
        assert_eq!(press(Key::Command('n'), CMD), Some("newSession"));
        assert_eq!(press(Key::Command('k'), CMD), Some("goToSession"));
        assert_eq!(press(Key::Command('.'), CMD), Some("stop"));
        assert_eq!(press(Key::Command('r'), CMD), Some("refresh"));
        assert_eq!(press(Key::Up, CMD), Some("previousSession"));
        assert_eq!(press(Key::Down, CMD), Some("nextSession"));
        assert_eq!(press(Key::Command('l'), CMD), Some("jumpToLatest"));
        assert_eq!(press(Key::Command('f'), CMD), Some("findSession"));
        assert_eq!(press(Key::Command('t'), Mods { alt: true, ..CMD }), Some("talk"));
        assert_eq!(press(Key::Command('='), CMD), Some("textBigger"));
        assert_eq!(press(Key::Command('-'), CMD), Some("textSmaller"));
        assert_eq!(press(Key::Command('0'), CMD), Some("textActual"), "⌘0 is Actual Text Size, as in the Mac app's View menu");
        assert_eq!(press(Key::Command('['), CMD), Some("goBack"));
        assert_eq!(press(Key::Command(']'), CMD), Some("goForward"));
        assert_eq!(press(Key::Command('p'), Mods { shift: true, ..CMD }), Some("togglePin"));
    }

    #[test]
    fn other_modifiers_leave_the_keys_alone() {
        assert_eq!(press(Key::Command('.'), Mods { ctrl: true, ..CMD }), None);
        assert_eq!(press(Key::Command('r'), Mods { alt: true, ..CMD }), None);
        assert_eq!(press(Key::Up, Mods::default()), None);
        assert_eq!(press(Key::Text(".".into()), Mods::default()), None);
        assert_eq!(press(Key::Command('s'), Mods { shift: true, ..CMD }), Some("showChats"), "⇧⌘S is the Chats page");
        assert_eq!(press(Key::Command('n'), Mods { shift: true, ..CMD }), Some("goHome"), "⇧⌘N is Home");
        assert_eq!(press(Key::Command('j'), CMD), Some("nextNeed"), "⌘J is the next need");
        assert_eq!(press(Key::Command('t'), CMD), Some("newTab"), "⌘T opens a new tab, as the Mac app does");
        assert_eq!(press(Key::Command('b'), Mods { alt: true, ..CMD }), None, "⌥⌘B stays the project overview toggle");
    }

    #[test]
    fn every_binding_is_distinct_and_menu_keys_parse() {
        let all = commands::all();
        for (i, a) in all.iter().enumerate() {
            assert!(!all[i + 1..].contains(a), "{} is listed twice", a.id);
            let Some(x) = bindings::chord(a.id) else {
                assert_eq!(a.keys, commands::Keys::None, "{} has no shortcut", a.id);
                continue;
            };
            assert!(bindings::shortcut(a.id).is_some(), "{}", a.id);
            for b in &all[i + 1..] {
                let Some(y) = bindings::chord(b.id) else { continue };
                assert!(!x.same_keys(&y, KeyPlatform::Mac), "{} and {} clash", a.id, b.id);
            }
        }
        let menu = |of: &str| in_menus().filter(|(_, m)| m.of == of).map(|(_, m)| m.title).collect::<Vec<_>>();
        assert_eq!(menu("File"), ["New Chat", "New Tab"]);
        assert_eq!(menu("Chat"), ["Go to Chat…", "Stop", "Talk to Orchestrator…", "Open in New Window", "Next Tab", "Previous Tab"]);
        assert_eq!(menu("View"), ["Focus", "Back", "Forward", "Show Inspector", "Split Right", "Split Down", "Zoom Pane", "Pin or Unpin Project", "Refresh", "Make Text Bigger", "Make Text Smaller", "Actual Text Size"]);
    }

    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "presses the Mac's keys")]
    fn the_file_menu_closes_the_tab_shown_or_else_the_window() {
        assert_eq!(close_title(&MenuState { tab: true, ..MenuState::default() }), "Close Tab");
        assert_eq!(close_title(&MenuState::default()), "Close Window");
        assert_eq!(press(Key::Command('w'), CMD), Some("closeTab"));
        assert_eq!(close_shortcut(&MenuState::default()).map(|k| k.to_string()), "mod+w".parse::<rune::Shortcut>().ok().map(|k| k.to_string()), "Close Window keeps the standard key whatever Close Tab is set to");
        assert_eq!(close_shortcut(&MenuState { tab: true, ..MenuState::default() }).map(|k| k.to_string()), bindings::shortcut("closeTab").map(|k| k.to_string()));
    }

    #[test]
    fn off_the_mac_the_message_box_keeps_its_control_keys() {
        let ev = KeyEvent { key: Key::Text("j".into()), mods: Mods { ctrl: true, ..Mods::default() } };
        let linux = |c: &Chord| c.matches_on(&ev, KeyPlatform::Linux);
        assert_eq!(first(commands::all().iter().copied(), linux).map(|c| c.id), Some("composerNewline"), "typing a message");
        assert_eq!(find(linux).map(|c| c.id), Some("nextNeed"), "anywhere else");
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
