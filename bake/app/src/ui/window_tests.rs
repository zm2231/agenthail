use std::collections::HashMap;

use feed::derive::live::Overview;
use feed::windows::{Frame, Saved};
use rune::WindowPlacement;

use super::*;
use crate::ui::paste;
use crate::{App, Fixtures};

fn app() -> App {
    let mut s = crate::empty(Overview::default(), false);
    s.fixtures = Some(Fixtures { dir: std::env::temp_dir().display().to_string(), streams: HashMap::new(), speed: 1.0 });
    s
}

fn typed(s: &mut App, text: &str) {
    paste::set_composer(s, text);
}

#[test]
fn each_window_keeps_its_own_session_and_composer() {
    let mut s = app();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    typed(&mut s, "to a");
    let w = open(&mut s, "b");
    assert_eq!((s.windows.current(), s.selected()), (MAIN, Some("a")), "opening a window leaves the main window as it was");
    enter(&mut s, w);
    assert!(s.selected() == Some("b") && s.selected().is_some());
    assert!(!s.ov.inspector.is_open(), "a session window opens with its inspector hidden");
    typed(&mut s, "to b");
    enter(&mut s, MAIN);
    assert_eq!((s.selected(), paste::draft(&s).as_str()), (Some("a"), "to a"));
    assert_eq!(s.drafts.get("b"), "to b", "drafts are shared, saved when a window is left");
    enter(&mut s, w);
    assert_eq!(paste::draft(&s), "to b");
}

#[test]
fn entering_the_current_window_again_changes_nothing_and_any_order_restores() {
    let mut s = app();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    let b = open(&mut s, "b");
    let c = open(&mut s, "c");
    enter(&mut s, b);
    typed(&mut s, "half");
    enter(&mut s, b);
    assert_eq!((s.selected(), paste::draft(&s).as_str()), (Some("b"), "half"));
    enter(&mut s, c);
    enter(&mut s, MAIN);
    enter(&mut s, b);
    assert_eq!((s.selected(), paste::draft(&s).as_str()), (Some("b"), "half"));
    enter(&mut s, MAIN);
    assert_eq!(s.selected(), Some("a"));
    enter(&mut s, 99);
    assert_eq!(s.windows.current(), MAIN, "a window that isn't open is never entered");
}

#[test]
fn the_same_draft_shows_in_every_window_holding_its_session() {
    let mut s = app();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    let w = open(&mut s, "a");
    enter(&mut s, w);
    typed(&mut s, "from the window");
    enter(&mut s, MAIN);
    assert_eq!(paste::draft(&s), "from the window");
    typed(&mut s, "from main");
    enter(&mut s, w);
    assert_eq!(paste::draft(&s), "from main");
}

#[test]
fn a_session_opens_one_window_and_closing_keeps_its_draft() {
    let mut s = app();
    let w = open(&mut s, "b");
    assert_eq!(open(&mut s, "b"), w);
    assert_eq!(s.windows.open.len(), 1);
    enter(&mut s, w);
    typed(&mut s, "unsent words");
    close(&mut s, w);
    assert_eq!(s.windows.current(), MAIN);
    assert!(s.windows.open.is_empty() && !s.windows.holds("b"));
    assert_eq!(s.drafts.get("b"), "unsent words");
    close(&mut s, MAIN);
    assert_eq!(s.windows.current(), MAIN);
}

#[test]
fn a_window_keeps_its_transcript_loaded_past_the_recent_limit() {
    let mut s = app();
    open(&mut s, "held");
    for i in 0..12 {
        crate::select(&mut s, &format!("s{i}"));
    }
    assert!(s.panes.contains_key("held"));
    assert!(s.panes.len() <= 9);
}

#[test]
fn a_moved_session_moves_its_window() {
    let mut s = app();
    let w = open(&mut s, "old");
    rekeyed(&mut s, "old", "new");
    assert_eq!(s.windows.session(w), Some("new"));
    enter(&mut s, w);
    assert_eq!(s.selected(), Some("new"));
}

#[test]
fn saved_windows_reopen_with_their_frames() {
    let mut s = app();
    let frame = Frame { x: 40, y: 60, width: 900, height: 820, scale: 1.0, maximized: false, full_screen: false };
    let ids = restore(&mut s, &[Saved { session: "a".into(), frame: Some(frame), panel: None }, Saved { session: "b".into(), frame: None, panel: None }]);
    assert_eq!(ids.len(), 2);
    assert_eq!(saved(&s), vec![Saved { session: "a".into(), frame: Some(frame), panel: None }, Saved { session: "b".into(), frame: None, panel: None }]);
    assert_eq!(take_to_show(&mut s), vec![(ids[0], true), (ids[1], true)], "windows saved at quit come back without taking focus");
    show(&mut s, "c");
    assert_eq!(take_to_show(&mut s).len(), 1);
}

#[test]
fn each_window_keeps_the_panel_width_dragged_in_it() {
    let mut s = app();
    let w = open(&mut s, "a");
    open(&mut s, "b");
    s.ov.inspector.set_width(420.0);
    within(&mut s, w, |s| s.ov.inspector.set_width(310.0));
    let kept = |s: &App| {
        let v: serde_json::Value = serde_json::from_str(&crate::over::layout::encode(s)).unwrap();
        (v["paneWidths"]["inspector"].as_f64(), feed::windows::read(&v["windows"]).into_iter().map(|w| w.panel).collect::<Vec<_>>())
    };
    let expected = (Some(420.0), vec![Some(310.0), None]);
    assert_eq!(kept(&s), expected);
    enter(&mut s, w);
    assert_eq!(kept(&s), expected, "saving from inside the second window mixes nothing up");
    let mut next = app();
    crate::shell::panes::carry(&s, &mut next);
    assert_eq!(next.ov.inspector.width(), 420.0, "and a computer switch from there carries the main window's");
    let ids = restore(&mut next, &saved(&s));
    assert_eq!(inspector(&next, ids[0]).unwrap().0.width(), 310.0);
    assert_eq!(kept(&next), expected);
}

#[test]
fn a_window_saves_where_it_is_and_a_maximized_one_its_normal_frame() {
    let placed = WindowPlacement { position: (10, 20), content_size: (1800, 1640), scale: 2.0, ..Default::default() };
    assert_eq!(placement_frame(placed), Frame { x: 10, y: 20, width: 1800, height: 1640, scale: 2.0, maximized: false, full_screen: false });
    let big = WindowPlacement { maximized: true, restore: Some(((5, 6), (900, 820))), ..placed };
    assert_eq!(placement_frame(big), Frame { x: 5, y: 6, width: 900, height: 820, scale: 2.0, maximized: true, full_screen: false });
    let zoomed = WindowPlacement { maximized: true, position: (0, 0), content_size: (3000, 1900), ..placed };
    let normal = Frame { x: 7, y: 8, width: 1000, height: 900, scale: 2.0, maximized: false, full_screen: false };
    assert_eq!(saved_frame(Some(normal), zoomed), Frame { maximized: true, ..normal }, "without a restore frame the last normal one is kept");
    assert_eq!(saved_frame(None, zoomed).width, 3000);
}

fn spec() -> rune::AppSpec<App> {
    rune::AppSpec { poll: Some(poll), on_key: Some(crate::on_key), ..rune::AppSpec::new("Session", (900.0, 820.0), crate::placeholder, crate::ui::session_window) }
}

fn turn(s: &mut App, rt: &mut rune::Runtime<App>, key: &str) {
    turn_with(s, rt, key, |_, _| {});
}

fn turn_with(s: &mut App, rt: &mut rune::Runtime<App>, key: &str, f: impl FnOnce(&mut App, &mut rune::Tx) + 'static) {
    std::mem::swap(s, &mut rt.state);
    on_enter(&mut rt.state, Some(key));
    rt.update(f);
    rt.frame(1.0 / 60.0);
    on_leave(&mut rt.state, Some(key));
    std::mem::swap(s, &mut rt.state);
}

fn two_windows() -> (App, rune::Runtime<App>, rune::Runtime<App>, Id) {
    let mut s = app();
    s.sessions = ["a", "b"].iter().map(|id| serde_json::from_value(serde_json::json!({"id": id, "surface": "claude", "name": id, "status": "idle", "open": true})).unwrap()).collect::<Vec<_>>().into();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    let w = show(&mut s, "b");
    let env = rune::Env { system_dark: true, scale: 1.0 };
    let main = rune::AppSpec::<App> { ..rune::AppSpec::new("Agenthail", (1440.0, 900.0), crate::placeholder, crate::ui::view) };
    let main = rune::App::new(main).init(crate::placeholder).headless_runtime((1440.0, 900.0), env);
    let win = rune::App::new(spec()).init(crate::placeholder).headless_runtime((900.0, 820.0), env);
    (s, main, win, w)
}

#[test]
fn a_session_window_opens_with_its_inspector_hidden_and_its_toolbar_shows_it() {
    let (mut s, mut main, mut win, w) = two_windows();
    let main_open = s.ov.inspector.is_open();
    turn(&mut s, &mut main, "main");
    turn(&mut s, &mut win, &key(w));
    assert!(win.presented("inspector-toggle").is_some());
    enter(&mut s, w);
    assert!(!s.ov.inspector.is_open());
    enter(&mut s, MAIN);
    turn_with(&mut s, &mut win, &key(w), |s, tx| crate::ui::keys::run(s, crate::ui::keys::Act::ToggleInspector, tx));
    enter(&mut s, w);
    assert!(s.ov.inspector.is_open(), "the inspector command opens it in the window it ran in");
    enter(&mut s, MAIN);
    assert_eq!(s.ov.inspector.is_open(), main_open, "the main window's inspector is its own");
}

