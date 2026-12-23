use agenthail_ui::theme::space;

use super::*;

fn presented(rt: &Runtime<App>, key: &str) -> [f32; 4] {
    rt.presented(key).unwrap_or_else(|| panic!("{key} is on screen")).0
}

fn words_of(rt: &Runtime<App>, key: &str) -> [f32; 4] {
    rt.elements().into_iter().find(|e| !e.exiting && e.text.is_some() && (e.key.as_deref() == Some(key) || e.path.contains(&format!("/{key}/")))).map(|e| e.rect).unwrap_or_else(|| panic!("{key} has words on screen"))
}

fn settle(rt: &mut Runtime<App>) {
    frames(rt);
}

#[test]
fn on_touch_the_message_box_and_the_chat_share_their_left_and_right_edges() {
    if !isolated("phone_pages::chat::on_touch_the_message_box_and_the_chat_share_their_left_and_right_edges") {
        return;
    }
    form::follow_width();
    for screen in Screen::ALL {
        let dir = Dir::new("chat-edges-line-up");
        let rt = chat_open(&dir, screen, Data::Busy, false, "a", Chat::Long);
        let boxed = presented(&rt, "composer-box");
        let line = rt.elements().into_iter().rfind(|e| !e.exiting && e.path.contains("/rows-a/") && e.text.as_deref().is_some_and(|t| t.starts_with("The cover keeps"))).map(|e| e.rect).expect("the reply's long paragraph is on screen");
        assert!((boxed[0] - line[0]).abs() < 0.5 && (boxed[0] + boxed[2] - line[0] - line[2]).abs() < 0.5, "{}: the box {boxed:?} and the text {line:?} share both edges", screen.name());
    }
}

#[test]
fn at_the_largest_text_the_placeholder_sits_on_the_line_of_the_stop_and_send_discs() {
    if !isolated("phone_pages::chat::at_the_largest_text_the_placeholder_sits_on_the_line_of_the_stop_and_send_discs") {
        return;
    }
    form::follow_width();
    for scale in [None, Some(1.6)] {
        crate::look::hold_text_scale(scale);
        for screen in Screen::ALL {
            let dir = Dir::new("chat-hint-centre");
            let rt = chat_open(&dir, screen, Data::Busy, false, "a", Chat::Long);
            let hint = presented(&rt, "composer-hint");
            let send = rt.elements().into_iter().find(|e| !e.exiting && e.path.ends_with("/send/#0")).map(|e| e.rect).expect("Send is shown");
            let (mid, disc) = (hint[1] + hint[3] / 2.0, send[1] + send[3] / 2.0);
            assert!((mid - disc).abs() < 1.0, "{} at {scale:?}: the placeholder's middle {mid} is the disc's {disc}", screen.name());
        }
    }
    crate::look::release_text_scale();
}

#[test]
fn a_failed_send_on_touch_starts_its_words_and_buttons_at_16_with_retry_first() {
    if !isolated("phone_pages::chat::a_failed_send_on_touch_starts_its_words_and_buttons_at_16_with_retry_first") {
        return;
    }
    form::follow_width();
    for screen in [Screen::Cover, Screen::Phone, Screen::Upright] {
        let dir = Dir::new("chat-failed-send");
        let rt = chat_open(&dir, screen, Data::Busy, false, "a", Chat::FailedSend);
        let boxed = presented(&rt, "composer-box");
        let note = words_of(&rt, "composer-note");
        assert!((note[0] - boxed[0] - space::S16).abs() < 0.5, "{}: the failed note starts 16 in: {note:?} in {boxed:?}", screen.name());
        let starts: Vec<(&str, f32)> = ["send-retry", "send-put-back", "send-dismiss"].into_iter().filter_map(|key| rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(&format!("/{key}/")) && e.rect[2] > 0.0).map(|e| e.rect[0]).reduce(f32::min).map(|x| (key, x))).collect();
        assert_eq!(starts.first().map(|l| l.0), Some("send-retry"), "{}: Retry comes first: {starts:?}", screen.name());
        assert!((starts[0].1 - note[0]).abs() < 0.5, "{}: Retry's icon and words line up with the note: {starts:?} note {note:?}", screen.name());
        assert!(starts.windows(2).all(|w| w[0].1 < w[1].1), "{}: Retry, then Put back, then Dismiss: {starts:?}", screen.name());
    }
}

