use feed::devices::Host;
use rune::{Color, El, col, el, icon, row, text};
use rune_kit::{ControlSize, Kit};
use time::OffsetDateTime;

use super::super::parts::{self, section};
use super::super::{Prefs, standing};
use agenthail_ui::icons;
use agenthail_ui::theme::{self, BODY, META, space};

fn state(h: &Host) -> (String, Color) {
    match h.state.as_str() {
        "unreachable" => ("Can't be reached".into(), theme::ink2()),
        "connected" | "connecting" => (h.state_label(), theme::ink2()),
        _ => (h.state_label(), theme::fail()),
    }
}

fn computer(name: &str, (said, color): (String, Color), more: Vec<(String, Color)>, k: &Kit) -> El {
    let small = |(words, color): (String, Color)| parts::wrapped(text(words).font(k.text(META)).color(color));
    col().w_full().gap(space::S2).px(space::S16).py(space::S12).child(parts::told(text(name.to_string()).font(k.text(BODY)).color(theme::ink()))).child(small((said, color))).children(more.into_iter().map(small))
}

fn other(s: &Prefs, h: &Host, k: &Kit) -> El {
    let told = |words: &Option<String>| words.clone().filter(|w| !w.trim().is_empty());
    let (id, reason) = (format!("computer-{}", h.id), told(&h.detail));
    let open = s.overview.shows(&id);
    let more = [(reason.clone().filter(|_| open), theme::ink2()), (told(&h.notice), theme::fail())].into_iter().filter_map(|(words, color)| Some((words?, color))).collect();
    let row = computer(&h.name, state(h), more, k);
    let row = if reason.is_none() {
        row
    } else {
        let turn = icon(if open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, k.text_size(14.0)).color(theme::ink3()).shrink_by(0.0);
        let said = format!("{}, {}. {}", h.name, state(h).0, if open { "Hide why" } else { "Why" });
        let key = id.clone();
        rune::row().w_full().pr(space::S16).items_center().hover(theme::hover()).role("button").label(said).expanded(open).on_press(move |s: &mut Prefs| s.overview.flip(&key)).child(row.w(1.0).grow(1.0)).child(turn)
    };
    row.key(format!("settings-{id}"))
}

fn add(s: &mut Prefs) {
    crate::ui::delivery::ask(crate::ui::delivery::Asked::AddComputer);
    super::super::touch::away(s);
}

pub fn page(s: &Prefs, k: &Kit) -> El {
    let here = if standing::away(s) { "Can't be reached" } else { "This phone is connected here" };
    let mut rows = vec![computer(&crate::pairing::here(), (here.into(), theme::ink2()), Vec::new(), k).key("settings-computer-here")];
    match &s.base {
        None => rows.push(parts::words("Reading the other computers…", k)),
        Some(Ok(b)) => rows.extend(b.daemon.hosts.iter().flatten().map(|h| other(s, h, k))),
        Some(Err(_)) => {}
    }
    let mut out = parts::page().child(section("", rows, None, k));
    if crate::pairing::on() {
        out = out.child(row().child(parts::button("Add a computer").control_size(ControlSize::Small).on_press(add).build(k).key("settings-add-computer")));
    }
    if let Some(d) = &s.dev.own {
        out = out.child(section("", vec![parts::line(d.title(), Some(d.detail(OffsetDateTime::now_utc())), el(), k).key("settings-own-device")], None, k));
    }
    out
}
