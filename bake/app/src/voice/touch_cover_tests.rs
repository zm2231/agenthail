use super::*;
use crate::loop_tests::phone::{Screen, Shots};
use crate::shell::beside;

const CLOCK: f32 = 84.0;
const CLOCK_FOOT: f32 = 174.0;
const GUTTER: f32 = 16.0;
const LARGEST: f32 = 1.6;

fn alone(test: &str) -> bool {
    crate::loop_tests::alone(&format!("voice::touch::tests::cover::{test}"))
}

fn folded(scene: &str) -> Runtime<Win> {
    let mut rt = opened(COVER, scene);
    Screen::Cover.shape(&mut rt);
    settle(&mut rt);
    rt
}

fn unreachable_ended(rt: &mut Runtime<Win>) {
    play(rt, "connected", false);
    rt.update(|w, _| {
        let stop = scenes::job(w.call.peer("connection", "failed", 1.0)).expect("the computer is told to end the call");
        w.call.reply(stop, Err("the computer can't be reached".into()), 2.0);
        w.call.connection_error = Some("Reconnecting: os error 61".into());
    });
    settle(rt);
}

fn words(rt: &Runtime<Win>, starts: &str) -> [f32; 4] {
    rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.starts_with(starts))).unwrap_or_else(|| panic!("{starts} is on screen")).rect
}

fn under_the_clock(rt: &Runtime<Win>) -> Vec<String> {
    let behind = |[x, y, w, h]: [f32; 4]| w > 0.0 && h > 0.0 && y + 0.5 < CLOCK_FOOT && x + w > COVER.0 - CLOCK + 0.5;
    rt.elements().into_iter().filter(|e| !e.exiting && behind(e.rect)).filter_map(|e| e.text.or(e.label)).filter(|t| !t.is_empty()).collect()
}

#[test]
fn a_page_without_a_call_starts_beside_the_clock_and_goes_on_at_full_width() {
    if !alone("a_page_without_a_call_starts_beside_the_clock_and_goes_on_at_full_width") {
        return;
    }
    let mut rt = folded("ready");
    let mut found = Vec::new();
    for (scene, _) in scenes::SCENES {
        play(&mut rt, scene, false);
        if rt.state.call.has_local_call() {
            continue;
        }
        assert_eq!(rt.scroll_offset_f64("voice-body").unwrap().1, 0.0, "{scene}");
        found.extend(under_the_clock(&rt).into_iter().map(|t| format!("{scene}: {t}")));
    }
    assert!(found.is_empty(), "{found:#?}");
    play(&mut rt, "ready", false);
    let [x, y, w, _] = rect(&rt, "voice-route").unwrap();
    assert!(y >= CLOCK_FOOT && x == GUTTER && x + w == COVER.0 - GUTTER, "the field is as wide as the screen: {x} {y} {w}");
    let heading = words(&rt, "What would you like");
    assert!(heading[1] < CLOCK_FOOT, "the heading starts beside the clock: {heading:?}");
}