#[test]
fn an_empty_chat_on_a_computer_that_cannot_be_reached_says_it_will_load_when_the_computer_is_back() {
    if !isolated("phone_pages::chat::an_empty_chat_on_a_computer_that_cannot_be_reached_says_it_will_load_when_the_computer_is_back") {
        return;
    }
    form::follow_width();
    as_phone();
    let dir = Dir::new("chat-offline-empty");
    let mut rt = opened(&dir, PHONE, |rt| Screen::Phone.shape(rt), Data::Busy, false);
    rt.update(|s, _| {
        crate::over::nav::go(s, Route::session("b"));
        crate::load_pane(s, "b");
        s.fixtures = None;
        s.snapshots = 3;
        crate::ui::connect::down(s, feed::connect::Problem::NotRunning("http://127.0.0.1:7412".into()));
        if let Some(pane) = s.panes.get_mut("b") {
            pane.status = "reconnecting: Agenthail isn't reachable".into();
        }
    });
    settle(&mut rt);
    assert!(rt.presented("page-link").is_some(), "the connection bar is showing");
    let words: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("empty-b")).filter_map(|e| e.text).collect();
    assert_eq!(words, vec![crate::transcript::UNREACHED.to_string()], "the chat says once, in plain words, that it loads when the computer is back");
}

#[test]
fn a_message_still_being_sent_again_reads_in_plain_ink_and_one_not_sent_in_red() {
    if !isolated("phone_pages::chat::a_message_still_being_sent_again_reads_in_plain_ink_and_one_not_sent_in_red") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("chat-resending");
    let mut rt = chat_open(&dir, Screen::Phone, Data::Busy, false, "a", Chat::Short);
    let now = feed::composer::now_ms();
    rt.update(move |s, _| s.unsent.add("a", feed::composer::Unsent { session: "a".into(), text: "Can you also check the sideways layout?".into(), key: "k1".into(), maybe_delivered: true, unanswered: true, sent_at: now, tries: 1, error: "the computer didn't answer".into(), ..Default::default() }));
    settle(&mut rt);
    let note = |rt: &Runtime<App>| rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("composer-note")).and_then(|e| e.text.map(|t| (t, e.text_color)));
    let (words, color) = note(&rt).expect("the note under the box shows");
    assert!(words.contains("Sending again automatically"), "the note says it's sending again: {words}");
    assert_eq!(color, Some(agenthail_ui::theme::ink2()), "a message still being sent isn't a failure, so it isn't red");
    rt.update(|s, _| {
        s.unsent.remove("a", "k1");
        s.unsent.add("a", feed::composer::Unsent { session: "a".into(), text: "Can you also check the sideways layout?".into(), key: "k2".into(), maybe_delivered: false, tries: 3, error: "the computer didn't answer".into(), ..Default::default() });
    });
    settle(&mut rt);
    let (_, color) = note(&rt).expect("the note under the box shows");
    assert_eq!(color, Some(agenthail_ui::theme::fail()), "a message that wasn't sent is red");
}

#[test]
fn on_touch_the_offline_bar_leaves_the_placeholder_plain() {
    if !isolated("phone_pages::chat::on_touch_the_offline_bar_leaves_the_placeholder_plain") {
        return;
    }
    form::follow_width();
    as_phone();
    let dir = Dir::new("chat-offline-hint");
    let rt = chat_open(&dir, Screen::Phone, Data::Busy, false, "a", Chat::Offline);
    assert!(rt.presented("page-link").is_some(), "the connection bar is showing");
    let hint = rt.elements().into_iter().find(|e| !e.exiting && e.path.contains("composer-hint") && e.text.is_some()).and_then(|e| e.text).expect("the placeholder is shown");
    assert!(hint.starts_with("Message ") && !hint.contains(" · "), "the bar says what's wrong, so the placeholder is plain: {hint}");
}

#[test]
fn your_photo_sits_on_the_right_like_your_messages() {
    if !isolated("phone_pages::chat::your_photo_sits_on_the_right_like_your_messages") {
        return;
    }
    form::follow_width();
    for screen in [Screen::Cover, Screen::Phone] {
        let dir = Dir::new("chat-photo-side");
        let rt = chat_open(&dir, screen, Data::Busy, false, "a", Chat::Photo);
        let all = rt.elements();
        let bubble = all.iter().filter(|e| !e.exiting && e.path.contains("/item:u1/") && e.rect[2] > 0.0).map(|e| e.rect[0] + e.rect[2]).fold(f32::MIN, f32::max);
        let page = presented(&rt, "transcript-a");
        let picture = presented(&rt, "image-pic");
        assert!((picture[0] + picture[2] - bubble).abs() < 0.5 && picture[0] > page[0] + page[2] / 4.0, "{}: the photo {picture:?} sits right, leaving the left side free", screen.name());
    }
}

