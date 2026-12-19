use std::collections::{HashMap, HashSet};

use feed::shortcuts::{ANY_APP, ANY_APP_ID, COMMANDS, Group, Shortcuts};
use rune::{El, Shortcut, ShortcutError, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, ShortcutRecorder, ShortcutRecorderState, shortcut_error_message};

use super::Prefs;
use super::parts::{self, line, section};
use crate::ui::bindings;

#[derive(Default)]
pub struct Form {
    rows: HashMap<&'static str, ShortcutRecorderState>,
    any_app: ShortcutRecorderState,
    kept: Vec<(&'static str, &'static str)>,
    kept_at: u64,
    seen: u64,
    unsaved: Option<String>,
    waits: HashMap<&'static str, Wait>,
    timed_out: HashSet<&'static str>,
}

const NOTHING_ARRIVED_SECS: f64 = 5.0;
const LATE_KEY_SECS: f64 = 0.25;

#[derive(Clone, Copy)]
enum Wait {
    Until(f64),
    Late(f64),
    Arrived,
}
pub const NOTHING_ARRIVED: &str = "Nothing arrived; that shortcut may be taken by another app.";

pub const PAGE: usize = 2;

pub fn opened(s: &mut Prefs) {
    if s.tab != super::GENERAL_TAB || s.general_page != PAGE {
        return;
    }
    bindings::refresh();
    s.keyboard.kept.clear();
    s.keyboard.unsaved = None;
    sync_rows(s);
}

pub fn poll(s: &mut Prefs, tx: &mut Tx) -> bool {
    let now = tx.clock();
    let f = &mut s.keyboard;
    let mut lapsed = wait(&mut f.waits, &mut f.timed_out, ANY_APP_ID, &mut f.any_app, now, tx);
    for (id, state) in f.rows.iter_mut() {
        lapsed |= wait(&mut f.waits, &mut f.timed_out, *id, state, now, tx);
    }
    let recording = s.keyboard.any_app.is_recording() || s.keyboard.rows.values().any(ShortcutRecorderState::is_recording);
    let changed = s.keyboard.seen != bindings::generation() && !recording;
    if changed {
        sync_rows(s);
    }
    if crate::hotkey::asks_again() {
        s.keyboard.any_app.mark_unregistered();
    }
    changed || lapsed
}

fn wait(waits: &mut HashMap<&'static str, Wait>, timed_out: &mut HashSet<&'static str>, id: &'static str, state: &mut ShortcutRecorderState, now: f64, tx: &mut Tx) -> bool {
    if !state.is_recording() {
        return matches!(waits.remove(id), Some(Wait::Late(_))) && timed_out.remove(id);
    }
    match waits.get(id).copied() {
        None => {
            let at = now + NOTHING_ARRIVED_SECS;
            waits.insert(id, Wait::Until(at));
            tx.wake_at(at);
            let shown = !timed_out.is_empty();
            timed_out.clear();
            shown
        }
        Some(Wait::Until(_) | Wait::Late(_)) if state.rejection().is_some() => {
            waits.insert(id, Wait::Arrived);
            timed_out.remove(id)
        }
        Some(Wait::Until(at)) if now >= at => {
            waits.insert(id, Wait::Late(now + LATE_KEY_SECS));
            tx.wake_at(now + LATE_KEY_SECS);
            timed_out.insert(id)
        }
        Some(Wait::Late(end)) if now >= end => {
            state.cancel();
            waits.remove(id);
            true
        }
        Some(_) => false,
    }
}

fn arrived(s: &mut Prefs, id: &str) {
    s.keyboard.waits.remove(id);
    s.keyboard.timed_out.remove(id);
}

fn hinted(s: &Prefs, id: &str, recorder: El, k: &Kit) -> El {
    let field = col().w(180.0).gap(4.0).child(recorder);
    if !s.keyboard.timed_out.contains(id) {
        return field;
    }
    field.child(text(NOTHING_ARRIVED).key(format!("settings-shortcut-nothing-arrived-{id}")).role("alert").font(k.ty.small_medium).color(k.role_color(rune_kit::TextRole::Error)).wrap().w_full())
}