#[test]
fn a_call_reads_at_full_width_from_below_the_clock() {
    if !alone("a_call_reads_at_full_width_from_below_the_clock") {
        return;
    }
    let mut rt = folded("live-before-words");
    let mut found = Vec::new();
    for (scene, _) in scenes::SCENES {
        play(&mut rt, scene, false);
        if !rt.state.call.has_local_call() {
            continue;
        }
        assert_eq!(rect(&rt, "voice-talk").map(|r| r[0] + r[2]), Some(COVER.0), "{scene}");
        let scrolled = rt.scroll_offset_f64("voice-talk").unwrap().1 > 0.0;
        assert!(rect(&rt, "clock-band").is_some(), "{scene}: what is scrolled passes under the clock's own ground");
        if !scrolled {
            found.extend(under_the_clock(&rt).into_iter().map(|t| format!("{scene}: {t}")));
        }
    }
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn an_error_sits_beside_the_clock_and_the_conversation_under_it_is_full_width() {
    if !alone("an_error_sits_beside_the_clock_and_the_conversation_under_it_is_full_width") {
        return;
    }
    let mut rt = folded("connected");
    unreachable_ended(&mut rt);
    let [x, y, w, _] = rect(&rt, "voice-error").expect("the reason is shown");
    assert!(y < CLOCK_FOOT && x + w <= COVER.0 - CLOCK, "{x} {y} {w}");
    let [bx, by, bw, _] = rect(&rt, "voice-body").unwrap();
    assert!(by >= CLOCK_FOOT - 0.5 && bx == 0.0 && bw == COVER.0, "{bx} {by} {bw}");
    assert_eq!(under_the_clock(&rt), Vec::<String>::new());
}

fn long(rt: &mut Runtime<Win>) {
    play(rt, "connected", false);
    for n in 0..12 {
        arrives(rt, n);
    }
    settle(rt);
}

fn arrives(rt: &mut Runtime<Win>, n: usize) {
    rt.update(|w, _| {
        let state = w.call.state.as_mut().expect("a call is on");
        let sequence = 100 + state.events.len();
        let role = if n % 2 == 0 { "assistant" } else { "user" };
        let said = serde_json::json!({"sequence": sequence, "method": "thread/realtime/transcript/done", "params": {"role": role, "text": format!("Package {n} has finished and every one of its checks passed, so the next one is starting now.")}});
        state.events.push(serde_json::from_value(said).unwrap());
    });
}

fn newest_in_view(rt: &Runtime<Win>, what: &str) {
    let last = rt.elements().into_iter().filter(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.starts_with("Package"))).map(|e| e.rect).max_by(|a, b| a[1].total_cmp(&b[1])).unwrap_or_else(|| panic!("{what}: the conversation is on screen"));
    let dock = rect(rt, "voice-controls").unwrap();
    let header = rect(rt, "voice-header").unwrap();
    assert!(last[1] + last[3] <= dock[1] + 0.5 && last[1] + last[3] > header[1] + header[3] + 12.0, "{what}: {last:?} between {header:?} and {dock:?}");
    let list = rect(rt, "voice-talk").unwrap();
    assert!(dock[1] - (last[1] + last[3]) < 40.0 || list[3] <= 0.0, "{what}: the newest words end {} above the controls", dock[1] - (last[1] + last[3]));
}

#[test]
fn the_newest_words_stay_in_view_through_the_keyboard_at_every_text_size() {
    if !alone("the_newest_words_stay_in_view_through_the_keyboard_at_every_text_size") {
        return;
    }
    for scale in [1.0, LARGEST] {
        crate::look::hold_text_scale(Some(scale));
        let mut rt = folded("connected");
        long(&mut rt);
        newest_in_view(&rt, &format!("{scale} before"));
        assert_eq!(rect(&rt, "voice-talk").map(|r| r[2] > COVER.0 - CLOCK), Some(beside::full_width(rect(&rt, "voice-controls").map(|r| r[1]))), "chat's rule decides the width");
        let steps = (1..=20).map(|i| KEYBOARD * i as f32 / 20.0);
        for keyboard in steps.clone().chain(steps.rev()).chain([0.0]) {
            rt.set_keyboard_inset(keyboard);
            for frame in 0..3 {
                rt.frame(DT);
                newest_in_view(&rt, &format!("{scale} keyboard {keyboard} frame {frame}"));
            }
            if keyboard == KEYBOARD {
                settle(&mut rt);
                let [x, _, w, _] = rect(&rt, "voice-talk").unwrap();
                assert!(x + w <= COVER.0 - CLOCK + 0.5, "{scale}: with the keyboard up the words keep left of the clock");
                newest_in_view(&rt, &format!("{scale} keyboard up"));
            }
        }
        settle(&mut rt);
        assert_eq!(rt.scroll_offset_f64("voice-talk").map(|o| o.1 > 0.0), Some(true));
        newest_in_view(&rt, &format!("{scale} after"));
    }
}