#[test]
fn a_file_you_sent_sits_on_the_right_and_an_agents_file_on_the_left() {
    if !isolated("phone_pages::chat::a_file_you_sent_sits_on_the_right_and_an_agents_file_on_the_left") {
        return;
    }
    form::follow_width();
    for screen in [Screen::Cover, Screen::Phone] {
        let dir = Dir::new("chat-file-side");
        let rt = chat_open(&dir, screen, Data::Busy, false, "a", Chat::File);
        let all = rt.elements();
        let bubble = all.iter().filter(|e| !e.exiting && e.path.contains("/item:u1/") && e.rect[2] > 0.0).map(|e| e.rect[0] + e.rect[2]).fold(f32::MIN, f32::max);
        let reply = all.iter().filter(|e| !e.exiting && e.path.contains("/item:a1/") && e.text.is_some()).map(|e| e.rect[0]).fold(f32::MAX, f32::min);
        let (yours, theirs) = (presented(&rt, "sent-file-f1"), presented(&rt, "sent-file-f2"));
        assert!((yours[0] + yours[2] - bubble).abs() < 0.5, "{}: your file {yours:?} ends where your bubble ends ({bubble})", screen.name());
        assert!((theirs[0] - reply).abs() < 0.5, "{}: the agent's file {theirs:?} starts where its words start ({reply})", screen.name());
    }
}

#[test]
fn on_touch_an_agent_row_puts_its_words_under_its_name_and_the_group_has_even_gaps() {
    if !isolated("phone_pages::chat::on_touch_an_agent_row_puts_its_words_under_its_name_and_the_group_has_even_gaps") {
        return;
    }
    form::follow_width();
    for screen in [Screen::Cover, Screen::Phone] {
        let dir = Dir::new("chat-agent-rows");
        let rt = chat_open(&dir, screen, Data::Busy, false, "a", Chat::Agents);
        for id in ["in1", "s1"] {
            let name = rt.elements().into_iter().find(|e| !e.exiting && e.path.contains(&format!("/agent-{id}/")) && e.text.as_deref().is_some_and(|t| t.starts_with("From @") || t.starts_with("To @"))).map(|e| e.rect).unwrap_or_else(|| panic!("{id} names its agent"));
            let words = presented(&rt, &format!("agent-summary-{id}"));
            assert!(words[1] >= name[1] + name[3] - 0.5, "{}: {id}'s words sit under its name line: {words:?} under {name:?}", screen.name());
        }
        for id in ["in1", "s1"] {
            let (card, words) = (presented(&rt, &format!("agent-{id}")), presented(&rt, &format!("agent-summary-{id}")));
            assert!(words[1] + words[3] <= card[1] + card[3] - 0.5, "{}: {id}'s words stay inside its card: {words:?} in {card:?}", screen.name());
        }
        let bottom = |r: [f32; 4]| r[1] + r[3];
        let content = |item: &str| rt.elements().into_iter().find(|e| !e.exiting && e.path.ends_with(&format!("/item:{item}/#0"))).map(|e| e.rect).unwrap_or_else(|| panic!("{item} is on screen"));
        let above = presented(&rt, "agent-in1")[1] - bottom(content("u1"));
        let below = content("a1")[1] - bottom(presented(&rt, "agent-s1"));
        assert!((above - below).abs() < 0.5, "{}: the same gap above and below the agent rows: {above} and {below}", screen.name());
    }
}

fn ask(id: &str, title: &str) -> feed::catalog::OpenRequest {
    serde_json::from_value(json!({"id": id, "kind": "ask", "title": title, "questions": [{"question": title, "options": [{"id": format!("{id}-yes"), "label": "Yes"}, {"id": format!("{id}-no"), "label": "No"}]}], "actions": [{"id": format!("{id}-yes"), "title": "Yes"}, {"id": format!("{id}-no"), "title": "No"}]})).unwrap()
}

