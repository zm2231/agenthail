use agenthail_ui::{form, theme::{self, META, radius, space}};
use feed::catalog::Session;
use feed::settings::Chip;
use rune::{El, icon, row, text};
use rune_kit::{Kit, ProgressCircle};

use crate::App;
use agenthail_ui::icons;
use crate::ui::session_menu::{chips_for, compact};
use crate::ui::spot::Spot;

pub fn fact(name: &str, value: El, k: &Kit) -> El {
    row()
        .w_full()
        .min_h(form::target(k.text_size(24.0)))
        .gap(space::S8)
        .items_center()
        .child(text(name.to_string()).font(k.text(META)).color(theme::ink3()))
        .child(super::spacer())
        .child(value)
}

pub fn pickable(fact: El, key: String, label: String, k: &Kit) -> El {
    fact.child(icon(&icons::CHEVRON_DOWN, k.text_size(10.0)).color(theme::ink3())).key(key).px(space::S8).mx(-space::S8).radius(radius::CONTROL).role("button").label(label).hover(theme::hover())
}

fn chip_row(s: &App, x: &Session, chip: &Chip, k: &Kit) -> El {
    let busy = s.menus.busy.contains(&(x.id.clone(), chip.key));
    let value = if busy { "Changing…".to_string() } else { chip.label() };
    let mut el = fact(chip.name, text(value).font(k.text(META)).color(theme::ink()).truncate().max_w(180.0), k);
    if let Some(note) = &chip.note {
        el = el.description(note.clone());
    }
    let at = Spot::drawn(s);
    let key = format!("{}-trigger", at.key(&format!("chip-{}", chip.key)));
    if !chip.changeable || busy {
        return el.key(key).label(format!("{}, {}", chip.name, chip.label()));
    }
    let (id, which) = (x.id.clone(), chip.key);
    pickable(el, key, format!("{}, {}", chip.name, chip.label()), k).on_press(move |s: &mut App| {
        s.menus.open = None;
        let here = std::mem::replace(&mut s.menus.at, at) == at;
        s.menus.chip = match &s.menus.chip {
            Some((open, k)) if here && *open == id && *k == which => None,
            _ => Some((id.clone(), which)),
        };
    })
}

fn context_row(s: &App, x: &Session, k: &Kit) -> Option<El> {
    let compacting = s.menus.busy.contains(&(x.id.clone(), "compact"));
    let mut value = row().key("context-use").gap(space::S8).items_center().justify_end().flex_wrap().shrink().min_w(0.0);
    if let Some(usage) = s.menus.context.get(&x.id) {
        if let Some(f) = usage.fraction() {
            value = value.child(ProgressCircle::new(f).size(14.0).label("Context used").build(k));
        }
        let words = if usage.compacting { "Compacting…".to_string() } else { usage.label() };
        value = value.label(format!("Context {}", usage.label())).child(text(words).font(k.text(META)).color(theme::ink()));
    } else if let Some(error) = s.menus.context_error.get(&x.id) {
        value = value.child(text(format!("unknown: {error}")).font(k.text(META)).color(theme::ink3()).truncate().max_w(180.0));
    } else if !x.capabilities.compact {
        return None;
    }
    if x.capabilities.compact {
        let id = x.id.clone();
        let mut button = row()
            .key("compact")
            .min_h(form::target(0.0))
            .gap(space::S4)
            .items_center()
            .px(6.0)
            .py(space::S2)
            .radius(radius::CONTROL)
            .fill(theme::hover())
            .role("button")
            .child(icon(&icons::SHRINK, k.text_size(12.0)).color(theme::ink3()))
            .child(text(if compacting { "Compacting…" } else { "Compact" }).font(k.text(META)).color(theme::ink2()));
        if !compacting {
            button = button.hover(theme::selected()).on_press(move |s: &mut App| compact(s, &id));
        }
        value = value.child(button);
    }
    Some(fact("Context", value, k))
}

pub fn rows(s: &App, x: &Session, k: &Kit) -> Vec<El> {
    let agent = row().key("session-agent").gap(space::S4).items_center().child(crate::marks::kind(&x.surface, k)).child(text(x.surface.clone()).font(k.text(META)).color(theme::ink()));
    let mut out = vec![fact("Agent", agent, k)];
    out.extend(chips_for(s, &x.id).iter().map(|chip| chip_row(s, x, chip, k)));
    out.extend(super::turn_options::row(s, x, k));
    out.extend(context_row(s, x, k));
    out.extend(super::holders::row(s, x, k));
    if let Some(note) = s.menus.note.get(&x.id) {
        out.push(text(note.clone()).font(k.text(META)).color(theme::ink3()).wrap().key("session-settings-note"));
    }
    out
}
