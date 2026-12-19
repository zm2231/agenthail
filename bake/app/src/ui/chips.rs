use agenthail_ui::theme::{space, radius};
use feed::catalog::Session;
use feed::settings::{Chip, ContextUsage};
use rune::{El, icon, row, text};
use rune_kit::{Kit, ProgressCircle};

use crate::App;
use agenthail_ui::icons;
use crate::ui::session_menu::{chips_for, compact};

fn chip_el(s: &App, x: &Session, chip: &Chip, k: &Kit) -> El {
    let busy = s.menus.busy.contains(&(x.id.clone(), chip.key));
    let label = if busy { "Changing…".to_string() } else { chip.label() };
    let mut el = row()
        .key(format!("chip-{}-trigger", chip.key))
        .gap(space::S2)
        .items_center()
        .px(6.0)
        .py(space::S2)
        .radius(radius::CONTROL)
        .fill(agenthail_ui::theme::hover())
        .label(format!("{}, {}", chip.name, chip.label()))
        .child(text(label).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink2()).truncate().max_w(200.0));
    if let Some(note) = &chip.note {
        el = el.description(note.clone());
    }
    if !chip.changeable || busy {
        return el;
    }
    let (id, key) = (x.id.clone(), chip.key);
    el.hover(agenthail_ui::theme::hover())
        .on_press(move |s: &mut App| {
            s.menus.open = None;
            s.menus.chip = match &s.menus.chip {
                Some((open, k)) if *open == id && *k == key => None,
                _ => Some((id.clone(), key)),
            };
        })
        .child(icon(&icons::SELECTOR, k.text_size(10.0)).color(agenthail_ui::theme::ink3()))
}

fn context_el(usage: &ContextUsage, k: &Kit) -> El {
    let mut r = row().key("context-use").gap(space::S4).items_center().px(6.0).label(format!("Context {}", usage.label()));
    if let Some(f) = usage.fraction() {
        r = r.child(ProgressCircle::new(f).size(14.0).label("Context used").build(k));
    }
    let words = if usage.compacting { "Compacting…".to_string() } else { usage.label() };
    r.child(text(words).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3()))
}

fn compact_el(s: &App, x: &Session, k: &Kit) -> El {
    let busy = s.menus.busy.contains(&(x.id.clone(), "compact"));
    let id = x.id.clone();
    let mut b = row()
        .key("compact")
        .gap(space::S4)
        .items_center()
        .px(6.0)
        .py(space::S2)
        .radius(radius::CONTROL)
        .fill(agenthail_ui::theme::hover())
        .role("button")
        .child(icon(&icons::SHRINK, k.text_size(12.0)).color(agenthail_ui::theme::ink3()))
        .child(text(if busy { "Compacting…" } else { "Compact" }).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink2()));
    if !busy {
        b = b.hover(agenthail_ui::theme::hover()).on_press(move |s: &mut App| compact(s, &id));
    }
    b
}

pub fn turn(s: &App, x: &Session, k: &Kit) -> Vec<El> {
    let mut r: Vec<El> = chips_for(s, &x.id).iter().map(|chip| chip_el(s, x, chip, k)).collect();
    if let Some(usage) = s.menus.context.get(&x.id) {
        r.push(context_el(usage, k));
    } else if let Some(error) = s.menus.context_error.get(&x.id) {
        r.push(text(format!("Context use unknown: {error}")).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3()).truncate().max_w(280.0).key("context-use"));
    }
    if x.capabilities.compact {
        r.push(compact_el(s, x, k));
    }
    if let Some(note) = s.menus.note.get(&x.id) {
        r.push(text(note.clone()).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3()));
    }
    r
}
