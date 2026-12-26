use super::panel_decisions::{crew_in, open_panel};
use super::rows_memo_lines::settle;
use super::*;

use crate::ui::panel::INSET;

fn rect(rt: &Runtime<App>, key: &str) -> [f32; 4] {
    rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key} is on screen")).rect
}

fn texts_in(rt: &Runtime<App>, inside: &str) -> Vec<[f32; 4]> {
    rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(inside) && e.text.as_deref().is_some_and(|t| !t.trim().is_empty()) && e.rect[2] > 0.0).map(|e| e.rect).collect()
}

fn leftmost(rects: &[[f32; 4]]) -> f32 {
    rects.iter().map(|r| r[0]).fold(f32::INFINITY, f32::min)
}

fn centre_y(r: [f32; 4]) -> f32 {
    r[1] + r[3] / 2.0
}

fn pick(rt: &mut Runtime<App>, tab: &str) {
    let tab = tab.to_string();
    rt.update(move |s, _| crate::ui::panel::select(s, &tab));
    settle(rt);
}

pub(super) fn with_an_edit(rt: &mut Runtime<App>, id: &str) {
    let id = id.to_string();
    rt.update(move |s, _| {
        crate::load_pane(s, &id);
        let items: Vec<feed::Item> = serde_json::from_value(json!([
            {"id": "e1", "kind": "toolCall", "title": "Edit", "callId": "e1", "text": "{\"file_path\":\"src/parser.rs\",\"old_string\":\"let a = 1;\\nlet b = 2;\",\"new_string\":\"let a = 1;\\nlet b = 3;\\nlet c = 4;\"}"},
        ]))
        .unwrap();
        if let Some(pane) = s.panes.get_mut(&id) {
            pane.transcript.prepend(items);
            let mut counter = 0;
            pane.rebuild(&mut counter);
        }
        crate::refresh_diff(s);
    });
    settle(rt);
}

fn assert_one_card(rt: &Runtime<App>, width: f32) {
    let (card, chat, pane) = (rect(rt, "main-pane"), rect(rt, "main-detail"), rect(rt, "inspector-pane"));
    assert!(pane[2] > 200.0, "at {width} the panel is open: {pane:?}");
    assert_eq!((pane[1], pane[1] + pane[3]), (chat[1], chat[1] + chat[3]), "at {width} the panel and the chat share their top and bottom");
    assert!((chat[0] + chat[2] - pane[0]).abs() < 0.5, "at {width} nothing lies between the chat and the panel: chat {chat:?}, panel {pane:?}");
    assert!(pane[0] + pane[2] <= card[0] + card[2] + 0.5 && card[0] + card[2] - (pane[0] + pane[2]) <= 1.5, "at {width} the panel ends at the card's edge: card {card:?}, panel {pane:?}");
    let head = rect(rt, "inspector-head");
    assert!((head[0] - pane[0]).abs() < 0.5, "at {width} the panel's tabs start at its divider: head {head:?}, panel {pane:?}");
    let toolbar = rect(rt, "toolbar");
    let word = texts_in(rt, "/panel-tab-overview/");
    assert!(!word.is_empty(), "at {width} Overview's tab is a word");
    let needs: Vec<[f32; 4]> = rt.elements().into_iter().filter(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains("need you"))).map(|e| e.rect).collect();
    assert!((centre_y(word[0]) - centre_y(toolbar)).abs() < 0.5, "at {width} the panel's tab words sit on the toolbar's centre line: {:?} vs {toolbar:?}", word[0]);
    assert!((centre_y(word[0]) - centre_y(needs[0])).abs() < 0.5, "at {width} the panel's tab words line up with the toolbar's words: {:?} vs {:?}", word[0], needs[0]);
}

