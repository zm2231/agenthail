use rune_kit::{ControlSize, Kit};
use feed::handoffs::{GOAL_COMPLETED, Handoffs, Relay, RelayEdit, TURN_FINISHED, WORDS, rule_choices, rule_of, rule_pattern};
use rune::{El, TextEdit, col, row, text};
use time::OffsetDateTime;

use super::super::parts::{self, line};
use super::super::{Prefs, Section, busy, saving};
use super::{Field, Who, change, draft, edited, field, matches, note, remove, small, status};
use agenthail_ui::theme::{self, BODY, META};

const NO_WORDS: &str = "Say which words to look for.";

pub fn add(s: &mut Prefs) {
    let d = draft(s);
    if let Some(p) = d.problem().or(words_missing(&s.handoffs.relay_rule, &s.handoffs.relay_pattern)) {
        return note(s, Section::Relays, Some(p));
    }
    if !busy(s) {
        change(s, Section::Relays, "relay-add".into(), move |c| c.relay_add(&d));
    }
}

pub fn start_edit(s: &mut Prefs, r: &Relay) {
    let e = r.edit();
    let (rule, words) = rule_of(&e.pattern);
    let f = &mut s.handoffs;
    f.editing = Some(r.clone());
    let shown = feed::delivery::who(&e.to);
    f.chosen.remove(&Who::EditTo);
    if shown != e.to {
        f.chosen.insert(Who::EditTo, (shown.clone(), e.to.clone()));
    }
    f.edit_to = TextEdit::new(&shown);
    f.edit_pattern = TextEdit::new(&words);
    f.edit_rule = rule.into();
    f.edit_handoff = e.handoff;
    f.edit_once = e.once;
    super::forget(s);
    edited(s, Section::RelayRows);
}

pub fn stop_edit(s: &mut Prefs) {
    s.handoffs.editing = None;
    s.handoffs.shown.page = None;
    s.handoffs.chosen.remove(&Who::EditTo);
    super::forget(s);
    edited(s, Section::RelayRows);
}

fn words_missing(rule: &str, words: &TextEdit) -> Option<&'static str> {
    (rule == WORDS && words.text.trim().is_empty()).then_some(NO_WORDS)
}

fn edit_draft(s: &Prefs) -> RelayEdit {
    let f = &s.handoffs;
    let kept = f.editing.as_ref().map_or(".*", |r| r.pattern.as_str());
    RelayEdit { to: super::sent(s, Who::EditTo), pattern: rule_pattern(&f.edit_rule, &f.edit_pattern.text, kept), handoff: f.edit_handoff.clone(), once: f.edit_once }
}

pub fn save_edit(s: &mut Prefs) {
    let Some(was) = s.handoffs.editing.clone() else { return stop_edit(s) };
    let e = edit_draft(s);
    if let Some(p) = e.problem(&was.from).or(words_missing(&s.handoffs.edit_rule, &s.handoffs.edit_pattern)) {
        return note(s, Section::RelayRows, Some(p));
    }
    let Some(body) = e.body(&was) else { return stop_edit(s) };
    if !busy(s) {
        change(s, Section::RelayRows, format!("relay-edit-{}", was.id), move |c| c.relay_edit(body));
    }
}

pub fn ready(s: &Prefs) -> bool {
    draft(s).problem().is_none() && words_missing(&s.handoffs.relay_rule, &s.handoffs.relay_pattern).is_none()
}

pub fn pause(s: &mut Prefs, id: i64, paused: bool) {
    if paused {
        change(s, Section::RelayRows, format!("relay-pause-{id}"), move |c| c.relay_pause(id));
    } else {
        change(s, Section::RelayRows, format!("relay-resume-{id}"), move |c| c.relay_resume(id));
    }
}

pub fn delete(s: &mut Prefs, id: i64) {
    change(s, Section::RelayRows, format!("relay-remove-{id}"), move |c| c.relay_remove(id));
}

fn ghost(label: &str, key: String, off: bool, press: impl Fn(&mut Prefs) + 'static, k: &Kit) -> El {
    parts::button(label).control_size(ControlSize::Small).disabled(off).on_press(press).build(k).key(format!("settings-{key}"))
}

