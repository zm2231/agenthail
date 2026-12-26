use agenthail_ui::nav::Route;
use rune::{Key, KeyEvent, Mods};
use rune_kit::shell::DockEdge;

use super::rows_memo_lines::settle;
use super::*;
use crate::shell::splits;
use crate::ui::chat_pane::{self, FIRST};

const SIZE: (f32, f32) = (1440.0, 900.0);

fn ready(id: &str) -> Session {
    session(id, 0, json!({"capabilities": {"send": true, "attach": true}}))
}

fn opened(dir: &Dir) -> Runtime<App> {
    let mut rt = runtime(app(["a", "b", "c", "d"].into_iter().map(ready).collect(), dir), SIZE);
    rt.update(|s, _| s.ov.inspector.set_open(false));
    go(&mut rt, "a");
    rt
}

fn go(rt: &mut Runtime<App>, id: &str) {
    let id = id.to_string();
    rt.update(|s, _| crate::over::nav::go(s, Route::session(id)));
    settle(rt);
    talk(rt);
}

/// Gives every chat on screen something to read.
fn talk(rt: &mut Runtime<App>) {
    rt.update(|s, _| {
        for (id, pane) in s.panes.iter_mut().filter(|(_, p)| p.blocks.is_empty()) {
            let said: Vec<_> = (0..40).map(|n| json!({"id": format!("{id}{n}"), "kind": "message", "role": if n % 2 == 0 { "user" } else { "assistant" }, "text": format!("{id} says {n}")})).collect();
            pane.transcript.prepend(serde_json::from_value(json!(said)).unwrap());
            pane.rebuild(&mut 0);
        }
    });
    settle(rt);
}

fn press(rt: &mut Runtime<App>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    settle(rt);
    talk(rt);
}

const CMD: Mods = Mods { shift: false, cmd: true, alt: false, ctrl: false, logo: false };

fn letters(rt: &mut Runtime<App>, words: &str) {
    for c in words.chars() {
        rt.key(KeyEvent { key: Key::Text(c.to_string()), mods: Mods::default() });
        rt.frame(DT);
    }
    settle(rt);
}

fn shown(rt: &Runtime<App>) -> Vec<Vec<String>> {
    let name = |t: &agenthail_ui::nav::State| match t.route().and_then(|at| at.session_id()) {
        Some(id) => id.to_string(),
        None => format!("{:?}", t.route()),
    };
    let order: Vec<_> = rt.state.chats.layout.panes().into_iter().copied().collect();
    order.into_iter().map(|id| rt.state.chats.get(id).unwrap().nav.tabs().iter().map(name).collect()).collect()
}

fn rect(rt: &Runtime<App>, key: &str) -> [f32; 4] {
    rt.presented(key).unwrap_or_else(|| panic!("{key} is drawn")).0
}

fn press_at(rt: &mut Runtime<App>, [x, y, w, h]: [f32; 4]) {
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

#[test]
fn splitting_puts_two_chats_side_by_side_and_each_takes_its_own_words() {
    if !isolated("split::splitting_puts_two_chats_side_by_side_and_each_takes_its_own_words") {
        return;
    }
    let dir = Dir::new("split-two");
    let mut rt = opened(&dir);
    press(&mut rt, Key::Command('d'), CMD);
    assert_eq!(shown(&rt), [["a"], ["a"]], "the new pane starts on the same page");
    go(&mut rt, "b");
    assert_eq!(shown(&rt), [["a"], ["b"]], "a chat opens in the pane in use");
    let (left, right) = (rect(&rt, "pane-0"), rect(&rt, "pane-1"));
    assert!((left[0] + left[2] - right[0]).abs() < 1.0 && left[2] > 400.0 && right[2] > 400.0, "{left:?} {right:?}");
    letters(&mut rt, "right");
    let left = rect(&rt, "composer");
    press_at(&mut rt, left);
    letters(&mut rt, "left");
    assert_eq!((crate::unsent_text(&rt.state, "a"), crate::unsent_text(&rt.state, "b")), ("left".into(), "right".into()));
    super::steer_now::Camera::new().shot(&mut rt, SIZE, "split-two");
}

#[test]
fn any_page_draws_in_a_pane_and_a_press_in_it_makes_it_the_one_in_use() {
    if !isolated("split::any_page_draws_in_a_pane_and_a_press_in_it_makes_it_the_one_in_use") {
        return;
    }
    let dir = Dir::new("split-pages");
    let mut rt = opened(&dir);
    press(&mut rt, Key::Command('d'), CMD);
    let mut camera = super::steer_now::Camera::new();
    for route in [Route::home(), Route::project("p1"), crate::over::sessions::route(), Route::apps(), Route::new_chat(None)] {
        let to = route.clone();
        rt.update(|s, _| {
            chat_pane::within(s, 1, |s| crate::over::nav::go(s, to));
            chat_pane::activate(s, FIRST);
        });
        settle(&mut rt);
        let [x, y, w, h] = rect(&rt, "pane-1");
        assert!(rt.elements().iter().any(|e| !e.exiting && e.text.is_some() && e.rect[0] >= x && e.rect[1] > y + 60.0), "{route:?} draws in the right pane");
        rt.pointer_move(x + w - 30.0, y + h - 30.0);
        rt.pointer_down(x + w - 30.0, y + h - 30.0);
        rt.pointer_up(x + w - 30.0, y + h - 30.0);
        settle(&mut rt);
        assert_eq!(rt.state.chats.active(), 1, "{route:?}");
        let name = format!("split-page-{}", format!("{route:?}").split([' ', '{']).next().unwrap().to_lowercase());
        camera.shot(&mut rt, SIZE, &name);
    }
}

#[test]
fn closing_the_last_tab_closes_the_pane_and_keeps_its_draft() {
    if !isolated("split::closing_the_last_tab_closes_the_pane_and_keeps_its_draft") {
        return;
    }
    let dir = Dir::new("split-close");
    let mut rt = opened(&dir);
    press(&mut rt, Key::Command('d'), CMD);
    go(&mut rt, "b");
    letters(&mut rt, "kept");
    press(&mut rt, Key::Command('w'), CMD);
    assert_eq!(shown(&rt), [["a"]]);
    assert_eq!((rt.state.chats.active(), rt.state.drafts.get("b")), (FIRST, "kept"));
    assert!(rt.presented("pane-0").is_none(), "one pane fills the window as it always has");
    go(&mut rt, "b");
    assert_eq!(rt.state.chat().composer.text, "kept");
}

#[test]
fn a_tab_moves_to_a_pane_of_its_own_with_its_way_back() {
    if !isolated("split::a_tab_moves_to_a_pane_of_its_own_with_its_way_back") {
        return;
    }
    let dir = Dir::new("split-move");
    let mut rt = opened(&dir);
    rt.update(|s, _| crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::session("b"))));
    go(&mut rt, "c");
    assert_eq!(shown(&rt), [["a", "c"]]);
    let tab = rt.state.chat().nav.ids()[1];
    rt.update(|s, _| splits::move_tab(s, FIRST, tab, FIRST, DockEdge::Bottom));
    settle(&mut rt);
    assert_eq!(shown(&rt), [["a"], ["c"]]);
    let (top, bottom) = (rect(&rt, "pane-0"), rect(&rt, "pane-1"));
    assert!((top[1] + top[3] - bottom[1]).abs() < 1.0 && (top[0] - bottom[0]).abs() < 1.0);
    rt.update(|s, _| assert!(crate::over::nav::back(s)));
    settle(&mut rt);
    assert_eq!(shown(&rt), [["a"], ["b"]], "Back came along");
    let tab = rt.state.chats.get(1).unwrap().nav.ids()[0];
    rt.update(|s, _| splits::move_tab(s, 1, tab, FIRST, DockEdge::Center));
    settle(&mut rt);
    assert_eq!(shown(&rt), [["a", "b"]], "moving the only tab away closes the pane it left");
}