#[test]
fn the_panel_and_the_chat_are_one_card_with_one_inset_for_every_tab() {
    if !isolated("panel_card::the_panel_and_the_chat_are_one_card_with_one_inset_for_every_tab") {
        return;
    }
    let dir = Dir::new("panel-card");
    for width in [1100.0, 1440.0, 1900.0] {
        let (mut rt, _) = crew_in(&dir, (width, 900.0));
        open_panel(&mut rt, "w1");
        with_an_edit(&mut rt, "w1");
        assert_one_card(&rt, width);
        let pane = rect(&rt, "inspector-pane")[0];
        let word = leftmost(&texts_in(&rt, "/panel-tab-overview/"));
        assert!((word - pane - INSET).abs() < 0.5, "at {width} the first tab's word is {INSET} in from the divider: {}", word - pane);
        pick(&mut rt, crate::ui::panel::OVERVIEW);
        let overview = leftmost(&texts_in(&rt, "panel-body-overview/"));
        pick(&mut rt, crate::ui::panel_decisions::DECISIONS);
        let decisions = rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k == "own-asks" || k.starts_with("ask-card-")) && e.path.contains("panel-body-")).map(|e| e.rect[0]).fold(f32::INFINITY, f32::min);
        pick(&mut rt, crate::ui::panel::CHANGES);
        let changes = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("/file-row-0/") && e.rect[2] > 0.0).map(|e| e.rect[0]).fold(f32::INFINITY, f32::min);
        let file = texts_in(&rt, "/file-row-0/");
        assert!(!file.is_empty(), "at {width} Changes lists the edited file in a row");
        for (tab, x) in [("Overview", overview), ("Decisions", decisions), ("Changes", changes)] {
            assert!((x - word).abs() < 0.5, "at {width} {tab}'s body starts under the first tab's word: {x} vs {word}");
        }
        assert_one_card(&rt, width);
    }
}

