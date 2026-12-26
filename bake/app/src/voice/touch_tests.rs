use std::collections::BTreeSet;

use rune::{AppSpec, DisplayFeature, DisplayFeatureOrientation, DisplayFeatureState, Env, Runtime};

use super::*;
use crate::voice::{At, scenes};

const DT: f64 = 1.0 / 60.0;
const PHONE: (f32, f32) = (402.0, 874.0);
const COVER: (f32, f32) = (466.0, 678.0);
const COVER_SIDEWAYS: (f32, f32) = (678.0, 466.0);
const UPRIGHT: (f32, f32) = (669.0, 951.0);
const SIDEWAYS: (f32, f32) = (951.0, 669.0);
const TOP: f32 = 54.0;
const FOOT: f32 = 34.0;
const KEYBOARD: f32 = 250.0;

fn alone(test: &str) -> bool {
    crate::loop_tests::alone(&format!("voice::touch::tests::{test}"))
}

fn settle(rt: &mut Runtime<Win>) {
    for _ in 0..40 {
        rt.frame(DT);
    }
}

fn opened(size: (f32, f32), scene: &str) -> Runtime<Win> {
    form::follow_width();
    let mut rt = rune::App::new(crate::voice::spec()).headless_runtime(size, Env { system_dark: true, scale: 1.0 });
    rt.set_safe_area([TOP, 0.0, FOOT, 0.0]);
    play(&mut rt, scene, false);
    rt
}

fn play(rt: &mut Runtime<Win>, scene: &str, away: bool) {
    let (_, play) = scenes::SCENES.iter().find(|(name, _)| *name == scene).expect("the scene exists");
    rt.update(|w, _| {
        *w = Win::blank();
        w.desk.client = None;
        play(w);
        w.at = Some(At { computer: "studio".into(), away });
        w.call.computer = "studio".into();
    });
    settle(rt);
}

fn rect(rt: &Runtime<Win>, key: &str) -> Option<[f32; 4]> {
    rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).map(|e| e.rect)
}

fn says(rt: &Runtime<Win>, words: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(words)))
}

fn types(rt: &Runtime<Win>) -> bool {
    ["voice-type", "voice-route"].iter().any(|field| rect(rt, field).is_some())
}