#[test]
fn two_windows_take_turns_over_one_app() {
    let mut s = app();
    s.sessions = ["a", "b"].iter().map(|id| serde_json::from_value(serde_json::json!({"id": id, "surface": "claude", "name": id, "status": "idle", "open": true})).unwrap()).collect::<Vec<_>>().into();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    crate::over::nav::send(&mut s, agenthail_ui::nav::Event::NewTab(agenthail_ui::nav::Route::Home));
    crate::over::nav::send(&mut s, agenthail_ui::nav::Event::ActivateTab(0));
    let w = show(&mut s, "b");
    let env = rune::Env { system_dark: true, scale: 1.0 };
    let main = rune::AppSpec::<App> { poll: Some(crate::poll), ..rune::AppSpec::new("Agenthail", (1440.0, 900.0), crate::placeholder, crate::ui::view) };
    let mut main = rune::App::new(main).init(crate::placeholder).headless_runtime((1440.0, 900.0), env);
    let mut win = rune::App::new(spec()).init(crate::placeholder).headless_runtime((900.0, 820.0), env);
    for _ in 0..2 {
        turn(&mut s, &mut main, "main");
        turn(&mut s, &mut win, &key(w));
    }
    assert_eq!((s.windows.current(), s.selected()), (MAIN, Some("a")), "between turns the app is the main window's");
    assert!(main.presented("session-tabs").is_some() && win.presented("session-tabs").is_none());
    assert_eq!(win.state.windows.open.len(), 0, "the window holds a placeholder outside its turn");
    std::mem::swap(&mut s, &mut win.state);
    on_enter(&mut win.state, Some(&key(w)));
    assert_eq!(win.state.selected(), Some("b"));
    typed(&mut win.state, "from the window");
    on_leave(&mut win.state, Some(&key(w)));
    std::mem::swap(&mut s, &mut win.state);
    assert_eq!(s.drafts.get("b"), "from the window");
    assert_eq!(s.windows.open[0].title, "b", "the window is named for its session");
}

#[test]
fn a_session_window_draws_the_conversation_without_the_sidebar() {
    let mut s = app();
    s.sessions = ["a", "b"].iter().map(|id| serde_json::from_value(serde_json::json!({"id": id, "surface": "claude", "name": id, "status": "idle", "open": true})).unwrap()).collect::<Vec<_>>().into();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    let w = open(&mut s, "b");
    enter(&mut s, w);
    let spec = rune::AppSpec::<App> { poll: Some(poll), ..rune::AppSpec::new("Session", (900.0, 820.0), crate::init, crate::ui::session_window) };
    let mut rt = rune::App::new(spec).init(move || s).headless_runtime((900.0, 820.0), rune::Env { system_dark: true, scale: 1.0 });
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.presented("composer").is_some(), "the window shows its session and composer");
    assert!(rt.presented("sidebar-scroll").is_none(), "a session window has no sidebar");
    assert!(rt.presented("session-tabs").is_none(), "tabs live in the main window only");
    assert_eq!(rt.state.selected(), Some("b"));
}

#[test]
fn a_result_for_a_window_that_is_not_in_front_lands_in_that_window() {
    let mut s = app();
    let w = open(&mut s, "b");
    enter(&mut s, w);
    s.menus.renaming = Some("b".into());
    enter(&mut s, MAIN);
    assert_eq!(holder(&s, |l| l.renaming() == Some("b")), Some(w));
    within(&mut s, w, |s| s.menus.rename_saving = true);
    assert!(s.windows.current() == MAIN && !s.menus.rename_saving);
    enter(&mut s, w);
    assert!(s.menus.rename_saving);
    assert_eq!(holder(&s, |l| l.renaming() == Some("b")), None, "the window in front isn't a holder");
}

#[test]
fn the_shown_session_keeps_its_transcript_when_windows_hold_the_rest() {
    let mut s = app();
    for i in 0..9 {
        open(&mut s, &format!("w{i}"));
    }
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("main"));
    assert!(s.panes.contains_key("main"));
}

#[test]
fn a_rename_started_elsewhere_does_not_outdate_this_window_s_rename() {
    let mut s = app();
    let w = open(&mut s, "b");
    let mine = s.windows.stash[&w].rename_seq;
    enter(&mut s, w);
    let main = s.windows.stash[&MAIN].rename_seq;
    assert_ne!(mine, main, "each window counts its renames apart");
    enter(&mut s, MAIN);
    assert_eq!(s.windows.stash[&w].rename_seq, mine);
}

#[test]
fn a_result_goes_to_the_window_whose_request_it_answers_when_two_rename_one_session() {
    let mut s = app();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("b"));
    let w = open(&mut s, "b");
    s.menus.renaming = Some("b".into());
    enter(&mut s, w);
    s.menus.renaming = Some("b".into());
    let theirs = s.windows.stash[&MAIN].rename_seq;
    enter(&mut s, MAIN);
    let mine = s.windows.stash[&w].rename_seq;
    assert_eq!(holder(&s, |l| l.renaming() == Some("b") && l.rename_seq() == mine), Some(w));
    assert!(s.menus.renaming_with("b", theirs) && !s.menus.renaming_with("b", mine));
}

#[test]
fn the_image_cache_made_for_the_main_window_reaches_the_shared_app() {
    let mut s = app();
    let mut stand_in = crate::placeholder();
    crate::ui::attach::setup(&mut stand_in, std::sync::Arc::new(|| {}));
    assert!(stand_in.attach.cache.is_none() && s.attach.cache.is_none());
    crate::ui::attach::adopt(&mut s);
    assert!(s.attach.cache.is_some());
}

fn press(s: &mut App, rt: &mut rune::Runtime<App>, key: &str, ev: rune::KeyEvent) {
    turn_with(s, rt, key, move |s, tx| {
        crate::on_key(s, &ev, tx);
    });
}

const ESCAPE: rune::KeyEvent = rune::KeyEvent { key: rune::Key::Escape, mods: rune::Mods { shift: false, cmd: false, alt: false, ctrl: false, logo: false } };

fn picking(session: &str) -> Option<(String, String)> {
    Some((session.into(), "t".into()))
}

#[test]
fn a_dialog_stays_with_its_window_when_another_window_opens_the_palette_and_keys_go_to_each_one_s_own() {
    let (mut s, mut main, mut win, w) = two_windows();
    turn_with(&mut s, &mut win, &key(w), |s, _| s.limits.picking = picking("b"));
    turn_with(&mut s, &mut main, "main", crate::over::open_jump);
    turn(&mut s, &mut win, &key(w));
    turn(&mut s, &mut main, "main");
    assert_eq!((owner(&s, Kind::LimitPick), owner(&s, Kind::Jump)), (Some(w), Some(MAIN)));
    assert_eq!((win.presented("limit-pick-cancel").is_some(), main.presented("limit-pick-cancel").is_some()), (true, false));
    assert!(main.presented("jump-input").is_some() && win.presented("jump-input").is_none());
    press(&mut s, &mut win, &key(w), ESCAPE);
    assert!(s.ov.jump.is_some(), "Escape in the chat window doesn't reach main's palette");
    press(&mut s, &mut main, "main", ESCAPE);
    assert!(s.ov.jump.is_none(), "Escape in main closes its palette");
    assert_eq!((s.limits.picking.as_ref().map(|p| p.0.as_str()), owner(&s, Kind::LimitPick)), (Some("b"), Some(w)), "the picker never moved");
}

#[test]
fn opening_a_kind_another_window_has_open_leaves_it_there() {
    let (mut s, mut main, mut win, w) = two_windows();
    turn_with(&mut s, &mut win, &key(w), |s, _| s.limits.picking = picking("b"));
    turn_with(&mut s, &mut main, "main", |s, _| assert!(!may_open(s, Kind::LimitPick), "main may not open a second account picker"));
    assert!(may_open(&s, Kind::PrLink));
    assert_eq!(owner(&s, Kind::LimitPick), Some(w));
    close(&mut s, w);
    assert!(s.limits.picking.is_none() && owner(&s, Kind::LimitPick).is_none(), "with no other window on its session, a closed window's dialog closes with it");
    let w = open(&mut s, "b");
    within(&mut s, w, |s| s.limits.picking = picking("b"));
    give(&mut s, Kind::LimitPick, w);
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("b"));
    let other = open(&mut s, "a");
    close(&mut s, w);
    assert_eq!(owner(&s, Kind::LimitPick), Some(MAIN), "it moves to a window still showing its session");
    within(&mut s, other, |s| assert!(!shows(s, Kind::LimitPick), "and no other window draws it"));
}

#[test]
fn a_goal_editor_closes_with_the_only_window_on_its_session_and_app_wide_dialogs_move_to_main() {
    let (mut s, _, _, w) = two_windows();
    within(&mut s, w, |s| s.inspect.editing = Some(crate::ui::inspect::Editing { session: "b".into(), act: feed::inspect::GoalAct::Set, text: rune::TextEdit::new("ship it") }));
    give(&mut s, Kind::Editor, w);
    within(&mut s, w, |s| s.ov.jump = Some(rune::TextEdit::new("")));
    give(&mut s, Kind::Jump, w);
    close(&mut s, w);
    assert!(s.inspect.editing.is_none(), "main doesn't show b, so its editor can't be saved there");
    assert_eq!(owner(&s, Kind::Jump), Some(MAIN));
}

