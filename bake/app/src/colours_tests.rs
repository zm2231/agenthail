use super::*;

fn violet() {
    let view: feed::look::View = serde_json::from_value(json!({"colors": {"accent": {"dark": "#a371f7", "light": "#a371f7"}}, "chosen": {"theme.accent": "#a371f7"}})).unwrap();
    crate::look::take_view(crate::look::ticket(), view);
}

fn chat(dir: &Dir, dark: bool) -> Runtime<App> {
    let root = json!({"project": {"id": "p1", "name": "Alpha", "rootPath": "/w/alpha"}, "capabilities": {"send": true, "compact": true}});
    let mut rt = runtime(app(vec![session("a", 0, root)], dir), (1440.0, 900.0));
    rt.set_system_dark(!dark);
    rt.set_system_dark(dark);
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("a")));
    rt.frame(DT);
    rt.settle_all();
    rt
}

fn typed(rt: &mut Runtime<App>, words: &str) {
    let words = words.to_string();
    rt.update(move |s, _| crate::ui::paste::set_composer(s, &words));
    rt.frame(DT);
    rt.settle_all();
    rt.frame(DT);
}

fn fill(rt: &Runtime<App>, key: &str) -> rune::Color {
    rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key} is on screen")).fill
}

#[test]
fn send_takes_the_accent_when_ready_and_follows_a_picked_one_in_both_themes() {
    if !isolated("colours::send_takes_the_accent_when_ready_and_follows_a_picked_one_in_both_themes") {
        return;
    }
    for dark in [true, false] {
        let dir = Dir::new("colours-send");
        let mut rt = chat(&dir, dark);
        assert_ne!(fill(&rt, "send"), agenthail_ui::theme::accent(), "an empty box's send is quiet");
        typed(&mut rt, "hello");
        let system = fill(&rt, "send");
        assert_eq!(system, agenthail_ui::theme::accent(), "ready, send is the accent (dark: {dark})");
        violet();
        rt.frame(DT);
        rt.settle_all();
        let picked = fill(&rt, "send");
        assert!(picked != system && picked == agenthail_ui::theme::accent() && picked.b > picked.g, "send follows the picked accent: {picked:?}");
        crate::look::take_view(crate::look::ticket(), feed::look::View::default());
    }
}

#[test]
fn the_slash_pickers_selection_is_the_sidebars_neutral_one_even_with_a_picked_accent() {
    if !isolated("colours::the_slash_pickers_selection_is_the_sidebars_neutral_one_even_with_a_picked_accent") {
        return;
    }
    let dir = Dir::new("colours-picker");
    let mut rt = chat(&dir, true);
    violet();
    typed(&mut rt, "/");
    let rows: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("completion-"))).collect();
    assert!(rows.len() > 1, "the picker lists commands");
    let picked: Vec<_> = rows.iter().filter(|e| e.fill.a > 0.0).collect();
    assert_eq!(picked.len(), 1, "one row is selected");
    let chat_row = fill(&rt, &crate::shell::rows::chat_key("a"));
    assert_eq!(picked[0].fill, agenthail_ui::theme::selected(), "the picker selects with the neutral fill");
    assert_eq!(picked[0].fill, chat_row, "the same fill as the selected sidebar chat");
    assert_ne!(picked[0].fill, agenthail_ui::theme::accent().alpha(picked[0].fill.a));
}

#[test]
fn project_tiles_are_coloured_and_chat_rows_carry_no_tile() {
    if !isolated("colours::project_tiles_are_coloured_and_chat_rows_carry_no_tile") {
        return;
    }
    let dir = Dir::new("colours-tiles");
    let rt = chat(&dir, true);
    let all = rt.elements();
    let tile = all.iter().find(|e| !e.exiting && e.key.as_deref() == Some("monogram") && e.path.contains("p-p1")).expect("the project row has its tile");
    let (hi, lo) = (tile.fill.r.max(tile.fill.g).max(tile.fill.b), tile.fill.r.min(tile.fill.g).min(tile.fill.b));
    assert!(hi - lo > 0.15, "the tile is in colour: {:?}", tile.fill);
    let row = all.iter().find(|e| !e.exiting && e.key.as_deref() == Some(crate::shell::rows::chat_key("a").as_str())).expect("the chat row shows");
    assert!(!all.iter().any(|e| !e.exiting && e.key.as_deref() == Some("monogram") && e.path.starts_with(&row.path)), "a chat row has no letter tile");
    assert!(all.iter().any(|e| !e.exiting && e.key.as_deref() == Some("kind") && e.path.starts_with(&row.path)), "it keeps the agent glyph");
}