fn press(rt: &mut Runtime<Win>, key: &str) {
    let [x, y, w, h] = rect(rt, key).unwrap_or_else(|| panic!("{key} is on screen"));
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn bend(rt: &mut Runtime<Win>, size: (f32, f32), across: bool) -> (f32, f32) {
    let middle = if across { size.1 } else { size.0 } / 2.0;
    let (from, to) = (middle - 10.0, middle + 10.0);
    let (bounds, way) = if across { ([0.0, from, size.0, 20.0], DisplayFeatureOrientation::Horizontal) } else { ([from, 0.0, 20.0, size.1], DisplayFeatureOrientation::Vertical) };
    rt.set_display_features([DisplayFeature::fold(bounds, way, DisplayFeatureState::HalfOpened)]);
    settle(rt);
    (from, to)
}

const ALWAYS: [&str; 2] = ["voice-close", "voice-menu"];
const DOCK: [&str; 8] = ["voice-call", "voice-mute", "voice-hangup", "voice-hangup-again", "voice-type", "voice-send", "voice-ask-yes", "voice-ask-cancel"];

fn faults(rt: &mut Runtime<Win>, what: &str, foot: f32) -> BTreeSet<String> {
    let (wide, high) = rt.viewport();
    let mut found = BTreeSet::new();
    for key in ALWAYS {
        if rect(rt, key).is_none() {
            found.insert(format!("{what}: {key} is missing"));
        }
    }
    for key in ALWAYS.into_iter().chain(DOCK) {
        if let Some([x, y, w, h]) = rect(rt, key)
            && (x < 0.0 || x + w > wide || y < TOP - 0.5 || y + h > high - foot + 0.5)
        {
            found.insert(format!("{what}: {key} is outside the free part of the screen, {x},{y} {w}x{h}"));
        }
    }
    for _ in 0..4 {
        for e in rt.elements().into_iter().filter(|e| !e.exiting && e.rect[2] > 0.0 && e.rect[3] > 0.0) {
            let [x, _, w, h] = e.rect;
            let named = e.label.clone().or_else(|| e.text.clone()).unwrap_or_default();
            if named.is_empty() {
                continue;
            }
            if x < -0.5 || x + w > wide + 0.5 {
                found.insert(format!("{what}: {named:?} runs off the side, {}..{}", x.round(), (x + w).round()));
            }
            if ["button", "link", "menuitem"].contains(&&*e.role) && (h < TARGET - 0.5 || w < TARGET - 0.5) {
                found.insert(format!("{what}: {named:?} is {}x{}", w.round(), h.round()));
            }
            if e.text.is_some() && w < 90.0 && h > 60.0 {
                found.insert(format!("{what}: {named:?} is squeezed to {}x{}", w.round(), h.round()));
            }
        }
        rt.wheel(wide * 0.25, TOP + 90.0, 400.0);
        settle(rt);
    }
    found
}

#[test]
fn every_call_fits_every_phone_with_buttons_big_enough_for_a_finger() {
    if !alone("every_call_fits_every_phone_with_buttons_big_enough_for_a_finger") {
        return;
    }
    let mut rt = opened(PHONE, "ready");
    let mut found = BTreeSet::new();
    for size in [PHONE, COVER, COVER_SIDEWAYS, UPRIGHT, SIDEWAYS] {
        rt.set_viewport(size, 1.0);
        for keyboard in [0.0, KEYBOARD] {
            rt.set_keyboard_inset(keyboard);
            for (scene, _) in scenes::SCENES {
                for away in [false, true] {
                    play(&mut rt, scene, away);
                    if keyboard > 0.0 && !types(&rt) {
                        continue;
                    }
                    let what = format!("{scene} on {}x{}, keyboard {keyboard}, away {away}", size.0, size.1);
                    found.extend(faults(&mut rt, &what, f32::max(keyboard, FOOT)));
                }
            }
        }
    }
    assert!(found.is_empty(), "{} faults\n{}", found.len(), found.into_iter().take(40).collect::<Vec<_>>().join("\n"));
}

#[test]
fn a_bent_phone_keeps_the_call_off_the_crease_and_every_button_in_reach() {
    if !alone("a_bent_phone_keeps_the_call_off_the_crease_and_every_button_in_reach") {
        return;
    }
    let mut rt = opened(UPRIGHT, "ready");
    let mut found = BTreeSet::new();
    for (size, across) in [(UPRIGHT, true), (UPRIGHT, false), (SIDEWAYS, true), (SIDEWAYS, false)] {
        rt.set_viewport(size, 1.0);
        let (from, to) = bend(&mut rt, size, across);
        for keyboard in [0.0, KEYBOARD] {
            rt.set_keyboard_inset(keyboard);
            for (scene, _) in scenes::SCENES {
                play(&mut rt, scene, false);
                if keyboard > 0.0 && !types(&rt) {
                    continue;
                }
                let what = format!("{scene} bent on {}x{}, across {across}, keyboard {keyboard}", size.0, size.1);
                found.extend(faults(&mut rt, &what, f32::max(keyboard, FOOT)));
                let end = if across { size.0 } else { size.1 };
                for at in (0..).map(|i| i as f32 * 8.0).take_while(|at| *at < end) {
                    for line in [from + 0.5, to - 0.5] {
                        let (x, y) = if across { (at, line) } else { (line, at) };
                        found.extend(rt.elements_at(x, y).into_iter().map(|e| e.path().to_string()).filter(|p| p.contains("voice-window/") && !p.ends_with("-shade")).map(|p| format!("{what}: {p} is on the crease")));
                    }
                }
            }
        }
    }
    assert!(found.is_empty(), "{} faults\n{}", found.len(), found.into_iter().take(40).collect::<Vec<_>>().join("\n"));
}

#[test]
fn a_call_on_another_computer_names_it_and_offers_no_other_chat() {
    if !alone("a_call_on_another_computer_names_it_and_offers_no_other_chat") {
        return;
    }
    let mut rt = opened(PHONE, "routed");
    assert!(says(&rt, "On studio") && !says(&rt, "This call is on"));
    press(&mut rt, "voice-menu");
    assert!(rect(&rt, "voice-timeline").is_some() && rect(&rt, "voice-reroute").is_some());
    play(&mut rt, "routed", true);
    assert!(says(&rt, "On studio") && says(&rt, "This call is on studio. Hang up to call from"));
    press(&mut rt, "voice-menu");
    assert!(rect(&rt, "voice-timeline").is_none() && rect(&rt, "voice-reroute").is_none() && rect(&rt, "voice-routing").is_none() && rect(&rt, "voice-new").is_none());
    for key in ["voice-mute", "voice-hangup", "voice-type"] {
        assert!(rect(&rt, key).is_some(), "{key} still works for the running call");
    }
}

#[test]
fn choosing_another_chat_in_a_call_shows_the_field_only_when_asked() {
    if !alone("choosing_another_chat_in_a_call_shows_the_field_only_when_asked") {
        return;
    }
    let mut rt = opened(PHONE, "connected");
    rt.update(|w, _| scenes::roster(w));
    assert!(rect(&rt, "voice-route").is_none());
    press(&mut rt, "voice-menu");
    press(&mut rt, "voice-reroute");
    press(&mut rt, "voice-route");
    rt.paste("sh");
    settle(&mut rt);
    let row = rect(&rt, "voice-pick-shop-lead").expect("the lead is offered");
    assert!(row[3] >= TARGET);
    press(&mut rt, "voice-pick-shop-lead");
    assert!(rect(&rt, "voice-transfer").is_some());
    assert_eq!(rt.state.offer.as_ref().map(|(id, _)| id.as_str()), Some("shop-lead"));
}

#[test]
fn choosing_a_chat_keeps_the_field_its_matches_and_the_whole_call_button_in_view() {
    if !alone("choosing_a_chat_keeps_the_field_its_matches_and_the_whole_call_button_in_view") {
        return;
    }
    for size in [PHONE, COVER, UPRIGHT] {
        let mut rt = opened(size, "ready");
        rt.update(|w, _| {
            scenes::roster(w);
            for pick in &mut w.picks {
                pick.title = "The phone and folding phone layout audit for the installed app, first and second pass".into();
            }
        });
        press(&mut rt, "voice-route");
        rt.set_safe_area([TOP, 0.0, KEYBOARD, 0.0]);
        settle(&mut rt);
        rt.paste("s");
        settle(&mut rt);
        rt.paste("h");
        settle(&mut rt);
        assert_eq!(rt.state.route_edit.text, "sh", "{size:?}: typing carries on once matches show");
        let header = rect(&rt, "voice-header").unwrap();
        let field = rect(&rt, "voice-route").unwrap();
        assert!(field[1] >= header[1] + header[3], "{size:?}: the field {field:?} is under the header {header:?}");
        let call = rect(&rt, "voice-call").unwrap();
        let first = rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("voice-pick-"))).map(|e| e.rect).next().unwrap();
        assert!(first[1] >= field[1] + field[3] && first[1] + TARGET <= call[1], "{size:?}: the first match {first:?} is not above {call:?}");
        let label = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.starts_with("Call The phone"))).expect("the button names the chat").rect;
        assert!(label[0] >= call[0] && label[0] + label[2] <= call[0] + call[2], "{size:?}: {label:?} runs out of {call:?}");
        assert!(says(&rt, "The phone"), "{size:?}: the header names whom the button calls");
        let pick = rt.elements().into_iter().filter_map(|e| e.key).find(|k| k.starts_with("voice-pick-")).unwrap();
        press(&mut rt, &pick);
        let chosen = rt.state.route_edit.text.clone();
        rt.paste("x");
        settle(&mut rt);
        assert_eq!(rt.state.route_edit.text, chosen, "{size:?}: choosing a chat ends typing");
        rt.set_safe_area([TOP, 0.0, FOOT, 0.0]);
        settle(&mut rt);
        let (field, call) = (rect(&rt, "voice-route").unwrap(), rect(&rt, "voice-call").unwrap());
        assert!(field[1] >= header[1] + header[3] && field[1] + field[3] <= call[1], "{size:?}: the chosen chat {field:?} is out of view");
    }
}

