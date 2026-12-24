use agenthail_ui::form;
use rune::{FileHandle, FileHandleProvider};

use super::rows_memo_lines::settle;
use super::*;

const PHONE: (f32, f32) = (402.0, 874.0);

fn chat(dir: &Dir, size: (f32, f32)) -> Runtime<App> {
    let a = session("a", 0, json!({"capabilities": {"send": true, "attach": true}}));
    let mut rt = runtime(app(vec![a], dir), size);
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("a")));
    settle(&mut rt);
    rt
}

fn press(rt: &mut Runtime<App>, label: &str) {
    let r = rt.elements().into_iter().find(|e| !e.exiting && e.label.as_deref() == Some(label)).unwrap_or_else(|| panic!("{label} is on screen")).rect;
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn names(rt: &Runtime<App>) -> Vec<String> {
    rt.state.attach.tray.chips("a").iter().map(|c| c.name.clone()).collect()
}

fn attached(rt: &mut Runtime<App>, chips: usize) {
    let started = std::time::Instant::now();
    settle(rt);
    while names(rt).len() < chips || crate::ui::attach::adding(&rt.state, "a") != 0 {
        assert!(started.elapsed() < WAIT, "{chips} chips never settled: {:?}", names(rt));
        std::thread::sleep(std::time::Duration::from_millis(5));
        settle(rt);
    }
}

struct Library(Vec<u8>, u64);

impl FileHandleProvider for Library {
    fn reader(&self) -> std::io::Result<Box<dyn std::io::Read + Send>> {
        Ok(Box::new(std::io::Cursor::new(self.0.clone())))
    }

    fn size(&self) -> Option<u64> {
        Some(self.1)
    }
}

fn from_library(name: &str, size: u64) -> FileHandle {
    let picked = FileHandle::from_provider(name, Library(picture(), size));
    assert!(picked.path().is_none(), "the phone's library hands over pictures without a path");
    picked
}

fn picture() -> Vec<u8> {
    let mut out = Vec::new();
    let mut png = png::Encoder::new(&mut out, 6, 4);
    png.set_color(png::ColorType::Rgb);
    png.write_header().and_then(|mut w| w.write_image_data(&[90; 72])).expect("the picture encodes");
    out
}

#[test]
fn the_paperclip_on_a_phone_offers_the_library_and_files_and_attaches_what_is_picked() {
    if !isolated("attach_phone::the_paperclip_on_a_phone_offers_the_library_and_files_and_attaches_what_is_picked") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("attach-phone");
    let mut rt = chat(&dir, PHONE);

    press(&mut rt, "Attach files or images");
    assert!(!rt.file_dialog_handles(), "nothing opens until a source is chosen");
    press(&mut rt, "Photo Library");
    assert!(rt.state.chat().attach_menu.is_none(), "choosing closes the sheet");
    assert!(rt.file_dialog_multiple() && rt.file_dialog_handles(), "several photos can be picked at once");
    rt.resolve_file_dialog_handles(Some(vec![from_library("IMG_0002.png", 90), from_library("IMG_0001.png", 90)])).unwrap();
    attached(&mut rt, 2);
    assert_eq!(names(&rt), ["IMG_0002.png", "IMG_0001.png"], "in the order picked");
    assert!(rt.state.attach.tray.chips("a").iter().all(|c| c.image));

    press(&mut rt, "Attach files or images");
    press(&mut rt, "Photo Library");
    rt.resolve_file_dialog_handles(None).unwrap();
    attached(&mut rt, 2);
    assert_eq!(names(&rt).len(), 2, "cancelling adds nothing");

    press(&mut rt, "Attach files or images");
    press(&mut rt, "Photo Library");
    rt.resolve_file_dialog_handles(Some(vec![from_library("huge.png", feed::attach::MAX_FILE_BYTES + 1)])).unwrap();
    attached(&mut rt, 2);
    assert!(rt.state.status_line["a"].contains("huge.png is larger than 25 MB"));

    let notes = dir.0.join("notes.txt");
    std::fs::write(&notes, "hello").unwrap();
    press(&mut rt, "Attach files or images");
    press(&mut rt, "Choose File");
    rt.resolve_file_dialog_files(Some(vec![notes])).unwrap();
    attached(&mut rt, 3);
    assert_eq!(names(&rt)[2], "notes.txt");
}

#[test]
fn a_photo_taken_attaches_to_its_chat_and_a_refused_camera_says_so() {
    if !isolated("attach_phone::a_photo_taken_attaches_to_its_chat_and_a_refused_camera_says_so") {
        return;
    }
    let dir = Dir::new("attach-photo");
    let mut rt = chat(&dir, (1440.0, 900.0));
    let taken = picture();
    rt.update(move |s, _| {
        crate::over::nav::go(s, agenthail_ui::nav::Route::home());
        crate::ui::attach::took(s, "a", Ok(Box::new(move || Some(taken))));
    });
    attached(&mut rt, 1);
    assert_eq!(names(&rt), ["Photo.jpg"], "the photo goes to the chat the camera was opened from");
    rt.update(|s, _| crate::ui::attach::took(s, "a", Err("Allow the camera".into())));
    settle(&mut rt);
    assert_eq!(names(&rt).len(), 1);
    assert!(rt.state.status_line["a"].contains("Allow the camera"));
}

#[test]
fn the_paperclip_in_a_window_opens_the_file_dialog_at_once() {
    if !isolated("attach_phone::the_paperclip_in_a_window_opens_the_file_dialog_at_once") {
        return;
    }
    let dir = Dir::new("attach-window");
    let mut rt = chat(&dir, (1440.0, 900.0));
    press(&mut rt, "Attach files or images");
    assert!(rt.state.chat().attach_menu.is_none());
    assert!(rt.file_dialog_multiple() && !rt.file_dialog_handles());
}