const ASKS: [(&str, &str); 3] = [("q1", "Keep the page beside the clock all the way down?"), ("q2", "Ship the cover fade at every text size?"), ("q3", "Run the Duo check before the release?")];

pub(super) fn asking(rt: &mut Runtime<App>, shown: &str) {
    let shown = shown.to_string();
    rt.update(move |s, _| {
        s.requests.insert("x".into(), ASKS.iter().map(|(id, title)| ask(id, title)).collect());
        s.asks.show("x", &shown);
    });
    frames(rt);
}

#[test]
fn on_touch_the_waiting_line_is_two_lines_a_finger_tall_and_opens_the_question_it_names() {
    if !isolated("phone_pages::chat::on_touch_the_waiting_line_is_two_lines_a_finger_tall_and_opens_the_question_it_names") {
        return;
    }
    form::follow_width();
    for scale in [None, Some(1.6), Some(0.8)] {
        crate::look::hold_text_scale(scale);
        for screen in [Screen::Cover, Screen::Phone] {
            let at = format!("{} at {scale:?}", screen.name());
            let dir = Dir::new("chat-waiting-line");
            let mut rt = chat_open(&dir, screen, Data::Busy, false, "x", Chat::Waiting);
            let line = presented(&rt, "question-line");
            assert!(line[3] >= form::TARGET - 0.5, "{at}: the line is a finger tall: {line:?}");
            let reason = words_of(&rt, "question-line-named");
            assert!(reason[1] > line[1] + 4.0, "{at}: the reason is the second line");
            if scale == Some(0.8) {
                continue;
            }
            asking(&mut rt, "q2");
            let named = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("question-line-named")).and_then(|e| e.text);
            assert_eq!(named.as_deref(), Some(ASKS[1].1), "{at}: with three waiting, the line names the one on show");
            let line_words = rt.elements().into_iter().find(|e| !e.exiting && e.path.contains("/question-line/") && e.text.as_deref().is_some_and(|t| t.starts_with("Waiting on you"))).and_then(|e| e.text);
            let button = rt.elements().into_iter().find(|e| !e.exiting && e.path.contains("/show-panel/") && e.text.is_some()).and_then(|e| e.text);
            assert_eq!((line_words.as_deref(), button.as_deref()), (Some("Waiting on you · 3 questions"), Some("3")), "{at}: the panel button counts the same three questions as the line");
            let line = presented(&rt, "question-line");
            let (x, y) = (line[0] + line[2] / 2.0, line[1] + line[3] / 2.0);
            let tap = |rt: &mut Runtime<App>| {
                rt.touch(3, rune::TouchPhase::Started, x, y, 0.0);
                rt.touch(3, rune::TouchPhase::Ended, x, y, 0.1);
                frames(rt);
                settle_poll(rt);
                frames(rt);
            };
            if scale == Some(1.6) {
                tap(&mut rt);
                rt.update(|_, tx| tx.scroll_to_bottom("panel-decisions"));
                frames(&mut rt);
                assert!(rt.scroll_offset_f64("panel-decisions").is_some_and(|o| o.1 > 100.0), "{at}: the tall card scrolls in its panel");
                rt.update(|s, _| s.ov.inspector.set_open(false));
                frames(&mut rt);
            }
            tap(&mut rt);
            assert!(rt.state.tab == crate::ui::panel_decisions::DECISIONS, "{at}: a tap opens Decisions");
            let tab = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.starts_with("Decisions"))).and_then(|e| e.text);
            assert_eq!(tab.as_deref(), Some("Decisions · 3"), "{at}: and so does the tab");
            let heading = rt.elements().into_iter().find(|e| !e.exiting && e.path.contains("/own-asks/") && e.text.as_deref() == Some(ASKS[1].1)).map(|e| e.rect);
            let view = presented(&rt, "panel-decisions");
            assert!(heading.is_some_and(|h| h[1] >= form::clock_bottom() - 0.5 && h[1] >= view[1] - 0.5 && h[1] + h[3] <= view[1] + view[3] + 0.5), "{at}: the question it named is in view: {heading:?} in {view:?}");
        }
    }
    crate::look::release_text_scale();
}

