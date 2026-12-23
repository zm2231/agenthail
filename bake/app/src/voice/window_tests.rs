use feed::look::Wallpaper;
use rune::{AppSpec, Env, Runtime, col, text};
use rune_kit::KitCx;

use super::{Win, scenes, spec};
use agenthail_ui::theme;

const DT: f64 = 1.0 / 60.0;
const MAIN: (f32, f32) = (900.0, 1000.0);
const VOICE: (f32, f32) = (460.0, 620.0);

fn busy(_: &(), cx: &mut rune::Cx<()>) -> rune::El {
    page(cx)
}

fn page<S>(cx: &mut rune::Cx<S>) -> rune::El {
    crate::look::frame(cx, false, true, |cx, _| {
        let k = cx.kit();
        let mut page = col().w_full().h_full().child(crate::look::backdrop(false));
        let mut lines = col().absolute(40.0, 40.0).gap(10.0);
        for i in 0..34 {
            lines = lines.child(text(format!("Waiting on you · Next 2-minute phone run, line {i} of the busy window behind")).font(k.text(theme::TITLE)).color(theme::ink()));
        }
        page = page.child(lines);
        page
    })
}

fn main_window(dark: bool) -> Runtime<()> {
    let spec = AppSpec::<()> { fonts: rune_theme_opencode::FONTS, families: rune_theme_opencode::FAMILIES, ..AppSpec::new("Main", MAIN, || (), busy) };
    rune::App::new(spec).headless_runtime(MAIN, Env { system_dark: dark, scale: 1.0 })
}

fn voice_window(dark: bool, scene: &str) -> Runtime<Win> {
    let app = rune::App::new(spec()).window_options(rune::WindowOptions::default().transparent(true).resizable(true).visible(true)).srgb_blend(true);
    let mut rt = app.headless_runtime(VOICE, Env { system_dark: dark, scale: 1.0 });
    let (_, play) = scenes::SCENES.iter().find(|(name, _)| *name == scene).expect("the scene exists");
    rt.update(|w, _| {
        w.desk.client = None;
        play(w);
    });
    rt
}

fn desk(w: &Win, cx: &mut rune::Cx<Win>) -> rune::El {
    let back = page(cx);
    let front = super::view::view(w, cx);
    col().w_full().h_full().child(back).child(rune::el().absolute(220.0, 50.0).size(VOICE.0, MAIN.1 - 100.0).clip_rounded(10.0).child(front))
}

fn desktop(dark: bool, scene: &str) -> Runtime<Win> {
    let spec = AppSpec::<Win> { fonts: rune_theme_opencode::FONTS, families: rune_theme_opencode::FAMILIES, ..AppSpec::new("Desk", MAIN, Win::blank, desk) };
    let mut rt = rune::App::new(spec).srgb_blend(true).headless_runtime(MAIN, Env { system_dark: dark, scale: 1.0 });
    let (_, play) = scenes::SCENES.iter().find(|(name, _)| *name == scene).expect("the scene exists");
    rt.update(|w, _| play(w));
    rt
}

fn stripes() -> Wallpaper {
    let stops = vec![([0.9, 0.45, 0.2], 0.0), ([0.1, 0.4, 0.45], 0.33), ([0.95, 0.7, 0.35], 0.66), ([0.15, 0.25, 0.45], 1.0)];
    Wallpaper::Linear { angle: 30.0, stops }
}

#[test]
fn the_call_window_stays_solid_while_the_main_window_is_glass() {
    crate::look::hold_glass(stripes());
    for dark in [true, false] {
        let mut main = main_window(dark);
        let mut voice = voice_window(dark, "transferred");
        main.frame(DT);
        if dark {
            assert!(theme::paint().side.a < 1.0, "the main window draws glass in dark mode");
        }
        voice.frame(DT);
        let solid = theme::paint().side.a;
        if let Some(mut shots) = Shots::new() {
            shots.take(dark);
        }
        assert_eq!(solid, 1.0, "the call window paints its own solid background (dark: {dark})");
    }
}

struct Shots {
    gpu: rune::render::Gpu,
    renderer: rune::render::Renderer,
    dir: std::path::PathBuf,
}

impl Shots {
    fn new() -> Option<Shots> {
        let dir = std::path::PathBuf::from(std::env::var_os("AGENTHAIL_SHOT_DIR")?);
        let gpu = rune::render::Gpu::headless();
        let renderer = rune::render::Renderer::new(&gpu.device, rune::render::OFFSCREEN_FORMAT);
        Some(Shots { gpu, renderer, dir })
    }

