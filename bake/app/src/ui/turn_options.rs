use std::collections::HashSet;

use feed::catalog::Session;
use feed::composer::{TurnOptions, turn_label};
use rune::{El, row, text};
use rune_kit::Kit;

use crate::App;
use crate::theme::{META_BOLD, muted};

#[derive(Default)]
pub struct Turns {
    fast: HashSet<String>,
}

pub fn takes(x: &Session) -> bool {
    x.surface == feed::create::CODEX
}

pub fn fast(s: &App, id: &str) -> bool {
    s.turn.fast.contains(id) && crate::session(s, id).is_some_and(takes)
}

pub fn options(s: &App, id: &str) -> Option<TurnOptions> {
    fast(s, id).then(TurnOptions::fast)
}

pub fn toggle(s: &mut App, id: &str) {
    if !s.turn.fast.remove(id) {
        s.turn.fast.insert(id.to_string());
    }
}

pub fn rekey(s: &mut App, old: &str, new: &str) {
    if s.turn.fast.remove(old) {
        s.turn.fast.insert(new.to_string());
    }
}

pub fn chip(s: &App, x: &Session, k: &Kit) -> Option<El> {
    if !takes(x) {
        return None;
    }
    let on = fast(s, &x.id);
    let label = turn_label(on);
    let id = x.id.clone();
    let mut chip = row()
        .key("composer-turn-speed")
        .px(8.0)
        .py(3.0)
        .radius(7.0)
        .role("button")
        .label(format!("Speed, {label}"))
        .help(if on { "Messages you send here run on the fast tier. Press for normal." } else { "Messages you send here run at normal speed. Press for fast." })
        .on_press(move |s: &mut App| toggle(s, &id))
        .child(text(label).font(k.text(META_BOLD)).color(if on { crate::theme::text() } else { muted() }));
    chip = if on { chip.fill(crate::theme::ink(0.10)) } else { chip.hover(crate::theme::ink(0.08)) };
    Some(chip)
}