#[test]
fn chat_moves_shot() {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated("phone_pages::chat::chat_moves_shot") {
        return;
    }
    let Some(mut shots) = Shots::new() else { return };
    form::follow_width();
    as_phone();
    for (look, dark) in [("dark", true), ("light", false)] {
        for screen in [Screen::Phone, Screen::Cover] {
            let dir = Dir::new("shot-wide");
            let mut rt = chat_open(&dir, screen, Data::Busy, dark, "a", Chat::Wide);
            shots.take(&mut rt, screen.size(), &format!("chat-wide-rest-{}-{look}", screen.name()));
            let (table, _, code, _) = wide_parts(&rt);
            for block in [code, table] {
                let y = block[1] + block[3] / 2.0;
                drag(&mut rt, (block[0] + block[2] - 30.0, y), (block[0] + 30.0, y), |rt| {
                    rt.frame(DT);
                });
            }
            shots.take(&mut rt, screen.size(), &format!("chat-wide-scrolled-{}-{look}", screen.name()));
        }
        for (from, to) in [(Screen::Upright, Screen::Cover), (Screen::Cover, Screen::Upright)] {
            for (place, back) in [("middle", 500.0), ("end", 0.0)] {
                let dir = Dir::new("shot-fold");
                let mut rt = chat_open(&dir, from, Data::Busy, dark, "a", Chat::Long);
                if back > 0.0 {
                    let y = offset(&rt) - back;
                    rt.update(move |_, tx| tx.scroll_to_y("transcript-a", y));
                    frames(&mut rt);
                }
                let tag = format!("chat-fold-{place}-{}-to-{}", from.name(), to.name());
                shots.take(&mut rt, from.size(), &format!("{tag}-1-before-{look}"));
                reshape(&mut rt, to);
                shots.take(&mut rt, to.size(), &format!("{tag}-2-after-{look}"));
                reshape(&mut rt, from);
                shots.take(&mut rt, from.size(), &format!("{tag}-3-back-{look}"));
            }
        }
        for screen in [Screen::Cover, Screen::Phone] {
            let dir = Dir::new("shot-waiting");
            let mut rt = chat_open(&dir, screen, Data::Busy, dark, "x", Chat::Waiting);
            asking(&mut rt, "q2");
            shots.take(&mut rt, screen.size(), &format!("chat-waiting-several-{}-{look}", screen.name()));
            let line = presented(&rt, "question-line");
            let (x, y) = (line[0] + line[2] / 2.0, line[1] + line[3] / 2.0);
            rt.touch(3, rune::TouchPhase::Started, x, y, 0.0);
            rt.touch(3, rune::TouchPhase::Ended, x, y, 0.1);
            frames(&mut rt);
            shots.take(&mut rt, screen.size(), &format!("chat-waiting-tapped-{}-{look}", screen.name()));
        }
    }
}

#[test]
fn on_touch_open_in_new_window_opens_the_chat_in_the_one_window() {
    if !isolated("phone_pages::chat::on_touch_open_in_new_window_opens_the_chat_in_the_one_window") {
        return;
    }
    form::follow_width();
    let mut starting = crate::empty(Overview::default(), false);
    assert!(!form::touch(), "a phone starts before its first frame has told it the screen's shape");
    crate::ui::window::restore(&mut starting, &feed::windows::read(&json!([{"session": "a"}])));
    assert!(starting.windows.open.is_empty() && crate::ui::window::take_to_show(&mut starting).is_empty(), "a phone starting up doesn't reopen windows saved on a computer");
    let dir = Dir::new("chat-one-window");
    let mut rt = chat_open(&dir, Screen::Phone, Data::Busy, false, "a", Chat::Long);
    rt.update(|s, _| {
        crate::ui::window::show(s, "b");
    });
    frames(&mut rt);
    assert!(rt.state.windows.open.is_empty(), "a phone keeps one window");
    assert!(matches!(rt.state.route(), Some(Route::Session { id }) if id == "b"), "the chat opens where you are");
    rt.update(|s, _| {
        let saved = feed::windows::read(&json!([{"session": "a"}, {"session": "b"}]));
        assert_eq!(saved.len(), 2, "the saved layout lists two chat windows");
        crate::ui::window::restore(s, &saved);
    });
    frames(&mut rt);
    assert!(rt.state.windows.open.is_empty() && crate::ui::window::take_to_show(&mut rt.state).is_empty(), "windows saved on a computer don't come back on a phone");
    assert!(matches!(rt.state.route(), Some(Route::Session { id }) if id == "b"), "and the chat on screen stays");
}

