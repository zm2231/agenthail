use feed::prefs::Preference;
use rune::{El, row};
use rune_kit::{ControlSize, Kit};

use super::super::parts::{self, line, section};
use super::super::{Prefs, Read, Section, busy, write};

fn this_phone(k: &Kit) -> El {
    let shown = crate::alerts::shown();
    let on = shown.on;
    let switch = parts::switch("phone-alerts", "Alerts on this phone", on, shown.denied, move |_| crate::alerts::turn(!on), k);
    let mut rows = vec![line("Alerts on this phone", (shown.said != "On").then_some(shown.said), switch, k)];
    rows.extend(shown.problems.iter().map(|why| parts::problem(why.as_str(), k)));
    if shown.denied {
        let open = parts::button("Open iPhone Settings").control_size(ControlSize::Small).on_press(|_: &mut Prefs| crate::alerts::open_settings()).build(k).key("settings-phone-alerts-open");
        rows.push(parts::spread(row().gap(8.0).items_center().px(16.0).py(12.0)).child(open));
    }
    section("", rows, Some("When an agent finishes, fails or asks you something, on every computer this phone is paired with.".into()), k)
}

fn words(p: &Preference) -> (&str, &str) {
    match p.id.as_str() {
        "leadCompletionsOnly" => ("Only the lead, in projects with one", "Other agents there finish quietly."),
        "agentStartedTurns" => ("Work that agents start themselves", "Alerts you when it finishes."),
        _ => (&p.title, &p.detail),
    }
}

fn choices(s: &Prefs, list: &[Preference], k: &Kit) -> El {
    let rows = list
        .iter()
        .map(|p| {
            let (id, value) = (p.id.clone(), p.value);
            let (title, detail) = words(p);
            let control = parts::switch(&format!("preference-{}", p.id), title, value, busy(s), move |s| {
                let id = id.clone();
                write(s, format!("preference-{id}"), Section::Notify, &[Read::Preferences], move |c| c.set_notification_preference(&id, !value).map(drop));
            }, k);
            line(title, Some(detail.to_string()), control, k)
        })
        .collect();
    section("When agents finish", rows, Some("Questions and anything that needs you always come through.".into()), k)
}

pub fn page(s: &Prefs, k: &Kit) -> El {
    let mut out = parts::page().children(crate::alerts::available().then(|| this_phone(k)));
    if let Some(f) = s.notes.get(&Section::Notify) {
        out = out.child(parts::failure(s, f, k));
    }
    match &s.preferences {
        None => out.child(parts::reading("what alerts you", k)),
        Some(Err(f)) if f.denied => out.child(parts::failure(s, f, k)),
        Some(Err(_)) => out,
        Some(Ok(list)) if list.is_empty() => out,
        Some(Ok(list)) => out.child(choices(s, list, k)),
    }
}
