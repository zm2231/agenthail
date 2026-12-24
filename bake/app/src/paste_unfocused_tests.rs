use super::rows_memo_lines::settle;
use super::*;

fn attaching(dir: &Dir) -> Runtime<App> {
    let a = session("a", 0, json!({"capabilities": {"send": true, "attach": true}}));
    let mut rt = runtime(app(vec![a], dir), (1440.0, 900.0));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("a")));
    settle(&mut rt);
    rt
}

fn names(rt: &Runtime<App>) -> Vec<String> {
    rt.state.attach.tray.chips("a").iter().map(|c| c.name.clone()).collect()
}

fn settled(rt: &mut Runtime<App>, chips: usize) {
    let started = std::time::Instant::now();
    settle(rt);
    while names(rt).len() < chips || crate::ui::attach::adding(&rt.state, "a") != 0 {
        assert!(started.elapsed() < WAIT, "{chips} chips never settled: {:?}", names(rt));
        std::thread::sleep(std::time::Duration::from_millis(5));
        settle(rt);
    }
}

fn blur(rt: &mut Runtime<App>) {
    rt.update(|s, tx| {
        s.chat_mut().composer.focused = false;
        tx.blur();
    });
    settle(rt);
    assert!(!rt.state.chat().composer.focused);
}

#[test]
fn a_paste_with_the_message_box_unfocused_attaches_to_the_open_session() {
    if !isolated("paste_unfocused::a_paste_with_the_message_box_unfocused_attaches_to_the_open_session") {
        return;
    }
    let dir = Dir::new("paste-unfocused");
    let file = std::path::Path::new(&dir.path()).join("notes.txt");
    std::fs::write(&file, b"paste check").unwrap();
    let mut rt = attaching(&dir);

    blur(&mut rt);
    rt.paste_content(rune::ClipboardContent::new("notes.txt").with_files([file]));
    settled(&mut rt, 1);
    assert_eq!(names(&rt), ["notes.txt"]);
    assert!(rt.state.chat().composer.focused, "the message box takes focus");
    assert_eq!(rt.state.chat().composer.text, "");

    blur(&mut rt);
    let png: Vec<u8> = vec![
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0, 3, 1, 1,
        0, 201, 254, 146, 239, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    let image = rune::clipboard::ClipboardImage::from_png(png).unwrap();
    rt.paste_content(rune::ClipboardContent::new("").with_image(image));
    settled(&mut rt, 2);
    assert_eq!(names(&rt), ["notes.txt", "Pasted image.png"]);

    blur(&mut rt);
    rt.paste_content(rune::ClipboardContent::new("short words"));
    settle(&mut rt);
    assert_eq!(rt.state.chat().composer.text, "short words");
    assert!(rt.state.chat().composer.focused);

    blur(&mut rt);
    let long = (1..=40).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
    assert!(feed::paste::is_long(&long));
    rt.paste_content(rune::ClipboardContent::new(long.clone()));
    settle(&mut rt);
    let shown = rt.state.chat().composer.text.clone();
    assert!(shown.starts_with("short words") && shown.len() > "short words".len() && !shown.contains("line 40"), "{shown}");
    assert_eq!(crate::ui::paste::expand(&crate::ui::paste::draft(&rt.state)), format!("short words{long}"));
}

#[test]
fn a_paste_with_nothing_focused_off_a_session_page_does_nothing() {
    if !isolated("paste_unfocused::a_paste_with_nothing_focused_off_a_session_page_does_nothing") {
        return;
    }
    let dir = Dir::new("paste-unfocused-now");
    let a = session("a", 0, json!({"capabilities": {"send": true, "attach": true}}));
    let mut rt = runtime(app(vec![a], &dir), (1440.0, 900.0));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::home()));
    settle(&mut rt);
    rt.paste_content(rune::ClipboardContent::new("short words"));
    settle(&mut rt);
    assert_eq!(rt.state.chat().composer.text, "");
    assert!(names(&rt).is_empty());
}