    fn read<S>(&mut self, rt: &mut Runtime<S>, size: (f32, f32)) -> Vec<u8> {
        let target = rune::render::Offscreen::new(&self.gpu.device, size.0 as u32, size.1 as u32);
        self.renderer.render_runtime_to_offscreen(&self.gpu.device, &self.gpu.queue, &target, rt);
        target.read(&self.gpu.device)
    }

    fn take(&mut self, dark: bool) {
        for scene in ["transferred", "ready"] {
            let mut rt = desktop(dark, scene);
            rt.frame(DT);
            rt.frame(DT);
            let rgba = self.read(&mut rt, MAIN);
            let name = format!("{scene}-{}", if dark { "dark" } else { "light" });
            rune::render::write_png(&self.dir.join(format!("{name}.png")), MAIN.0 as u32, MAIN.1 as u32, &rgba).unwrap();
        }
    }
}

fn element(rt: &Runtime<Win>, key: &str) -> rune::ElementInfo {
    rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key} is on screen"))
}

#[test]
fn every_call_button_fits_the_default_window_and_the_window_is_one_surface() {
    for dark in [true, false] {
        let mut rt = voice_window(dark, "transferred");
        rt.update(|w, _| {
            w.fill_route("", "");
        });
        rt.frame(DT);
        rt.frame(DT);
        for key in ["voice-transfer", "voice-stop-target", "voice-mute", "voice-hangup"] {
            let [x, y, w, h] = element(&rt, key).rect;
            assert!(x >= 0.0 && x + w <= VOICE.0 - 19.5, "{key} ends at {} in a {}-wide window (dark: {dark})", x + w, VOICE.0);
            assert!(y >= 0.0 && y + h <= VOICE.1, "{key} is inside the window's height (dark: {dark})");
        }
        let [hx, hy, hw, _] = element(&rt, "voice-hangup").rect;
        let [mx, my, mw, _] = element(&rt, "voice-mute").rect;
        assert!((hx + hw - (VOICE.0 - 20.0)).abs() < 1.0, "Hang up sits at the right edge (dark: {dark})");
        assert!((my - hy).abs() < 1.0 && mx + mw < hx, "Mute sits just left of Hang up (dark: {dark})");
        for key in ["voice-body", "voice-controls"] {
            assert_eq!(element(&rt, key).fill.a, 0.0, "{key} shows the window's own surface (dark: {dark})");
        }
    }
}

#[test]
fn after_a_transfer_the_activity_line_follows_the_routed_session() {
    let mut rt = voice_window(true, "transferred");
    rt.update(|w, _| {
        w.take_shared();
        w.activity = Some(feed::voice::Activity { busy: true, state: Some("Working".into()), latest: Some("Running cargo test".into()) });
    });
    rt.frame(DT);
    assert_eq!(super::SHARED.with_borrow(|s| s.watched.clone()), "s-approver", "the window follows the routed session's transcript");
    assert_eq!(element(&rt, "voice-operator-state").text.as_deref(), Some("@approver · Working"));
    assert_eq!(element(&rt, "voice-operator-latest").text.as_deref(), Some("Running cargo test"));
    assert!(rt.elements().iter().all(|e| e.key.as_deref() != Some("voice-interrupt")), "interrupting the orchestrator is not offered for a routed session");

    let mut rt = voice_window(true, "operator-step");
    rt.update(|w, _| {
        w.take_shared();
    });
    rt.frame(DT);
    assert_eq!(super::SHARED.with_borrow(|s| s.watched.clone()), "operator");
    assert!(element(&rt, "voice-operator-state").text.as_deref().is_some_and(|t| t.starts_with("Orchestrator")));
}

#[test]
fn returning_to_the_orchestrator_moves_the_activity_line_back() {
    let mut rt = voice_window(true, "transferred");
    rt.update(|w, _| {
        w.take_shared();
        w.activity = Some(feed::voice::Activity { busy: false, state: None, latest: Some("Noted".into()) });
        if let Some(state) = w.call.state.as_mut() {
            state.target = None;
            state.target_label = None;
        }
        w.take_shared();
        assert!(w.activity.is_none(), "the routed session's words leave with the route");
    });
    rt.frame(DT);
    assert_eq!(super::SHARED.with_borrow(|s| s.watched.clone()), "operator");
    assert_eq!(element(&rt, "voice-operator-state").text.as_deref(), Some("Orchestrator"));
}