#[test]
fn the_newest_words_stay_in_view_through_folds_and_turns_while_more_arrive() {
    if !alone("the_newest_words_stay_in_view_through_folds_and_turns_while_more_arrive") {
        return;
    }
    let mut rt = folded("connected");
    long(&mut rt);
    let mut n = 12;
    for round in 0..2 {
        for screen in [Screen::Upright, Screen::Cover, Screen::Sideways, Screen::Upright, Screen::Sideways, Screen::Cover] {
            for late in [false, true] {
                if late {
                    screen.shape(&mut rt);
                } else {
                    rt.set_viewport(screen.size(), 1.0);
                }
                for _ in 0..4 {
                    arrives(&mut rt, n);
                    n += 1;
                    rt.frame(DT);
                }
            }
            settle(&mut rt);
            newest_in_view(&rt, &format!("round {round}, {}", screen.name()));
        }
    }
}

#[test]
fn a_computer_that_went_away_says_why_it_cannot_be_called_yet() {
    if !alone("a_computer_that_went_away_says_why_it_cannot_be_called_yet") {
        return;
    }
    let mut rt = opened(PHONE, "connected");
    for screen in Screen::ALL {
        rt.set_viewport(screen.size(), 1.0);
        screen.shape(&mut rt);
        unreachable_ended(&mut rt);
        assert!(rect(&rt, "voice-error").is_some() && rect(&rt, "voice-hangup-again").is_some(), "{}", screen.name());
        let line = words(&rt, "studio didn't answer. It ends the call by itself within a minute.");
        assert_eq!(rt.elements().iter().filter(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains("didn't answer"))).count(), 1, "{}", screen.name());
        let again = rect(&rt, "voice-hangup-again").unwrap();
        assert!(line[1] + line[3] <= again[1], "{}: {line:?} above {again:?}", screen.name());
    }
}

#[test]
fn an_ended_call_asks_to_call_again_only_when_that_is_possible() {
    if !alone("an_ended_call_asks_to_call_again_only_when_that_is_possible") {
        return;
    }
    let mut rt = opened(PHONE, "connected");
    for screen in Screen::ALL {
        rt.set_viewport(screen.size(), 1.0);
        screen.shape(&mut rt);
        for keyboard in [0.0, KEYBOARD] {
            rt.set_keyboard_inset(0.0);
            unreachable_ended(&mut rt);
            rt.set_keyboard_inset(keyboard);
            settle(&mut rt);
            let what = format!("{} keyboard {keyboard}", screen.name());
            let says_whole = |rt: &Runtime<Win>| rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).any(|t| t.contains("Call again"));
            assert!(rt.state.call.can_hang_up_again() && rect(&rt, "voice-call").is_none(), "{what}");
            assert!(says(&rt, "Audio disconnected.") && !says_whole(&rt), "{what}: it can't be called yet");
            rt.update(|w, _| {
                w.call.connection_error = None;
                w.call.expire(1000.0);
            });
            settle(&mut rt);
            assert!(rt.state.call.can_call() && rect(&rt, "voice-call").is_some(), "{what}");
            assert!(says_whole(&rt), "{what}: it can be called again");
        }
    }
}

fn picks_another_chat(rt: &mut Runtime<Win>, keyboard: f32) {
    rt.set_keyboard_inset(0.0);
    play(rt, "connected", false);
    rt.update(|w, _| scenes::roster(w));
    for key in ["voice-menu", "voice-reroute", "voice-route"] {
        press(rt, key);
    }
    rt.set_keyboard_inset(keyboard);
    settle(rt);
    rt.paste("sh");
    settle(rt);
}

#[test]
fn the_chats_that_match_stay_in_view_during_a_call_as_the_keyboard_comes_and_goes() {
    if !alone("the_chats_that_match_stay_in_view_during_a_call_as_the_keyboard_comes_and_goes") {
        return;
    }
    let mut rt = opened(PHONE, "connected");
    for screen in Screen::ALL {
        rt.set_viewport(screen.size(), 1.0);
        screen.shape(&mut rt);
        picks_another_chat(&mut rt, KEYBOARD);
        for keyboard in [KEYBOARD, 0.0, KEYBOARD] {
            rt.set_keyboard_inset(keyboard);
            settle(&mut rt);
            let what = format!("{} keyboard {keyboard}", screen.name());
            let field = rect(&rt, "voice-route").unwrap();
            let first = rect(&rt, "voice-pick-shop-lead").unwrap_or_else(|| panic!("{what}: the lead is offered"));
            let header = rect(&rt, "voice-header").unwrap();
            let dock = rect(&rt, "voice-controls").unwrap();
            assert!(field[1] >= header[1] + header[3] - 0.5 && first[1] >= field[1] + field[3] && first[1] + first[3] <= dock[1] + 0.5, "{what}: {field:?} {first:?} between {header:?} and {dock:?}");
        }
    }
}

