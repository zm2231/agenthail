use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use feed::handoffs::{GOAL_COMPLETED, Handoffs, Relay, RelayEdit, TURN_FINISHED};
use rune::{El, TextEdit, col, row, text};
use time::OffsetDateTime;

use super::super::parts::{self, line};
use super::super::{Prefs, Section, busy, saving};
use super::{Field, Who, change, draft, edited, field, matches, note, remove, small, status};
use crate::theme::{self, BODY, META, attention, muted};

fn add(s: &mut Prefs) {
    let d = draft(s);
    if let Some(p) = d.problem() {
        return note(s, Section::Relays, Some(p));
    }
    if !busy(s) {
        change(s, Section::Relays, "relay-add".into(), move |c| c.relay_add(&d));
    }
}

fn listed(s: &Prefs, id: i64) -> Option<Relay> {
    match &s.base {
        Some(Ok(b)) => b.handoffs.relays.iter().find(|r| r.id == id).cloned(),
        _ => None,
    }
}

fn start_edit(s: &mut Prefs, r: &Relay) {
    let e = r.edit();
    let f = &mut s.handoffs;
    f.editing = Some(r.id);
    f.edit_to = TextEdit::new(&e.to);
    f.edit_pattern = TextEdit::new(&e.pattern);
    f.edit_handoff = e.handoff;
    f.edit_once = e.once;
    super::forget(s);
    edited(s, Section::RelayRows);
}

fn stop_edit(s: &mut Prefs) {
    s.handoffs.editing = None;
    super::forget(s);
    edited(s, Section::RelayRows);
}

fn edit_draft(s: &Prefs) -> RelayEdit {
    let f = &s.handoffs;
    RelayEdit { to: f.edit_to.text.clone(), pattern: f.edit_pattern.text.clone(), handoff: f.edit_handoff.clone(), once: f.edit_once }
}

fn save_edit(s: &mut Prefs) {
    let Some(was) = s.handoffs.editing.and_then(|id| listed(s, id)) else { return stop_edit(s) };
    let e = edit_draft(s);
    if let Some(p) = e.problem(&was.from) {
        return note(s, Section::RelayRows, Some(p));
    }
    let Some(body) = e.body(&was) else { return stop_edit(s) };
    if !busy(s) {
        change(s, Section::RelayRows, format!("relay-edit-{}", was.id), move |c| c.relay_edit(body));
    }
}

fn ghost(label: &str, key: String, off: bool, press: impl Fn(&mut Prefs) + 'static, k: &Kit) -> El {
    Button::new(label).variant(ButtonVariant::Ghost).control_size(ControlSize::Small).disabled(off).on_press(press).build(k).key(format!("settings-{key}"))
}

fn editor(s: &Prefs, off: bool, layer: &mut Vec<El>, k: &Kit) -> Vec<El> {
    let f = &s.handoffs;
    let choices = vec![("Turn finished".to_string(), TURN_FINISHED.to_string()), ("Goal completed".to_string(), GOAL_COMPLETED.to_string())];
    let when = parts::select(s, parts::Picker { key: "settings-relay-edit-handoff", label: "Hand off when", disabled: off }, choices, &f.edit_handoff, layer, |s, value| {
        s.handoffs.edit_handoff = value;
        edited(s, Section::RelayRows);
    }, k);
    let once = f.edit_once;
    let mut rows = vec![line("Hand off to", None, field(Field { key: "relay-edit-to", section: Section::RelayRows, label: "Hand off to", hint: "Find a session or @alias", who: Some(Who::EditTo), pick: |s| &mut s.handoffs.edit_to, submit: save_edit }, &f.edit_to, off, k), k)];
    rows.extend(matches(s, Who::EditTo, off, k));
    rows.push(line("Hand off when", None, when, k));
    rows.push(line("Finishes with text matching", Some("A regular expression; .* matches every reply".into()), field(Field { key: "relay-edit-pattern", section: Section::RelayRows, label: "Finishes with text matching", hint: ".*", who: None, pick: |s| &mut s.handoffs.edit_pattern, submit: save_edit }, &f.edit_pattern, off, k), k));
    rows.push(line("Run this handoff once", None, parts::switch("relay-edit-once", "Run this handoff once", once, off, move |s| {
        s.handoffs.edit_once = !once;
        edited(s, Section::RelayRows);
    }, k), k));
    let id = f.editing.unwrap_or_default();
    let saving_it = saving(s, &format!("relay-edit-{id}"));
    rows.push(
        row()
            .w_full()
            .gap(8.0)
            .px(14.0)
            .py(10.0)
            .child(col().grow(1.0))
            .child(ghost("Cancel", "relay-edit-cancel".into(), off, stop_edit, k))
            .child(small(if saving_it { "Saving…" } else { "Save" }, "relay-edit-save", off, save_edit, k)),
    );
    rows
}