#[test]
fn panes_resize_zoom_and_take_the_keyboard_by_side() {
    if !isolated("split::panes_resize_zoom_and_take_the_keyboard_by_side") {
        return;
    }
    let dir = Dir::new("split-sizes");
    let mut rt = opened(&dir);
    press(&mut rt, Key::Command('d'), CMD);
    go(&mut rt, "b");
    press(&mut rt, Key::Command('d'), Mods { shift: true, ..CMD });
    go(&mut rt, "c");
    assert_eq!(shown(&rt), [["a"], ["b"], ["c"]]);
    let before = rect(&rt, "pane-0")[2];
    let [x, y, w, h] = rect(&rt, "pane-divider-root");
    let (x, y) = (x + w / 2.0, y + h / 3.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    for by in 1..=10 {
        rt.pointer_move(x + 12.0 * by as f32, y);
        rt.frame(DT);
    }
    rt.pointer_up(x + 120.0, y);
    settle(&mut rt);
    assert!((rect(&rt, "pane-0")[2] - before - 120.0).abs() < 2.0, "the divider follows the pointer: {before} {:?}", rect(&rt, "pane-0"));
    letters(&mut rt, "still c");
    assert_eq!(crate::unsent_text(&rt.state, "c"), "still c", "dragging a divider leaves the cursor where it was");
    super::steer_now::Camera::new().shot(&mut rt, SIZE, "split-three");
    let alt = Mods { alt: true, ..CMD };
    press(&mut rt, Key::Up, alt);
    assert_eq!(rt.state.selected(), Some("b"));
    press(&mut rt, Key::Left, alt);
    assert_eq!(rt.state.selected(), Some("a"));
    letters(&mut rt, "here");
    assert_eq!(crate::unsent_text(&rt.state, "a"), "here", "the cursor goes along");
    press(&mut rt, Key::Enter, Mods { shift: true, ..CMD });
    assert!(rt.presented("pane-1").is_none() && rect(&rt, "pane-0")[2] > 900.0, "the pane fills the window");
    press(&mut rt, Key::Enter, Mods { shift: true, ..CMD });
    assert!(rt.presented("pane-1").is_some() && rt.presented("pane-2").is_some());
}

#[test]
fn panes_come_back_after_a_restart() {
    if !isolated("split::panes_come_back_after_a_restart") {
        return;
    }
    let dir = Dir::new("split-saved");
    let mut rt = opened(&dir);
    press(&mut rt, Key::Command('d'), CMD);
    go(&mut rt, "b");
    press(&mut rt, Key::Command('d'), Mods { shift: true, ..CMD });
    go(&mut rt, "c");
    rt.update(|s, _| {
        s.chats.layout.set_ratio(&[], 0.3);
        chat_pane::activate(s, 1);
    });
    let saved = crate::ui::tabs::saved(&rt.state);
    let mut again = app(["a", "b", "c", "d"].into_iter().map(ready).collect(), &dir);
    crate::ui::tabs::load(&mut again, &saved, &json!(null));
    let mut back = runtime(again, SIZE);
    back.update(|s, _| crate::over::nav::restored(s));
    settle(&mut back);
    assert_eq!((shown(&back), back.state.chats.active()), (shown(&rt), 1));
    assert_eq!(back.state.chats.layout, rt.state.chats.layout);
    assert_eq!(saved["tabs"].as_array().map(Vec::len), Some(1), "an older version still finds the tabs that were in use");
    for broken in [json!({"tree": 4}), json!({"tree": {"down": true, "at": 0.5, "first": 1, "second": 1}, "tabs": {"1": saved["panes"]["tabs"]["1"]}}), json!({"tree": {"first": 1}})] {
        let mut s = app(vec![ready("a")], &dir);
        let mut layout = saved.clone();
        layout["panes"] = broken;
        crate::ui::tabs::load(&mut s, &layout, &json!(null));
        assert_eq!(s.chats.iter().count(), 1, "a broken arrangement leaves one pane");
    }
}

fn drag(rt: &mut Runtime<App>, words: &str, nth: usize, to: (f32, f32), mut before_drop: impl FnMut(&mut Runtime<App>)) {
    let mut found: Vec<[f32; 4]> = rt.elements().into_iter().filter(|e| !e.exiting && e.role == "tab" && e.label.as_deref().is_some_and(|l| l.contains(words))).map(|e| e.rect).collect();
    found.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let [x, y, w, h] = found[nth];
    let from = (x + w / 3.0, y + h / 2.0);
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    for step in 1..=12 {
        let part = step as f32 / 12.0;
        rt.pointer_move(from.0 + (to.0 - from.0) * part, from.1 + (to.1 - from.1) * part);
        rt.frame(DT);
    }
    before_drop(rt);
    rt.pointer_up(to.0, to.1);
    settle(rt);
    talk(rt);
}

#[test]
fn a_tab_dragged_to_a_side_splits_there_and_to_the_middle_joins() {
    if !isolated("split::a_tab_dragged_to_a_side_splits_there_and_to_the_middle_joins") {
        return;
    }
    let dir = Dir::new("split-drag");
    let mut rt = runtime(app(["a", "b", "c"].into_iter().map(|id| session(id, 0, json!({"name": format!("Chat {id}"), "capabilities": {"send": true}}))).collect(), &dir), SIZE);
    rt.update(|s, _| s.ov.inspector.set_open(false));
    go(&mut rt, "a");
    for id in ["b", "c"] {
        rt.update(|s, _| crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::session(id))));
        settle(&mut rt);
        talk(&mut rt);
    }
    assert_eq!(shown(&rt), [["a", "b", "c"]]);
    let mut camera = super::steer_now::Camera::new();
    drag(&mut rt, "Chat b", 0, (1380.0, 500.0), |rt| {
        assert_eq!(rt.state.chats.landing, Some((FIRST, DockEdge::Right, "Chat b".into())));
        camera.shot(rt, SIZE, "split-dragging");
    });
    assert_eq!(shown(&rt), [vec!["a", "c"], vec!["b"]]);
    assert!(rt.state.chats.landing.is_none() && rt.state.chats.active() == 1);
    let left = rect(&rt, "pane-0");
    drag(&mut rt, "Chat b", 0, (left[0] + left[2] / 2.0, left[1] + left[3] / 2.0), |_| {});
    assert_eq!(shown(&rt), [["a", "c", "b"]], "the emptied pane closes");
    drag(&mut rt, "Chat a", 0, (900.0, 32.0), |_| {});
    assert_eq!(shown(&rt), [["c", "b", "a"]], "along the row it reorders");
    drag(&mut rt, "Chat c", 0, (120.0, 700.0), |_| {});
    assert_eq!(shown(&rt), [["c", "b", "a"]], "let go outside the panes, it goes back");
}

/// Two panes on "a" and "b", the right one in use.
fn two(dir: &Dir) -> Runtime<App> {
    let mut rt = opened(dir);
    press(&mut rt, Key::Command('d'), CMD);
    go(&mut rt, "b");
    rt
}

fn link(rt: &mut Runtime<App>, to: &str) {
    let url = format!("{}://{to}", crate::link::SCHEME);
    rt.update(|s, tx| crate::link::on_open_url(s, &url, tx));
    settle(rt);
}

#[test]
fn opening_a_chat_from_a_zoomed_pane_shows_the_pane_it_is_in() {
    if !isolated("split::opening_a_chat_from_a_zoomed_pane_shows_the_pane_it_is_in") {
        return;
    }
    let dir = Dir::new("split-zoom-open");
    let mut rt = two(&dir);
    press(&mut rt, Key::Left, Mods { alt: true, ..CMD });
    press(&mut rt, Key::Enter, Mods { shift: true, ..CMD });
    assert!(rt.presented("pane-0").is_some() && rt.presented("pane-1").is_none());
    go(&mut rt, "b");
    letters(&mut rt, "seen");
    assert!(rt.presented("pane-1").is_some() && rt.presented("pane-0").is_none(), "the pane in use is the one on screen");
    assert_eq!(crate::unsent_text(&rt.state, "b"), "seen");
    let saved = crate::ui::tabs::saved(&rt.state);
    let mut again = app(["a", "b"].into_iter().map(ready).collect(), &dir);
    crate::ui::tabs::load(&mut again, &saved, &json!(null));
    assert_eq!((again.chats.active(), again.chats.layout.maximized().copied()), (1, Some(1)));
}

#[test]
fn a_late_link_to_questions_leaves_the_panel_of_the_chat_in_use_alone() {
    if !isolated("split::a_late_link_to_questions_leaves_the_panel_of_the_chat_in_use_alone") {
        return;
    }
    let dir = Dir::new("split-late-decisions");
    let mut rt = two(&dir);
    press(&mut rt, Key::Left, Mods { alt: true, ..CMD });
    link(&mut rt, "session/late/decisions");
    let right = rect(&rt, "composer@1");
    press_at(&mut rt, right);
    letters(&mut rt, "wri");
    let tab = rt.state.tab.clone();
    send(&rt, snapshot(2, ["a", "b", "c", "d", "late"].into_iter().map(ready).collect(), None));
    settle(&mut rt);
    letters(&mut rt, "ting");
    assert_eq!((shown(&rt), crate::unsent_text(&rt.state, "b")), (vec![vec!["late".to_string()], vec!["b".to_string()]], "writing".into()));
    assert!(!rt.state.ov.inspector.is_open() && rt.state.tab == tab, "b's panel stays shut and on its tab");
    let left = rect(&rt, "composer");
    press_at(&mut rt, left);
    assert_eq!(rt.state.tab, crate::ui::panel_decisions::DECISIONS, "it's waiting when you get there");
}

#[test]
fn a_new_chat_opens_in_the_pane_its_form_was_in() {
    if !isolated("split::a_new_chat_opens_in_the_pane_its_form_was_in") {
        return;
    }
    let dir = Dir::new("split-new-chat");
    let mut rt = two(&dir);
    rt.update(|s, _| {
        chat_pane::within(s, FIRST, |s| crate::over::nav::go(s, Route::new_chat(None)));
        crate::ui::new_session::touch_for_test(s);
    });
    settle(&mut rt);
    let right = rect(&rt, "composer@1");
    press_at(&mut rt, right);
    letters(&mut rt, "ri");
    rt.update(|s, _| crate::ui::window::unasked(s, |s| crate::ui::new_session::outcome_for_test(s, feed::create::Outcome::Started { session: "c".into(), note: "Its folder has changes.".into() })));
    assert_eq!(rt.state.ov.notice.as_deref(), Some("Its folder has changes."), "closing the other copy leaves what was said");
    settle(&mut rt);
    letters(&mut rt, "ght");
    assert_eq!((shown(&rt), crate::unsent_text(&rt.state, "b")), (vec![vec!["c".to_string()], vec!["b".to_string()]], "right".into()));
}

#[test]
fn a_second_copy_of_a_finished_form_closes() {
    if !isolated("split::a_second_copy_of_a_finished_form_closes") {
        return;
    }
    let dir = Dir::new("split-two-forms");
    let mut rt = opened(&dir);
    rt.update(|s, _| crate::over::nav::go(s, Route::new_chat(None)));
    settle(&mut rt);
    rt.update(|s, _| {
        splits::open_beside(s, agenthail_ui::nav::Nav::new(Route::new_chat(None)), DockEdge::Right);
    });
    settle(&mut rt);
    assert_eq!(rt.state.chats.iter().count(), 2);
    rt.update(|s, _| {
        crate::ui::new_session::touch_for_test(s);
        crate::ui::new_session::outcome_for_test(s, feed::create::Outcome::Started { session: "c".into(), note: String::new() });
    });
    settle(&mut rt);
    assert_eq!(shown(&rt), [["c"]], "no blank form is left behind");
}

#[test]
fn archiving_a_chat_moves_its_pane_on_even_if_the_next_one_is_beside_it() {
    if !isolated("split::archiving_a_chat_moves_its_pane_on_even_if_the_next_one_is_beside_it") {
        return;
    }
    let dir = Dir::new("split-archive");
    let mut rt = two(&dir);
    letters(&mut rt, "kept");
    rt.update(|s, _| crate::ui::window::unasked(s, |s| crate::ui::session_menu::archived_for_test(s, "a", &["a", "b", "c"])));
    settle(&mut rt);
    letters(&mut rt, "!");
    assert_eq!((shown(&rt), crate::unsent_text(&rt.state, "b")), (vec![vec!["c".to_string()], vec!["b".to_string()]], "kept!".into()));
}

#[test]
fn a_link_to_a_page_that_is_open_goes_to_its_tab() {
    if !isolated("split::a_link_to_a_page_that_is_open_goes_to_its_tab") {
        return;
    }
    let dir = Dir::new("split-link");
    let mut rt = two(&dir);
    let before: Vec<_> = rt.state.chats.iter().map(|p| p.nav.clone()).collect();
    link(&mut rt, "session/a");
    assert_eq!(rt.state.chats.active(), FIRST);
    assert!(rt.state.chats.iter().map(|p| p.nav.clone()).eq(before), "neither pane's history changed");
}

