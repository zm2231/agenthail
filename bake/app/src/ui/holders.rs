use super::spot::Spot;
use feed::catalog::Session;
use feed::holders::{self, pins};
use rune::{El, icon, text};
use agenthail_ui::menu::{Menu, MenuItem};
use rune_kit::{Kit, Placement};

use agenthail_ui::icons;

use super::chat_pane::within;
use crate::App;

pub fn row(s: &App, x: &Session, k: &Kit) -> Option<El> {
    let shared = x.shared_holders();
    if shared.is_empty() {
        return None;
    }
    let picked = pins().picked(x);
    let words = picked.map_or("Choose a terminal".to_string(), |h| format!("pid {}", h.pid));
    let said = picked.map_or(format!("Open in {} terminals. Choose a terminal", shared.len()), |h| format!("Sending to terminal {}", h.label()));
    let id = x.id.clone();
    let at = Spot::drawn(s);
    let open = s.chat().holder_menu.as_ref().is_some_and(|(id, there)| *id == x.id && *there == at);
    let value = rune::row().gap(5.0).items_center().child(icon(&icons::TERMINAL, k.text_size(12.0)).color(agenthail_ui::theme::ink3())).child(text(words).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink()));
    let fact = super::chips::fact("Terminal", value, k).help(holders::summary(shared));
    Some(super::chips::pickable(fact, format!("{}-trigger", at.key("holder-picker")), said, k).on_press(super::chat_pane::act(s.chat().id, move |s, _| s.chat_mut().holder_menu = if open { None } else { Some((id.clone(), at)) })))
}

pub fn overlays(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let pane = s.chat().id;
    let here = Spot::drawn(s);
    let Some(x) = s.chat().holder_menu.as_ref().filter(|(id, at)| *at == here && here.chat(s) == Some(id)).and_then(|(id, _)| crate::session(s, id)) else { return };
    let shared = x.shared_holders();
    if shared.is_empty() {
        return;
    }
    let picked = pins().picked(x).map(|h| h.pid);
    let id = x.id.clone();
    let mut m = Menu::new(Spot::drawn(s).key("holder-picker")).open(true).min_width(220.0).placement(Placement::BottomStart).on_close(move |s: &mut App| {
        within(s, pane, |s| s.chat_mut().holder_menu = None);
    }).group_label("Terminal");
    let none = id.clone();
    m = m.item(MenuItem::new("Choose a terminal").checked(picked.is_none()).on_select(move |s: &mut App| {
        within(s, pane, |s| pick(s, &none, None));
    }));
    for h in shared {
        let (id, pin) = (id.clone(), h.pin());
        m = m.item(MenuItem::new(h.label()).checked(picked == Some(h.pid)).on_select(move |s: &mut App| {
            within(s, pane, |s| pick(s, &id, Some(pin)));
        }));
    }
    m.build(k, layer);
}

/// The menu goes with the place it was opened in. Whether it did.
pub fn let_go(s: &mut App) -> bool {
    let gone = s.chat().holder_menu.as_ref().is_some_and(|(id, at)| at.chat(s) != Some(id));
    if gone {
        s.chat_mut().holder_menu = None;
    }
    gone
}

fn pick(s: &mut App, id: &str, pin: Option<holders::Pin>) {
    pins().pick(id, pin);
    s.chat_mut().holder_menu = None;
}
