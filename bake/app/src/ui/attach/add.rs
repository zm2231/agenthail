use std::num::NonZeroUsize;

use rune::{FileHandle, PhotoPickerError, PhotoPickerOptions};

use super::*;
use crate::device;

const PHOTO_NAME: &str = "Photo.jpg";

pub(super) fn pressed(s: &mut App, tx: &mut Tx) {
    let Some(session) = target(s) else { return };
    if !agenthail_ui::form::touch() {
        return files(session, tx);
    }
    tx.blur();
    s.attach.menu = Some(Open { target: Target::New { session }, at: PointerPress { x: 0.0, y: 0.0 } });
}

pub(super) fn ways(camera: bool) -> Vec<(&'static str, &'static str, bool)> {
    let mut ways = vec![("Photo Library", "photos", true), ("Choose File", "files", true)];
    if camera {
        ways.insert(1, ("Take Photo", "camera", true));
    }
    ways
}

pub(super) fn glyph(way: &str) -> Option<&'static Icon> {
    match way {
        "photos" => Some(&icons::IMAGE),
        "camera" => Some(&icons::CAMERA),
        "files" => Some(&icons::FILE),
        _ => None,
    }
}

pub(super) fn from(s: &mut App, session: String, way: &str, tx: &mut Tx) {
    match way {
        "photos" => photos(s, session, tx),
        "camera" => device::take_photo(Box::new(move |s, answer| took(s, &session, answer))),
        _ => files(session, tx),
    }
}

fn files(id: String, tx: &mut Tx) {
    let options = FileDialogOptions { title: "Attach files or images".into(), ..Default::default() };
    tx.open_files(options, move |s: &mut App, result, _| match result {
        Ok(Some(paths)) => add_paths(s, &id, paths),
        Ok(None) => {}
        Err(error) => crate::note(s, &id, format!("Couldn't open the file picker: {error}")),
    });
}

fn photos(s: &mut App, id: String, tx: &mut Tx) {
    let room = attach::MAX_COUNT.saturating_sub(s.attach.tray.chips(&id).len());
    let options = PhotoPickerOptions::new().selection_limit(Some(NonZeroUsize::new(room).unwrap_or(NonZeroUsize::MIN)));
    tx.pick_photos(options, move |s: &mut App, result, _| match result {
        Ok(Some(picked)) => add_picked(s, &id, picked),
        Ok(None) => {}
        Err(PhotoPickerError::Unsupported) => crate::note(s, &id, "The photo library isn't available here.".into()),
        Err(PhotoPickerError::Failed(error)) => crate::note(s, &id, format!("Couldn't attach from the photo library: {error}")),
    });
}

fn add_picked(s: &mut App, id: &str, picked: Vec<FileHandle>) {
    let names = picked.iter().map(|p| p.name().to_string()).collect();
    prepare(s, id, names, move || picked.iter().map(read).collect());
}

fn read(picked: &FileHandle) -> Result<Prepared, Problem> {
    picked.path().map_or_else(|| Err(Problem::Unreadable(picked.name().into())), attach::file)
}

pub(crate) fn took(s: &mut App, id: &str, answer: Result<device::Photo, String>) {
    match answer {
        Ok(photo) => prepare(s, id, vec![PHOTO_NAME.into()], move || vec![photo().ok_or_else(|| Problem::Unreadable(PHOTO_NAME.into())).and_then(|jpeg| attach::picture(PHOTO_NAME, &jpeg))]),
        Err(why) => crate::note(s, id, why),
    }
}