#[test]
fn starting_a_new_conversation_is_confirmed_where_the_call_button_was() {
    if !alone("starting_a_new_conversation_is_confirmed_where_the_call_button_was") {
        return;
    }
    let mut rt = opened(PHONE, "ready");
    press(&mut rt, "voice-menu");
    press(&mut rt, "voice-new");
    assert!(rect(&rt, "voice-ask-yes").is_some() && rect(&rt, "voice-call").is_none() && !types(&rt));
    press(&mut rt, "voice-ask-cancel");
    assert!(rect(&rt, "voice-ask-yes").is_none() && rect(&rt, "voice-call").is_some() && types(&rt));
}

#[test]
fn a_tap_anywhere_on_a_field_starts_typing_in_it() {
    if !alone("a_tap_anywhere_on_a_field_starts_typing_in_it") {
        return;
    }
    for (scene, field) in [("connected", "voice-type"), ("ready", "voice-route")] {
        for low in [false, true] {
            let mut rt = opened(PHONE, scene);
            let [x, y, w, h] = rect(&rt, field).unwrap();
            assert!(h >= TARGET && w > 200.0, "{field} is {w}x{h}");
            let (x, y) = if low { (x + w - 4.0, y + h - 4.0) } else { (x + 4.0, y + 4.0) };
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            settle(&mut rt);
            rt.paste("hello");
            settle(&mut rt);
            let words = if field == "voice-type" { &rt.state.typed.text } else { &rt.state.route_edit.text };
            assert_eq!(words, "hello", "{field} low {low}");
        }
    }
}

