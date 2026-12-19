use agenthail_ui::theme::{space, radius};
use std::collections::HashMap;

use feed::catalog::Session;
use feed::composer::{TurnOptions, turn_label};
use rune::{El, row, text};
use rune_kit::Kit;

use crate::App;

#[derive(Default)]
pub struct Turns {
    fast: HashMap<String, bool>,
}

pub fn takes(x: &Session) -> bool {
    x.surface == feed::create::CODEX
}

pub fn fast(s: &App, id: &str) -> bool {
    s.turn.fast.get(id).copied().unwrap_or_default() && crate::session(s, id).is_some_and(takes)
}

pub fn options(s: &App, id: &str) -> Option<TurnOptions> {
    fast(s, id).then(TurnOptions::fast)
}

pub fn toggle(s: &mut App, id: &str) {
    let on = !fast(s, id);
    s.turn.fast.insert(id.to_string(), on);
}

pub fn rekey(s: &mut App, old: &str, new: &str) {
    if let Some(on) = s.turn.fast.remove(old) {
        s.turn.fast.entry(new.to_string()).or_insert(on);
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
        .px(6.0)
        .py(space::S2)
        .radius(radius::CONTROL)
        .role("button")
        .label(format!("Speed, {label}"))
        .help(if on { "Messages you send here ask for the fast tier. Press for normal." } else { "Messages you send here use the session's own tier. Press for fast." })
        .on_press(move |s: &mut App| toggle(s, &id))
        .child(text(label).font(k.text(agenthail_ui::theme::META)).color(if on { agenthail_ui::theme::ink() } else { agenthail_ui::theme::ink2() }));
    chip = if on { chip.fill(agenthail_ui::theme::selected()) } else { chip.hover(agenthail_ui::theme::hover()) };
    Some(chip)
}