#[cfg(test)]
pub fn timed_out(s: &Prefs, id: &str) -> bool {
    s.keyboard.timed_out.contains(id)
}

#[cfg(test)]
pub fn recorder<'a>(s: &'a Prefs, id: &str) -> Option<&'a ShortcutRecorderState> {
    if id == ANY_APP_ID { Some(&s.keyboard.any_app) } else { s.keyboard.rows.get(id) }
}

fn follow(state: &mut ShortcutRecorderState, stored: Option<Shortcut>) -> bool {
    if state.is_recording() {
        return false;
    }
    if state.shortcut() != stored.as_ref() {
        *state = ShortcutRecorderState::new(stored);
    }
    true
}

fn sync_rows(s: &mut Prefs) {
    crate::hotkey::sync();
    let mut all = follow(&mut s.keyboard.any_app, bindings::any_app());
    for c in COMMANDS {
        all &= follow(s.keyboard.rows.entry(c.id).or_default(), bindings::shortcut(c.id));
    }
    if all {
        s.keyboard.seen = bindings::generation();
    }
}

fn row_state<'a>(s: &'a mut Prefs, id: &'static str) -> &'a mut ShortcutRecorderState {
    s.keyboard.rows.entry(id).or_insert_with(|| ShortcutRecorderState::new(bindings::shortcut(id)))
}

fn composer(id: &str) -> bool {
    feed::shortcuts::command(id).is_some_and(|c| c.group == Group::Composer && id != "stop")
}

fn propose(id: &'static str, next: Option<&Shortcut>) -> Result<(), ShortcutError> {
    let stored = match next {
        None => None,
        Some(shortcut) => Some(bindings::stored(shortcut).ok_or_else(|| ShortcutError::InvalidAccelerator(shortcut.to_string()))?),
    };
    if stored.is_some_and(|s| s.types()) {
        return Err(ShortcutError::InvalidAccelerator(next.map(Shortcut::to_string).unwrap_or_default()));
    }
    bindings::change(|sc| sc.set(id, stored)).map_err(ShortcutError::Backend)?.map_err(|_| ShortcutError::Conflict)
}

fn propose_any_app(next: Option<&Shortcut>) -> Result<(), ShortcutError> {
    let stored = match next {
        None => None,
        Some(shortcut) => Some(bindings::stored(shortcut).ok_or_else(|| ShortcutError::InvalidAccelerator(shortcut.to_string()))?),
    };
    bindings::change(|sc| sc.set_any_app(stored)).map_err(ShortcutError::Backend)?.map_err(|_| ShortcutError::Conflict)?;
    crate::hotkey::chose();
    Ok(())
}

fn message(id: &'static str, error: &ShortcutError, shortcut: Option<&Shortcut>) -> String {
    let Some(shortcut) = shortcut else { return shortcut_error_message(error, None) };
    let keys = if id == ANY_APP_ID { crate::hotkey::keycaps(shortcut) } else { bindings::keycaps(shortcut) };
    match error {
        ShortcutError::Backend(why) => format!("{keys} couldn't be saved: {why}."),
        ShortcutError::Conflict => match bindings::stored(shortcut).and_then(|s| bindings::read(|sc| if id == ANY_APP_ID { sc.any_app_owner(s) } else { sc.owner(s, id) })) {
            Some(owner) => format!("{keys} is already used by {owner}."),
            None => shortcut_error_message(error, Some(shortcut)),
        },
        ShortcutError::InvalidAccelerator(_) if bindings::stored(shortcut).is_none() => format!("{keys} can't be saved as a shortcut."),
        ShortcutError::InvalidAccelerator(_) if bindings::stored(shortcut).is_some_and(|s| s.types()) => format!("{keys} types in the message box. Add ⌘, ⌃ or ⌥."),
        _ => shortcut_error_message(error, Some(shortcut)),
    }
}

fn reset(s: &mut Prefs, id: &'static str) {
    match bindings::change(|sc| sc.reset(id)) {
        Ok(Ok(())) => {
            s.keyboard.unsaved = None;
            *row_state(s, id) = ShortcutRecorderState::new(bindings::shortcut(id));
        }
        Ok(Err(_)) => {}
        Err(error) => s.keyboard.unsaved = Some(format!("The default couldn't be saved: {error}.")),
    }
}