#[test]
fn the_newest_words_stay_above_the_controls_while_typing() {
    if !alone("the_newest_words_stay_above_the_controls_while_typing") {
        return;
    }
    for size in [PHONE, COVER, UPRIGHT] {
        let mut rt = opened(size, "routed");
        for keyboard in [0.0, KEYBOARD] {
            rt.set_keyboard_inset(keyboard);
            settle(&mut rt);
            let dock = rect(&rt, "voice-controls").unwrap();
            let words = rt.elements().into_iter().find(|e| e.text.as_deref() == Some("Tell me when it finishes.")).expect("the last words are shown").rect;
            assert!(words[1] > TOP + TARGET && words[1] + words[3] <= dock[1], "{size:?} keyboard {keyboard}: {words:?} above {dock:?}");
        }
    }
}

#[test]
fn why_a_call_ended_is_in_view_however_much_was_said() {
    if !alone("why_a_call_ended_is_in_view_however_much_was_said") {
        return;
    }
    for size in [PHONE, COVER, COVER_SIDEWAYS, UPRIGHT, SIDEWAYS] {
        let mut rt = opened(size, "routed");
        rt.update(|w, _| {
            w.call.peer("connection", "failed", 9.0);
        });
        settle(&mut rt);
        let [_, y, _, h] = rect(&rt, "voice-error").expect("the reason is shown");
        let [_, below, _, _] = rect(&rt, "voice-body").unwrap();
        assert!(says(&rt, "Audio disconnected") && y > TOP + TARGET && y + h <= below, "{size:?}: {y} {h} above {below}");
    }
}

#[test]
fn a_short_screen_with_the_keyboard_up_still_says_why_a_call_failed() {
    if !alone("a_short_screen_with_the_keyboard_up_still_says_why_a_call_failed") {
        return;
    }
    for scene in ["routed", "ready"] {
        let mut rt = opened(COVER_SIDEWAYS, scene);
        rt.set_safe_area([20.0, 0.0, 20.0, 0.0]);
        rt.set_keyboard_inset(KEYBOARD);
        rt.update(|w, _| {
            if w.call.has_local_call() {
                w.call.peer("connection", "failed", 9.0);
            } else {
                w.call.mic_denied = true;
            }
        });
        settle(&mut rt);
        let [_, y, _, h] = rect(&rt, "voice-reason").expect("the header says why");
        let reason = if scene == "routed" { "Audio disconnected" } else { "Microphone access is off" };
        assert!(says(&rt, reason) && y >= 20.0 && y + h <= COVER_SIDEWAYS.1 - KEYBOARD, "{scene}: {y} {h}");
        rt.set_keyboard_inset(0.0);
        settle(&mut rt);
        assert!(rect(&rt, "voice-reason").is_none() && rect(&rt, "voice-trouble").is_some(), "{scene}: with room, the whole reason is pinned under the header");
    }
}