#[test]
fn the_palette_lives_in_main_and_command_k_in_a_session_window_opens_it_there() {
    let (mut s, mut main, mut win, w) = two_windows();
    let cmd_k = || rune::KeyEvent { key: rune::Key::Command('k'), mods: rune::Mods { cmd: true, ..rune::Mods::default() } };
    press(&mut s, &mut win, &key(w), cmd_k());
    assert_eq!((s.ov.jump.is_some(), owner(&s, Kind::Jump)), (true, Some(MAIN)));
    turn_with(&mut s, &mut main, "main", |s, _| {
        if s.ov.jump.is_some() {
            s.ov.jump = Some(rune::TextEdit::new("fix"));
        }
    });
    press(&mut s, &mut win, &key(w), cmd_k());
    assert_eq!(s.ov.jump.as_ref().map(|j| j.text.as_str()), Some("fix"), "pressing it again in the chat window keeps main's palette and its query");
    turn_with(&mut s, &mut win, &key(w), |s, tx| crate::over::search::run(s, feed::search::Command::Refresh, tx));
    assert!(s.ov.jump.is_some(), "a command in the chat window leaves main's palette open");
    turn(&mut s, &mut main, "main");
    assert!(main.presented("jump-input").is_some());
    press(&mut s, &mut main, "main", cmd_k());
    assert!(s.ov.jump.is_none());
}

#[test]
fn a_result_goes_to_the_window_that_asked_or_else_the_one_showing_its_session() {
    let mut s = app();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("b"));
    let w = open(&mut s, "b");
    assert_eq!(asker_or_showing(&s, w, "b"), Some(w), "the asker wins even though main shows the chat too");
    assert_eq!(asker_or_showing(&s, MAIN, "b"), Some(MAIN));
    assert_eq!(asker_or_showing(&s, w + 9, "b"), Some(MAIN), "a closed asker falls back to the window showing the chat");
    assert_eq!(asker_or_showing(&s, w + 9, "zzz"), None);
    s.inspect.logs = Some(("b".into(), "log lines".into()));
    give(&mut s, Kind::Logs, w);
    assert_eq!(owner(&s, Kind::Logs), Some(w));
    assert!(is_open(&s, Kind::Logs), "a second logs result finds the kind open and goes to the Process section instead");
}

fn codex(id: &str) -> feed::catalog::Session {
    feed::catalog::Session { id: id.into(), surface: "codex".into(), ..Default::default() }
}

#[test]
fn a_session_window_keeps_its_codex_queue_and_editor_while_main_shows_another_session() {
    use crate::ui::native_queue::{Editor, drain, queue};
    let mut s = app();
    s.sessions = vec![codex("a"), codex("b")].into();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    let w = open(&mut s, "b");
    assert!(queue(&s, "a").is_some() && queue(&s, "b").is_some(), "each shown session has its own queue");
    s.native_queue.editor = Some(Editor { session: "b".into(), item: None, original: String::new(), text: rune::TextEdit::new("then tag"), saving: None, error: None, unknown: true });
    give(&mut s, Kind::Queue, w);
    drain(&mut s);
    assert!(s.native_queue.editor.as_ref().is_some_and(|e| e.session == "b" && e.unknown), "main's poll keeps the window's editor and its unknown outcome");
    assert!(queue(&s, "a").is_some() && queue(&s, "b").is_some(), "main's poll keeps the window's queue");
    assert_eq!(owner(&s, Kind::Queue), Some(w));
    close(&mut s, w);
    drain(&mut s);
    assert!(s.native_queue.editor.is_none() && queue(&s, "b").is_none() && queue(&s, "a").is_some(), "closing the window drops only its session's queue");
}

#[test]
fn a_fork_result_lands_in_the_window_that_asked() {
    use crate::ui::complete::{Done, done};
    let mut s = app();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    let w = open(&mut s, "b");
    let refused = feed::catalog::RespondError::from_status("session-fork", 400, r#"{"error":{"code":"invalid_request","message":"no fork here"}}"#);
    done(&mut s, Done::Forked("b".into(), "b/".into(), String::new(), "k1".into(), w, Err(refused.clone())));
    assert_eq!((s.ov.notice.as_deref(), s.status_line.get("b").map(String::as_str)), (None, Some("Couldn't fork: no fork here")), "a refusal shows in the window that asked, not main's notice");
    let interrupted = feed::catalog::RespondError::from_status("session-fork", 409, r#"{"error":{"code":"action_outcome_unknown","message":"This request was interrupted before its outcome was recorded, so it may have happened."}}"#);
    done(&mut s, Done::Forked("b".into(), "b/".into(), String::new(), "k2".into(), w, Err(interrupted)));
    assert!(s.ov.notice.is_none() && s.status_line.get("b").is_some_and(|l| l.ends_with("Fork again as new sends a new request.")));
    done(&mut s, Done::Forked("b".into(), "b/".into(), String::new(), "k4".into(), w, Ok("d".into())));
    close(&mut s, w);
    let v = open(&mut s, "b");
    within(&mut s, v, |s| s.chat_mut().composer_for = Some("b".into()));
    done(&mut s, Done::ForkRead("b".into(), "d".into(), w, Box::new(Ok(codex("d")))));
    assert!(s.windows.of("d").is_some(), "a fork from a session window opens in a window, even after the asking one closed and another shows its session");
    assert!(crate::session(&s, "d").is_some());
    assert_eq!((s.windows.current(), s.selected()), (MAIN, Some("a")), "main stays where it was");
    done(&mut s, Done::Forked("a".into(), "a/".into(), String::new(), "k5".into(), MAIN, Err(refused)));
    assert_eq!(s.ov.notice.as_deref(), Some("Couldn't fork: no fork here"), "a fork from main tells main");
}

#[test]
fn a_fork_not_listed_yet_opens_from_its_own_record_never_as_a_missing_session() {
    use crate::ui::complete::{Done, done};
    let mut s = app();
    s.sessions = vec![codex("a")].into();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    done(&mut s, Done::Forked("a".into(), "a/i1".into(), "try again".into(), "k1".into(), MAIN, Ok("f".into())));
    assert_eq!(s.selected(), Some("a"), "an unlisted fork waits for its record");
    done(&mut s, Done::ForkRead("a".into(), "f".into(), MAIN, Box::new(Ok(codex("f")))));
    assert_eq!((s.selected(), s.selected().is_some(), s.drafts.get("f")), (Some("f"), true, "try again"));
    assert!(crate::session(&s, "f").is_some(), "the fork's own record stands in until Agenthail lists it");
    crate::ui::gone::watch(&mut s);
    assert!(!s.missing.contains_key("f"), "it never shows as a session Agenthail no longer lists");
    s.rekeyed.insert("old".into(), "g".into());
    done(&mut s, Done::Forked("f".into(), "f/".into(), "again".into(), "k2".into(), MAIN, Ok("old".into())));
    assert_eq!(s.drafts.get("g"), "again", "a reply naming an id already moved keeps the prompt with the moved id");
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    done(&mut s, Done::ForkRead("f".into(), "g".into(), MAIN, Box::new(Ok(codex("g")))));
    assert_eq!(s.selected(), Some("g"), "the fork opens where it was asked for, as in the Mac app");
    s.sessions = vec![codex("a"), codex("f"), codex("h")].into();
    done(&mut s, Done::Forked("a".into(), "a/".into(), String::new(), "k3".into(), MAIN, Ok("h".into())));
    assert_eq!(s.selected(), Some("h"), "a listed fork opens at once");
    assert!(!crate::ui::complete::forking(&s));
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    done(&mut s, Done::Forked("a".into(), "a/".into(), String::new(), "k4".into(), MAIN, Ok("j".into())));
    assert!(crate::ui::complete::forking(&s), "Fork reads Forking… until the fork opens");
    done(&mut s, Done::ForkRead("a".into(), "j".into(), MAIN, Box::new(Err("status code 500".into()))));
    assert!(!crate::ui::complete::forking(&s));
    assert_eq!((s.selected(), s.ov.notice.as_deref()), (Some("a"), Some("The fork was made, but couldn't be opened: status code 500")), "a failed read stays put and says why");
    assert!(!s.missing.contains_key("j"));
    done(&mut s, Done::Forked("a".into(), "a/".into(), "moved".into(), "k5".into(), MAIN, Ok("k".into())));
    crate::follow_rekeys(&mut s, [("k".to_string(), "m".to_string())]);
    done(&mut s, Done::ForkRead("a".into(), "k".into(), MAIN, Box::new(Ok(codex("k")))));
    assert_eq!((s.selected(), crate::session(&s, "m").map(|x| x.id.as_str()), s.drafts.get("m")), (Some("m"), Some("m"), "moved"), "an id moved during the read opens under its new id, prompt and all");
    let w = open(&mut s, "a");
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("f"));
    done(&mut s, Done::Forked("a".into(), "a/".into(), String::new(), "k6".into(), w, Ok("n".into())));
    within(&mut s, w, |s| s.chat_mut().composer_for = Some("f".into()));
    s.ov.notice = None;
    done(&mut s, Done::ForkRead("a".into(), "n".into(), w, Box::new(Err("status code 500".into()))));
    assert_eq!(s.ov.notice.as_deref(), Some("The fork was made, but couldn't be opened: status code 500"), "a failed read from a window that moved on shows in the main window");
}

#[test]
fn a_codex_queue_row_menu_open_in_one_window_is_not_taken_over_by_another() {
    let mut s = app();
    s.sessions = vec![codex("a"), codex("b")].into();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    let w = open(&mut s, "b");
    enter(&mut s, w);
    s.native_queue.editor = None;
    crate::ui::native_queue::open_row_menu(&mut s, "b", "q1");
    claim(&mut s);
    enter(&mut s, MAIN);
    crate::ui::native_queue::open_row_menu(&mut s, "a", "q9");
    assert_eq!((owner(&s, Kind::Queue), s.native_queue.row_menu()), (Some(w), Some(("b", "q1"))), "the menu stays with the window that opened it");
}

#[test]
fn a_session_list_rebuilds_the_overview_once_with_a_session_window_open() {
    let (mut s, _, mut win, w) = two_windows();
    let env = rune::Env { system_dark: true, scale: 1.0 };
    let main = rune::AppSpec::<App> { poll: Some(crate::poll), ..rune::AppSpec::new("Agenthail", (1440.0, 900.0), crate::placeholder, crate::ui::view) };
    let mut main = rune::App::new(main).init(crate::placeholder).headless_runtime((1440.0, 900.0), env);
    let rows = |ids: &[&str]| ids.iter().map(|id| serde_json::from_value(serde_json::json!({"id": id, "surface": "claude", "name": id, "status": "idle", "open": true, "lastActive": "2026-11-27T09:00:00Z"})).unwrap()).collect::<Vec<feed::catalog::Session>>();
    let both = |s: &mut App, main: &mut rune::Runtime<App>, win: &mut rune::Runtime<App>| {
        for _ in 0..2 {
            turn(s, main, "main");
            turn(s, win, &key(w));
        }
    };
    s.outbox.send(crate::Bg::Snapshot("2026-11-27T10:00:10Z".into(), String::new(), 0, rows(&["a", "b"]), None)).unwrap();
    both(&mut s, &mut main, &mut win);
    let before = s.rebuilds;

    s.outbox.send(crate::Bg::Snapshot("2026-11-27T10:00:20Z".into(), String::new(), 0, rows(&["a", "b"]), None)).unwrap();
    both(&mut s, &mut main, &mut win);
    assert_eq!(s.rebuilds, before, "the same list rebuilds nothing in either window");

    s.outbox.send(crate::Bg::Snapshot("2026-11-27T10:00:30Z".into(), String::new(), 0, rows(&["a", "b", "c"]), None)).unwrap();
    both(&mut s, &mut main, &mut win);
    assert_eq!(s.rebuilds, before + 1, "a change rebuilds once for the app, not once per window");
}

fn beside(queued: bool) -> (App, Id) {
    let mut s = app();
    s.hosts.connected(feed::catalog::Client::new("http://127.0.0.1:9", "t"));
    let row = |id: &str, count: i64| serde_json::from_value(serde_json::json!({"id": id, "surface": "codex", "name": id, "status": "idle", "open": true, "queueCount": count})).unwrap();
    s.sessions = vec![row("a", 0), row("b", if queued { 1 } else { 0 })].into();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    let w = open(&mut s, "b");
    s.queue_fetching.clear();
    (s, w)
}

#[test]
fn a_change_to_the_session_a_window_shows_refreshes_it_while_main_shows_another() {
    let (mut s, _) = beside(true);
    crate::changed_elsewhere(&mut s, feed::watch::Wants { session: Some("b".into()), ..Default::default() });
    assert!(s.queue_fetching.contains_key("b"), "the window's session is read again, not only main's");
    assert_eq!((s.windows.current(), s.selected()), (MAIN, Some("a")), "main is left as it was");
}

#[test]
fn a_reconnect_rereads_the_codex_queue_of_every_window() {
    let (mut s, _) = beside(false);
    for id in ["a", "b"] {
        crate::ui::native_queue::hold(&mut s, id);
    }
    crate::reopened(&mut s);
    assert!(["a", "b"].iter().all(|id| crate::ui::native_queue::reading(&s, id)), "both shown queues are read again");
    assert_eq!(s.selected(), Some("a"));
}

#[test]
fn a_session_window_on_changes_follows_new_edits() {
    let (mut s, _, _, w) = two_windows();
    let env = rune::Env { system_dark: true, scale: 1.0 };
    let main = rune::AppSpec::<App> { poll: Some(crate::poll), ..rune::AppSpec::new("Agenthail", (1440.0, 900.0), crate::placeholder, crate::ui::view) };
    let mut main = rune::App::new(main).init(crate::placeholder).headless_runtime((1440.0, 900.0), env);
    let edit = |n: usize| {
        let item: feed::Item = serde_json::from_value(serde_json::json!({"id": format!("e{n}"), "kind": "toolCall", "title": "Write", "text": serde_json::json!({"file_path": format!("/w/f{n}.txt"), "content": "hi"}).to_string()})).unwrap();
        feed::wire::Event::Upsert(item)
    };
    let key = |s: &mut App| {
        let mut key = (String::new(), 0);
        within(s, w, |s| key = (s.diff_shown.chat.clone(), s.diff.files().len()));
        key
    };
    s.panes.get_mut("b").unwrap().transcript.apply(1, vec![edit(1)]);
    within(&mut s, w, crate::show_changes);
    assert_eq!(key(&mut s), ("b".to_string(), 1));

    let (live, rx) = agenthail_ui::wake::channel();
    s.panes.get_mut("b").unwrap().live = Some(feed::source::Feed::new(rx).0);
    live.send(feed::source::Message::Batch(feed::source::Batch { seq: 2, events: vec![edit(2)] })).unwrap();
    turn(&mut s, &mut main, "main");
    assert_eq!(key(&mut s), ("b".to_string(), 2), "the window's diff follows the edit");
    assert_eq!(s.diff_shown.chat, "", "main's own diff is untouched");
}

#[test]
fn a_session_main_left_for_now_is_refreshed_as_the_window_that_shows_it() {
    let (mut s, w) = beside(false);
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("b"));
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::Home);
    assert_eq!(shown(&s), vec![(w, "b".to_string())], "the window on the chat, not main on Now");
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    let mut ids: Vec<String> = shown(&s).into_iter().map(|(_, id)| id).collect();
    ids.sort();
    assert_eq!(ids, ["a", "b"]);
}

