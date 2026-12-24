use super::lead_chat::lead_chat;
use super::text_scale::laid_out_in;
use super::*;

const SIZES: [(f32, f32); 2] = [(1200.0, 700.0), (900.0, 600.0)];

fn draft(lines: usize) -> String {
    (1..=lines).map(|i| format!("Line {i} of a long draft that says what to change next")).collect::<Vec<_>>().join("\n")
}

fn settled(rt: &mut Runtime<App>) {
    rt.settle_all();
    rt.frame(DT);
    rt.frame(DT);
}

fn write_long(rt: &mut Runtime<App>, lines: usize) {
    let text = draft(lines);
    rt.update(move |s, tx| {
        crate::ui::paste::set_composer(s, &text);
        let end = s.chat().composer.text.len();
        s.chat_mut().composer.set_caret(end);
        s.chat_mut().composer.focused = true;
        tx.focus("composer", false);
    });
    settled(rt);
    rt.ime(rune::Ime::Commit("x".into()));
    settled(rt);
}

fn at(rt: &Runtime<App>, key: &str) -> Option<[f32; 4]> {
    rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).map(|e| e.rect)
}

fn inside(inner: [f32; 4], outer: [f32; 4]) -> bool {
    inner[0] >= outer[0] - 0.5 && inner[1] >= outer[1] - 0.5 && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5 && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
}

fn controls_fit(rt: &Runtime<App>, size: (f32, f32), running: bool, what: &str) {
    let window = [0.0, 0.0, size.0, size.1];
    let boxed = at(rt, "composer-box").unwrap_or_else(|| panic!("{what}: the box"));
    assert!(inside(boxed, window), "{what}: the box {boxed:?} is inside the window");
    let mut controls = vec!["send"];
    if running {
        controls.extend(["stop", "steer-now"]);
    }
    for key in controls {
        let r = at(rt, key).unwrap_or_else(|| panic!("{what}: {key} is drawn"));
        assert!(inside(r, boxed), "{what}: {key} {r:?} is inside the box {boxed:?}");
    }
    let field = at(rt, "composer-field").expect("the draft field");
    let caret = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("composer")).and_then(|e| e.caret).unwrap_or_else(|| panic!("{what}: the caret is drawn"));
    assert!(inside(caret, field), "{what}: the caret {caret:?} is inside the field {field:?}");
    assert!(inside(field, boxed), "{what}: the field {field:?} is inside the box {boxed:?}");
}

fn docks(rt: &mut Runtime<App>, queue: bool, attachments: bool) {
    rt.update(move |s, _| {
        s.queue.remove("lead");
        s.attach.tray = Default::default();
        if queue {
            let rows = (1..=4).map(|i| json!({"id": i, "sessionId": "lead", "message": format!("Queued message {i}"), "status": "pending"}));
            s.queue.insert("lead".into(), serde_json::from_value(json!(rows.collect::<Vec<_>>())).unwrap());
        }
        if attachments {
            for name in ["notes.md", "trace.log", "plan.pdf"] {
                s.attach.tray.add_failed("lead", name, "Too large to attach".into());
            }
        }
    });
}