#[test]
fn each_pane_lists_its_own_tabs_beside_its_own_button() {
    if !isolated("split::each_pane_lists_its_own_tabs_beside_its_own_button") {
        return;
    }
    let dir = Dir::new("split-lists");
    let mut rt = two(&dir);
    for pane in [FIRST, 1] {
        rt.update(|s, _| {
            chat_pane::within(s, pane, |s| {
                for n in 0..9 {
                    crate::over::nav::send(s, agenthail_ui::nav::Event::OpenBehind(Route::session(format!("x{pane}{n}"))));
                }
            });
        });
    }
    settle(&mut rt);
    for (pane, key) in [(FIRST, "tab-list-button"), (1, "tab-list-button@1")] {
        let button = rect(&rt, key);
        press_at(&mut rt, button);
        assert!(rt.state.chats.get(pane).unwrap().strip.listing && rt.state.chats.active() == pane);
        let menu = rt.elements().into_iter().find(|e| !e.exiting && e.role == "menu").expect("the list is open").rect;
        let place = rect(&rt, &format!("pane-{pane}"));
        assert!(menu[0] + menu[2] <= place[0] + place[2] + 1.0 && menu[0] + menu[2] > place[0] + place[2] / 2.0, "pane {pane}: {menu:?} in {place:?}");
        press(&mut rt, Key::Escape, Mods::default());
        assert!(!rt.state.chats.get(pane).unwrap().strip.listing);
    }
}

#[test]
fn two_app_pages_side_by_side_each_keep_their_own() {
    if !isolated("split::two_app_pages_side_by_side_each_keep_their_own") {
        return;
    }
    use crate::web::tests::{current_finishes, current_starts, instant_pages, opened_current};
    let dir = Dir::new("split-apps");
    let mut rt = two(&dir);
    let (client, _asked) = super::project_page::serving(|port| json!([{"id": "notes", "label": "Notes", "state": "loaded", "page": {"port": port, "entry": "/"}}, {"id": "maps", "label": "Maps", "state": "loaded", "page": {"port": port, "entry": "/maps"}}]));
    rt.update(|s, _| s.hosts.connected(client));
    for (pane, id) in [(FIRST, "local/notes/page"), (1, "local/maps/page")] {
        rt.update(|s, _| {
            chat_pane::within(s, pane, |s| {
                instant_pages(&mut s.chat_mut().web);
                crate::over::nav::open_page(s, id);
            });
        });
    }
    let started = std::time::Instant::now();
    let open = |rt: &Runtime<App>| rt.state.chats.iter().filter(|p| opened_current(&p.web)).count();
    while open(&rt) < 2 {
        assert!(started.elapsed() < WAIT, "{} of 2 opened", open(&rt));
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
    }
    for pane in rt.state.chats.iter() {
        current_starts(&pane.web, None);
        current_finishes(&pane.web);
    }
    settle(&mut rt);
    let slots = |rt: &Runtime<App>| rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.split('@').next() == Some("ext-page"))).map(|e| e.rect[0]).collect::<Vec<_>>();
    assert_eq!(slots(&rt).len(), 2, "both pages are on screen");
    for pane in [FIRST, 1] {
        rt.update(|s, _| chat_pane::activate(s, pane));
        settle(&mut rt);
        assert_eq!(slots(&rt).len(), 2, "and stay there when pane {pane} is in use");
    }
    rt.update(|s, _| {
        chat_pane::within(s, 1, |s| s.chat_mut().web.reload());
    });
    assert!(opened_current(&rt.state.chats.get(FIRST).unwrap().web) && !opened_current(&rt.state.chats.get(1).unwrap().web), "reloading one leaves the other");
}

fn app_pages(rt: &mut Runtime<App>) {
    let (client, _asked) = super::project_page::serving(|port| json!([{"id": "notes", "label": "Notes", "state": "loaded", "page": {"port": port, "entry": "/"}}]));
    rt.update(|s, _| s.hosts.connected(client));
}

fn waits(rt: &mut Runtime<App>, what: &str, done: impl Fn(&App) -> bool) {
    let started = std::time::Instant::now();
    while !done(&rt.state) {
        assert!(started.elapsed() < WAIT, "{what}");
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
    }
}

#[test]
fn an_app_goes_on_loading_beside_the_chat_in_use() {
    if !isolated("split::an_app_goes_on_loading_beside_the_chat_in_use") {
        return;
    }
    use crate::web::tests::opened_current;
    let dir = Dir::new("split-app-loads");
    let mut rt = two(&dir);
    app_pages(&mut rt);
    rt.update(|s, _| {
        chat_pane::within(s, FIRST, |s| crate::over::nav::open_page(s, "local/notes/page"));
        chat_pane::activate(s, 1);
    });
    assert!(!opened_current(&rt.state.chats.get(FIRST).unwrap().web), "it hasn't signed in yet");
    waits(&mut rt, "the app signs in and opens with the chat in use", |s| s.chats.get(FIRST).unwrap().web.slot().is_some() && s.chats.get(FIRST).unwrap().web.phase() != crate::web::Phase::SigningIn);
    assert_eq!(rt.state.chats.active(), 1);
}

#[test]
fn opening_a_failed_app_again_from_the_other_pane_tries_it_again() {
    if !isolated("split::opening_a_failed_app_again_from_the_other_pane_tries_it_again") {
        return;
    }
    let dir = Dir::new("split-app-retry");
    let mut rt = two(&dir);
    app_pages(&mut rt);
    rt.update(|s, _| {
        chat_pane::within(s, FIRST, |s| crate::over::nav::open_page(s, "local/notes/page"));
    });
    waits(&mut rt, "the app is listed", |s| crate::over::extensions::current_entry_in(s, FIRST).is_some());
    waits(&mut rt, "the page is made", |s| s.chats.get(FIRST).unwrap().web.slot().is_some());
    rt.update(|s, _| {
        chat_pane::within(s, FIRST, |s| s.chat_mut().web.fail_for_test("down"));
        chat_pane::activate(s, 1);
    });
    assert_eq!(rt.state.chats.get(FIRST).unwrap().web.phase(), crate::web::Phase::Failed("down".into()));
    rt.update(|s, _| {
        let entry = crate::over::extensions::current_entry_in(s, FIRST).unwrap();
        crate::over::extensions::open(s, &entry);
    });
    assert_eq!(rt.state.chats.active(), FIRST);
    assert!(!matches!(rt.state.chats.get(FIRST).unwrap().web.phase(), crate::web::Phase::Failed(_)), "it tries again");
}

#[test]
fn the_form_that_was_sent_becomes_the_chat_not_a_hidden_copy() {
    if !isolated("split::the_form_that_was_sent_becomes_the_chat_not_a_hidden_copy") {
        return;
    }
    let dir = Dir::new("split-hidden-form");
    let mut rt = opened(&dir);
    rt.update(|s, _| crate::over::nav::go(s, Route::new_chat(None)));
    settle(&mut rt);
    rt.update(|s, _| {
        splits::open_beside(s, agenthail_ui::nav::Nav::new(Route::new_chat(None)), DockEdge::Right);
    });
    settle(&mut rt);
    rt.update(|s, _| {
        chat_pane::activate(s, 1);
        crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::session("b")));
        crate::ui::new_session::touch_for_test(s);
        crate::ui::new_session::sent_from_for_test(s, FIRST);
    });
    settle(&mut rt);
    letters(&mut rt, "ri");
    rt.update(|s, _| crate::ui::window::unasked(s, |s| crate::ui::new_session::outcome_for_test(s, feed::create::Outcome::Started { session: "c".into(), note: "Its folder has changes.".into() })));
    assert_eq!(rt.state.ov.notice.as_deref(), Some("Its folder has changes."), "closing the other copy leaves what was said");
    settle(&mut rt);
    letters(&mut rt, "ght");
    assert_eq!((shown(&rt), crate::unsent_text(&rt.state, "b")), (vec![vec!["c".to_string()], vec!["b".to_string()]], "right".into()));
}

#[test]
fn archiving_goes_to_the_tab_that_already_has_the_next_chat() {
    if !isolated("split::archiving_goes_to_the_tab_that_already_has_the_next_chat") {
        return;
    }
    let dir = Dir::new("split-archive-tab");
    let mut rt = opened(&dir);
    rt.update(|s, _| {
        crate::over::nav::send(s, agenthail_ui::nav::Event::OpenBehind(Route::session("b")));
        crate::ui::window::unasked(s, |s| crate::ui::session_menu::archived_for_test(s, "a", &["a", "b", "c"]));
    });
    settle(&mut rt);
    assert_eq!(rt.state.selected(), Some("b"));
    assert_eq!(shown(&rt)[0].iter().filter(|id| *id == "b").count(), 1);
}

#[test]
fn a_zoomed_layout_from_the_build_before_opens_zoomed() {
    if !isolated("split::a_zoomed_layout_from_the_build_before_opens_zoomed") {
        return;
    }
    let dir = Dir::new("split-old-zoom");
    let rt = two(&dir);
    let mut saved = crate::ui::tabs::saved(&rt.state);
    saved["panes"]["zoomed"] = json!(0);
    let mut s = app(["a", "b"].into_iter().map(ready).collect(), &dir);
    crate::ui::tabs::load(&mut s, &saved, &json!(null));
    assert_eq!((s.chats.active(), s.chats.layout.maximized().copied()), (1, Some(1)));
}

#[test]
fn splitting_beside_the_new_chat_form_does_not_copy_it() {
    if !isolated("split::splitting_beside_the_new_chat_form_does_not_copy_it") {
        return;
    }
    let dir = Dir::new("split-one-form");
    let mut rt = opened(&dir);
    rt.update(|s, _| crate::over::nav::go(s, Route::new_chat(None)));
    settle(&mut rt);
    press(&mut rt, Key::Command('d'), CMD);
    assert_eq!((rt.state.chats.active(), rt.state.route()), (1, Some(&Route::home())));
    assert_eq!(rt.state.chats.get(FIRST).unwrap().nav.route(), Some(&Route::new_chat(None)));
}

#[test]
fn a_link_found_late_in_a_tab_already_open_settles_the_tab_that_waited() {
    if !isolated("split::a_link_found_late_in_a_tab_already_open_settles_the_tab_that_waited") {
        return;
    }
    let dir = Dir::new("split-link-tab");
    let mut rt = opened(&dir);
    rt.update(|s, _| crate::over::nav::send(s, agenthail_ui::nav::Event::OpenBehind(Route::session("old"))));
    link(&mut rt, "session/old2");
    assert!(matches!(rt.state.chat().nav.state(), agenthail_ui::nav::State::Resolving { .. }));
    rt.update(|s, _| crate::link::found_for_test(s, ready("old")));
    settle(&mut rt);
    assert_eq!(rt.state.selected(), Some("old"));
    rt.update(|s, _| s.clock += 1000.0);
    for _ in 0..10 {
        rt.frame(DT);
    }
    assert_eq!(shown(&rt), [["a", "old"]], "the tab that waited is back on what it showed");
}