#[test]
fn a_role_read_that_failed_for_a_window_s_session_is_tried_again() {
    let (mut s, _) = beside(false);
    crate::ui::role::forget(&mut s);
    crate::ui::role::failed_a_while_ago(&mut s, "b");
    crate::ui::role::drain(&mut s);
    assert!(crate::ui::role::asked(&s, "b"), "retried though main shows another session");
    crate::ui::role::load(&mut s, "a");
    assert!(crate::ui::role::asked(&s, "b"), "selecting in main keeps what a window shows");
}

#[test]
fn subagent_rows_a_window_shows_are_held_while_main_shows_another_session() {
    let (s, _) = beside(false);
    assert!(crate::ui::subagents::holds(&s, "a") && crate::ui::subagents::holds(&s, "b"));
}

#[test]
fn a_missing_session_in_each_window_gets_its_own_lookup() {
    let (mut s, _) = beside(false);
    s.snapshots = 1;
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("x"));
    let w = open(&mut s, "y");
    assert!(crate::ui::gone::watch(&mut s));
    assert!(s.missing.contains_key("x") && s.missing.contains_key("y"), "main's and the window's missing sessions are both looked up");
    close(&mut s, w);
    crate::ui::gone::watch(&mut s);
    assert!(!s.missing.contains_key("y"), "a session no window shows is let go");
}

#[test]
fn failed_session_settings_are_retried_for_every_window() {
    let (mut s, _) = beside(false);
    for id in ["a", "b"] {
        crate::ui::session_menu::failed_a_while_ago(&mut s, id);
    }
    crate::ui::session_menu::drain(&mut s);
    assert!(["a", "b"].iter().all(|id| crate::ui::session_menu::asked(&s, id)), "each shown session's settings are read again");
}

fn goal(text: &str) -> feed::wire::Streamed {
    feed::wire::Streamed::Goal(Some(feed::inspect::Goal { objective: text.into(), ..Default::default() }))
}

#[test]
fn a_window_s_session_coming_back_leaves_main_s_inspector_stream_alone() {
    let (mut s, _) = beside(false);
    crate::ui::inspect::streamed(&mut s, "a", goal("main's goal"));
    s.snapshots = 1;
    let rows = s.sessions.clone();
    feed::shared::own(&mut s.sessions).retain(|x| x.id != "b");
    crate::ui::gone::watch(&mut s);
    s.sessions = rows;
    crate::ui::gone::watch(&mut s);
    assert!(crate::ui::inspect::is_streamed(&s, "a", "goal"), "b returning in its window doesn't touch main's stream");
}

#[test]
fn each_window_s_inspector_takes_its_own_session_s_streamed_goal() {
    let (mut s, w) = beside(false);
    crate::ui::inspect::streamed(&mut s, "a", goal("main's goal"));
    crate::ui::inspect::streamed(&mut s, "b", goal("the window's goal"));
    assert!(crate::ui::inspect::is_streamed(&s, "a", "goal") && crate::ui::inspect::is_streamed(&s, "b", "goal"), "both windows stream");
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("c"));
    assert!(crate::ui::inspect::is_streamed(&s, "b", "goal"), "main moving on leaves the window's stream");
    close(&mut s, w);
    assert!(!crate::ui::inspect::holds_any(&s, "b"), "the stream is let go with its window");
    crate::ui::inspect::streamed(&mut s, "b", goal("late"));
    assert!(!crate::ui::inspect::holds_any(&s, "b"), "and nothing shows it, so a late event is ignored");
}

#[test]
fn selecting_a_session_another_window_shows_keeps_its_stream_ahead_of_reads() {
    let (mut s, _) = beside(false);
    crate::ui::inspect::streamed(&mut s, "b", goal("streamed"));
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("b"));
    assert!(crate::ui::inspect::is_streamed(&s, "b", "goal"), "a read landing now must not undo the window's streamed goal");
}