#[test]
fn a_long_draft_scrolls_inside_its_box_and_keeps_its_buttons_in_the_window() {
    if !isolated("composer_fit::a_long_draft_scrolls_inside_its_box_and_keeps_its_buttons_in_the_window") {
        return;
    }
    let dir = Dir::new("composer-fit-long");
    for size in SIZES {
        for (running, crew) in [(false, false), (true, false), (false, true), (true, true)] {
            let lead = if running { json!({"status": "busy", "display": {"kind": "working", "label": "Working"}, "capabilities": {"send": true, "steer": true, "interrupt": true}}) } else { json!({}) };
            let mut rt = lead_chat(&dir, lead, crew, size);
            for place in ["chat", "project"] {
                rt.update(move |s, _| crate::over::nav::go(s, if place == "chat" { agenthail_ui::nav::Route::session("lead") } else { agenthail_ui::nav::Route::project("p1") }));
                settled(&mut rt);
                for (queue, attachments) in [(false, false), (true, false), (false, true), (true, true)] {
                    docks(&mut rt, queue, attachments);
                    for lines in [30, 200] {
                        write_long(&mut rt, lines);
                        let what = format!("{size:?} {place} running={running} crew={crew} queue={queue} attachments={attachments} {lines} lines");
                        if crew {
                            assert!(at(&rt, "lead-line").is_some(), "{what}: the crew line is shown");
                        }
                        controls_fit(&rt, size, running, &what);
                        if queue && place == "chat" {
                            let dock = at(&rt, "composer-stack").unwrap();
                            assert!(dock[3] > 0.0, "{what}: the queue keeps a strip of its own {dock:?}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_one_line_draft_lays_out_as_before() {
    if !isolated("composer_fit::a_one_line_draft_lays_out_as_before") {
        return;
    }
    let dir = Dir::new("composer-fit-one-line");
    let mut rt = laid_out_in(1.0, "lead", &dir, (1200.0, 700.0), None);
    settled(&mut rt);
    assert_eq!(at(&rt, "composer-box"), Some([244.0, 610.0, 584.0, 42.0]), "the chat's box");
    assert_eq!(at(&rt, "send"), Some([796.0, 620.0, 24.0, 24.0]), "the chat's Send");
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::project("p1")));
    settled(&mut rt);
    assert_eq!(at(&rt, "composer-box"), Some([324.0, 614.0, 844.0, 40.0]), "the project's box");
    assert_eq!(at(&rt, "composer-row"), Some([332.0, 622.0, 828.0, 24.0]), "the project's row");
}

fn long_transcript(rt: &mut Runtime<App>, id: &'static str) {
    rt.update(move |s, _| {
        crate::load_pane(s, id);
        let items: Vec<feed::Item> = (0..60)
            .map(|i| {
                let (role, text) = if i % 2 == 0 { ("user", format!("Question {i} about the release plan")) } else { ("assistant", format!("Answer {i}: the release plan keeps every step in order, and this line runs long enough to wrap across the column.")) };
                serde_json::from_value(json!({"id": format!("m{i}"), "kind": "message", "role": role, "text": text})).unwrap()
            })
            .collect();
        if let Some(pane) = s.panes.get_mut(id) {
            pane.transcript.prepend(items);
            pane.rebuild(&mut 0);
        }
    });
    settled(rt);
}

#[test]
fn no_transcript_text_shows_under_the_box() {
    if !isolated("composer_fit::no_transcript_text_shows_under_the_box") {
        return;
    }
    let dir = Dir::new("composer-fit-strip");
    for theme in ["dark", "light"] {
        for crew in [false, true] {
            let what = format!("{theme} crew={crew}");
            let mut rt = lead_chat(&dir, json!({}), crew, (1200.0, 700.0));
            rt.set_system_dark(theme == "dark");
            super::diff_colours::zain(theme, true);
            long_transcript(&mut rt, "lead");
            let middle = rt.scroll_offset_f64("transcript-lead").expect("the transcript scrolls").1 as f32 / 2.0;
            rt.update(move |_, tx| tx.scroll_to_y("transcript-lead", middle));
            for _ in 0..120 {
                rt.frame(DT);
            }
            assert_eq!(at(&rt, "lead-line").is_some(), crew, "{what}: the crew line");
            let (view, boxed) = (at(&rt, "transcript-lead").unwrap(), at(&rt, "composer-box").unwrap());
            let bottom = boxed[1] + boxed[3];
            assert!(view[1] + view[3] <= bottom + 0.5, "{what}: the transcript {view:?} ends at the box's bottom edge {bottom}, so nothing of it is drawn in the strip below");
            let rows: Vec<[f32; 4]> = rt.elements().into_iter().filter(|e| !e.exiting && e.text.is_some() && e.path.contains("/rows-lead/")).map(|e| e.rect).collect();
            assert!(rows.iter().any(|r| r[1] + r[3] > bottom), "{what}: scrolled to the middle, rows run on past the box");
            let jump = at(&rt, "jump-to-latest").expect("Jump to latest while scrolled up");
            let covered = rt.state.chat().cover.composer.unwrap();
            assert!((covered[1] - (jump[1] + jump[3]) - feed::composer::Cover::GAP - 12.0).abs() < 0.5, "{what}: Jump to latest {jump:?} sits where it did, just above the box {covered:?}");
            let target = "transcript-lead".to_string();
            rt.update(move |_, tx| tx.scroll_to_bottom(target.clone()));
            settled(&mut rt);
            let last = rt.elements().into_iter().filter(|e| !e.exiting && e.text.is_some() && e.path.contains("/rows-lead/")).map(|e| e.rect[1] + e.rect[3]).fold(f32::MIN, f32::max);
            assert!(last <= covered[1] + 0.5, "{what}: at the end the last row ends at {last}, above the box {covered:?}");
        }
    }
}


#[test]
fn the_draft_takes_the_wheel_and_keeps_its_caret_in_view() {
    if !isolated("composer_fit::the_draft_takes_the_wheel_and_keeps_its_caret_in_view") {
        return;
    }
    let dir = Dir::new("composer-fit-wheel");
    let mut rt = lead_chat(&dir, json!({}), false, (1200.0, 700.0));
    long_transcript(&mut rt, "lead");
    write_long(&mut rt, 200);
    let field = at(&rt, "composer-field").unwrap();
    let (draft, chat) = (rt.scroll_offset_f64("composer-field").unwrap().1, rt.scroll_offset_f64("transcript-lead").unwrap().1);
    assert!(draft > 0.0, "typing at the end of a long draft scrolls the field to it");
    rt.wheel(field[0] + field[2] / 2.0, field[1] + field[3] / 2.0, 120.0);
    for _ in 0..30 {
        rt.frame(DT);
    }
    let (wheeled, still) = (rt.scroll_offset_f64("composer-field").unwrap().1, rt.scroll_offset_f64("transcript-lead").unwrap().1);
    assert!(wheeled < draft, "the wheel over the field scrolls the draft: {draft} -> {wheeled}");
    assert_eq!(still, chat, "and leaves the chat where it was");
    for _ in 0..80 {
        rt.key(rune::KeyEvent { key: rune::Key::Up, mods: rune::Mods::default() });
        rt.frame(DT);
        let caret = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("composer")).and_then(|e| e.caret).expect("the caret");
        assert!(inside(caret, at(&rt, "composer-field").unwrap()), "moving up a line keeps the caret {caret:?} in the field");
    }
}