fn restore(s: &mut Prefs) {
    s.keyboard.kept = match bindings::change(Shortcuts::reset_all) {
        Ok(kept) => {
            s.keyboard.unsaved = None;
            kept
        }
        Err(error) => {
            s.keyboard.unsaved = Some(format!("The defaults couldn't be saved: {error}."));
            Vec::new()
        }
    };
    s.keyboard.kept_at = bindings::generation();
    s.keyboard.rows.clear();
    s.keyboard.any_app = ShortcutRecorderState::default();
    sync_rows(s);
}

fn any_app_state(s: &mut Prefs) -> &mut ShortcutRecorderState {
    &mut s.keyboard.any_app
}

fn any_app_row(s: &Prefs, k: &Kit) -> El {
    let recorder = ShortcutRecorder::new("settings-shortcut-any-app", &s.keyboard.any_app, any_app_state)
        .label(ANY_APP.to_string())
        .width(180.0)
        .on_change(|s: &mut Prefs, next, _| {
            arrived(s, ANY_APP_ID);
            propose_any_app(next)
        })
        .error_message(|error, shortcut| message(ANY_APP_ID, error, shortcut))
        .build(k);
    let recorder = hinted(s, ANY_APP_ID, recorder, k);
    let row = line(ANY_APP, Some("Brings Agenthail forward with the session palette open, from any app.".to_string()), recorder, k);
    section("", vec![row], crate::hotkey::note(), k)
}

fn command_row(s: &Prefs, id: &'static str, title: &str, k: &Kit) -> El {
    let fresh;
    let state = match s.keyboard.rows.get(id) {
        Some(state) => state,
        None => {
            fresh = ShortcutRecorderState::new(bindings::shortcut(id));
            &fresh
        }
    };
    let mut recorder = ShortcutRecorder::new(format!("settings-shortcut-{id}"), state, move |s: &mut Prefs| row_state(s, id))
        .label(title.to_string())
        .width(180.0)
        .on_change(move |s: &mut Prefs, next, _| {
            arrived(s, id);
            propose(id, next)
        })
        .error_message(move |error, shortcut| message(id, error, shortcut));
    if composer(id) {
        recorder = recorder.allow_unmodified();
    }
    let mut controls = row().gap(8.0).items_center();
    let customized = bindings::read(|sc| sc.customized(id));
    let taken = if customized { None } else { bindings::read(|sc| sc.default_blocker(id)).map(|owner| format!("Its default is used by {owner}.")) };
    if customized {
        let blocker = bindings::read(|sc| sc.default_blocker(id));
        let help = blocker.map_or_else(|| "Use the default shortcut.".to_string(), |owner| format!("The default is used by {owner}."));
        let reset = Button::new("Reset")
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Small)
            .disabled(blocker.is_some())
            .help(help)
            .on_press(move |s: &mut Prefs| reset(s, id))
            .build(k)
            .key(format!("settings-shortcut-reset-{id}"));
        controls = controls.child(reset);
    }
    line(title, taken, controls.child(hinted(s, id, recorder.build(k), k)), k)
}

pub fn page(s: &Prefs, k: &Kit) -> El {
    let mut out = parts::page().child(any_app_row(s, k));
    for group in Group::ALL {
        let rows = COMMANDS.iter().filter(|c| c.group == group).map(|c| command_row(s, c.id, c.title, k)).collect();
        out = out.child(section(group.title(), rows, None, k));
    }
    let restore = Button::new("Restore Defaults")
        .control_size(ControlSize::Small)
        .disabled(!bindings::read(Shortcuts::any_customized))
        .on_press(restore)
        .build(k)
        .key("settings-shortcuts-restore");
    let current = s.keyboard.kept_at == bindings::generation();
    for (title, owner) in s.keyboard.kept.iter().filter(|_| current) {
        out = out.child(text(format!("{title} kept its shortcut: its default is used by {owner}.")).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::muted()).wrap().px(4.0));
    }
    if let Some(unsaved) = &s.keyboard.unsaved {
        out = out.child(text(unsaved.clone()).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::muted()).wrap().px(4.0));
    }
    out.child(row().w_full().child(el().grow(1.0)).child(restore))
}