#[test]
fn a_rekeyed_session_s_new_id_streams_at_once() {
    let (mut s, _) = beside(false);
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a2"));
    crate::ui::inspect::streamed(&mut s, "a2", goal("after the rekey"));
    assert!(crate::ui::inspect::is_streamed(&s, "a2", "goal"));
}

#[test]
fn main_coming_back_to_its_sessions_tab_finds_its_inspector_state_kept() {
    let (mut s, w) = beside(false);
    crate::ui::inspect::streamed(&mut s, "a", goal("main's goal"));
    crate::ui::inspect::expand(&mut s, "a");
    crate::over::nav::send(&mut s, agenthail_ui::nav::Event::NewTab(agenthail_ui::nav::Route::Home));
    within(&mut s, w, |s| crate::over::nav::go(s, agenthail_ui::nav::Route::session("c")));
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    assert!(crate::ui::inspect::is_streamed(&s, "a", "goal") && crate::ui::inspect::expanded(&s, "a"), "another window's selection keeps a's stream and expanded goal");
    crate::ui::inspect::streamed(&mut s, "a", goal("newer"));
    assert!(crate::ui::inspect::is_streamed(&s, "a", "goal"));
}

#[test]
fn selecting_the_session_already_shown_keeps_its_stream_ahead_of_reads() {
    let (mut s, _) = beside(false);
    crate::ui::inspect::streamed(&mut s, "a", goal("streamed"));
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    assert!(crate::ui::inspect::is_streamed(&s, "a", "goal"));
}

#[test]
fn a_stream_missed_while_its_tab_is_hidden_is_read_again_when_the_session_shows() {
    let (mut s, _) = beside(false);
    crate::ui::inspect::streamed(&mut s, "a", goal("first"));
    let before = crate::ui::inspect::ticket(&mut s);
    crate::over::nav::send(&mut s, agenthail_ui::nav::Event::NewTab(agenthail_ui::nav::Route::Home));
    crate::ui::inspect::streamed(&mut s, "a", goal("while hidden"));
    crate::ui::inspect::read(&mut s, "a", before, Ok(feed::inspect::Metadata::default()));
    assert!(crate::ui::inspect::missed(&s, "a"), "a read asked before the miss doesn't count as catching up");
    assert!(!crate::ui::inspect::is_streamed(&s, "a", "goal") && crate::ui::inspect::missed(&s, "a"), "the next read may replace the stale goal");
    crate::ui::inspect::drain(&mut s);
    assert!(crate::ui::inspect::missed(&s, "a"), "nothing is read while it stays hidden");
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    crate::ui::inspect::drain(&mut s);
    let failed = feed::inspect::Metadata { goal_failed: true, ..Default::default() };
    let ticket = crate::ui::inspect::ticket(&mut s);
    crate::ui::inspect::read(&mut s, "a", ticket, Ok(failed));
    assert!(crate::ui::inspect::missed(&s, "a"), "a read that couldn't get the goal leaves it to try again");
    let ticket = crate::ui::inspect::ticket(&mut s);
    crate::ui::inspect::read(&mut s, "a", ticket, Ok(feed::inspect::Metadata::default()));
    assert!(!crate::ui::inspect::missed(&s, "a"), "a read with the goal catches up");
}

#[test]
fn a_missed_stream_still_pending_wakes_for_its_next_catch_up() {
    let (mut s, _) = beside(false);
    crate::ui::inspect::streamed(&mut s, "a", goal("first"));
    crate::over::nav::send(&mut s, agenthail_ui::nav::Event::NewTab(agenthail_ui::nav::Route::Home));
    crate::ui::inspect::streamed(&mut s, "a", goal("while hidden"));
    agenthail_ui::wake::begin(agenthail_ui::wake::Window::Main);
    crate::ui::inspect::drain(&mut s);
    assert_eq!(agenthail_ui::wake::next(agenthail_ui::wake::Window::Main), None, "a hidden session's catch-up waits for it to show, not for a timer");
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    agenthail_ui::wake::begin(agenthail_ui::wake::Window::Main);
    crate::ui::inspect::drain(&mut s);
    let next = agenthail_ui::wake::next(agenthail_ui::wake::Window::Main).expect("the next catch-up is woken for while it is pending");
    let left = next.saturating_duration_since(std::time::Instant::now()).as_secs();
    assert!((29..=30).contains(&left), "{left}");
}

#[test]
fn a_rekey_keeps_an_open_goal_edit_and_logs_on_the_session() {
    let (mut s, _) = beside(false);
    s.inspect.editing = Some(crate::ui::inspect::Editing { session: "a".into(), act: feed::inspect::GoalAct::Set, text: rune::TextEdit::new("typed") });
    s.inspect.logs = Some(("a".into(), "output".into()));
    crate::follow_rekeys(&mut s, HashMap::from([("a".to_string(), "a2".to_string())]));
    assert_eq!(s.inspect.logs.as_ref().map(|(id, _)| id.as_str()), Some("a2"));
    assert_eq!(s.inspect.editing.as_ref().map(|e| e.session.as_str()), Some("a2"));
}

#[test]
fn a_rekey_carries_the_inspector_to_the_new_id() {
    let (mut s, _) = beside(false);
    crate::ui::inspect::streamed(&mut s, "a", goal("streamed"));
    crate::ui::inspect::expand(&mut s, "a");
    crate::follow_rekeys(&mut s, HashMap::from([("a".to_string(), "a2".to_string())]));
    assert_eq!(s.selected(), Some("a2"));
    assert!(crate::ui::inspect::is_streamed(&s, "a2", "goal") && crate::ui::inspect::expanded(&s, "a2") && crate::ui::inspect::has_meta(&s, "a2"));
}

#[test]
fn a_rekey_keeps_the_streamed_context_and_lands_late_reads_on_the_new_id() {
    let (mut s, _) = beside(false);
    let usage: feed::settings::ContextUsage = serde_json::from_value(serde_json::json!({"usedTokens": 10, "contextWindow": 100})).unwrap();
    crate::ui::inspect::streamed(&mut s, "a", feed::wire::Streamed::Context(Some(usage)));
    let ticket = crate::ui::inspect::ticket(&mut s);
    crate::follow_rekeys(&mut s, HashMap::from([("a".to_string(), "a2".to_string())]));
    assert!(s.menus.context.contains_key("a2") && !s.menus.context.contains_key("a"), "the streamed context moves with the chat");
    crate::ui::inspect::read(&mut s, "a", ticket, Ok(feed::inspect::Metadata::default()));
    assert!(crate::ui::inspect::has_meta(&s, "a2") && !crate::ui::inspect::has_meta(&s, "a"), "a read asked under the old id lands on the new one");
}

#[test]
fn a_read_landing_after_its_window_closed_is_not_kept() {
    let (mut s, w) = beside(false);
    close(&mut s, w);
    crate::ui::inspect::read(&mut s, "b", 1, Ok(feed::inspect::Metadata::default()));
    assert!(!crate::ui::inspect::has_meta(&s, "b"));
}

#[test]
fn a_context_read_that_failed_for_a_shown_session_is_tried_again() {
    let (mut s, _) = beside(false);
    s.menus.context_error.insert("b".into(), "unreachable".into());
    crate::ui::session_menu::failed_a_while_ago(&mut s, "b");
    s.menus.note.remove("b");
    crate::ui::session_menu::drain(&mut s);
    assert!(crate::ui::session_menu::asked(&s, "b"), "the window's failed context is read again");
}

#[test]
fn a_read_without_context_leaves_a_missed_context_to_catch_up() {
    let (mut s, _) = beside(false);
    crate::over::nav::send(&mut s, agenthail_ui::nav::Event::NewTab(agenthail_ui::nav::Route::Home));
    let usage: feed::settings::ContextUsage = serde_json::from_value(serde_json::json!({"usedTokens": 10, "contextWindow": 100})).unwrap();
    crate::ui::inspect::streamed(&mut s, "a", feed::wire::Streamed::Context(Some(usage.clone())));
    assert!(crate::ui::inspect::missed(&s, "a"));
    let ticket = crate::ui::inspect::ticket(&mut s);
    crate::ui::inspect::read(&mut s, "a", ticket, Ok(feed::inspect::Metadata::default()));
    assert!(crate::ui::inspect::missed(&s, "a"), "a goal-only read doesn't settle the missed context");
    crate::ui::inspect::caught_up(&mut s, "a", "context", ticket);
    assert!(!crate::ui::inspect::missed(&s, "a"), "a context read asked after the miss does");
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    crate::ui::inspect::streamed(&mut s, "a", goal("first"));
    crate::over::nav::send(&mut s, agenthail_ui::nav::Event::NewTab(agenthail_ui::nav::Route::Home));
    crate::ui::inspect::streamed(&mut s, "a", goal("unseen"));
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    crate::ui::inspect::streamed(&mut s, "a", goal("fresh"));
    assert!(!crate::ui::inspect::missed(&s, "a"), "a fresh stream once shown is caught up too");
}

#[test]
fn a_read_asked_before_a_stream_keeps_the_streamed_goal_and_one_asked_after_replaces_it() {
    let (mut s, _) = beside(false);
    let before = crate::ui::inspect::ticket(&mut s);
    crate::ui::inspect::streamed(&mut s, "a", goal("streamed"));
    let after = crate::ui::inspect::ticket(&mut s);
    crate::ui::inspect::read(&mut s, "a", before, Ok(feed::inspect::Metadata::default()));
    assert_eq!(crate::ui::inspect::goal_of(&s, "a").as_deref(), Some("streamed"));
    let read = feed::inspect::Metadata { goal: Some(feed::inspect::Goal { objective: "read".into(), ..Default::default() }), ..Default::default() };
    crate::ui::inspect::read(&mut s, "a", after, Ok(read));
    assert_eq!(crate::ui::inspect::goal_of(&s, "a").as_deref(), Some("read"));
}

