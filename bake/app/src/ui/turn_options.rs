use std::collections::HashMap;

use feed::catalog::Session;
use feed::composer::{TurnOptions, turn_label};
use rune::{El, text};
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

pub fn row(s: &App, x: &Session, k: &Kit) -> Option<El> {
    if !takes(x) {
        return None;
    }
    let on = fast(s, &x.id);
    let label = turn_label(on);
    let id = x.id.clone();
    let value = text(label).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink());
    let fact = super::chips::fact("Speed", value, k).help(if on { "Messages you send here ask for the fast tier. Press for normal." } else { "Messages you send here use the session's own tier. Press for fast." });
    Some(super::chips::pickable(fact, "turn-speed".into(), format!("Speed, {label}"), k).on_press(move |s: &mut App| toggle(s, &id)))
}