#[test]
fn the_field_for_another_chat_is_as_tall_as_its_words_at_every_text_size() {
    if !alone("the_field_for_another_chat_is_as_tall_as_its_words_at_every_text_size") {
        return;
    }
    for scale in [1.0, LARGEST] {
        crate::look::hold_text_scale(Some(scale));
        for screen in Screen::ALL {
            let mut rt = opened(screen.size(), "connected");
            screen.shape(&mut rt);
            settle(&mut rt);
            long(&mut rt);
            press(&mut rt, "voice-menu");
            press(&mut rt, "voice-reroute");
            let height = |key: &str| rect(&rt, key).unwrap_or_else(|| panic!("{scale} {}: {key}", screen.name()))[3];
            assert_eq!(height("voice-route"), height("voice-type"), "{scale} {}: both fields hold one line of the same text", screen.name());
        }
    }
}

#[test]
fn a_silent_microphone_is_named_in_the_title() {
    if !alone("a_silent_microphone_is_named_in_the_title") {
        return;
    }
    let mut rt = folded("connected");
    rt.update(|w, _| w.call.held = true);
    settle(&mut rt);
    assert!(says(&rt, "On hold") && !says(&rt, "Listening"));
    rt.update(|w, _| (w.call.held, w.call.audio_off) = (false, true));
    settle(&mut rt);
    assert!(says(&rt, "Audio is off") && !says(&rt, "Listening"));
}

#[test]
fn pictures_of_the_folded_call_screen() {
    if !alone("pictures_of_the_folded_call_screen") {
        return;
    }
    let Some(mut shots) = Shots::new() else { return };
    for dark in [false, true] {
        form::follow_width();
        let look = if dark { "dark" } else { "light" };
        for screen in Screen::ALL {
            let mut rt = rune::App::new(crate::voice::spec()).headless_runtime(screen.size(), Env { system_dark: dark, scale: 1.0 });
            screen.shape(&mut rt);
            let mut take = |rt: &mut Runtime<Win>, what: &str| {
                settle(rt);
                shots.take_as_is(rt, screen.size(), &format!("{}-{look}-{what}", screen.name()));
            };
            for scene in ["ready", "connected", "second-call", "still-held", "denied", "host-ended"] {
                play(&mut rt, scene, false);
                take(&mut rt, scene);
            }
            picks_another_chat(&mut rt, KEYBOARD);
            take(&mut rt, "picker-keyboard");
            rt.set_keyboard_inset(0.0);
            take(&mut rt, "picker");
            rt.set_keyboard_inset(0.0);
            unreachable_ended(&mut rt);
            take(&mut rt, "unreachable-ended");
            rt.update(|w, _| {
                w.call.connection_error = None;
                w.call.expire(1000.0);
            });
            take(&mut rt, "can-call-again");
            play(&mut rt, "connected", false);
            rt.update(|w, _| w.call.held = true);
            take(&mut rt, "on-hold");
            rt.update(|w, _| (w.call.held, w.call.audio_off) = (false, true));
            take(&mut rt, "audio-off");
            play(&mut rt, "connected", false);
            for (scale, size) in [(1.0, "normal"), (LARGEST, "largest")] {
                crate::look::hold_text_scale(Some(scale));
                long(&mut rt);
                for (step, keyboard) in [("1-before", 0.0), ("2-opening", KEYBOARD / 2.0), ("3-open", KEYBOARD), ("4-after", 0.0)] {
                    rt.set_keyboard_inset(keyboard);
                    take(&mut rt, &format!("keyboard-{size}-{step}"));
                }
            }
            crate::look::hold_text_scale(Some(1.0));
        }
    }
}
