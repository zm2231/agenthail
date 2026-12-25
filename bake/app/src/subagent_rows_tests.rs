use agenthail_ui::nav::Route;

use super::*;

fn opened(dir: &Dir) -> Runtime<App> {
    let child = json!({"subagent": {"parentId": "a", "rootId": "a", "depth": 1}});
    let mut rt = runtime(app(vec![session("a", 0, json!({})), session("b", 1, child)], dir), (1440.0, 900.0));
    rt.update(|s, _| {
        crate::over::nav::go(s, Route::session("a"));
        s.ov.inspector.set_open(true);
    });
    calm(&mut rt);
    rt
}

fn calm(rt: &mut Runtime<App>) {
    (0..60).for_each(|_| _ = rt.frame(DT));
}

fn press(rt: &mut Runtime<App>, key: &str) {
    let r = rt.presented(key).unwrap_or_else(|| panic!("{key} is on screen")).0;
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    calm(rt);
}

#[test]
fn a_subagents_row_opens_its_chat_and_spawned_by_goes_back() {
    if !isolated("subagent_rows::a_subagents_row_opens_its_chat_and_spawned_by_goes_back") {
        return;
    }
    let dir = Dir::new("subagent-rows");
    let mut rt = opened(&dir);
    press(&mut rt, "subagent-b");
    assert_eq!(rt.state.route(), Some(&Route::session("b")));
    press(&mut rt, "subagent-parent");
    assert_eq!(rt.state.route(), Some(&Route::session("a")));
}

#[test]
fn a_chats_own_window_opens_a_subagent_in_another() {
    if !isolated("subagent_rows::a_chats_own_window_opens_a_subagent_in_another") {
        return;
    }
    use crate::ui::window;
    let dir = Dir::new("subagent-window");
    let mut rt = opened(&dir);
    rt.update(|s, _| {
        let w = window::open(s, "a");
        window::within(s, w, |s| {
            crate::ui::subagents::open(s, "b");
            assert_eq!(s.route(), Some(&Route::session("a")), "the window keeps to its chat");
        });
        assert!(s.windows.holds("b"));
    });
}
