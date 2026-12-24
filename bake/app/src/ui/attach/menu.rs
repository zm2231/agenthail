use agenthail_ui::menu::{Menu, MenuItem};

use super::*;
use crate::ui::chat_pane;

fn run(s: &mut App, target: Target, act_: &'static str, tx: &mut Tx) {
    s.chat_mut().attach_menu = None;
    match (target, act_) {
        (Target::Image { session, attachment }, "open") => open_picture(s, &session, &attachment, Then::Open, tx),
        (Target::Image { session, attachment }, "look") => open_picture(s, &session, &attachment, Then::Look, tx),
        (Target::Image { session, attachment }, "reveal") => open_picture(s, &session, &attachment, Then::Reveal, tx),
        (Target::Image { attachment, .. }, "copy") => {
            if let Some(Picture::Ready(image)) = s.attach.pictures.get(&attachment.id) {
                tx.copy_image(image);
            }
        }
        (Target::File { session, item }, "open") => fetch_sent(s, &session, &item, Then::Open, tx),
        (Target::File { session, item }, "look") => fetch_sent(s, &session, &item, Then::Look, tx),
        (Target::File { session, item }, "reveal") => fetch_sent(s, &session, &item, Then::Reveal, tx),
        (Target::File { item, .. }, "copy") => {
            let path = item.files.first().map(|f| f.path.clone()).unwrap_or_default();
            copy_path(s, &item.id, &path, tx);
        }
        (Target::New { session }, way) => add::from(s, session, way, tx),
        (Target::Path { path, reason: None, .. }, "open") => act(tx, Then::Open, Path::new(&path)),
        (Target::Path { path, reason: None, .. }, "look") => act(tx, Then::Look, Path::new(&path)),
        (Target::Path { path, reason: None, .. }, "reveal") => act(tx, Then::Reveal, Path::new(&path)),
        (Target::Path { key, path, .. }, "copy") => copy_path(s, &key, &path, tx),
        _ => {}
    }
}

pub fn overlays(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let pane = s.chat().id;
    let Some(open) = &s.chat().attach_menu else { return };
    let mut m = Menu::new("attachment-menu").title(if matches!(open.target, Target::New { .. }) { "Attach" } else { "Attachment" }).open(true).min_width(200.0).at(open.at.x, open.at.y).on_close(move |s: &mut App| {
        chat_pane::within(s, pane, |s| s.chat_mut().attach_menu = None);
    });
    let reason = match &open.target {
        Target::Path { reason, .. } => reason.clone(),
        _ => None,
    };
    let entries: Vec<(&str, &'static str, bool)> = match &open.target {
        Target::New { .. } => add::ways(crate::device::takes_photos()),
        Target::Image { attachment, .. } => {
            let ready = matches!(s.attach.pictures.get(&attachment.id), Some(Picture::Ready(_)));
            vec![("Quick Look", "look", ready), ("Open in Preview", "open", ready), ("Show in Finder", "reveal", ready), ("Copy Image", "copy", ready)]
        }
        Target::File { session, item } => {
            let host = crate::session(s, session).map(|x| x.host.name.clone());
            let opens = attach::sent_reason(item, host.as_deref()).is_none();
            let path = item.files.first().is_some_and(|f| !f.path.is_empty());
            vec![("Quick Look", "look", opens), ("Open", "open", opens), ("Show in Finder", "reveal", opens), ("Copy Path", "copy", path)]
        }
        Target::Path { path, reason, .. } => {
            let opens = reason.is_none();
            vec![("Quick Look", "look", opens), ("Open", "open", opens), ("Show in Finder", "reveal", opens), ("Copy Path", "copy", !path.is_empty())]
        }
    };
    for (label, act_, enabled) in entries {
        let target = open.target.clone();
        let mut item = MenuItem::new(label).disabled(!enabled);
        if let Some(glyph) = add::glyph(act_) {
            item = item.icon(glyph);
        }
        if let (false, Some(why)) = (enabled, &reason) {
            item = item.description(why.clone());
        }
        m = m.item(item.on_select_tx(chat_pane::act(pane, move |s, tx| run(s, target.clone(), act_, tx))));
    }
    m.build(k, layer);
}

pub(super) fn menu_at(pane: chat_pane::Id, target: Target) -> impl Fn(&mut App, PointerPress, &mut Tx) + 'static {
    move |s: &mut App, at, _: &mut Tx| {
        chat_pane::activate(s, pane);
        chat_pane::within(s, pane, |s| s.chat_mut().attach_menu = Some(Open { target: target.clone(), at }));
    }
}