#[test]
fn a_session_coming_back_keeps_its_streamed_goal_from_an_older_read_and_reads_again() {
    let (mut s, _) = beside(false);
    s.snapshots = 1;
    let before = crate::ui::inspect::ticket(&mut s);
    crate::ui::inspect::streamed(&mut s, "a", goal("streamed"));
    let rows = s.sessions.clone();
    feed::shared::own(&mut s.sessions).retain(|x| x.id != "a");
    crate::ui::gone::watch(&mut s);
    assert!(s.missing.contains_key("a"));
    s.sessions = rows;
    crate::ui::gone::watch(&mut s);
    assert!(!s.missing.contains_key("a"));
    crate::ui::inspect::read(&mut s, "a", before, Ok(feed::inspect::Metadata::default()));
    assert_eq!(crate::ui::inspect::goal_of(&s, "a").as_deref(), Some("streamed"), "a read asked before the stream doesn't undo it");
    assert!(crate::ui::inspect::missed(&s, "a"), "coming back reads the goal and context again");
}

#[test]
fn a_rekey_onto_a_session_another_window_shows_keeps_its_values_and_rereads_what_the_old_id_streamed() {
    let (mut s, _) = beside(false);
    crate::ui::inspect::streamed(&mut s, "b", goal("b's goal"));
    crate::ui::inspect::streamed(&mut s, "a", goal("a's goal"));
    assert!(crate::ui::session_menu::context_fresh(&mut s, "a", 9) && crate::ui::session_menu::context_fresh(&mut s, "b", 4));
    crate::follow_rekeys(&mut s, HashMap::from([("a".to_string(), "b".to_string())]));
    assert_eq!(crate::ui::inspect::goal_of(&s, "b").as_deref(), Some("b's goal"));
    assert!(crate::ui::inspect::is_streamed(&s, "b", "goal") && !crate::ui::inspect::holds_any(&s, "a"));
    assert!(crate::ui::inspect::missed(&s, "b"), "what a streamed is read again on b");
    assert!(!crate::ui::session_menu::context_fresh(&mut s, "b", 9), "a's newer context read still counts on b");
}

#[test]
fn after_a_rekey_onto_a_shown_session_the_old_id_s_late_read_and_actions_leave_its_own_alone() {
    use crate::ui::inspect::{Done, busy, settle, start};
    let (mut s, _) = beside(false);
    let mine = feed::inspect::Metadata { goal: Some(feed::inspect::Goal { objective: "b's goal".into(), ..Default::default() }), ..Default::default() };
    let b_read = crate::ui::inspect::ticket(&mut s);
    crate::ui::inspect::read(&mut s, "b", b_read, Ok(mine));
    let b_done = start(&mut s, "b", None);
    settle(&mut s, Done::Goal("b".into(), b_done, feed::inspect::GoalAct::Pause, Ok(false)));
    let b_note = crate::ui::inspect::note_of(&s, "b");
    assert!(b_note.is_some());
    crate::ui::inspect::streamed(&mut s, "a", goal("a's goal"));
    let late = crate::ui::inspect::ticket(&mut s);
    let (a_goal, b_goal) = (start(&mut s, "a", None), start(&mut s, "b", None));
    let (a_life, b_life) = (start(&mut s, "a", Some(feed::inspect::LifecycleAct::Status)), start(&mut s, "b", Some(feed::inspect::LifecycleAct::Status)));
    crate::follow_rekeys(&mut s, HashMap::from([("a".to_string(), "b".to_string())]));
    let read = feed::inspect::Metadata { goal: Some(feed::inspect::Goal { objective: "a's read".into(), ..Default::default() }), ..Default::default() };
    crate::ui::inspect::read(&mut s, "a", late, Ok(read));
    assert_eq!(crate::ui::inspect::goal_of(&s, "b").as_deref(), Some("b's goal"), "a read asked under a before the rekey doesn't replace b's goal");
    let usage: feed::settings::ContextUsage = serde_json::from_value(serde_json::json!({"usedTokens": 10, "contextWindow": 100})).unwrap();
    crate::ui::session_menu::settle(&mut s, crate::ui::session_menu::Done::Context("a".into(), 50, Ok(Some(usage)), late, Ok(Default::default())));
    assert!(!s.menus.context.contains_key("b"), "nor its context");
    assert!(crate::ui::inspect::missed(&s, "b"), "b is read again after the rekey");
    settle(&mut s, Done::Status("b".into(), b_life, Ok(feed::inspect::LifecycleResult { state: Some("b".into()), ..Default::default() })));
    settle(&mut s, Done::Goal("a".into(), a_goal, feed::inspect::GoalAct::Pause, Err(feed::catalog::RespondError { message: "a failed".into(), code: String::new(), maybe_delivered: false, reply: serde_json::Value::Null, answered: false, status: 500 })));
    assert_eq!(busy(&s, "b"), (true, true), "a's actions are still running");
    settle(&mut s, Done::Status("a".into(), a_life, Ok(feed::inspect::LifecycleResult { state: Some("a".into()), ..Default::default() })));
    assert_eq!(busy(&s, "b"), (true, false));
    assert_eq!(crate::ui::inspect::note_of(&s, "b"), b_note, "a's goal result doesn't replace b's note");
    settle(&mut s, Done::Goal("b".into(), b_goal, feed::inspect::GoalAct::Pause, Ok(true)));
    assert_eq!(busy(&s, "b"), (false, false));
    assert_eq!(crate::ui::inspect::status_of(&s, "b").as_deref(), Some("b"), "a's late status doesn't replace b's");
    let fresh = crate::ui::inspect::ticket(&mut s);
    let newer = feed::inspect::Metadata { goal: Some(feed::inspect::Goal { objective: "after".into(), ..Default::default() }), ..Default::default() };
    crate::ui::inspect::read(&mut s, "b", fresh, Ok(newer));
    assert_eq!(crate::ui::inspect::goal_of(&s, "b").as_deref(), Some("after"), "a read asked after the rekey brings b up to date");
}

#[test]
fn a_released_session_s_late_read_doesn_t_land_on_the_shown_session_it_rekeys_onto() {
    let (mut s, _) = beside(false);
    let mine = feed::inspect::Metadata { goal: Some(feed::inspect::Goal { objective: "b's goal".into(), ..Default::default() }), ..Default::default() };
    let b_read = crate::ui::inspect::ticket(&mut s);
    crate::ui::inspect::read(&mut s, "b", b_read, Ok(mine));
    let late = crate::ui::inspect::ticket(&mut s);
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("c"));
    assert!(!crate::ui::inspect::has_meta(&s, "a"));
    crate::follow_rekeys(&mut s, HashMap::from([("a".to_string(), "b".to_string())]));
    let read = feed::inspect::Metadata { goal: Some(feed::inspect::Goal { objective: "a's read".into(), ..Default::default() }), ..Default::default() };
    crate::ui::inspect::read(&mut s, "a", late, Ok(read));
    assert_eq!(crate::ui::inspect::goal_of(&s, "b").as_deref(), Some("b's goal"));
    assert!(crate::ui::inspect::missed(&s, "b"));
}

#[test]
fn a_rekey_onto_a_shown_session_without_values_doesn_t_show_the_old_id_s() {
    let (mut s, _) = beside(false);
    let usage: feed::settings::ContextUsage = serde_json::from_value(serde_json::json!({"usedTokens": 10, "contextWindow": 100})).unwrap();
    crate::ui::inspect::streamed(&mut s, "a", goal("a's goal"));
    crate::ui::inspect::streamed(&mut s, "a", feed::wire::Streamed::Context(Some(usage.clone())));
    crate::ui::inspect::streamed(&mut s, "b", feed::wire::Streamed::Context(None));
    crate::follow_rekeys(&mut s, HashMap::from([("a".to_string(), "b".to_string())]));
    assert!(!s.menus.context.contains_key("b") && !s.menus.context.contains_key("a"), "b had no context, and a's isn't b's");
    assert!(!crate::ui::inspect::has_meta(&s, "b") && !crate::ui::inspect::has_meta(&s, "a"), "b hadn't been read, and a's goal isn't b's");
    let ticket = crate::ui::inspect::ticket(&mut s);
    crate::ui::session_menu::settle(&mut s, crate::ui::session_menu::Done::Context("b".into(), 50, Ok(Some(usage)), ticket, Ok(feed::inspect::Metadata { goal: Some(feed::inspect::Goal { objective: "b's goal".into(), ..Default::default() }), ..Default::default() })));
    assert!(s.menus.context.contains_key("b"));
    assert_eq!(crate::ui::inspect::goal_of(&s, "b").as_deref(), Some("b's goal"));
    assert!(!crate::ui::inspect::missed(&s, "b"), "a read asked after the rekey catches b up");
}

#[test]
fn a_rekey_onto_a_shown_session_closes_the_old_id_s_goal_edit_and_logs() {
    let (mut s, _) = beside(false);
    s.inspect.editing = Some(crate::ui::inspect::Editing { session: "a".into(), act: feed::inspect::GoalAct::Set, text: rune::TextEdit::new("for a") });
    s.inspect.logs = Some(("a".into(), "a's output".into()));
    crate::follow_rekeys(&mut s, HashMap::from([("a".to_string(), "b".to_string())]));
    assert!(s.inspect.editing.is_none() && s.inspect.logs.is_none());
}