#[test]
fn a_call_shows_the_conversation_and_keeps_every_other_action_in_one_menu() {
    if !alone("a_call_shows_the_conversation_and_keeps_every_other_action_in_one_menu") {
        return;
    }
    let mut rt = opened(PHONE, "connected");
    rt.update(|w, _| w.activity = Some(feed::voice::Activity { busy: true, state: Some("Working".into()), latest: None }));
    settle(&mut rt);
    assert!(says(&rt, "Orchestrator · Working"), "one line says who and whether they work");
    for key in ["voice-interrupt", "voice-timeline", "voice-reroute", "voice-details-toggle", "voice-new", "voice-operator"] {
        assert!(rect(&rt, key).is_none(), "{key} is in the menu only");
    }
    press(&mut rt, "voice-menu");
    press(&mut rt, "voice-interrupt");
    assert!(rect(&rt, "voice-ask-yes").is_some() && rect(&rt, "voice-hangup").is_some(), "it asks first and Hang up stays");
    press(&mut rt, "voice-ask-cancel");
    press(&mut rt, "voice-menu");
    press(&mut rt, "voice-details-toggle");
    assert!(rect(&rt, "voice-details").is_some());
    play(&mut rt, "routed", false);
    press(&mut rt, "voice-menu");
    press(&mut rt, "voice-stop-target");
    assert!(says(&rt, "Stop the selected chat's active turn?") && rect(&rt, "voice-hangup").is_some());
}

#[test]
fn mute_and_hang_up_are_filled_and_forty_eight_points_tall() {
    if !alone("mute_and_hang_up_are_filled_and_forty_eight_points_tall") {
        return;
    }
    let rt = opened(COVER, "connected");
    let at = |key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap();
    let (mute, hang_up) = (at("voice-mute"), at("voice-hangup"));
    assert!(mute.rect[3] >= 48.0 && hang_up.rect[3] >= 48.0 && mute.rect[2] >= 100.0);
    assert_eq!(hang_up.fill, theme::fail());
    assert!(mute.fill.a > 0.1);
}

#[test]
fn a_computer_that_cannot_be_reached_is_named_once_and_only_typing_stops() {
    if !alone("a_computer_that_cannot_be_reached_is_named_once_and_only_typing_stops") {
        return;
    }
    let mut rt = opened(PHONE, "connected");
    rt.update(|w, _| w.call.connection_error = Some("Reconnecting: os error 61".into()));
    settle(&mut rt);
    let said = rt.elements().into_iter().filter(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains("Reconnecting"))).count();
    assert!(said == 1 && says(&rt, "Reconnecting to studio…") && !says(&rt, "os error"));
    press(&mut rt, "voice-type");
    rt.paste("hello");
    settle(&mut rt);
    assert_eq!(rt.state.typed.text, "");
    press(&mut rt, "voice-mute");
    assert!(rt.state.call.muted);
    press(&mut rt, "voice-hangup");
    assert!(!rt.state.call.has_local_call());
}

#[test]
fn a_call_that_ended_says_so_with_its_reason_once_even_while_the_computer_is_gone() {
    if !alone("a_call_that_ended_says_so_with_its_reason_once_even_while_the_computer_is_gone") {
        return;
    }
    let mut rt = opened(PHONE, "connected");
    rt.update(|w, _| {
        w.call.peer("connection", "failed", 1.0);
        w.call.connection_error = Some("Reconnecting: os error 61".into());
    });
    settle(&mut rt);
    rt.update(|w, _| w.call.expire(100.0));
    settle(&mut rt);
    let said = |rt: &Runtime<Win>, words: &str| rt.elements().into_iter().filter(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(words))).count();
    assert_eq!((said(&rt, "Call ended"), said(&rt, "Audio disconnected"), said(&rt, "Reconnecting")), (1, 1, 0));
    assert!(says(&rt, "studio can't be reached right now.") && rect(&rt, "voice-hangup-again").is_none());
}

#[test]
fn a_computer_that_still_has_the_last_call_offers_to_hang_up_again() {
    if !alone("a_computer_that_still_has_the_last_call_offers_to_hang_up_again") {
        return;
    }
    for size in [PHONE, COVER, UPRIGHT, SIDEWAYS] {
        let mut rt = opened(size, "still-held");
        assert!(says(&rt, "still has the last call. Hang up again before you call it."), "{size:?}");
        assert!(rect(&rt, "voice-call").is_none() && !types(&rt), "{size:?}");
        let again = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("voice-hangup-again")).unwrap();
        assert!(again.rect[3] >= 48.0 && again.rect[2] >= 200.0 && again.fill == theme::fail(), "{size:?}: {:?}", again.rect);
        press(&mut rt, "voice-hangup-again");
        assert!(rt.state.call.working() && rt.state.call.can_hang_up_again(), "{size:?}: it is asked again");
    }
}