fn editor(s: &Prefs, off: bool, layer: &mut Vec<El>, k: &Kit) -> Vec<El> {
    let f = &s.handoffs;
    let choices = vec![("Turn finished".to_string(), TURN_FINISHED.to_string()), ("Goal completed".to_string(), GOAL_COMPLETED.to_string())];
    let when = parts::select(s, parts::Picker { key: "settings-relay-edit-handoff", label: "Hand off when", disabled: off }, choices, &f.edit_handoff, layer, |s, value| {
        s.handoffs.edit_handoff = value;
        edited(s, Section::RelayRows);
    }, k);
    let once = f.edit_once;
    let mut rows = vec![line("Hand off to", None, field(Field { key: "relay-edit-to", section: Section::RelayRows, label: "Hand off to", hint: "Find a chat or @alias", who: Some(Who::EditTo), pick: |s| &mut s.handoffs.edit_to, submit: save_edit }, &f.edit_to, off, k), k)];
    rows.extend(matches(s, Who::EditTo, off, k));
    rows.push(line("Hand off when", None, when, k));
    let kept = f.editing.as_ref().map_or("", |r| r.pattern.as_str());
    let which = parts::select(s, parts::Picker { key: "settings-relay-edit-rule", label: "Which replies", disabled: off }, rule_choices(kept), &f.edit_rule, layer, |s, value| {
        s.handoffs.edit_rule = value;
        edited(s, Section::RelayRows);
    }, k);
    rows.push(line("Which replies", None, which, k));
    if f.edit_rule == WORDS {
        rows.push(line("Words to look for", None, field(Field { key: "relay-edit-pattern", section: Section::RelayRows, label: "Words to look for", hint: "done", who: None, pick: |s| &mut s.handoffs.edit_pattern, submit: save_edit }, &f.edit_pattern, off, k), k));
    }
    rows.push(line("Run this handoff once", None, parts::switch("relay-edit-once", "Run this handoff once", once, off, move |s| {
        s.handoffs.edit_once = !once;
        edited(s, Section::RelayRows);
    }, k), k));
    let id = f.editing.as_ref().map_or(0, |e| e.id);
    let saving_it = saving(s, &format!("relay-edit-{id}"));
    rows.push(
        row()
            .w_full()
            .gap(8.0)
            .px(16.0)
            .py(12.0)
            .child(col().grow(1.0))
            .child(ghost("Cancel", "relay-edit-cancel".into(), off, stop_edit, k))
            .child(small(if saving_it { "Saving…" } else { "Save" }, "relay-edit-save", off, save_edit, k)),
    );
    rows
}

fn relay(s: &Prefs, r: &Relay, now: OffsetDateTime, off: bool, k: &Kit) -> El {
    let mut words = parts::lead(col().gap(2.0))
        .child(text(r.route()).font(k.text(BODY)).color(theme::ink()).wrap())
        .child(text(r.rule()).font(k.text(META)).color(theme::ink2()).wrap())
        .child(text(r.state(now)).font(k.text(META)).color(theme::ink2()).wrap());
    if r.paused && r.active {
        words = words.child(text("Replies said while it's paused won't hand off.".to_string()).font(k.text(META)).color(theme::ink2()).wrap());
    }
    if let Some(problem) = r.problem() {
        words = words.child(text(problem).font(k.text(META)).color(theme::you()).wrap());
    }
    let id = r.id;
    let mut buttons = parts::spread(row().gap(8.0).items_center());
    if r.changeable() {
        let (label, action) = if r.paused { ("Resume", "resume") } else { ("Pause", "pause") };
        let key = format!("relay-{action}-{id}");
        let paused = r.paused;
        buttons = buttons.child(ghost(label, key.clone(), off || saving(s, &key), move |s| pause(s, id, !paused), k));
        if s.handoffs.editing.as_ref().is_none_or(|e| e.id != id) {
            let r = r.clone();
            buttons = buttons.child(ghost("Edit", format!("relay-edit-{id}"), off, move |s| start_edit(s, &r), k));
        }
    }
    let key = format!("relay-remove-{id}");
    buttons = buttons.child(remove(&key, off || saving(s, &key), move |s| delete(s, id), k));
    parts::beside(words, buttons)
}

pub fn section(s: &Prefs, h: &Handoffs, off: bool, layer: &mut Vec<El>, k: &Kit) -> El {
    let now = OffsetDateTime::now_utc();
    let f = &s.handoffs;
    let mut rows: Vec<El> = Vec::new();
    for r in &h.relays {
        rows.push(relay(s, r, now, off, k));
        if f.editing.as_ref().is_some_and(|e| e.id == r.id) && r.changeable() {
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
    rows.push(line("When", Some("The chat whose replies hand off".into()), field(Field { key: "relay-from", section: Section::Relays, label: "When", hint: "Find a chat or @alias", who: Some(Who::From), pick: |s| &mut s.handoffs.relay_from, submit: add }, &f.relay_from, off, k), k));
    rows.extend(matches(s, Who::From, off, k));
    rows.push(line("Hand off when", None, when, k));
    let which = parts::select(s, parts::Picker { key: "settings-relay-rule", label: "Which replies", disabled: off }, rule_choices(".*"), &f.relay_rule, layer, |s, value| {
        s.handoffs.relay_rule = value;
        edited(s, Section::Relays);
    }, k);
    rows.push(line("Which replies", None, which, k));
    if f.relay_rule == WORDS {
        rows.push(line("Words to look for", None, field(Field { key: "relay-pattern", section: Section::Relays, label: "Words to look for", hint: "done", who: None, pick: |s| &mut s.handoffs.relay_pattern, submit: add }, &f.relay_pattern, off, k), k));
    }
    rows.push(line("Hand off to", None, field(Field { key: "relay-to", section: Section::Relays, label: "Hand off to", hint: "Find a chat or @alias", who: Some(Who::To), pick: |s| &mut s.handoffs.relay_to, submit: add }, &f.relay_to, off, k), k));
    rows.extend(matches(s, Who::To, off, k));
    rows.push(line("Run this handoff once", None, parts::switch("relay-once", "Run this handoff once", once, off, move |s| {
        s.handoffs.relay_once = !once;
        edited(s, Section::Relays);
    }, k), k));
    rows.extend(status(s, Section::Relays, k));
    rows.push(row().w_full().px(16.0).py(12.0).child(col().grow(1.0)).child(small("Add handoff", "relay-add", off || !ready(s), add, k)));
    parts::section(&format!("Automatic handoffs · {}", h.relays.len()), rows, Some("When one chat finishes a reply you chose, Agenthail sends that reply to another.".into()), k)
}