#[test]
fn a_later_unrelated_rekey_doesn_t_count_an_earlier_one_again() {
    use crate::ui::inspect::{Done, busy, settle, start};
    let (mut s, _) = beside(false);
    let life = start(&mut s, "a", Some(feed::inspect::LifecycleAct::Status));
    crate::follow_rekeys(&mut s, HashMap::from([("a".to_string(), "a2".to_string())]));
    assert_eq!(s.selected(), Some("a2"));
    crate::follow_rekeys(&mut s, HashMap::from([("a".to_string(), "a2".to_string()), ("x".to_string(), "y".to_string())]));
    settle(&mut s, Done::Status("a".into(), life, Ok(feed::inspect::LifecycleResult { state: Some("running".into()), ..Default::default() })));
    assert_eq!(busy(&s, "a2"), (false, false));
    assert_eq!(crate::ui::inspect::status_of(&s, "a2").as_deref(), Some("running"), "the status asked under a still lands on a2");
}

fn refused(message: &str) -> feed::catalog::RespondError {
    feed::catalog::RespondError { message: message.into(), code: "conflict".into(), maybe_delivered: false, reply: serde_json::Value::Null, answered: false, status: 409 }
}

#[test]
fn a_failed_session_action_shows_in_that_session_s_window_wherever_it_settles() {
    use crate::ui::session_menu::{Done, settle};
    use feed::menu::Act;
    let (mut s, _, _, w) = two_windows();
    let c = open(&mut s, "c");
    settle(&mut s, Done::Acted("b".into(), Act::Pin(true), Err(refused("the daemon said no"))));
    let said = "Pinning didn't work: the daemon said no";
    assert_eq!(crate::ui::notice_here(&s, true), Some(said), "the main window shows it");
    within(&mut s, w, |s| assert_eq!(crate::ui::notice_here(s, false), Some(said), "and so does b's own window"));
    within(&mut s, c, |s| assert_eq!(crate::ui::notice_here(s, false), None, "another session's window doesn't"));
    within(&mut s, c, |s| settle(s, Done::Set("b".into(), "model", "opus".into(), Err(refused("unknown model")))));
    within(&mut s, w, |s| assert_eq!(crate::ui::notice_here(s, false), Some("Changing the setting didn't work: unknown model"), "a result settling in another window still reaches b's"));
    s.rekeyed.insert("b".into(), "hb::b".into());
    rekeyed(&mut s, "b", "hb::b");
    within(&mut s, w, |s| assert_eq!(crate::ui::notice_here(s, false), Some("Changing the setting didn't work: unknown model"), "and follows b when it moves"));
}

#[test]
fn a_role_menu_shows_only_in_the_window_that_opened_it() {
    let (mut s, mut main, mut win, w) = two_windows();
    turn_with(&mut s, &mut win, &key(w), |s, _| crate::ui::role::set_menu(s, "b"));
    assert_eq!(owner(&s, Kind::RoleMenu), Some(w));
    turn_with(&mut s, &mut main, "main", |s, _| assert!(!shows(s, Kind::RoleMenu), "the main window doesn't draw b's role menu"));
    within(&mut s, w, |s| assert!(shows(s, Kind::RoleMenu)));
}

#[test]
fn a_role_menu_closes_with_the_window_that_opened_it() {
    let (mut s, _, mut win, w) = two_windows();
    turn_with(&mut s, &mut win, &key(w), |s, _| crate::ui::role::set_menu(s, "b"));
    close(&mut s, w);
    assert!(!crate::ui::role::menu_open(&s), "it doesn't move to another window");
}

#[test]
fn a_reopen_whose_run_did_not_start_still_lands_unarchived_and_says_so_in_its_window() {
    use crate::ui::session_menu::{Done, settle};
    let (mut s, _, _, w) = two_windows();
    let rows: Vec<feed::catalog::Session> = ["a", "b"].iter().map(|id| serde_json::from_value(serde_json::json!({"id": id, "surface": "claude", "name": id, "status": "offline", "archived": *id == "b"})).unwrap()).collect();
    s.ov.live.take_sessions("2026-11-29T10:00:00Z", "e", 1, rows);
    s.sessions = s.ov.live.shared_sessions();
    assert!(crate::session(&s, "b").is_some_and(|x| x.archived));
    settle(&mut s, Done::Reopened("b".into(), feed::menu::Act::Reopen, Ok(Some("it's unarchived, but it couldn't start again: no Claude".into()))));
    within(&mut s, w, |s| assert_eq!(crate::ui::notice_here(s, false), Some("Reopening didn't finish: it's unarchived, but it couldn't start again: no Claude")));
    assert!(crate::session(&s, "b").is_some_and(|x| !x.archived));
}

#[test]
fn each_session_window_keeps_its_own_failure_until_it_is_dismissed_there() {
    use crate::ui::session_menu::{Done, settle};
    use feed::menu::Act;
    let (mut s, _, _, wb) = two_windows();
    let wa = open(&mut s, "a");
    settle(&mut s, Done::Acted("b".into(), Act::Pin(true), Err(refused("b refused"))));
    settle(&mut s, Done::Acted("a".into(), Act::Pin(true), Err(refused("a refused"))));
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::Home);
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    within(&mut s, wb, |s| assert_eq!(crate::ui::notice_here(s, false), Some("Pinning didn't work: b refused"), "a later failure elsewhere and moving around in main leave b's"));
    within(&mut s, wa, |s| assert_eq!(crate::ui::notice_here(s, false), Some("Pinning didn't work: a refused")));
    within(&mut s, wb, |s| crate::over::dismiss_window_notice(s, "b"));
    within(&mut s, wb, |s| assert_eq!(crate::ui::notice_here(s, false), None));
    within(&mut s, wa, |s| assert_eq!(crate::ui::notice_here(s, false), Some("Pinning didn't work: a refused"), "dismissing b's leaves a's"));
    close(&mut s, wa);
    let wa = open(&mut s, "a");
    within(&mut s, wa, |s| assert_eq!(crate::ui::notice_here(s, false), None, "a closed window takes its notice with it"));
}

#[test]
fn a_role_menu_open_in_one_window_moves_to_the_other_on_its_first_press() {
    let (mut s, _, _, w) = two_windows();
    within(&mut s, w, |s| crate::ui::role::set_menu(s, "b"));
    give(&mut s, Kind::RoleMenu, w);
    crate::ui::role::open_menu(&mut s, "b");
    assert!(crate::ui::role::menu_open(&s) && owner(&s, Kind::RoleMenu) == Some(MAIN), "pressed in main, it opens in main");
    crate::ui::role::open_menu(&mut s, "b");
    assert!(!crate::ui::role::menu_open(&s), "pressed again where it shows, it closes");
}

#[test]
fn a_moved_session_s_newer_failure_replaces_its_older_one_and_a_closed_window_gets_none() {
    use crate::ui::session_menu::{Done, settle};
    use feed::menu::Act;
    let (mut s, _, _, w) = two_windows();
    settle(&mut s, Done::Acted("b".into(), Act::Pin(true), Err(refused("old"))));
    s.rekeyed.insert("b".into(), "hb::b".into());
    rekeyed(&mut s, "b", "hb::b");
    settle(&mut s, Done::Acted("hb::b".into(), Act::Pin(true), Err(refused("new"))));
    within(&mut s, w, |s| assert_eq!(crate::ui::notice_here(s, false), Some("Pinning didn't work: new")));
    assert_eq!(s.ov.session_notices.len(), 1);
    close(&mut s, w);
    settle(&mut s, Done::Acted("hb::b".into(), Act::Pin(true), Err(refused("late"))));
    let w = open(&mut s, "hb::b");
    within(&mut s, w, |s| assert_eq!(crate::ui::notice_here(s, false), None, "a result after its window closed shows in main only"));
    assert_eq!(s.ov.notice.as_deref(), Some("Pinning didn't work: late"));
}

#[test]
fn closing_one_of_two_windows_a_move_merged_keeps_the_other_s_notice() {
    use crate::ui::session_menu::{Done, settle};
    use feed::menu::Act;
    let (mut s, _, _, w) = two_windows();
    let other = open(&mut s, "c");
    s.rekeyed.insert("c".into(), "b".into());
    rekeyed(&mut s, "c", "b");
    settle(&mut s, Done::Acted("b".into(), Act::Pin(true), Err(refused("no"))));
    close(&mut s, other);
    within(&mut s, w, |s| assert_eq!(crate::ui::notice_here(s, false), Some("Pinning didn't work: no")));
}

#[test]
fn two_windows_a_move_merges_show_the_newer_of_their_notices() {
    use crate::ui::session_menu::{Done, settle};
    use feed::menu::Act;
    let (mut s, _, _, w) = two_windows();
    let other = open(&mut s, "c");
    settle(&mut s, Done::Acted("b".into(), Act::Pin(true), Err(refused("first"))));
    settle(&mut s, Done::Acted("c".into(), Act::Pin(true), Err(refused("second"))));
    s.rekeyed.insert("c".into(), "b".into());
    rekeyed(&mut s, "c", "b");
    for win in [w, other] {
        within(&mut s, win, |s| assert_eq!(crate::ui::notice_here(s, false), Some("Pinning didn't work: second")));
    }
}