#[test]
fn a_page_without_a_call_starts_at_its_top_on_one_left_edge() {
    if !alone("a_page_without_a_call_starts_at_its_top_on_one_left_edge") {
        return;
    }
    for size in [PHONE, COVER, COVER_SIDEWAYS, UPRIGHT, SIDEWAYS] {
        for scene in ["ready", "denied"] {
            let rt = opened(size, scene);
            let words = |starts: &str| rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.starts_with(starts))).unwrap_or_else(|| panic!("{starts} is on screen")).rect;
            let [x, y, _, h] = words("What would you like");
            let header = rect(&rt, "voice-header").unwrap();
            let dock = rect(&rt, "voice-controls").unwrap();
            assert!(y >= header[1] + header[3] && (size == COVER_SIDEWAYS || y + h <= dock[1]), "{size:?} {scene}: the heading at {y}");
            for edge in [words("Talk to the orchestrator, or")[0], words("Who to call")[0], rect(&rt, "voice-route").unwrap()[0], rect(&rt, "voice-call").unwrap()[0]] {
                assert!((edge - x).abs() < 0.6, "{size:?} {scene}: {edge} beside {x}");
            }
            let close = rect(&rt, "voice-close").unwrap();
            assert!((close[0] - (x - 12.0)).abs() < 0.6, "{size:?}: the header lines up with the column");
        }
    }
}

struct Page {
    running: Running,
    opened: bool,
}

fn page(p: &Page, cx: &mut Cx<Page>) -> El {
    under_strip(Some(&p.running), cx, |p: &mut Page| p.opened = true, |cx| {
        narrow::sized(cx);
        el().w_full().h_full()
    })
}

#[test]
fn the_strip_names_the_computer_and_leads_to_the_call_at_every_size() {
    if !alone("the_strip_names_the_computer_and_leads_to_the_call_at_every_size") {
        return;
    }
    form::follow_width();
    let long = || "A chat with a name that goes on for much longer than any phone is wide ".repeat(3);
    let start = || Page { running: Running { title: "Voice connected".into(), computer: "studio".into(), failed: false }, opened: false };
    let spec = AppSpec::<Page> { fonts: rune_theme_opencode::FONTS, families: rune_theme_opencode::FAMILIES, ..AppSpec::new("Page", PHONE, start, page) };
    let mut rt = rune::App::new(spec).headless_runtime(PHONE, Env { system_dark: true, scale: 1.0 });
    rt.set_safe_area([TOP, 0.0, FOOT, 0.0]);
    let at = |rt: &Runtime<Page>, key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key} is on screen"));
    let words = |rt: &Runtime<Page>, words: &str| rt.elements().into_iter().find(|e| e.text.as_deref().is_some_and(|t| t.starts_with(words))).unwrap_or_else(|| panic!("{words} is on screen")).rect;
    for size in [PHONE, COVER, UPRIGHT, SIDEWAYS] {
        rt.set_viewport(size, 1.0);
        for failed in [false, true] {
            rt.update(|p, _| {
                p.running = Running { title: long(), computer: "studio".into(), failed };
                p.opened = false;
            });
            rt.frame(DT);
            rt.frame(DT);
            let strip = at(&rt, "voice-strip");
            assert_eq!(strip.rect, [0.0, TOP, size.0, STRIP]);
            let go = words(&rt, if failed { "See why" } else { "Return to call" });
            assert!(go[0] + go[2] <= size.0 - 15.0 && go[3] < STRIP, "{go:?} on {size:?}");
            assert!(strip.label.as_deref().is_some_and(|l| l.contains("studio")));
            assert!(words(&rt, "studio · ")[0] < go[0], "the computer comes first, so a long title can't push it out");
            let (x, y) = (size.0 / 2.0, TOP + STRIP / 2.0);
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(DT);
            assert!(rt.state.opened);
        }
    }
}

#[path = "touch_cover_tests.rs"]
mod cover;