#[test]
fn splitting_takes_the_cursor_from_every_field_of_the_form() {
    if !isolated("split::splitting_takes_the_cursor_from_every_field_of_the_form") {
        return;
    }
    for field in 0..4 {
        let dir = Dir::new("split-form-fields");
        let mut rt = opened(&dir);
        rt.update(|s, _| {
            crate::over::nav::go(s, Route::new_chat(None));
            crate::ui::new_session::focus_for_test(s, field);
        });
        settle(&mut rt);
        rt.update(|s, _| splits::split(s, DockEdge::Right));
        settle(&mut rt);
        assert!(rt.state.chats.active() == 1 && !crate::ui::new_session::focused_for_test(&rt.state), "field {field}");
    }
}

#[test]
fn two_lists_of_chats_keep_their_own_search_and_filters() {
    if !isolated("split::two_lists_of_chats_keep_their_own_search_and_filters") {
        return;
    }
    let dir = Dir::new("split-two-lists");
    let mut rt = opened(&dir);
    rt.update(|s, _| crate::over::sessions::open(s, |list| list.query = rune::TextEdit::new("left")));
    settle(&mut rt);
    press(&mut rt, Key::Command('d'), CMD);
    let words = |rt: &Runtime<App>| rt.state.chats.iter().map(|p| p.page::<crate::over::listing::State>().query.text.clone()).collect::<Vec<_>>();
    assert_eq!(words(&rt), ["left", ""]);
    press(&mut rt, Key::Command('f'), CMD);
    press(&mut rt, Key::Text("r".into()), Mods::default());
    assert_eq!(words(&rt), ["left", "r"], "typing goes to the pane in use");
    rt.update(|s, _| crate::over::sessions::open(s, |list| list.status = Some("working".into())));
    settle(&mut rt);
    let status = |id| rt.state.chats.get(id).unwrap().page::<crate::over::listing::State>().status.clone();
    assert_eq!((status(FIRST), status(1)), (None, Some("working".into())));
}

#[test]
fn a_page_in_a_wide_pane_and_a_narrow_one_fits_each() {
    if !isolated("split::a_page_in_a_wide_pane_and_a_narrow_one_fits_each") {
        return;
    }
    let dir = Dir::new("split-two-widths");
    let mut rt = opened(&dir);
    rt.update(|s, _| crate::over::nav::go(s, Route::project("p1")));
    settle(&mut rt);
    press(&mut rt, Key::Command('d'), CMD);
    rt.update(|s, _| {
        s.chats.layout.set_ratio(&rune_kit::DockPath::root(), 0.7);
    });
    settle(&mut rt);
    let sizes = |rt: &Runtime<App>| rt.state.chats.iter().map(|p| p.sizes["overview-width"]).collect::<Vec<_>>();
    let was = sizes(&rt);
    assert!(was[0] > was[1] * 1.5, "each has its own width: {was:?}");
    for _ in 0..5 {
        rt.frame(DT);
    }
    assert_eq!(sizes(&rt), was, "and they don't take turns");
}

#[test]
fn a_filter_left_open_closes_with_the_pane_and_never_changes_the_other_list() {
    if !isolated("split::a_filter_left_open_closes_with_the_pane_and_never_changes_the_other_list") {
        return;
    }
    use crate::over::listing::State;
    let dir = Dir::new("split-filter-menu");
    let mut rt = opened(&dir);
    rt.update(|s, _| crate::over::sessions::open(s, |_| {}));
    settle(&mut rt);
    press(&mut rt, Key::Command('d'), CMD);
    let chat = Route::session("d");
    rt.update(|s, _| crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(chat)));
    rt.update(|s, _| chat_pane::activate(s, FIRST));
    for filter in 0..3 {
        rt.update(|s, _| {
            chat_pane::activate(s, FIRST);
            let list: &mut State = s.chat_mut().page_mut();
            *[&mut list.status_open, &mut list.surface_open, &mut list.project_open][filter] = true;
        });
        settle(&mut rt);
        link(&mut rt, "session/d");
        settle(&mut rt);
        assert_eq!(rt.state.chats.active(), 1);
        assert!(!rt.state.chats.iter().any(|p| p.page::<State>().menu_open()), "filter {filter}");
    }
    rt.update(|s, _| crate::over::listing::change(s, FIRST, |list| list.status_open = true));
    settle(&mut rt);
    press(&mut rt, Key::Escape, Mods::default());
    assert!(!rt.state.chats.get(FIRST).unwrap().page::<State>().menu_open(), "a menu closes in the pane that drew it");
}

#[test]
fn home_behind_a_zoomed_chat_is_not_on_screen() {
    if !isolated("split::home_behind_a_zoomed_chat_is_not_on_screen") {
        return;
    }
    let dir = Dir::new("split-zoom-pace");
    let mut rt = opened(&dir);
    press(&mut rt, Key::Command('d'), CMD);
    rt.update(|s, _| {
        chat_pane::within(s, FIRST, |s| crate::over::nav::go(s, Route::home()));
        chat_pane::activate(s, 1);
    });
    settle(&mut rt);
    assert!(crate::ledger_pace::on_screen(&rt.state).every());
    rt.update(|s, _| {
        s.chats.layout.maximize(1);
    });
    assert!(!crate::ledger_pace::on_screen(&rt.state).every(), "zoomed over");
    rt.update(|s, _| {
        s.chats.layout.restore();
    });
    assert!(crate::ledger_pace::on_screen(&rt.state).every());
}

#[test]
fn a_project_found_late_is_brought_into_the_sidebar() {
    if !isolated("split::a_project_found_late_is_brought_into_the_sidebar") {
        return;
    }
    let dir = Dir::new("split-late-project");
    let mut rt = opened(&dir);
    link(&mut rt, "project/not-listed");
    settle(&mut rt);
    assert!(matches!(rt.state.chat().nav.state(), agenthail_ui::nav::State::Gone { .. }), "{:?}", rt.state.chat().nav.state());
    assert_eq!(rt.state.revealed, None, "a row that isn't there wasn't shown");
    let raw: feed::derive::Recorded = serde_json::from_value(json!({"updatedAt": at(1), "hostEpoch": super::EPOCH, "catalogSeq": 1, "projects": [{"id": "not-listed", "displayName": "Late", "lastActive": at(1)}]})).unwrap();
    rt.update(|s, _| {
        s.ov.live = feed::derive::live::Overview::recorded(raw);
        s.panes_moved = true;
        s.built_at = f64::NEG_INFINITY;
    });
    settle(&mut rt);
    assert_eq!(rt.state.route(), Some(&Route::project("not-listed")), "found by the update that listed it");
    assert!(rt.state.revealed.is_some());
    let raw: feed::derive::Recorded = serde_json::from_value(json!({"updatedAt": at(1), "hostEpoch": super::EPOCH, "catalogSeq": 2, "projects": [{"id": "other", "displayName": "Other", "lastActive": at(1)}]})).unwrap();
    rt.update(|s, _| {
        s.ov.live = feed::derive::live::Overview::recorded(raw);
        s.panes_moved = true;
        s.built_at = f64::NEG_INFINITY;
    });
    settle(&mut rt);
    assert!(matches!(rt.state.chat().nav.state(), agenthail_ui::nav::State::Gone { .. }), "and gone with the update that dropped it");
}

#[test]
fn a_chat_behind_a_zoomed_pane_is_not_on_screen_either() {
    if !isolated("split::a_chat_behind_a_zoomed_pane_is_not_on_screen_either") {
        return;
    }
    let dir = Dir::new("split-zoom-chat");
    let mut rt = runtime(app(vec![session("a", 0, json!({"project": {"id": "pa", "name": "A"}})), session("b", 0, json!({"project": {"id": "pb", "name": "B"}}))], &dir), SIZE);
    go(&mut rt, "a");
    press(&mut rt, Key::Command('d'), CMD);
    go(&mut rt, "b");
    let seen = |rt: &Runtime<App>| crate::ledger_pace::on_screen(&rt.state);
    assert_eq!(seen(&rt), crate::ledger_pace::OnScreen::of(&["pa", "pb"]));
    rt.update(|s, _| {
        s.chats.layout.maximize(1);
    });
    assert_eq!(seen(&rt), crate::ledger_pace::OnScreen::of(&["pb"]));
}

#[test]
fn a_new_chat_whose_first_message_failed_keeps_it_when_its_pane_closes() {
    for several in [false, true] {
        if !isolated("split::a_new_chat_whose_first_message_failed_keeps_it_when_its_pane_closes") {
            return;
        }
        let dir = Dir::new("split-halted");
        let mut rt = opened(&dir);
        press(&mut rt, Key::Command('d'), CMD);
        rt.update(|s, _| {
            if several {
                crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::new_chat(None)));
            } else {
                crate::over::nav::go(s, Route::new_chat(None));
            }
            crate::ui::new_session::write_for_test(s, "Fix the build");
            crate::ui::new_session::halt_for_test(s, "b");
        });
        settle(&mut rt);
        press(&mut rt, Key::Command('w'), CMD);
        settle(&mut rt);
        let s = &rt.state;
        assert!(s.new_session.is_none());
        assert_eq!(s.chats.iter().count(), if several { 2 } else { 1 });
        assert!(shown(&rt).concat().contains(&"b".to_string()), "the started chat has a tab: {:?}", shown(&rt));
        assert_eq!(crate::unsent_text(s, "b"), "Fix the build");
    }
}