fn stroke(rt: &mut Runtime<App>, at: &mut f64, points: &[(f32, f32)], step: f64) {
    let (first, rest) = points.split_first().expect("a stroke has a start");
    rt.touch(5, rune::TouchPhase::Started, first.0, first.1, *at);
    let mut last = *first;
    for to in rest {
        for i in 1..=10 {
            let t = i as f32 / 10.0;
            *at += step;
            rt.touch(5, rune::TouchPhase::Moved, last.0 + (to.0 - last.0) * t, last.1 + (to.1 - last.1) * t, *at);
            rt.frame(DT);
        }
        last = *to;
    }
    *at += step;
    rt.touch(5, rune::TouchPhase::Ended, last.0, last.1, *at);
    *at += 1.0;
    settle(rt);
}

fn actions_open(rt: &Runtime<App>) -> Vec<String> {
    rt.state.open.iter().filter(|k| k.starts_with("tools:")).cloned().collect()
}

#[test]
fn on_touch_a_drag_on_a_message_never_opens_its_actions_and_a_tap_right_after_opens_them_once() {
    if !isolated("phone_pages::chat::on_touch_a_drag_on_a_message_never_opens_its_actions_and_a_tap_right_after_opens_them_once") {
        return;
    }
    form::follow_width();
    for screen in [Screen::Phone, Screen::Cover] {
        let dir = Dir::new("chat-drag-not-tap");
        let mut rt = chat_open(&dir, screen, Data::Busy, false, "a", Chat::Wide);
        let (table, _, code, _) = wide_parts(&rt);
        let mut at = 0.0;
        let mid = |b: [f32; 4]| (b[0] + b[2] / 2.0, b[1] + b[3] / 2.0);
        let left = |b: [f32; 4]| (b[0] + 40.0, b[1] + b[3] / 2.0);
        let right = |b: [f32; 4]| (b[0] + b[2] - 30.0, b[1] + b[3] / 2.0);
        let strokes: [(&str, [f32; 4], Vec<(f32, f32)>, f64); 7] = [
            ("sideways on the code", code, vec![right(code), left(code)], 0.02),
            ("sideways on the table", table, vec![right(table), left(table)], 0.02),
            ("past the code's left end", code, vec![left(code), (left(code).0 + 120.0, left(code).1)], 0.02),
            ("past the table's right end", table, vec![right(table), left(table), right(table), left(table), left(table)], 0.02),
            ("out and back on the code", code, vec![mid(code), (mid(code).0 - 100.0, mid(code).1), mid(code)], 0.02),
            ("a swipe back let go early", code, vec![(10.0, mid(code).1), (50.0, mid(code).1)], 0.05),
            ("a flick on the code", code, vec![right(code), (right(code).0 - 150.0, right(code).1)], 0.003),
        ];
        for (what, block, points, step) in strokes {
            stroke(&mut rt, &mut at, &points, step);
            assert!(matches!(rt.state.route(), Some(Route::Session { .. })), "{}: {what} stays in the chat", screen.name());
            assert_eq!(actions_open(&rt), Vec::<String>::new(), "{}: {what} is not a tap, so no message opens its actions", screen.name());
            let tap = mid(block);
            stroke(&mut rt, &mut at, &[tap], 0.02);
            assert_eq!(actions_open(&rt), vec!["tools:item:a1".to_string()], "{}: a tap on the block right after {what} opens its message's actions once", screen.name());
            stroke(&mut rt, &mut at, &[tap], 0.02);
            assert_eq!(actions_open(&rt), Vec::<String>::new(), "{}: a second tap after {what} closes them", screen.name());
        }
        let mut fresh = chat_open(&dir, screen, Data::Busy, false, "a", Chat::Wide);
        let hold = left(wide_parts(&fresh).2);
        fresh.touch(5, rune::TouchPhase::Started, hold.0, hold.1, 0.0);
        for i in 1..=60 {
            fresh.frame(DT);
            fresh.touch(5, rune::TouchPhase::Moved, hold.0, hold.1, DT as f64 * i as f64);
        }
        fresh.touch(5, rune::TouchPhase::Ended, hold.0, hold.1, 1.1);
        settle(&mut fresh);
        assert!(fresh.touch_selection_snapshot().is_some(), "{}: a long press on the code still selects its text", screen.name());
        assert_eq!(actions_open(&fresh), Vec::<String>::new(), "{}: selecting text doesn't open the message's actions", screen.name());
        crate::OPENED_LINKS.with(|o| o.borrow_mut().clear());
        let word = fresh.find("https://example.com/screens").expect("the link is drawn");
        let mut then = 2.0;
        stroke(&mut fresh, &mut then, &[word], 0.02);
        assert_eq!(crate::OPENED_LINKS.with(|o| std::mem::take(&mut *o.borrow_mut())), vec!["https://example.com/screens".to_string()], "{}: a tap on a link opens it", screen.name());
        assert_eq!(actions_open(&fresh), Vec::<String>::new(), "{}: a tap on a link opens only the link", screen.name());
        stroke(&mut rt, &mut at, &[mid(code)], 0.02);
        let copy = presented(&rt, "copy-a1");
        while rt.take_copy_request().is_some() {}
        stroke(&mut rt, &mut at, &[(copy[0] + copy[2] / 2.0, copy[1] + copy[3] / 2.0)], 0.02);
        assert!(rt.take_copy_request().is_some(), "{}: Copy still copies", screen.name());
        assert_eq!(actions_open(&rt), vec!["tools:item:a1".to_string()], "{}: pressing Copy leaves the actions open", screen.name());
    }
}


