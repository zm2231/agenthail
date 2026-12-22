use feed::prefs::{self, Failure, Person};
use rune::{El, Tx, row};
use rune_kit::{ControlSize, Kit, RadioGroup, RadioItem, TextInput};

use super::parts::{self, line, section};
use super::{Prefs, Read, Section, busy, write};

const READ_ONLY: &str = "This app's sign-in doesn't include the settings permission, so these show read-only. Usage limit and Claude root settings need that permission to be read.";

const GENERAL: &[Read] = &[Read::Settings, Read::Base];

fn save_name(s: &mut Prefs, current: &Person) {
    if let Some(name) = prefs::name_submission(&s.name.text, current) {
        write(s, "person-name", Section::General, &[Read::Base], move |c| c.set_person_name(&name));
    }
}

fn name_section(s: &Prefs, person: &Person, writable: bool, k: &Kit) -> El {
    let busy = busy(s);
    let current = person.clone();
    let input = TextInput::new(&s.name)
        .label("Your name")
        .placeholder(person.name.clone())
        .width(None)
        .disabled(!writable || busy)
        .on_edit(|s: &mut Prefs| &mut s.name)
        .on_submit(move |s: &mut Prefs, _: &mut Tx| save_name(s, &current))
        .build(k);
    let current = person.clone();
    let save = parts::button("Save")
        .control_size(ControlSize::Small)
        .disabled(!writable || busy || prefs::name_submission(&s.name.text, person).is_none())
        .on_press(move |s: &mut Prefs| save_name(s, &current))
        .build(k)
        .key("settings-name-save");
    let mut buttons = parts::spread(row().gap(8.0).items_center()).child(save);
    if person.set {
        let reset = parts::button("Use this account's name")
            .control_size(ControlSize::Small)
            .disabled(!writable || busy)
            .on_press(|s: &mut Prefs| {
                s.name = rune::TextEdit::new("");
                write(s, "person-name", Section::General, &[Read::Base], |c| c.set_person_name(""));
            })
            .build(k)
            .key("settings-name-reset");
        buttons = buttons.child(reset);
    }
    let field = rune::col().w_full().gap(12.0).px(16.0).py(12.0).child(input).child(buttons);
    section("Your name", vec![field], Some(prefs::name_footer(person)), k)
}

fn composer(k: &Kit) -> El {
    let shown = !feed::notice::shared().hidden;
    let flip = parts::switch("turn-notice", "Show the terminal session note above the message box", shown, false, |_: &mut Prefs| {
        feed::notice::change(|n| n.set_shown(n.hidden));
        agenthail_ui::wake::poke();
    }, k);
    section("Message box", vec![line("Show the terminal session note above the message box", None, flip, k)], None, k)
}

fn delivery(s: &Prefs, current: &str, writable: bool, k: &Kit) -> El {
    let off = !writable || super::busy(s);
    let item = |label: &str, mode: &'static str| {
        RadioItem::new(label, current == mode).disabled(off).on_select(move |s: &mut Prefs| {
            write(s, "delivery", Section::General, GENERAL, move |c| c.change_delivery(prefs::Delivery::Busy(mode.into())));
        })
    };
    let choices = [item("Queue the message (default)", "queue"), item("Steer the running turn", "steer")];
    let group = if agenthail_ui::form::touch() {
        rune::col().w_full().role("radiogroup").children(choices.map(|choice| choice.build(k).w_full().min_h(agenthail_ui::form::TARGET).items_center()))
    } else {
        choices.into_iter().fold(RadioGroup::new(), RadioGroup::item).disabled(off).build(k)
    };
    section(
        "Sending while an agent works",
        vec![row().w_full().px(16.0).py(if agenthail_ui::form::touch() { 4.0 } else { 12.0 }).child(group).key("settings-delivery")],
        Some("The Steer now / After this turn chip by the message box switches one message the other way. Agents that can't be steered mid-turn send queued messages after the turn. This setting is shared with your iPhone and other Agenthail apps.".into()), k)
}

