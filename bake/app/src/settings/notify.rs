use feed::prefs::{Notify, NotifyStatus, Preference};
use rune::{El, row};
use rune_kit::{ControlSize, Kit};

use super::parts::{self, line, section};
use super::{Prefs, Read, Section, busy, notify, saving, write};

fn desktop(s: &Prefs, status: &NotifyStatus, k: &Kit) -> El {
    let toggling = busy(s);
    let on = status.enabled;
    let switch = parts::switch("desktop-notifications", "Desktop notifications", on, toggling, move |s| notify(s, if on { Notify::Disable } else { Notify::Enable }), k);
    let detail = if saving(s, Notify::Enable.action()) { "Asking macOS for permission…".to_string() } else { status.detail() };
    let test = parts::button("Send test notification")
        .control_size(ControlSize::Small)
        .disabled(!on || busy(s))
        .on_press(|s: &mut Prefs| notify(s, Notify::Test))
        .build(k)
        .key("settings-notify-test");
    let mut buttons = parts::spread(row().gap(8.0).items_center().px(16.0).py(12.0)).child(test);
    if status.denied() && !agenthail_ui::form::touch() {
        buttons = buttons.child(parts::button("Open System Settings…").control_size(ControlSize::Small).disabled(busy(s)).on_press(|s: &mut Prefs| notify(s, Notify::OpenSettings)).build(k));
    }
    let problem = status.problem().is_some() && !saving(s, Notify::Enable.action());
    let mut rows = vec![line("Desktop notifications", (!problem).then_some(detail), switch, k)];
    if problem {
        rows.push(parts::problem(status.detail(), k));
    }
    rows.push(buttons);
    section("", rows, Some("Agenthail notifies when an agent finishes or fails, and when a message can't be delivered.".into()), k)
}

fn this_phone(k: &Kit) -> El {
    let shown = crate::alerts::shown();
    let on = shown.on;
    let switch = parts::switch("phone-alerts", "Alerts on this phone", on, shown.denied, move |_| crate::alerts::turn(!on), k);
    let mut rows = vec![line("Alerts on this phone", Some(shown.said), switch, k)];
    rows.extend(shown.problems.iter().map(|why| parts::problem(why.as_str(), k)));
    if shown.denied {
        let open = parts::button("Open iPhone Settings").control_size(ControlSize::Small).on_press(|_: &mut Prefs| crate::alerts::open_settings()).build(k).key("settings-phone-alerts-open");
        rows.push(parts::spread(row().gap(8.0).items_center().px(16.0).py(12.0)).child(open));
    }
    section("", rows, Some("This phone is alerted when an agent finishes, fails or asks you something, on every computer it's paired with.".into()), k)
}

fn preferences(s: &Prefs, list: &[Preference], k: &Kit) -> El {
    let rows = list
        .iter()
        .map(|p| {
            let (id, value) = (p.id.clone(), p.value);
            let key = format!("preference-{}", p.id);
            let control = parts::switch(&key, &p.title, value, busy(s), move |s| {
                let id = id.clone();
                write(s, format!("preference-{id}"), Section::Notify, &[Read::Preferences], move |c| c.set_notification_preference(&id, !value).map(drop));
            }, k);
            line(&p.title, Some(p.detail.clone()), control, k)
        })
        .collect();
    section("What notifies", rows, None, k)
}

pub fn page(s: &Prefs, k: &Kit) -> El {
    let mut out = parts::page();
    if let Some(f) = s.notes.get(&Section::Notify) {
        out = out.child(parts::failure(s, f, k));
    }
    match &s.settings {
        _ if crate::alerts::available() => out = out.child(this_phone(k)),
        None => out = out.child(parts::reading("notification access", k)),
        Some(Err(_)) if super::view_only(s) => {}
        Some(Err(f)) => out = out.child(parts::failure(s, f, k)),
        Some(Ok(st)) => out = out.child(desktop(s, &st.notifications, k)),
    }
    match &s.preferences {
        None => out.child(parts::reading("notification preferences", k)),
        Some(Err(f)) => out.child(parts::failure(s, f, k)),
        Some(Ok(list)) if list.is_empty() => out,
        Some(Ok(list)) => out.child(preferences(s, list, k)),
    }
}
