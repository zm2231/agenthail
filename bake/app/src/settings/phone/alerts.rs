use feed::prefs::Preference;
use rune::{El, row};
use rune_kit::{ControlSize, Kit};

use super::super::parts::{self, Blocks, line, section};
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
    section("", rows, Some("When an agent finishes, fails or asks you something, on any paired computer.".into()), k)
}

fn words(p: &Preference) -> (&str, &str) {
    match p.id.as_str() {
        "leadCompletionsOnly" => ("Only the project lead", "In projects with a lead, other agents finish quietly."),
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

pub fn page(s: &Prefs, k: &Kit) -> Blocks {
    let mut rest: Vec<El> = s.notes.get(&Section::Notify).map(|f| parts::failure(s, f, k)).into_iter().collect();
    match &s.preferences {
        None => rest.push(parts::reading("what alerts you", k)),
        Some(Err(f)) if f.denied => rest.push(parts::failure(s, f, k)),
        Some(Ok(list)) if !list.is_empty() => rest.push(choices(s, list, k)),
        Some(_) => {}
    }
    Blocks::new(crate::alerts::available().then(|| this_phone(k)), rest)
}