#[test]
fn a_stop_confirmed_for_one_session_never_stops_another() {
    use feed::voice::Stop;
    let mut rt = voice_window(true, "transferred");
    let asked = |rt: &Runtime<Win>| rt.elements().iter().any(|e| e.text.as_deref() == Some("Stop the selected chat's active turn?"));
    let mut confirmed = None;
    rt.update(|w, _| {
        w.take_shared();
        confirmed = w.call.stop_target();
        w.ask = confirmed.clone().map(super::Ask::StopTarget);
    });
    let confirmed: Stop = confirmed.expect("a routed call can be stopped");
    rt.frame(DT);
    assert!(asked(&rt), "the confirmation shows for the routed session");
    let others = [
        Stop { target: "s-other".into(), ..confirmed.clone() },
        Stop { route_move: confirmed.route_move - 2, ..confirmed.clone() },
        Stop { attempt: "an-earlier-call".into(), ..confirmed.clone() },
    ];
    for other in &others {
        rt.update(|w, _| w.ask = Some(super::Ask::StopTarget(other.clone())));
        rt.frame(DT);
        assert!(!asked(&rt), "a confirmation for {other:?} is not offered on {confirmed:?}");
        rt.update(|w, _| assert!(w.call.interrupt_target(other).is_empty(), "nothing is sent for {other:?}"));
    }
    rt.update(|w, _| {
        let sent = w.call.interrupt_target(&confirmed);
        let action = sent.iter().find_map(|e| match e {
            feed::voice::Effect::Fetch(job) => job.action.clone(),
            _ => None,
        });
        let action = action.expect("the stop is sent");
        assert_eq!(
            (action.attempt_id.as_deref(), action.target_id.as_deref(), action.route_move),
            (Some(confirmed.attempt.as_str()), Some("s-approver"), Some(confirmed.route_move)),
            "the stop names the call, session and route it was confirmed on"
        );
    });
}

fn click(rt: &mut Runtime<Win>, key: &str) {
    let [x, y, w, h] = element(rt, key).rect;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.frame(DT);
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_up(x, y);
    rt.frame(DT);
}

#[test]
fn the_transfer_button_names_and_routes_to_the_highlighted_session() {
    let mut rt = voice_window(true, "connected");
    rt.update(|w, _| scenes::roster(w));
    rt.frame(DT);
    click(&mut rt, "voice-route");
    rt.paste("sh");
    rt.frame(DT);
    rt.key(rune::KeyEvent { key: rune::Key::Down, mods: rune::Mods::default() });
    rt.frame(DT);
    let mut chosen = None;
    rt.update(|w, _| chosen = super::view::highlighted(w));
    let chosen = chosen.expect("typing shows the chat list with one highlighted");
    assert_ne!(chosen.id, "sh");
    let labels: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).filter(|t| t.starts_with("Transfer to")).collect();
    assert_eq!(labels, [format!("Transfer to {}", chosen.label())], "the button names the highlighted session, not the typed text");
    click(&mut rt, "voice-transfer");
    rt.update(|w, _| {
        assert_eq!(w.call.target, chosen.id, "the call goes where the button said");
        assert_eq!(w.route_edit.text.trim(), chosen.label(), "the field shows the chat's name");
        assert_eq!(w.typed_route(), chosen.id);
    });
}

#[test]
fn undoing_an_edit_to_a_picked_name_keeps_that_chat() {
    let mut rt = voice_window(true, "ready");
    rt.update(|w, _| scenes::roster(w));
    rt.frame(DT);
    let mut picked = None;
    rt.update(|w, _| {
        let pick = w.picks.first().cloned().unwrap();
        let mut twin = pick.clone();
        twin.id = "twin".into();
        w.picks.push(twin);
        w.route(&pick.id, &pick.label());
        picked = Some(pick);
    });
    let picked = picked.unwrap();
    rt.frame(DT);
    click(&mut rt, "voice-route");
    rt.key(rune::KeyEvent { key: rune::Key::End, mods: rune::Mods::default() });
    rt.paste("x");
    rt.frame(DT);
    rt.update(|w, _| assert!(w.picking.is_some()));
    rt.key(rune::KeyEvent { key: rune::Key::Backspace, mods: rune::Mods::default() });
    rt.frame(DT);
    rt.update(|w, _| {
        assert_eq!(w.route_edit.text.trim(), picked.label());
        assert!(super::view::highlighted(w).is_none(), "another chat of that name isn't picked instead");
        assert_eq!(w.typed_route(), picked.id);
        assert_eq!((w.call.target.as_str(), w.name.clone()), (picked.id.as_str(), picked.label()));
    });
}