#[test]
fn a_command_given_the_close_keys_runs_and_nothing_closes() {
    if !isolated("split::a_command_given_the_close_keys_runs_and_nothing_closes") {
        return;
    }
    let dir = Dir::new("split-close-keys");
    let mut rt = opened(&dir);
    rt.update(|s, _| crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::session("b"))));
    settle(&mut rt);
    // Close tab on mod+], which a shifted ] also matches.
    crate::ui::bindings::change(|sc| *sc = crate::commands::Shortcuts::load(Some(br#"{"goForward":null,"closeTab":{"carbonKeyCode":30,"carbonModifiers":256},"zoomPane":{"carbonKeyCode":13,"carbonModifiers":256}}"#), None)).unwrap();
    for typing in [false, true] {
        rt.update(|s, _| s.chat_mut().composer.focused = typing);
        settle(&mut rt);
        let was = rt.state.chat().nav.active();
        press(&mut rt, Key::Command(']'), Mods { shift: true, ..CMD });
        assert_eq!((rt.state.chat().nav.tabs().len(), rt.state.chat().nav.active()), (2, 1 - was), "next tab, typing: {typing}");
    }
    press(&mut rt, Key::Command('d'), CMD);
    press(&mut rt, Key::Command('w'), CMD);
    assert!(rt.state.chats.layout.maximized().is_some(), "keys saved for another command run it");
}

/// Gives `chat` these edits, as its agent would make them.
fn edits(rt: &mut Runtime<App>, chat: &'static str, files: &[&str]) {
    let items: Vec<feed::Item> = files
        .iter()
        .map(|f| serde_json::from_value(json!({"id": format!("{chat}-{f}"), "kind": "toolCall", "title": "Edit", "text": json!({"file_path": format!("/w/{f}"), "old_string": "one\n", "new_string": "one\ntwo\n"}).to_string()})).unwrap())
        .collect();
    rt.update(move |s, _| {
        crate::load_pane(s, chat);
        let pane = s.panes.get_mut(chat).unwrap();
        let revision = std::mem::take(&mut pane.transcript).revision;
        pane.transcript.revision = revision + 1;
        pane.transcript.prepend(items);
        pane.rebuild(&mut 0);
    });
    settle(rt);
}

/// The edits page a pane shows.
fn on_page(rt: &Runtime<App>, pane: chat_pane::Id) -> &crate::ui::session::OnPage {
    let pane = rt.state.chats.get(pane).unwrap();
    pane.page::<crate::ui::session::Edits>().on(pane.nav.ids()[pane.nav.active()])
}

/// An agent edits one more file.
fn one_more(rt: &mut Runtime<App>, chat: &'static str, file: &str) {
    let made: feed::Item = serde_json::from_value(json!({"id": format!("{chat}-{file}"), "kind": "toolCall", "title": "Edit", "text": json!({"file_path": format!("/w/{file}"), "old_string": "", "new_string": "new\n"}).to_string()})).unwrap();
    rt.update(|s, _| {
        let pane = s.panes.get_mut(chat).unwrap();
        let seq = pane.transcript.seq + 1;
        pane.waiting.push(feed::source::Message::Batch(feed::source::Batch { seq, events: vec![feed::wire::Event::Upsert(made)] }));
    });
    settle(rt);
}

/// Turns the page of edits to `y`, as a wheel would.
fn turn(rt: &mut Runtime<App>, y: f32) {
    let r = rt.elements().into_iter().find(|e| !e.exiting && e.path.contains("diff-page-") && e.key.as_deref() == Some("scroll")).expect("it scrolls").rect;
    rt.wheel(r[0] + 40.0, r[1] + 200.0, -y);
    settle(rt);
}

/// The files on show in the panel, or on the pages of panes.
fn files(rt: &Runtime<App>, page: bool) -> Vec<String> {
    let there = |path: &str| path.contains("diff-page-") == page;
    rt.elements().into_iter().filter(|e| !e.exiting && there(&e.path) && e.key.as_deref().is_some_and(|k| k.starts_with("file-row-"))).filter_map(|e| e.label).collect()
}

#[test]
fn a_chats_changes_open_beside_it_and_stay_its_own() {
    if !isolated("split::a_chats_changes_open_beside_it_and_stay_its_own") {
        return;
    }
    let dir = Dir::new("split-changes");
    let mut rt = opened(&dir);
    edits(&mut rt, "a", &["first.rs", "second.rs"]);
    edits(&mut rt, "b", &["other.rs"]);
    rt.update(|s, _| crate::show_changes(s));
    settle(&mut rt);
    let own = files(&rt, false);
    assert_eq!(own.len(), 2, "the panel shows them");
    let at = rect(&rt, "panel-add-trigger");
    press_at(&mut rt, at);
    let item = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref() == Some("Open Changes beside the chat")).expect("the menu offers it").rect;
    press_at(&mut rt, item);
    assert!(!rt.state.panel.adding);
    assert!(!crate::over::panel::is_open(&rt.state), "they moved out of the panel");
    assert_eq!(rt.state.chats.iter().count(), 2);
    assert_eq!(rt.state.selected(), Some("a"), "the chat keeps the keyboard");
    assert_eq!(files(&rt, true), own);

    go(&mut rt, "b");
    assert_eq!(files(&rt, true), own, "they stay while the chat beside them turns to another");
    assert!(!crate::ui::window::shown_sessions(&rt.state).contains(&"a".to_string()), "and don't count as looking at the chat");
    rt.update(|s, _| crate::show_changes(s));
    settle(&mut rt);
    assert_eq!((files(&rt, false).len(), files(&rt, true)), (1, own.clone()), "the panel shows the other chat's at once");

    let page = rt.state.chats.iter().map(|p| p.id).max().unwrap();
    let folded = |rt: &Runtime<App>| on_page(rt, page).diff.collapsed(0);
    let row = rt.elements().into_iter().find(|e| !e.exiting && e.path.contains("diff-page-") && e.key.as_deref() == Some("file-row-0")).unwrap().rect;
    press_at(&mut rt, row);
    assert!(folded(&rt) && !rt.state.diff.collapsed(0), "a fold is its own");
    one_more(&mut rt, "a", "third.rs");
    assert_eq!(files(&rt, true).len(), 3, "a new edit arrives there");

    rt.update(|s, _| {
        s.rekeyed.insert("a".into(), "a2".into());
        chat_pane::each(s, |s| crate::over::nav::rekeyed(s, "a", "a2"));
    });
    assert_eq!(rt.state.chats.get(page).unwrap().nav.route(), Some(&Route::changes("a2")), "it follows its chat to a new id");
}

#[test]
fn a_changes_page_comes_from_a_link_and_a_restart_and_outlasts_its_chat() {
    if !isolated("split::a_changes_page_comes_from_a_link_and_a_restart_and_outlasts_its_chat") {
        return;
    }
    let dir = Dir::new("split-changes-saved");
    let mut rt = two(&dir);
    edits(&mut rt, "c", &["one.rs"]);
    link(&mut rt, "changes/c");
    assert_eq!((rt.state.route(), files(&rt, true).len()), (Some(&Route::changes("c")), 1));
    assert_eq!(rt.state.selected(), None, "it has no message box");
    let saved = crate::ui::tabs::saved(&rt.state);

    let mut again = app(["a", "b", "c", "d"].into_iter().map(ready).collect(), &dir);
    crate::ui::tabs::load(&mut again, &saved, &json!(null));
    let mut back = runtime(again, SIZE);
    back.update(|s, _| {
        crate::over::nav::restored(s);
        chat_pane::each(s, crate::over::nav::refresh);
    });
    edits(&mut back, "c", &["one.rs"]);
    back.update(|s, _| s.panes.get_mut("c").unwrap().waiting.push(feed::source::Message::CaughtUp));
    settle(&mut back);
    assert_eq!((back.state.route(), files(&back, true).len()), (Some(&Route::changes("c")), 1));

    if let Some(out) = std::env::var_os("AGENTHAIL_SHOT_DIR") {
        go(&mut rt, "a");
        rt.update(|s, _| crate::show_changes(s));
        settle(&mut rt);
        super::text_scale::render(&mut rt, SIZE, &std::path::PathBuf::from(out).join("changes-beside.png"));
    }

    send(&rt, Bg::Removed(vec![feed::watch::Removal { id: "c".into(), unlisted: true, rekeyed_to: None }]));
    settle(&mut rt);
    assert_eq!(files(&rt, true).len(), 1, "what was read stays, as in the chat's own tab");
}

#[test]
fn opening_changes_beside_leaves_the_keyboard_with_the_chat() {
    if !isolated("split::opening_changes_beside_leaves_the_keyboard_with_the_chat") {
        return;
    }
    let dir = Dir::new("split-changes-keys");
    let mut rt = opened(&dir);
    edits(&mut rt, "a", &["one.rs"]);
    letters(&mut rt, "half");
    for (way, words) in [("first", "half a"), ("open beside it", "half a th"), ("a hidden tab there", "half a thou"), ("a tab of this pane", "half a though")] {
        rt.update(|s, _| {
            let there = s.chats.iter().map(|p| p.id).find(|id| *id != FIRST);
            match (way, there) {
                ("a hidden tab there", Some(id)) => drop(chat_pane::within(s, id, |s| crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::home())))),
                ("a tab of this pane", Some(id)) => {
                    chat_pane::remove(s, id);
                    crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::changes("a")));
                    crate::over::nav::go(s, Route::session("a"));
                }
                _ => {}
            }
            chat_pane::activate(s, FIRST);
            crate::show_changes(s);
        });
        settle(&mut rt);
        let at = rect(&rt, "panel-add-trigger");
        press_at(&mut rt, at);
        let item = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref() == Some("Open Changes beside the chat")).expect("the menu offers it").rect;
        press_at(&mut rt, item);
        let typed = rt.state.chat().composer.text.clone();
        letters(&mut rt, &words[typed.len()..]);
        assert_eq!((rt.state.chat().composer.text.as_str(), rt.state.selected()), (words, Some("a")), "{way}");
        assert!(!files(&rt, true).is_empty() && rt.state.chats.iter().count() == 2, "{way}: and they show");
    }
}