fn recent(s: &Prefs, hours: i64, writable: bool, layer: &mut Vec<El>, k: &Kit) -> El {
    let choices = prefs::codex_recent_choices(hours).into_iter().map(|h| (prefs::hours_label(h), h.to_string())).collect();
    let pick = parts::select(s, parts::Picker { key: "settings-codex-recent", label: "Codex recent window", disabled: !writable || super::busy(s) }, choices, &hours.to_string(), layer, move |s, value| {
        let Ok(h) = value.parse::<i64>() else { return };
        if h != hours {
            write(s, "delivery", Section::General, GENERAL, move |c| c.change_delivery(prefs::Delivery::Hours(h)));
        }
    }, k);
    section("Current work", vec![line("Codex recent window", None, pick, k)], Some("Codex threads stay in Recent this long after their last activity.".into()), k)
}

fn limits(s: &Prefs, d: &prefs::Dashboard, writable: bool, k: &Kit) -> El {
    let on = d.switches_after_limit();
    let toggle = parts::switch("switch-after-limit", "Switch a stopped chat to another account of its proxy with room", on, !writable || busy(s), move |s| {
        write(s, "switch", Section::General, GENERAL, move |c| c.set_switch_after_limit(!on));
    }, k);
    section(
        "After a usage limit",
        vec![line("Switch a stopped chat to another account of its proxy with room", None, toggle, k)],
        Some("Messages to a Claude chat a usage limit stopped wait for the limit to reset. A chat Agenthail runs through an account proxy can instead switch to another account of that proxy with room and continue there, under the same Claude config root.".into()), k)
}

fn default_root(s: &Prefs, settings: &prefs::Settings, layer: &mut Vec<El>, k: &Kit) -> Option<El> {
    if settings.claude_roots.len() < 2 {
        return None;
    }
    let mut choices = vec![("The primary root".to_string(), String::new())];
    choices.extend(settings.claude_roots.iter().map(|r| (r.clone(), r.clone())));
    let current = settings.claude_default_root.clone();
    let shown = current.clone();
    let pick = parts::select(s, parts::Picker { key: "settings-default-root", label: "Claude root for chats you start", disabled: busy(s) }, choices, &shown, layer, move |s, value| {
        if value != current {
            write(s, "default-root", Section::General, GENERAL, move |c| c.set_claude_default_root(&value));
        }
    }, k);
    Some(section(
        "Claude root",
        vec![line("Claude root for chats you start", None, pick, k)],
        Some("A chat an agent starts stays in the agent's root, and a replacement lead in the old lead's root. Chats never move to another root on their own.".into()), k))
}

pub fn page(s: &Prefs, layer: &mut Vec<El>, k: &Kit) -> El {
    let mut out = parts::page();
    let settings = s.settings.as_ref().and_then(|r| r.as_ref().ok());
    let base = s.base.as_ref().and_then(|r| r.as_ref().ok());
    let writable = settings.is_some();
    match &s.settings {
        None => out = out.child(parts::reading("settings", k)),
        Some(Err(_)) if super::view_only(s) => out = out.child(parts::elsewhere("This phone shows your settings as they are. Change the greyed-out ones", k)),
        Some(Err(f)) if f.denied && super::token_verified(s) => out = out.child(parts::failure(s, &Failure { message: READ_ONLY.into(), scope: "", ..f.clone() }, k)),
        Some(Err(f)) => out = out.child(parts::failure(s, f, k)),
        Some(Ok(_)) => {}
    }
    if let Some(f) = s.notes.get(&Section::General) {
        out = out.child(parts::failure(s, f, k));
    }
    if let Some(person) = base.and_then(|b| b.person.as_ref()) {
        out = out.child(name_section(s, person, writable, k));
    }
    out = out.child(composer(k));
    let (busy, hours) = match (settings, base) {
        (Some(st), _) => (st.dashboard.busy_delivery.clone(), st.dashboard.codex_recent_hours),
        (None, Some(b)) => (b.busy_delivery.clone(), b.codex_recent_hours),
        (None, None) => return out,
    };
    let busy = if busy.is_empty() { "queue".to_string() } else { busy };
    out = out.child(delivery(s, &busy, writable, k)).child(recent(s, hours, writable, layer, k));
    if let Some(st) = settings {
        out = out.child(limits(s, &st.dashboard, writable, k));
        if let Some(root) = default_root(s, st, layer, k) {
            out = out.child(root);
        }
    }
    out
}