#[test]
fn a_name_picked_before_does_not_come_back_once_the_route_was_cleared_or_changed() {
    for clear in ["menu", "typing", "leaving"] {
        let mut rt = voice_window(true, "ready");
        rt.update(|w, _| w.route("chat-a", "Builder"));
        rt.frame(DT);
        let typed = |rt: &mut Runtime<Win>, text: &str| {
            rt.update(|w, _| {
                w.route_edit = rune::TextEdit::new(text);
                w.sync_route();
            });
        };
        match clear {
            "menu" => rt.update(|w, _| w.route("", "")),
            "typing" => typed(&mut rt, ""),
            _ => {
                typed(&mut rt, "other");
                rt.update(|w, _| w.finish_typing());
            }
        };
        typed(&mut rt, "Builder");
        rt.update(|w, _| {
            assert_eq!(w.typed_route(), "Builder", "{clear}: the computer resolves it");
            assert_eq!(w.call.target, "Builder", "{clear}");
        });
    }
}

#[test]
fn the_call_button_names_and_calls_the_highlighted_session() {
    let mut rt = voice_window(true, "ready");
    rt.update(|w, _| scenes::roster(w));
    rt.frame(DT);
    click(&mut rt, "voice-route");
    rt.paste("sh");
    rt.frame(DT);
    rt.key(rune::KeyEvent { key: rune::Key::Down, mods: rune::Mods::default() });
    rt.frame(DT);
    let mut chosen = None;
    rt.update(|w, _| chosen = super::view::highlighted(w));
    let chosen = chosen.expect("typing shows the chat list with one highlighted");
    let call_label = |rt: &Runtime<Win>| rt.elements().into_iter().filter_map(|e| e.text).filter(|t| t.starts_with("Call ") || t == "Talk to orchestrator").collect::<Vec<_>>();
    assert_eq!(call_label(&rt), [format!("Call {}", chosen.label())]);
    rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: rune::Mods::default() });
    rt.frame(DT);
    assert_eq!(call_label(&rt), ["Call sh"], "with the list dismissed the button names the typed text");
    rt.key(rune::KeyEvent { key: rune::Key::Down, mods: rune::Mods::default() });
    rt.frame(DT);
    rt.key(rune::KeyEvent { key: rune::Key::Down, mods: rune::Mods::default() });
    rt.frame(DT);
    let mut chosen = None;
    rt.update(|w, _| chosen = super::view::highlighted(w));
    let chosen = chosen.expect("the list comes back");
    click(&mut rt, "voice-call");
    rt.update(|w, _| assert_eq!(w.call.target, chosen.id, "the call goes where the button said"));
}

#[test]
fn a_held_session_never_outlives_its_route_roster_or_call() {
    let transfer_labels = |rt: &Runtime<Win>| rt.elements().into_iter().filter_map(|e| e.text).filter(|t| t.starts_with("Transfer to") || t == "Return to orchestrator").collect::<Vec<_>>();
    let hold = |w: &mut Win| {
        let pick = w.picks.iter().find(|p| p.id == "builder").cloned().expect("the roster has the builder");
        w.route_edit = rune::TextEdit::new("sh");
        w.picking = None;
        w.held = Some((pick, w.call.attempt().map(str::to_string)));
    };

    let mut rt = voice_window(true, "connected");
    rt.update(|w, _| {
        scenes::roster(w);
        hold(w);
    });
    rt.frame(DT);
    assert_eq!(transfer_labels(&rt), ["Transfer to @builder"], "a pick highlighted before the field lost focus still names the button");
    rt.update(|w, _| w.route("", ""));
    rt.frame(DT);
    assert_eq!(transfer_labels(&rt), Vec::<String>::new(), "an explicit route to the orchestrator drops the held pick");
    rt.update(|w, _| assert!(super::view::highlighted(w).is_none()));

    rt.update(|w, _| hold(w));
    let mut full = Vec::new();
    rt.update(|w, _| full = w.picks.clone());
    super::SHARED.with_borrow_mut(|s| {
        s.picks.retain(|p| p.id != "builder");
        s.version += 1;
    });
    rt.update(|w, _| {
        w.take_shared();
    });
    rt.frame(DT);
    assert_eq!(transfer_labels(&rt), ["Transfer to sh"], "a session that left the roster is not offered");
    super::SHARED.with_borrow_mut(|s| {
        s.picks = full.clone();
        s.version += 1;
    });
    rt.update(|w, _| {
        w.take_shared();
    });
    rt.frame(DT);
    assert_eq!(transfer_labels(&rt), ["Transfer to sh"], "a session that comes back is not chosen again without a new pick");

    rt.update(|w, _| {
        hold(w);
        if let Some((pick, _)) = w.held.as_mut() {
            pick.group = feed::voice::LEADS;
        }
    });
    rt.frame(DT);
    assert_eq!(transfer_labels(&rt), ["Transfer to sh"], "a pick whose place or name in the roster changed is not offered under its old label");

    rt.update(|w, _| {
        scenes::roster(w);
        hold(w);
        if let Some((_, attempt)) = w.held.as_mut() {
            *attempt = Some("an-earlier-call".into());
        }
    });
    rt.frame(DT);
    assert_eq!(transfer_labels(&rt), ["Transfer to sh"], "a pick held in another call is not offered");
}