#[test]
fn each_changes_tab_keeps_its_own_place_and_new_edits_wait_while_one_is_read() {
    if !isolated("split::each_changes_tab_keeps_its_own_place_and_new_edits_wait_while_one_is_read") {
        return;
    }
    let dir = Dir::new("split-changes-place");
    let mut rt = opened(&dir);
    let many: Vec<String> = (0..40).map(|n| format!("f{n}.rs")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    edits(&mut rt, "c", &many);
    edits(&mut rt, "d", &many);
    link(&mut rt, "changes/c");
    let row = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("file-row-0")).unwrap().rect;
    press_at(&mut rt, row);
    turn(&mut rt, 640.0);
    rt.update(|s, _| crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::changes("d"))));
    settle(&mut rt);
    let top = |rt: &Runtime<App>| rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("file-row-"))).map(|e| (e.label.unwrap(), e.rect[1].round())).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    assert!(top(&rt).1 < 200.0 && top(&rt).0.contains("f39"), "the other starts at its top, unfolded: {:?}", top(&rt));
    assert!(!on_page(&rt, FIRST).diff.collapsed(0));
    turn(&mut rt, 190.0);
    let d = top(&rt);
    let tab = |rt: &mut Runtime<App>, chat: &str| {
        let i = rt.state.chat().nav.tabs().iter().position(|t| t.route() == Some(&Route::changes(chat))).unwrap();
        rt.update(|s, _| crate::over::nav::send(s, agenthail_ui::nav::Event::ActivateTab(i)));
        settle(rt);
    };
    tab(&mut rt, "c");
    let c = top(&rt);
    assert!(on_page(&rt, FIRST).diff.collapsed(0) && c != d, "{c:?} {d:?}");
    tab(&mut rt, "d");
    assert_eq!(top(&rt), d);
    tab(&mut rt, "c");
    assert_eq!(top(&rt), c, "each is where it was left");

    one_more(&mut rt, "c", "new.rs");
    one_more(&mut rt, "c", "newer.rs");
    assert_eq!((top(&rt), on_page(&rt, FIRST).waiting), (c, 2), "what's being read stays put");
    let say = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref() == Some("2 new edits")).expect("it says so").rect;
    press_at(&mut rt, say);
    assert!(top(&rt).0.contains("newer") && on_page(&rt, FIRST).waiting == 0, "{:?}", top(&rt));
    assert!(on_page(&rt, FIRST).diff.collapsed(2), "the fold went with its file");

    // The same chat in the panel shares what was compared.
    rt.update(|s, _| crate::ui::session::show_edits(s, "c"));
    assert_eq!(rt.state.diff.files_ptr(), on_page(&rt, FIRST).diff.files_ptr());

    // The chat moves to a new id, whose conversation isn't read yet.
    rt.update(|s, _| {
        s.rekeyed.insert("c".into(), "c2".into());
        chat_pane::each(s, |s| crate::over::nav::rekeyed(s, "c", "c2"));
        s.panes.remove("c");
    });
    settle(&mut rt);
    assert!(top(&rt).0.contains("newer"), "what was there stays until it is");
    let tabs = rt.state.chat().nav.tabs().len();
    link(&mut rt, "changes/d");
    link(&mut rt, "changes/c");
    assert_eq!((rt.state.route(), rt.state.chat().nav.tabs().len()), (Some(&Route::changes("c2")), tabs), "an old link goes to the tab that's open");
    // It's read from its end again: the last edit first, with one made meanwhile, and the start later.
    let read = |rt: &mut Runtime<App>, made: Vec<&str>, next: i64| {
        let items = made.iter().map(|f| serde_json::from_value(json!({"id": format!("c-{f}"), "kind": "toolCall", "title": "Edit", "text": json!({"file_path": format!("/w/{f}"), "old_string": "one\n", "new_string": "one\ntwo\n"}).to_string()})).unwrap()).collect();
        rt.update(move |s, _| {
            crate::load_pane(s, "c2");
            let pane = s.panes.get_mut("c2").unwrap();
            pane.transcript.prepend(items);
            (pane.caught_up, pane.earlier.next) = (true, Some(next));
        });
        settle(rt);
    };
    read(&mut rt, vec!["f39.rs", "latest.rs"], 5);
    let page = on_page(&rt, FIRST);
    assert_eq!(page.diff.files().len(), 43, "what was shown stands until it's read that far back");
    assert!(page.diff.collapsed(1) && page.diff.files()[1].path().contains("f39"), "folds and all");
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Look further back")));
    read(&mut rt, many[..39].to_vec(), 0);
    let page = on_page(&rt, FIRST);
    assert!(page.diff.files().len() == 41 && page.diff.collapsed(1), "then only what it holds now: {}", page.diff.files().len());
    assert!(!rt.elements().iter().any(|e| !e.exiting && e.text.as_deref() == Some("Look further back")));
}

#[test]
fn edits_taken_back_while_a_page_is_read_leave_the_rest_as_they_are() {
    if !isolated("split::edits_taken_back_while_a_page_is_read_leave_the_rest_as_they_are") {
        return;
    }
    let dir = Dir::new("split-changes-back");
    let mut rt = opened(&dir);
    let many: Vec<String> = (0..40).map(|n| format!("f{n}.rs")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    edits(&mut rt, "c", &many);
    link(&mut rt, "changes/c");
    turn(&mut rt, 640.0);
    let take = |rt: &mut Runtime<App>, file: &str| {
        let id = format!("c-{file}");
        rt.update(move |s, _| {
            let pane = s.panes.get_mut("c").unwrap();
            let seq = pane.transcript.seq + 1;
            pane.waiting.push(feed::source::Message::Batch(feed::source::Batch { seq, events: vec![feed::wire::Event::Remove(id)] }));
        });
        settle(rt);
    };
    let now = |rt: &Runtime<App>| (on_page(rt, FIRST).diff.files().len(), on_page(rt, FIRST).waiting);
    one_more(&mut rt, "c", "new.rs");
    assert_eq!(now(&rt), (40, 1));
    take(&mut rt, "f0.rs");
    assert_eq!(now(&rt), (39, 1), "the new one still waits");

    // A second page on the same chat is given the same files, waiting or not.
    rt.update(|s, _| splits::split(s, DockEdge::Right));
    settle(&mut rt);
    let other = rt.state.chats.active();
    let at = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(&format!("diff-page-{other}-")) && e.key.as_deref() == Some("scroll")).map(|e| e.rect).next().unwrap();
    rt.wheel(at[0] + 40.0, at[1] + 200.0, -640.0);
    settle(&mut rt);
    one_more(&mut rt, "c", "newer.rs");
    assert_eq!((now(&rt).1, on_page(&rt, other).waiting), (2, 1));
    take(&mut rt, "newer.rs");
    take(&mut rt, "new.rs");
    assert_eq!(now(&rt), (39, 0), "nothing waits any more");

    // Another pane fills the window: this one rests, even as everything is read again.
    rt.update(|s, _| {
        chat_pane::activate(s, other);
        splits::zoom(s);
        crate::over::nav::go(s, Route::home());
    });
    settle(&mut rt);
    one_more(&mut rt, "c", "last.rs");
    rt.update(|s, _| chat_pane::each(s, crate::over::nav::refresh));
    settle(&mut rt);
    assert_eq!(now(&rt), (39, 0));
    rt.update(|s, _| splits::zoom(s));
    settle(&mut rt);
    assert_eq!(now(&rt).0 + now(&rt).1, 40, "and catches up when it's back");

    // A tab that's closed keeps nothing.
    let held = std::rc::Rc::downgrade(&on_page(&rt, FIRST).diff.shared_files());
    rt.update(|s, _| {
        s.panes.remove("c");
        chat_pane::within(s, FIRST, |s| crate::over::nav::send(s, agenthail_ui::nav::Event::CloseTab(s.chat().nav.active())));
    });
    settle(&mut rt);
    rt.update(|s, _| drop(s.panes.remove("c")));
    assert_eq!(held.strong_count(), 0);
}

#[test]
fn a_tab_not_turned_to_lately_still_counts_and_history_that_cant_be_read_is_told_of() {
    if !isolated("split::a_tab_not_turned_to_lately_still_counts_and_history_that_cant_be_read_is_told_of") {
        return;
    }
    let dir = Dir::new("split-changes-known");
    let mut rt = opened(&dir);
    edits(&mut rt, "c", &["one.rs", "two.rs"]);
    link(&mut rt, "changes/c");
    let row = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("file-row-1")).unwrap().rect;
    press_at(&mut rt, row);
    rt.update(|s, _| splits::split(s, DockEdge::Right));
    settle(&mut rt);
    let other = rt.state.chats.active();
    rt.update(|s, _| {
        chat_pane::within(s, FIRST, |s| crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::home())));
    });
    settle(&mut rt);
    one_more(&mut rt, "c", "three.rs");
    assert_eq!(on_page(&rt, other).diff.files().len(), 3);
    rt.update(|s, _| {
        splits::close(s, other);
        s.panes.remove("c");
    });
    settle(&mut rt);

    let paths = |rt: &Runtime<App>| on_page(rt, FIRST).diff.files().iter().map(|f| f.path().rsplit('/').next().unwrap().to_string()).collect::<Vec<_>>();
    let says = |rt: &Runtime<App>, words: &str| rt.elements().iter().any(|e| !e.exiting && e.text.as_deref() == Some(words));
    link(&mut rt, "changes/c");
    assert_eq!(paths(&rt), ["two.rs", "one.rs"], "before anything is read again");
    let reading = |rt: &mut Runtime<App>, f: &dyn Fn(&mut crate::transcript::Pane)| {
        rt.update(|s, _| f(s.panes.get_mut("c").unwrap()));
        settle(rt);
    };
    let tail: feed::Item = serde_json::from_value(json!({"id": "c-three.rs", "kind": "toolCall", "title": "Edit", "text": json!({"file_path": "/w/three.rs", "old_string": "", "new_string": "new\n"}).to_string()})).unwrap();
    reading(&mut rt, &|p| {
        p.transcript.prepend(vec![tail.clone()]);
        p.caught_up = true;
        p.earlier.note = Some("Still catching up".into());
    });
    assert_eq!(paths(&rt), ["three.rs", "two.rs", "one.rs"], "and with only its end");
    assert!(on_page(&rt, FIRST).diff.collapsed(2));
    assert!(says(&rt, "Still catching up") && says(&rt, "Try again"), "a first look that failed can be tried again");
    let shared = on_page(&rt, FIRST).diff.files_ptr();
    let word: feed::Item = serde_json::from_value(json!({"id": "said", "kind": "message", "role": "assistant", "text": "Done"})).unwrap();
    reading(&mut rt, &|p| p.waiting.push(feed::source::Message::Batch(feed::source::Batch { seq: 50, events: vec![feed::wire::Event::Upsert(word.clone())] })));
    assert_eq!(on_page(&rt, FIRST).diff.files_ptr(), shared, "words that edit nothing copy nothing");
    let gone = feed::history::Miss::Gone.note();
    reading(&mut rt, &|p| (p.earlier.next, p.earlier.note) = (Some(0), Some(feed::history::Miss::Gone.note())));
    assert_eq!(paths(&rt).len(), 3, "a start that isn't kept says nothing about them");
    assert!(says(&rt, &gone) && !says(&rt, "Try again"));
    reading(&mut rt, &|p| p.earlier.note = None);
    assert_eq!(paths(&rt), ["three.rs"], "one that has been read does");
}