fn relay(s: &Prefs, r: &Relay, now: OffsetDateTime, off: bool, k: &Kit) -> El {
    let mut words = col()
        .gap(2.0)
        .grow(1.0)
        .min_w(0.0)
        .child(text(r.route()).font(k.text(BODY)).color(theme::text()).wrap())
        .child(text(r.pattern.clone()).font(k.text(META)).color(muted()).wrap())
        .child(text(r.state(now)).font(k.text(META)).color(muted()).wrap());
    if r.paused && r.active {
        words = words.child(text("Replies said while it's paused won't hand off.".to_string()).font(k.text(META)).color(muted()).wrap());
    }
    if let Some(problem) = r.problem() {
        words = words.child(text(problem.to_string()).font(k.text(META)).color(attention()).wrap());
    }
    let id = r.id;
    let mut buttons = row().gap(6.0).items_center();
    if r.changeable() {
        let (label, action) = if r.paused { ("Resume", "resume") } else { ("Pause", "pause") };
        let key = format!("relay-{action}-{id}");
        let paused = r.paused;
        buttons = buttons.child(ghost(label, key.clone(), off || saving(s, &key), move |s| {
            if paused {
                change(s, Section::RelayRows, format!("relay-resume-{id}"), move |c| c.relay_resume(id));
            } else {
                change(s, Section::RelayRows, format!("relay-pause-{id}"), move |c| c.relay_pause(id));
            }
        }, k));
        if s.handoffs.editing != Some(id) {
            let r = r.clone();
            buttons = buttons.child(ghost("Edit", format!("relay-edit-{id}"), off, move |s| start_edit(s, &r), k));
        }
    }
    let key = format!("relay-remove-{id}");
    buttons = buttons.child(remove(&key, off || saving(s, &key), move |s| change(s, Section::RelayRows, format!("relay-remove-{id}"), move |c| c.relay_remove(id)), k));
    row().w_full().gap(16.0).items_center().px(14.0).py(10.0).child(words).child(buttons)
}

pub fn section(s: &Prefs, h: &Handoffs, off: bool, layer: &mut Vec<El>, k: &Kit) -> El {
    let now = OffsetDateTime::now_utc();
    let f = &s.handoffs;
    let mut rows: Vec<El> = Vec::new();
    for r in &h.relays {
        rows.push(relay(s, r, now, off, k));
        if f.editing == Some(r.id) && r.changeable() {
            rows.extend(editor(s, off, layer, k));
        }
    }
    if rows.is_empty() {
        rows.push(parts::words("No automatic handoffs yet.", k));
    }
    rows.extend(status(s, Section::RelayRows, k));
    let choices = vec![("Turn finished".to_string(), TURN_FINISHED.to_string()), ("Goal completed".to_string(), GOAL_COMPLETED.to_string())];
    let when = parts::select(s, parts::Picker { key: "settings-relay-handoff", label: "Hand off when", disabled: off }, choices, &f.relay_handoff, layer, |s, value| {
        s.handoffs.relay_handoff = value;
        edited(s, Section::Relays);
    }, k);
    let once = f.relay_once;
    rows.push(line("When", Some("The session whose replies hand off".into()), field(Field { key: "relay-from", section: Section::Relays, label: "When", hint: "Find a session or @alias", who: Some(Who::From), pick: |s| &mut s.handoffs.relay_from, submit: add }, &f.relay_from, off, k), k));
    rows.extend(matches(s, Who::From, off, k));
    rows.push(line("Hand off when", None, when, k));
    rows.push(line("Finishes with text matching", Some("A regular expression; .* matches every reply".into()), field(Field { key: "relay-pattern", section: Section::Relays, label: "Finishes with text matching", hint: ".*", who: None, pick: |s| &mut s.handoffs.relay_pattern, submit: add }, &f.relay_pattern, off, k), k));
    rows.push(line("Hand off to", None, field(Field { key: "relay-to", section: Section::Relays, label: "Hand off to", hint: "Find a session or @alias", who: Some(Who::To), pick: |s| &mut s.handoffs.relay_to, submit: add }, &f.relay_to, off, k), k));
    rows.extend(matches(s, Who::To, off, k));
    rows.push(line("Run this handoff once", None, parts::switch("relay-once", "Run this handoff once", once, off, move |s| {
        s.handoffs.relay_once = !once;
        edited(s, Section::Relays);
    }, k), k));
    rows.extend(status(s, Section::Relays, k));
    let ready = draft(s).problem().is_none();
    rows.push(row().w_full().px(14.0).py(10.0).child(col().grow(1.0)).child(small("Add Handoff", "relay-add", off || !ready, add, k)));
    parts::section(&format!("Automatic handoffs · {}", h.relays.len()), rows, Some("When one session finishes with matching text, Agenthail sends its reply to another.".into()), k)
}