#[test]
fn clearing_the_route_closes_the_list_so_the_button_returns_to_the_orchestrator() {
    let mut rt = voice_window(true, "transferred");
    rt.update(|w, _| {
        scenes::roster(w);
        w.route_edit = rune::TextEdit::new("");
    });
    rt.frame(DT);
    click(&mut rt, "voice-route");
    rt.paste("sh");
    rt.frame(DT);
    for _ in 0..2 {
        rt.key(rune::KeyEvent { key: rune::Key::Backspace, mods: rune::Mods::default() });
        rt.frame(DT);
    }
    rt.update(|w, _| {
        assert_eq!(w.route_edit.text, "");
        assert!(super::view::highlighted(w).is_none(), "an empty field highlights no session");
    });
    let labels: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).filter(|t| t.starts_with("Transfer to") || t == "Return to orchestrator").collect();
    assert_eq!(labels, ["Return to orchestrator"]);
}

fn texts(rt: &Runtime<Win>) -> Vec<(String, f32)> {
    rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text.map(|t| (t, e.rect[1]))).collect()
}

fn y_of(rt: &Runtime<Win>, starts: &str) -> f32 {
    texts(rt).into_iter().find(|(t, _)| t.starts_with(starts)).unwrap_or_else(|| panic!("{starts} is on screen")).1
}

const EMPTY: &str = "What would you like to work on?";

#[test]
fn a_live_call_never_shows_the_empty_prompt() {
    for scene in ["live-before-words", "second-call-connecting"] {
        let mut rt = voice_window(true, scene);
        rt.frame(DT);
        rt.update(|w, _| assert!(w.call.has_local_call(), "{scene} is a live call"));
        assert!(texts(&rt).iter().all(|(t, _)| t != EMPTY), "{scene}: no empty-state prompt during a call");
    }
    let mut rt = voice_window(true, "ready");
    rt.frame(DT);
    assert!(texts(&rt).iter().any(|(t, _)| t == EMPTY), "before any call the prompt still shows");
}

#[test]
fn a_second_call_keeps_the_first_calls_lines_above_a_divider() {
    let mut rt = voice_window(true, "second-call-connecting");
    rt.frame(DT);
    let first = y_of(&rt, "What is the builder working on?");
    let divider = y_of(&rt, "New call");
    assert!(first < divider, "the earlier call's lines stay above the new call's divider while it connects");
    let mut rt = voice_window(true, "second-call");
    rt.frame(DT);
    let (first, divider, now) = (y_of(&rt, "What is the builder working on?"), y_of(&rt, "New call"), y_of(&rt, "Hi again"));
    assert!(first < divider && divider < now, "first call, then the divider, then the new call: {first} {divider} {now}");
    assert_eq!(texts(&rt).iter().filter(|(t, _)| t.starts_with("New call")).count(), 1);
}

#[test]
fn the_hang_up_note_sits_under_hang_up_and_the_body_has_no_call_id() {
    for scene in ["connected", "picker", "transferred"] {
        let mut rt = voice_window(true, scene);
        rt.frame(DT);
        rt.frame(DT);
        let hangup = element(&rt, "voice-hangup").rect;
        let note = element(&rt, "voice-hangup-note").rect;
        assert!(note[1] >= hangup[1] + hangup[3], "{scene}: the note {note:?} is below Hang up {hangup:?}");
        assert!((note[0] + note[2] - (hangup[0] + hangup[2])).abs() < 1.0, "{scene}: the note ends where Hang up ends");
        if let Some(typed) = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("voice-type")) {
            assert!(note[1] + note[3] <= typed.rect[1], "{scene}: the note sits above the type field, not under it");
        }
        assert!(rt.elements().iter().all(|e| !e.text.as_deref().is_some_and(|t| t.starts_with("Call ID"))), "{scene}: the call ID lives in Voice details only");
    }
}