#[test]
fn an_edit_taken_back_stays_gone_whichever_tab_remembers_it() {
    if !isolated("split::an_edit_taken_back_stays_gone_whichever_tab_remembers_it") {
        return;
    }
    // Whether the chat moves to a new id, and whether the tab that saw it taken back is still open.
    for (moves, open) in [(false, true), (true, true), (false, false), (true, false)] {
        let dir = Dir::new("split-changes-withdrawn");
        let mut rt = opened(&dir);
        edits(&mut rt, "c", &["old.rs", "withdrawn.rs", "last.rs"]);
        link(&mut rt, "changes/c");
        rt.update(|s, _| splits::split(s, DockEdge::Right));
        settle(&mut rt);
        let other = rt.state.chats.active();
        rt.update(|s, _| {
            chat_pane::within(s, FIRST, |s| crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::home())));
            let pane = s.panes.get_mut("c").unwrap();
            let seq = pane.transcript.seq + 1;
            pane.waiting.push(feed::source::Message::Batch(feed::source::Batch { seq, events: vec![feed::wire::Event::Remove("c-withdrawn.rs".into())] }));
        });
        settle(&mut rt);
        assert_eq!(on_page(&rt, other).diff.files().len(), 2);
        // Another is taken back and made again, so it's there.
        let old = rt.state.panes["c"].transcript.item("c-old.rs").unwrap().clone();
        for event in [feed::wire::Event::Remove("c-old.rs".into()), feed::wire::Event::Upsert(old)] {
            rt.update(|s, _| {
                let pane = s.panes.get_mut("c").unwrap();
                let seq = pane.transcript.seq + 1;
                pane.waiting.push(feed::source::Message::Batch(feed::source::Batch { seq, events: vec![event] }));
            });
            settle(&mut rt);
        }
        assert_eq!(on_page(&rt, other).diff.files().len(), 2);
        rt.update(|s, _| {
            if !open {
                splits::close(s, other);
            }
            if moves {
                s.rekeyed.insert("c".into(), "c2".into());
                chat_pane::each(s, |s| crate::over::nav::rekeyed(s, "c", "c2"));
            }
            s.panes.remove("c");
        });
        settle(&mut rt);
        let id = if moves { "c2" } else { "c" };
        rt.update(|s, _| {
            chat_pane::activate(s, FIRST);
            let tab = s.chat().nav.tabs().iter().position(|t| t.route() == Some(&Route::changes(id))).unwrap();
            crate::over::nav::send(s, agenthail_ui::nav::Event::ActivateTab(tab));
        });
        settle(&mut rt);
        let tail: feed::Item = serde_json::from_value(json!({"id": "c-last.rs", "kind": "toolCall", "title": "Edit", "text": json!({"file_path": "/w/last.rs", "old_string": "one\n", "new_string": "one\ntwo\n"}).to_string()})).unwrap();
        rt.update(move |s, _| {
            let pane = s.panes.get_mut(id).unwrap();
            pane.transcript.prepend(vec![tail]);
            (pane.caught_up, pane.earlier.next) = (true, Some(4));
        });
        settle(&mut rt);
        let paths: Vec<_> = on_page(&rt, FIRST).diff.files().iter().map(|f| f.path().rsplit('/').next().unwrap().to_string()).collect();
        assert_eq!(paths, ["last.rs", "old.rs"], "moves {moves}, open {open}");
    }
}

#[test]
fn an_edit_taken_back_is_noted_as_it_happens_and_no_longer_than_needed() {
    if !isolated("split::an_edit_taken_back_is_noted_as_it_happens_and_no_longer_than_needed") {
        return;
    }
    let edit = |id: &str, file: &str| -> feed::Item { serde_json::from_value(json!({"id": id, "kind": "toolCall", "title": "Edit", "text": json!({"file_path": format!("/w/{file}"), "old_string": "one\n", "new_string": "one\ntwo\n"}).to_string()})).unwrap() };
    let news = |rt: &mut Runtime<App>, batches: Vec<Vec<feed::wire::Event>>| {
        rt.update(|s, _| {
            let pane = s.panes.get_mut("c").unwrap();
            for (n, events) in batches.into_iter().enumerate() {
                let seq = pane.transcript.seq + 1 + n as u64;
                pane.waiting.push(feed::source::Message::Batch(feed::source::Batch { seq, events }));
            }
        });
        settle(rt);
    };
    let paths = |rt: &Runtime<App>| on_page(rt, FIRST).diff.files().iter().map(|f| f.path().rsplit('/').next().unwrap().to_string()).collect::<Vec<_>>();
    // With nobody looking at its edits, or with the same edit made again under another id at once.
    for unseen in [true, false] {
        let dir = Dir::new("split-changes-heard");
        let mut rt = opened(&dir);
        edits(&mut rt, "c", &["old.rs", "withdrawn.rs", "last.rs"]);
        link(&mut rt, "changes/c");
        let remove = feed::wire::Event::Remove("c-withdrawn.rs".into());
        if unseen {
            rt.update(|s, _| crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::session("c"))));
            settle(&mut rt);
            news(&mut rt, vec![vec![remove]]);
        } else {
            news(&mut rt, vec![vec![remove], vec![feed::wire::Event::Upsert(edit("again", "withdrawn.rs"))]]);
            assert_eq!(paths(&rt).len(), 3);
        }
        rt.update(|s, _| {
            s.rekeyed.insert("c".into(), "c2".into());
            chat_pane::each(s, |s| crate::over::nav::rekeyed(s, "c", "c2"));
            s.panes.remove("c");
        });
        settle(&mut rt);
        link(&mut rt, "changes/c2");
        let tail = if unseen { edit("c-last.rs", "last.rs") } else { edit("again", "withdrawn.rs") };
        rt.update(move |s, _| {
            let pane = s.panes.get_mut("c2").unwrap();
            pane.transcript.prepend(vec![tail]);
            (pane.caught_up, pane.earlier.next) = (true, Some(4));
        });
        settle(&mut rt);
        let want: &[&str] = if unseen { &["last.rs", "old.rs"] } else { &["withdrawn.rs", "last.rs", "old.rs"] };
        assert_eq!(paths(&rt), want, "unseen {unseen}");
    }

    // A chat branched from it has calls by the same ids, and says nothing of what was taken back here.
    let dir = Dir::new("split-changes-branch");
    let mut rt = opened(&dir);
    edits(&mut rt, "c", &["old.rs", "withdrawn.rs"]);
    link(&mut rt, "changes/c");
    rt.update(|s, _| crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::home())));
    settle(&mut rt);
    news(&mut rt, vec![vec![feed::wire::Event::Remove("c-withdrawn.rs".into())]]);
    rt.update(|s, _| {
        crate::load_pane(s, "d");
        let batch = feed::source::Batch { seq: 1, events: vec![feed::wire::Event::Upsert(edit("c-withdrawn.rs", "withdrawn.rs"))] };
        s.panes.get_mut("d").unwrap().waiting.push(feed::source::Message::Batch(batch));
    });
    settle(&mut rt);
    rt.update(|s, _| drop(s.panes.remove("c")));
    link(&mut rt, "changes/c");
    assert_eq!(paths(&rt), ["old.rs"]);

    let dir = Dir::new("split-changes-bound");
    let mut rt = opened(&dir);
    edits(&mut rt, "c", &["kept.rs"]);
    link(&mut rt, "changes/c");
    for n in 0..60 {
        let id = format!("passing-{n}");
        news(&mut rt, vec![vec![feed::wire::Event::Upsert(edit(&id, &format!("{id}.rs")))]]);
        news(&mut rt, vec![vec![feed::wire::Event::Remove(id)]]);
        assert!(rt.state.laid.withdrawn_for_test() <= 1, "only what something could bring back: {}", rt.state.laid.withdrawn_for_test());
    }
    assert_eq!(paths(&rt), ["kept.rs"]);
}

/// `chat`'s agent shows version `version` of a view called "sales".
fn shows_a_view(rt: &mut Runtime<App>, chat: &'static str, version: u64) {
    let items: Vec<feed::Item> = serde_json::from_value(json!([
        {"id": format!("v{version}"), "kind": "toolCall", "title": "mcp__agenthail__agenthail_view", "callId": format!("k{version}"), "text": "{\"name\":\"sales\"}"},
        {"id": format!("r{version}"), "kind": "toolResult", "callId": format!("k{version}"), "text": "{}", "view": {"name": "sales", "title": "Sales by month", "height": 240, "version": version}},
    ]))
    .unwrap();
    rt.update(|s, _| {
        crate::load_pane(s, chat);
        let pane = s.panes.get_mut(chat).unwrap();
        let seq = pane.transcript.seq + 1;
        pane.waiting.push(feed::source::Message::Batch(feed::source::Batch { seq, events: items.into_iter().map(feed::wire::Event::Upsert).collect() }));
    });
    settle(rt);
}

