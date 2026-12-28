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
#[cfg_attr(not(target_os = "macos"), ignore = "presses the Mac's keys")]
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