#[test]
fn call_window_shots() {
    let Some(mut shots) = Shots::new() else { return };
    for dark in [true, false] {
        for scene in ["connected", "picker", "transferred", "second-call", "live-before-words"] {
            let mut rt = voice_window(dark, scene);
            rt.frame(DT);
            rt.frame(DT);
            let rgba = shots.read(&mut rt, VOICE);
            let name = format!("voice-{scene}-{}.png", if dark { "dark" } else { "light" });
            rune::render::write_png(&shots.dir.join(name), VOICE.0 as u32, VOICE.1 as u32, &rgba).unwrap();
        }
    }
}

#[test]
fn closing_hides_the_window_while_a_call_runs_and_closes_it_when_idle() {
    use super::window::Hidden;
    use rune::CloseResponse;
    let close = |rt: &mut Runtime<Win>| {
        let mut hid = false;
        let mut answer = CloseResponse::Close;
        rt.update(|w, _| answer = super::window::answer_close(w, Some(|| hid = true)));
        (answer, hid)
    };
    for scene in ["connected", "transferred", "speaking"] {
        let mut rt = voice_window(true, scene);
        rt.frame(DT);
        let (answer, hid) = close(&mut rt);
        assert!(matches!(answer, CloseResponse::Defer) && hid, "{scene}: closing hides the window and keeps the call");
        rt.update(|w, _| {
            assert!(w.call.has_local_call() && !w.call.closed(), "{scene}: the call is untouched");
            assert_eq!(super::window::while_hidden(w), Some(Hidden::Keep), "{scene}: a hidden window with a live call stays");
            let effects = w.call.hangup();
            w.run(effects);
            assert_eq!(super::window::while_hidden(w), Some(Hidden::Keep), "{scene}: it stays while the hangup is unconfirmed by the host");
        });
        super::window::HIDDEN.set(false);
        let (answer, hid) = close(&mut rt);
        assert!(matches!(answer, CloseResponse::Defer) && hid, "{scene}: closing a reopened window while the hangup is pending hides it again");
        super::window::HIDDEN.set(false);
    }
    for scene in ["ready", "host-ended", "denied"] {
        let mut rt = voice_window(true, scene);
        rt.frame(DT);
        let (answer, hid) = close(&mut rt);
        assert!(matches!(answer, CloseResponse::Close) && !hid, "{scene}: with no call the window closes");
        super::window::HIDDEN.set(true);
        rt.update(|w, _| assert_eq!(super::window::while_hidden(w), Some(Hidden::Close), "{scene}: a hidden window whose call is over goes"));
        super::window::HIDDEN.set(false);
    }
    let mut rt = voice_window(true, "unconfirmed");
    rt.frame(DT);
    super::window::HIDDEN.set(true);
    rt.update(|w, _| assert_eq!(super::window::while_hidden(w), Some(Hidden::Reveal), "a hangup the host didn't confirm brings the window back for Hang up again"));
    rt.update(|w, tx| super::window::seen(w, true, tx));
    rt.update(|w, _| assert_eq!(super::window::while_hidden(w), None, "any way the window comes back on screen clears the hidden mark"));
    rt.update(|w, tx| super::window::seen(w, false, tx));
    rt.update(|w, _| assert_eq!(super::window::while_hidden(w), None, "going off screen some other way is not a hide"));
    let mut rt = voice_window(true, "connected");
    rt.update(|w, _| {
        let answer = super::window::answer_close(w, None::<fn()>);
        assert!(matches!(answer, CloseResponse::Close), "a window the app can't hide closes as before");
    });
}

#[test]
fn a_kept_line_from_an_earlier_call_offers_no_send() {
    let mut rt = voice_window(true, "routed");
    rt.frame(DT);
    rt.update(|w, _| {
        let attempt = w.call.attempt().expect("a live call").to_string();
        let target = w.call.state.as_ref().and_then(|s| s.target.as_ref()).map(|t| t.id.clone()).expect("a routed call");
        let held = feed::voice::KeptLine { message: "voice-transcript:2".into(), target };
        assert!(super::view::sendable(w, &attempt, &held), "this call's kept line can be sent on");
        assert!(!super::view::sendable(w, "an-earlier-call", &held), "an earlier call's kept line can't: the daemon only holds this call's");
    });
}
