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
    let name = |t: &agenthail_ui::nav::State| match t.route() {
        Some(Route::Session { id }) => id.clone(),
        other => format!("{other:?}"),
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
    for route in [Route::Home, Route::project("p1"), crate::over::sessions::route(), Route::Apps, Route::NewSession { project: None }] {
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