#[test]
fn on_touch_the_message_box_corners_never_show_the_words_behind_it() {
    if !isolated("phone_pages::chat::on_touch_the_message_box_corners_never_show_the_words_behind_it") {
        return;
    }
    form::follow_width();
    for dark in [false, true] {
        for screen in Screen::ALL {
            let at = format!("{} {}", screen.name(), if dark { "dark" } else { "light" });
            let dir = Dir::new("box-corners");
            let mut rt = chat_open(&dir, screen, Data::Busy, dark, "a", Chat::Long);
            rt.set_keyboard_inset(0.0);
            settle(&mut rt);
            let bx = presented(&rt, "composer-box");
            let end = offset(&rt);
            let behind = |rt: &Runtime<App>| rt.elements().into_iter().any(|e| !e.exiting && e.path.contains("/rows-a/") && e.text.as_deref().is_some_and(|t| t.len() > 20) && e.rect[0] <= bx[0] + 2.0 && e.rect[0] + e.rect[2] >= bx[0] + bx[2] - 2.0 && e.rect[1] <= bx[1] + 2.0 && e.rect[1] + e.rect[3] >= bx[1] + 6.0);
            let mut d = 0.0;
            while !behind(&rt) {
                d += 2.0;
                assert!(d < 400.0, "{at}: a line of words can sit behind the top of the box");
                rt.update(move |_, tx| tx.scroll_to_y("transcript-a", end - d));
                settle(&mut rt);
            }
            let mut screen_px = super::super::text_scale::Capture::sized(screen.size());
            let px = screen_px.pixels(&mut rt);
            let w = screen.size().0 as usize;
            let at_px = |x: f32, y: f32| {
                let i = (y as usize * w + x as usize) * 4;
                [px[i], px[i + 1], px[i + 2]]
            };
            let ground = at_px(bx[0] + 1.0, bx[1] + bx[3] + 6.0);
            let r = agenthail_ui::theme::radius::CARD;
            for (corner, cx, cy) in [("top left", bx[0] + r, bx[1] + r), ("top right", bx[0] + bx[2] - r, bx[1] + r), ("bottom left", bx[0] + r, bx[1] + bx[3] - r), ("bottom right", bx[0] + bx[2] - r, bx[1] + bx[3] - r)] {
                for i in 0..r as i32 {
                    for j in 0..r as i32 {
                        let x = if cx < bx[0] + bx[2] / 2.0 { bx[0] + i as f32 + 0.5 } else { bx[0] + bx[2] - i as f32 - 0.5 };
                        let y = if cy < bx[1] + bx[3] / 2.0 { bx[1] + j as f32 + 0.5 } else { bx[1] + bx[3] - j as f32 - 0.5 };
                        if (x - cx).hypot(y - cy) < r + 1.5 {
                            continue;
                        }
                        let got = at_px(x, y);
                        assert!(got.iter().zip(ground).all(|(a, b)| a.abs_diff(b) <= 16), "{at}: outside the box's {corner} corner at ({x}, {y}) the page shows, not the words behind it: {got:?} vs {ground:?}");
                    }
                }
            }
        }
    }
}