#[test]
fn a_process_or_goal_failure_started_in_main_shows_in_the_session_s_window() {
    use crate::ui::inspect::{Done, settle, start};
    use feed::inspect::{GoalAct, LifecycleAct};
    let (mut s, _, _, w) = two_windows();
    let ticket = start(&mut s, "b", Some(LifecycleAct::Restart));
    settle(&mut s, Done::Life("b".into(), ticket, LifecycleAct::Restart, false, MAIN, Err(refused("no Claude"))));
    within(&mut s, w, |s| assert!(crate::ui::notice_here(s, false).is_some_and(|n| n.ends_with("no Claude")), "{:?}", crate::ui::notice_here(s, false)));
    within(&mut s, w, |s| crate::over::dismiss_window_notice(s, "b"));
    let token = start(&mut s, "b", None);
    settle(&mut s, Done::Goal("b".into(), token, GoalAct::Pause, Err(refused("no goal"))));
    within(&mut s, w, |s| assert!(crate::ui::notice_here(s, false).is_some_and(|n| n.ends_with("no goal")), "{:?}", crate::ui::notice_here(s, false)));
}

#[test]
fn a_role_menu_left_open_on_another_session_neither_shows_nor_blocks_the_next_one() {
    let (mut s, _, _, _) = two_windows();
    crate::ui::role::set_menu(&mut s, "a");
    give(&mut s, Kind::RoleMenu, MAIN);
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("b"));
    s.hosts.connected(feed::catalog::Client::new("http://127.0.0.1:9", "t"));
    crate::ui::role::open_menu(&mut s, "a");
    assert_eq!(crate::ui::role::menu_session(&s), Some("a".into()), "pressed for a after moving away, it opens again instead of closing an unseen menu");
}

#[test]
fn a_role_menu_toggles_by_the_session_s_current_id_after_it_moves() {
    let (mut s, _, _, _) = two_windows();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("b"));
    crate::ui::role::set_menu(&mut s, "b");
    give(&mut s, Kind::RoleMenu, MAIN);
    s.rekeyed.insert("b".into(), "hb::b".into());
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("hb::b"));
    crate::ui::role::open_menu(&mut s, "hb::b");
    assert!(!crate::ui::role::menu_open(&s), "pressing its control again closes it");
}

#[test]
fn a_refused_lead_change_shows_in_the_session_s_window() {
    use crate::over::projects::{Job, settle};
    let (mut s, _, _, w) = two_windows();
    settle(&mut s, Job::SetLead { session: "b".into(), replace: false }, Err(refused("the project has no folder")));
    within(&mut s, w, |s| assert!(crate::ui::notice_here(s, false).is_some_and(|n| n.ends_with("the project has no folder")), "{:?}", crate::ui::notice_here(s, false)));
}

#[test]
fn a_problem_with_something_asked_in_a_session_window_shows_there() {
    let (mut s, _, _, w) = two_windows();
    within(&mut s, w, |s| crate::over::say_here(s, "Text size is still loading.".into()));
    within(&mut s, w, |s| assert_eq!(crate::ui::notice_here(s, false), Some("Text size is still loading.")));
    crate::over::say_here(&mut s, "From main".into());
    assert_eq!(crate::ui::notice_here(&s, true), Some("From main"));
}

#[test]
fn a_session_moved_in_a_window_keeps_its_pane_when_every_other_pane_is_held_open() {
    let mut s = app();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("main"));
    let ids: Vec<String> = (0..9).map(|i| format!("w{i}")).collect();
    for id in &ids {
        open(&mut s, id);
        crate::load_pane(&mut s, id);
    }
    crate::follow_rekeys(&mut s, HashMap::from([("w4".to_string(), "hb::w4".to_string())]));
    assert!(s.panes.contains_key("hb::w4"), "the moved session's pane isn't the one evicted to make room");
    assert!(s.windows.of("hb::w4").is_some(), "the window follows the move");
}

#[test]
fn shared_session_windows_draw_and_type_their_own_session() {
    let mut s = app();
    s.sessions = ["alpha-sess", "beta-sess", "gamma-sess"].iter().map(|id| serde_json::from_value(serde_json::json!({"id": id, "surface": "claude", "name": id, "status": "idle", "open": true})).unwrap()).collect::<Vec<_>>().into();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("alpha-sess"));
    let (b, c) = (show(&mut s, "beta-sess"), show(&mut s, "gamma-sess"));
    let env = rune::Env { system_dark: true, scale: 1.0 };
    let main = rune::AppSpec::<App> { poll: Some(crate::poll), ..rune::AppSpec::new("Agenthail", (1440.0, 900.0), crate::placeholder, crate::ui::view) };
    let mut rt = rune::App::new(main).init(crate::placeholder).turn_scope_with_key(on_enter, on_leave).headless_runtime((1440.0, 900.0), env);
    std::mem::swap(&mut rt.state, &mut s);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.shared_window_keys(), [key(b).as_str(), key(c).as_str()]);
    let tree = |rt: &mut rune::Runtime<App>, k: &str| rt.with_window(k, |w| { w.frame(1.0 / 60.0); w.a11y_json() }).expect("window open");
    let (tb, tc) = (tree(&mut rt, &key(b)), tree(&mut rt, &key(c)));
    assert!(tb.contains("beta-sess") && !tb.contains("gamma-sess"), "the first window draws its own session");
    assert!(tc.contains("gamma-sess") && !tc.contains("beta-sess"), "the second window draws its own session");
    rt.with_window(&key(b), |w| w.update(|s, _| typed(s, "only in beta"))).expect("window open");
    let draft = |rt: &mut rune::Runtime<App>, k: &str| rt.with_window(k, |w| { w.frame(1.0 / 60.0); let mut d = String::new(); w.update(|s, _| d = paste::draft(s)); d }).expect("window open");
    assert_eq!((draft(&mut rt, &key(b)), draft(&mut rt, &key(c))), ("only in beta".to_string(), String::new()), "typing in one window leaves the other's composer alone");
    assert_eq!((rt.state.windows.current(), rt.state.selected()), (MAIN, Some("alpha-sess")), "outside a turn the app is the main window's");
    assert_eq!(paste::draft(&rt.state), "");
    assert!(rt.request_close_window(&key(b)));
    assert_eq!(rt.shared_window_keys(), [key(c).as_str()]);
    assert!(!rt.state.windows.holds("beta-sess") && rt.state.windows.holds("gamma-sess"), "closing a window closes that window only");
}

#[test]
fn a_moved_ledger_rewrites_the_work_routes_of_a_session_window_and_its_history() {
    let mut s = app();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    crate::over::nav::send(&mut s, agenthail_ui::nav::Event::NewTab(agenthail_ui::nav::Route::Home));
    let main_tabs = crate::ui::tabs::saved(&s);
    let w = open(&mut s, "b");
    let (old, new) = (agenthail_ui::nav::WorkKey::new("shared:old", "W1"), agenthail_ui::nav::WorkKey::new("shared:new", "W1"));
    enter(&mut s, w);
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::Work { key: old.clone() });
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("b"));
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::Work { key: old });
    enter(&mut s, MAIN);
    crate::over::nav::ledgers_moved(&mut s, &HashMap::from([("shared:old".to_string(), "shared:new".to_string())]));
    enter(&mut s, w);
    assert_eq!(s.route(), Some(&agenthail_ui::nav::Route::Work { key: new.clone() }), "the window's work page follows its ledger");
    assert_eq!(s.chat().nav.state().back(), &[agenthail_ui::nav::Route::session("b"), agenthail_ui::nav::Route::Work { key: new }, agenthail_ui::nav::Route::session("b")], "and so does its history");
    assert_eq!(crate::ui::tabs::saved(&s), main_tabs, "the saved tabs stay the main window's while the chat window is current");
    enter(&mut s, MAIN);
    let saved: serde_json::Value = serde_json::from_str(&crate::over::layout::encode(&s)).unwrap();
    assert_eq!(saved["navTabs"], main_tabs, "and the layout saves the main window's tabs after the move");
}

#[test]
fn a_chat_shown_in_a_second_window_streams_like_the_open_chat_and_a_wait_is_armed_only_while_output_is_held() {
    let (mut s, _, _, _) = two_windows();
    let batch = |seq: u64| {
        let items: Vec<feed::Item> = serde_json::from_value(serde_json::json!([{"id": "r", "kind": "message", "role": "assistant", "text": format!("reply {seq}")}])).unwrap();
        feed::source::Message::Batch(feed::source::Batch { seq, events: items.into_iter().map(feed::wire::Event::Upsert).collect() })
    };
    let mut streams = Vec::new();
    for id in ["b", "c"] {
        let (tx, rx) = agenthail_ui::wake::channel();
        let mut pane = crate::transcript::Pane::new();
        (pane.live, pane.caught_up) = (Some(feed::source::Feed::new(rx).0), true);
        s.panes.insert(id.to_string(), pane);
        streams.push(tx);
    }
    let seqs = |s: &App| (s.panes["b"].transcript.seq, s.panes["c"].transcript.seq);
    let poll = |s: &mut App, t: f64| {
        agenthail_ui::wake::begin(agenthail_ui::wake::Window::Main);
        crate::streams::poll(s, t);
        agenthail_ui::wake::pending(agenthail_ui::wake::Window::Main).len()
    };
    streams.iter().for_each(|tx| tx.send(batch(1)).unwrap());
    assert_eq!(poll(&mut s, 10.0), 0);
    assert_eq!(seqs(&s), (1, 1), "output after a quiet spell lands at once");
    streams.iter().for_each(|tx| tx.send(batch(2)).unwrap());
    assert!(poll(&mut s, 10.05) > 0, "held output arms a wait");
    assert_eq!(seqs(&s), (2, 1), "the chat in the second window is on screen; the other waits its quarter second");
    assert_eq!(poll(&mut s, 10.3), 0, "nothing held, nothing armed");
    assert_eq!(seqs(&s), (2, 2));
    assert_eq!(poll(&mut s, 11.0), 0, "idle panes arm nothing");
}