#[test]
fn a_web_view_opens_beside_its_chat_each_page_its_own() {
    if !isolated("split::a_web_view_opens_beside_its_chat_each_page_its_own") {
        return;
    }
    use crate::views::{Key as View, Place};
    let dir = Dir::new("split-view");
    let mut rt = opened(&dir);
    shows_a_view(&mut rt, "a", 1);
    letters(&mut rt, "half");
    rt.update(|s, _| crate::ui::panel::open_view(s, "sales"));
    settle(&mut rt);
    let at = rect(&rt, "panel-add-trigger");
    press_at(&mut rt, at);
    let item = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref() == Some("Open Sales by month beside the chat")).expect("the menu offers it").rect;
    press_at(&mut rt, item);
    let page = Route::chat_view("a", "sales");
    let on = |rt: &Runtime<App>| rt.state.chats.iter().filter(|p| p.nav.route() == Some(&page)).map(|p| Place::Page(p.id, p.nav.ids()[p.nav.active()])).collect::<Vec<_>>();
    let live = |rt: &Runtime<App>, place: &Place| crate::views::wanted(&rt.state).into_iter().find(|(k, _)| *k == View::new("a", "sales", place.clone())).map(|(_, version)| version);
    let one = on(&rt)[0].clone();
    assert_eq!((rt.state.selected(), live(&rt, &one)), (Some("a"), Some(1)));
    letters(&mut rt, " a thought");
    assert_eq!(rt.state.chat().composer.text, "half a thought", "the chat keeps the keyboard");
    assert!(!crate::over::panel::is_open(&rt.state));

    // The chat beside it turns to another, and a new version comes.
    go(&mut rt, "b");
    shows_a_view(&mut rt, "a", 2);
    assert_eq!(live(&rt, &one), Some(2), "it goes on");
    assert!(!crate::ui::window::shown_sessions(&rt.state).contains(&"a".to_string()), "{:?} {:?} without the chat counting as looked at", crate::ui::window::shown_sessions(&rt.state), shown(&rt));
    assert!(rt.elements().iter().any(|e| !e.exiting && e.text.as_deref() == Some("\u{2068}Sales by month\u{2069}")), "its tab says what it is");

    // The same view again, in the panel and in another tab, is a page of its own each time.
    rt.update(|s, _| {
        crate::over::nav::go(s, Route::session("a"));
        crate::ui::panel::open_view(s, "sales");
    });
    settle(&mut rt);
    assert_eq!((live(&rt, &Place::Tab), live(&rt, &one)), (Some(2), Some(2)));
    let Place::Page(pane, tab) = one else { unreachable!() };
    rt.update(|s, _| chat_pane::within(s, pane, |s| splits::split(s, DockEdge::Bottom)).unwrap());
    settle(&mut rt);
    assert_eq!(on(&rt).len(), 2);
    let frames: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.key).filter(|k| k.starts_with("view-") && k.contains("sales")).collect();
    let mut once = frames.clone();
    once.sort();
    once.dedup();
    assert_eq!(once.len(), frames.len(), "{frames:?}");
    assert!(on(&rt).iter().all(|place| live(&rt, place) == Some(2)));

    // One that a zoomed pane covers rests; one whose tab is closed stops.
    rt.update(|s, _| {
        chat_pane::activate(s, FIRST);
        splits::zoom(s);
    });
    settle(&mut rt);
    assert_eq!(live(&rt, &one), None);
    rt.update(|s, _| splits::zoom(s));
    settle(&mut rt);
    assert_eq!(live(&rt, &one), Some(2));
    let kept = |rt: &Runtime<App>| rt.state.views.has(&View::new("a", "sales", one.clone()));
    assert!(kept(&rt));
    rt.update(|s, _| {
        chat_pane::within(s, pane, |s| {
            crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::home()));
            let at = s.chat().nav.index_of(tab).unwrap();
            crate::over::nav::close_tab(s, at);
        });
    });
    settle(&mut rt);
    assert!(!kept(&rt), "a closed one goes with its tab");

    // From a link, after a restart, and with its chat to a new id.
    link(&mut rt, "view/a/sales");
    assert_eq!(rt.state.route(), Some(&page));
    let saved = crate::ui::tabs::saved(&rt.state);
    let mut again = app(["a", "b", "c", "d"].into_iter().map(ready).collect(), &dir);
    crate::ui::tabs::load(&mut again, &saved, &json!(null));
    assert_eq!(again.route(), Some(&page));
    rt.update(|s, _| {
        s.rekeyed.insert("a".into(), "a2".into());
        chat_pane::each(s, |s| crate::over::nav::rekeyed(s, "a", "a2"));
    });
    assert_eq!(rt.state.route(), Some(&Route::chat_view("a2", "sales")));
}

#[test]
fn a_views_page_is_told_by_its_title_from_the_start_and_costs_a_long_chat_nothing() {
    if !isolated("split::a_views_page_is_told_by_its_title_from_the_start_and_costs_a_long_chat_nothing") {
        return;
    }
    use crate::views::{Key as View, Place};
    let dir = Dir::new("split-view-title");
    let mut rt = opened(&dir);
    let title = "Sales · Europe / r\u{e9}sum\u{e9}";
    let items: Vec<feed::Item> = serde_json::from_value(json!([
        {"id": "v1", "kind": "toolCall", "title": "mcp__agenthail__agenthail_view", "callId": "k1", "text": "{\"name\":\"sales\"}"},
        {"id": "r1", "kind": "toolResult", "callId": "k1", "text": "{}", "view": {"name": "sales", "title": title, "height": 240, "version": 1}},
    ]))
    .unwrap();
    rt.update(|s, _| {
        let pane = s.panes.get_mut("a").unwrap();
        pane.waiting.push(feed::source::Message::Batch(feed::source::Batch { seq: pane.transcript.seq + 1, events: items.into_iter().map(feed::wire::Event::Upsert).collect() }));
        crate::ui::panel::open_view(s, "sales");
    });
    settle(&mut rt);
    let at = crate::ui::panel::page(&rt.state).unwrap();
    assert_eq!(crate::ui::panel::beside_words(&rt.state, &at), format!("Open {title} beside the chat"));
    rt.update(|s, _| crate::show_changes(s));
    edits(&mut rt, "b", &["one.rs"]);
    assert_eq!(crate::ui::panel::beside_words(&rt.state, &Route::changes("a")), "Open Changes beside the chat");

    link(&mut rt, "view/a/sales");
    let seen = |rt: &Runtime<App>| rt.state.panes["a"].views.get().cloned();
    let was = seen(&rt);
    assert!(was.is_some());
    for _ in 0..5 {
        rt.update(|_, _| ());
        rt.frame(DT);
    }
    assert!(std::rc::Rc::ptr_eq(&seen(&rt).unwrap(), &was.unwrap()), "nothing is looked for again while nothing arrives");

    // A view asked for past the most there may be goes with its tab.
    let here = rt.state.chat().id;
    let place = Place::Page(here, rt.state.chat().nav.ids()[rt.state.chat().nav.active()]);
    rt.update(|s, _| {
        s.views.ask(&View::new("a", "sales", place.clone()));
        crate::over::nav::close_tab(s, s.chat().nav.active());
    });
    settle(&mut rt);
    assert!(crate::views::wanted(&rt.state).iter().all(|(k, _)| k.place != place));
    let rev = rt.state.views.rev;
    for _ in 0..5 {
        rt.frame(DT);
    }
    assert_eq!(rt.state.views.rev, rev, "and leaves the app at rest");

    // What a tab said last time stands until its chat is read.
    link(&mut rt, "view/a/sales");
    rt.update(|s, _| crate::over::nav::send(s, agenthail_ui::nav::Event::NewTab(Route::changes("gone"))));
    settle(&mut rt);
    let mut saved = crate::ui::tabs::saved(&rt.state);
    for tab in saved["tabs"].as_array_mut().unwrap() {
        if tab["url"].as_str().unwrap().contains("changes") {
            tab["title"] = "Changes \u{b7} Its name".into();
        }
    }
    let mut again = app(["a", "b"].into_iter().map(ready).collect(), &dir);
    crate::ui::tabs::load(&mut again, &saved, &json!(null));
    assert_eq!(crate::ui::tabs::route_title(&again, &Route::chat_view("a", "sales")), title);
    assert_eq!(crate::ui::tabs::route_title(&again, &Route::changes("gone")), "Changes \u{b7} Its name");
    for (from, to) in [("a", "a2"), ("gone", "gone2")] {
        crate::over::nav::rekeyed(&mut again, from, to);
    }
    let titles = |s: &App| [Route::chat_view("a2", "sales"), Route::changes("gone2")].map(|at| crate::ui::tabs::route_title(s, &at));
    assert_eq!(titles(&again), [title, "Changes \u{b7} Its name"], "and follows the chat to a new id");
    let saved = crate::ui::tabs::saved(&again);
    let mut later = app(Vec::new(), &dir);
    crate::ui::tabs::load(&mut later, &saved, &json!(null));
    assert_eq!(titles(&later), titles(&again));
}

#[test]
fn a_view_that_failed_is_tried_again_when_a_newer_one_comes_and_words_cost_it_nothing() {
    if !isolated("split::a_view_that_failed_is_tried_again_when_a_newer_one_comes_and_words_cost_it_nothing") {
        return;
    }
    use crate::views::{Key as View, Place, State};
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let client = feed::catalog::Client::new(&format!("http://{}", listener.local_addr().unwrap()), "t");
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = asked.clone();
    let held = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hold = held.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut line = String::new();
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let _ = reader.read_line(&mut line);
            if line.contains("/views/") || line.contains("view") {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            while reader.read_line(&mut line).unwrap_or(0) > 2 {}
            while hold.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let _ = write!(stream, "HTTP/1.1 404 Not Found\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}");
        }
    });
    let asked = move || asked.load(std::sync::atomic::Ordering::SeqCst);
    let dir = Dir::new("split-view-failed");
    let mut rt = opened(&dir);
    link(&mut rt, "view/a/sales");
    rt.update(|s, _| s.hosts.connected(client));
    let key = View::new("a", "sales", Place::here(&rt.state));
    let failed = |rt: &mut Runtime<App>, times: usize| {
        let start = std::time::Instant::now();
        while asked() < times || !matches!(rt.state.views.state(&key), State::Failed(_)) {
            assert!(start.elapsed() < WAIT, "asked {} of {times}", asked());
            std::thread::sleep(std::time::Duration::from_millis(5));
            rt.frame(DT);
        }
        for _ in 0..30 {
            rt.frame(DT);
        }
        assert_eq!(asked(), times, "the same one isn't asked for again by itself");
    };
    failed(&mut rt, 1);
    shows_a_view(&mut rt, "a", 1);
    failed(&mut rt, 2);
    shows_a_view(&mut rt, "a", 2);
    failed(&mut rt, 3);
    // One that fails after a newer has come isn't told of: the newer is asked for in the same go.
    let hold = |on| held.store(on, std::sync::atomic::Ordering::SeqCst);
    hold(true);
    shows_a_view(&mut rt, "a", 3);
    while asked() < 4 {
        rt.frame(DT);
    }
    shows_a_view(&mut rt, "a", 4);
    hold(false);
    let start = std::time::Instant::now();
    while asked() < 5 {
        assert!(start.elapsed() < WAIT);
        assert!(!matches!(rt.state.views.state(&key), State::Failed(_)) || asked() >= 5, "the old one's error shows");
        std::thread::sleep(std::time::Duration::from_millis(1));
        rt.frame(DT);
    }
    failed(&mut rt, 5);

    let seen = |rt: &Runtime<App>| rt.state.panes["a"].views.get().cloned();
    let (was, had) = (seen(&rt), rt.state.panes["a"].blocks.len());
    let words: feed::Item = serde_json::from_value(json!({"id": "said", "kind": "message", "role": "assistant", "text": "Here it is"})).unwrap();
    rt.update(|s, _| {
        let pane = s.panes.get_mut("a").unwrap();
        pane.waiting.push(feed::source::Message::Batch(feed::source::Batch { seq: pane.transcript.seq + 1, events: vec![feed::wire::Event::Upsert(words)] }));
    });
    settle(&mut rt);
    assert!(was.is_some() && rt.state.panes["a"].blocks.len() > had);
    assert!(std::rc::Rc::ptr_eq(&seen(&rt).unwrap(), &was.unwrap()), "words bring no views");
}