#[test]
fn the_panel_resizes_and_closes_inside_the_card() {
    if !isolated("panel_card::the_panel_resizes_and_closes_inside_the_card") {
        return;
    }
    let dir = Dir::new("panel-card-resize");
    let (mut rt, _) = crew_in(&dir, (1440.0, 900.0));
    open_panel(&mut rt, "w1");
    let before = rect(&rt, "inspector-pane")[2];
    let grip = rect(&rt, "inspector-grip");
    let (x, y) = (grip[0] + grip[2] / 2.0, grip[1] + grip[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    for step in 1..=6 {
        rt.pointer_move(x - 10.0 * step as f32, y);
        rt.frame(DT);
    }
    assert!((rt.state.ov.inspector.width() - (before + 60.0)).abs() < 1.0, "dragging the divider 60pt left widens the panel by 60pt: {before} -> {}", rt.state.ov.inspector.width());
    assert_one_card(&rt, 1440.0);
    let dragged = rt.state.ov.inspector.width();
    rt.update(|s, _| {
        let ov = &mut s.ov;
        crate::shell::panes::fit_panes(900.0, None, Some((&mut ov.inspector, &mut ov.chosen.inspector)));
    });
    assert_eq!(rt.state.ov.inspector.width(), dragged, "fitting the window leaves a width the person is still dragging alone");
    rt.pointer_move(x + 400.0, y);
    rt.frame(DT);
    assert!(!rt.state.ov.inspector.is_open(), "dragging the divider far past the panel's minimum closes it");
    rt.pointer_move(x - 60.0, y);
    rt.frame(DT);
    assert!(rt.state.ov.inspector.is_open() && (rt.state.ov.inspector.width() - dragged).abs() < 1.0, "dragging back in the same gesture opens it again at the dragged width");
    rt.pointer_up(x - 60.0, y);
    settle(&mut rt);
    assert_one_card(&rt, 1440.0);
    rt.update(|s, _| {
        let ov = &mut s.ov;
        crate::shell::panes::fit_panes(1440.0, None, Some((&mut ov.inspector, &mut ov.chosen.inspector)));
    });
    assert!(rt.accessibility_action("inspector-grip", rune::accesskit::Action::SetValue, Some(rune::accesskit::ActionData::NumericValue(500.0))), "the divider takes a width from a screen reader");
    settle(&mut rt);
    assert_eq!(rt.state.ov.inspector.width(), 500.0, "a screen reader sets the panel's width through the divider");
    assert_one_card(&rt, 1440.0);
    rt.update(|s, _| crate::over::panel::toggle(s));
    settle(&mut rt);
    let (card, chat) = (rect(&rt, "main-pane"), rect(&rt, "main-detail"));
    assert!(card[0] + card[2] - (chat[0] + chat[2]) <= 1.5, "a closed panel gives the chat the whole card: card {card:?}, chat {chat:?}");
    assert!(rect(&rt, "inspector-head")[2] < 0.5 && rect(&rt, "inspector-pane")[2] < 0.5, "a closed panel takes no room in the toolbar or the card");
}

fn views_and_apps(dir: &Dir, size: (f32, f32), app: bool) -> Runtime<App> {
    let mut rt = super::panel_tabs::with_views_at(dir, size, 1.0);
    if app {
        rt.update(|s, _| {
            s.hosts.connected(super::panel_tabs::apps_daemon());
            crate::ui::panel::pin_extension(s, "local/notes/page");
        });
    }
    with_an_edit(&mut rt, "a");
    for _ in 0..200 {
        if !app || rt.find("panel-tab-ext:local/notes/page").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
    }
    rt
}

#[test]
fn views_and_apps_start_at_the_panel_inset_too() {
    if !isolated("panel_card::views_and_apps_start_at_the_panel_inset_too") {
        return;
    }
    let dir = Dir::new("panel-card-views");
    let mut rt = views_and_apps(&dir, (1440.0, 900.0), true);
    let word = leftmost(&texts_in(&rt, "/panel-tab-overview/"));
    for (tab, framed) in [("view:sales", "view-"), ("ext:local/notes/page", "panel-ext-")] {
        pick(&mut rt, tab);
        let x = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("/panel/") && e.key.as_deref().is_some_and(|k| k.starts_with(framed))).map(|e| e.rect[0]).fold(f32::INFINITY, f32::min);
        assert!((x - word).abs() < 0.5, "{tab}'s body starts under the first tab's word: {x} vs {word}");
    }
}

#[test]
fn shot() {
    let Some(out) = std::env::var_os("AGENTHAIL_SHOT_DIR") else { return };
    if !isolated("panel_card::shot") {
        return;
    }
    let out = std::path::PathBuf::from(out);
    let dir = Dir::new("panel-card-shot");
    for dark in [true, false] {
        let theme = if dark { "dark" } else { "light" };
        let (mut rt, _) = crew_in(&dir, (1440.0, 900.0));
        rt.set_system_dark(dark);
        open_panel(&mut rt, "w1");
        pick(&mut rt, crate::ui::panel_decisions::DECISIONS);
        super::text_scale::render(&mut rt, (1440.0, 900.0), &out.join(format!("decisions-{theme}.png")));
        for (tab, name) in [(crate::ui::panel::OVERVIEW, "overview"), (crate::ui::panel::CHANGES, "changes"), ("view:sales", "view"), ("ext:local/notes/page", "app")] {
            let mut rt = views_and_apps(&dir, (1440.0, 900.0), name == "app");
            rt.set_system_dark(dark);
            pick(&mut rt, tab);
            super::text_scale::render(&mut rt, (1440.0, 900.0), &out.join(format!("{name}-{theme}.png")));
        }
    }
}

fn start_drag(rt: &mut Runtime<App>) -> (f32, f32, f32) {
    let width = rt.state.ov.inspector.width();
    let grip = rect(rt, "inspector-grip");
    let (x, y) = (grip[0] + grip[2] / 2.0, grip[1] + grip[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    for step in 1..=4 {
        rt.pointer_move(x - 10.0 * step as f32, y);
        rt.frame(DT);
    }
    assert!(rt.state.ov.chosen.inspector.held(), "a drag on the divider holds the panel's width");
    (width, x, y)
}

#[test]
fn a_drag_that_ends_without_a_release_lets_go_of_the_panel() {
    if !isolated("panel_card::a_drag_that_ends_without_a_release_lets_go_of_the_panel") {
        return;
    }
    let dir = Dir::new("panel-card-lost");
    let (mut rt, _) = crew_in(&dir, (1440.0, 900.0));
    open_panel(&mut rt, "w1");
    let (before, x, y) = start_drag(&mut rt);
    rt.cancel_pointer();
    settle(&mut rt);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert!(!rt.state.ov.chosen.inspector.held(), "a cancelled drag lets go");
    assert_eq!(rt.state.ov.inspector.width(), before, "a cancelled drag puts the panel back as it was");
    start_drag(&mut rt);
    rt.window_focus(false);
    settle(&mut rt);
    rt.window_focus(true);
    settle(&mut rt);
    assert!(!rt.state.ov.chosen.inspector.held(), "switching away mid-drag lets go, so the window fits the panel again");
}

fn panel_texts(rt: &Runtime<App>) -> Vec<String> {
    rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("/panel-ext-body/")).filter_map(|e| e.text).collect()
}

fn slow_note_shows(rt: &Runtime<App>) -> bool {
    panel_texts(rt).iter().any(|t| t.starts_with("Still loading. If it doesn't open, check that ") && t.ends_with("is serving it, then Reload.")) && rt.find("panel-ext-reload").is_some()
}

#[test]
fn a_panel_app_that_stalls_after_it_starts_offers_reload_for_itself_alone() {
    if !isolated("panel_card::a_panel_app_that_stalls_after_it_starts_offers_reload_for_itself_alone") {
        return;
    }
    use crate::web::tests::{current_finishes, current_stalls, current_starts, instant_pages, opened_current};
    let dir = Dir::new("panel-ext-slow");
    let mut rt = super::panel_tabs::with_views_at(&dir, (1440.0, 900.0), 1.0);
    rt.update(|s, _| {
        instant_pages(&mut s.panel_web);
        instant_pages(&mut s.chat_mut().web);
        s.hosts.connected(super::panel_tabs::apps_daemon());
        crate::ui::panel::pin_extension(s, "local/notes/page");
    });
    with_an_edit(&mut rt, "a");
    for _ in 0..200 {
        if rt.find("panel-tab-ext:local/notes/page").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
    }
    pick(&mut rt, "ext:local/notes/page");
    for _ in 0..200 {
        if opened_current(&rt.state.panel_web) {
            break;
        }
        rt.frame(DT);
    }
    assert!(opened_current(&rt.state.panel_web), "the panel's page opens");

    rt.update(|s, _| current_starts(&s.panel_web, None));
    settle(&mut rt);
    assert!(!slow_note_shows(&rt), "a load that has just started shows only the spinner");
    rt.update(|s, _| current_stalls(&mut s.panel_web));
    settle(&mut rt);
    assert!(slow_note_shows(&rt), "a first load that stalls after it started offers Reload: {:?}", panel_texts(&rt));
    assert!(!matches!(rt.state.panel_web.phase(), crate::web::Phase::Failed(_)), "a page that has started isn't failed");

    rt.update(|s, _| current_finishes(&s.panel_web));
    settle(&mut rt);
    assert!(!slow_note_shows(&rt), "the note goes once the page finishes");
    rt.update(|s, _| current_starts(&s.panel_web, Some("https://example.com/docs")));
    settle(&mut rt);
    rt.update(|s, _| current_starts(&s.panel_web, None));
    settle(&mut rt);
    rt.update(|s, _| current_stalls(&mut s.panel_web));
    settle(&mut rt);
    assert!(slow_note_shows(&rt), "coming back from an outside link and stalling offers Reload too: {:?}", panel_texts(&rt));

    let screen = rt.state.chat().web.phase();
    let reload = rect(&rt, "panel-ext-reload");
    rt.pointer_move(reload[0] + reload[2] / 2.0, reload[1] + reload[3] / 2.0);
    rt.pointer_down(reload[0] + reload[2] / 2.0, reload[1] + reload[3] / 2.0);
    rt.pointer_up(reload[0] + reload[2] / 2.0, reload[1] + reload[3] / 2.0);
    rt.frame(DT);
    assert!(!opened_current(&rt.state.panel_web), "Reload opens the panel's page afresh");
    assert_eq!(rt.state.chat().web.phase(), screen, "the full page's own instance is untouched");
}
