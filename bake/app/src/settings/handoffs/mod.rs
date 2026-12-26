pub mod channels;
pub mod queue;
pub mod relays;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use feed::catalog::Client;
use feed::handoffs::{Pick, Relay, RelayDraft, TURN_FINISHED, Unsettled, picks};
use feed::prefs::Failure;
use rune::{El, TextEdit, Tx, col, row, text};
use rune_kit::{ControlSize, Kit, TextInput};

use super::parts;
use super::phone::messages;
use super::{Prefs, Read, Section, WINDOW, busy, explain, reread, token_verified, write};
use agenthail_ui::theme::{self, META};

pub const TAB: usize = 4;

const REREAD: &[Read] = &[Read::Base];

const READ_ONLY: &str = "This app's sign-in doesn't include the control permission, so channels and handoffs show read-only here.";

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Who {
    From,
    To,
    EditTo,
    Member,
}

pub struct Form {
    pub relay_from: TextEdit,
    pub relay_to: TextEdit,
    pub relay_pattern: TextEdit,
    pub relay_rule: String,
    pub relay_handoff: String,
    pub relay_once: bool,
    pub editing: Option<Relay>,
    pub edit_to: TextEdit,
    pub edit_pattern: TextEdit,
    pub edit_rule: String,
    pub edit_handoff: String,
    pub edit_once: bool,
    pub channel_name: TextEdit,
    pub picked: String,
    pub member: TextEdit,
    pub message: TextEdit,
    pub problems: HashMap<Section, &'static str>,
    pub sent: Arc<Mutex<Option<String>>>,
    pub unsettled: Arc<Mutex<Unsettled>>,
    pub found: Option<(Who, Vec<Pick>)>,
    pub chosen: HashMap<Who, (String, String)>,
    pub shown: messages::Shown,
    searching: Arc<AtomicU64>,
    stale: bool,
}

impl Default for Form {
    fn default() -> Self {
        Form {
            relay_from: TextEdit::new(""),
            relay_to: TextEdit::new(""),
            relay_pattern: TextEdit::new(""),
            relay_rule: feed::handoffs::EVERY.into(),
            relay_handoff: TURN_FINISHED.into(),
            relay_once: false,
            editing: None,
            edit_to: TextEdit::new(""),
            edit_pattern: TextEdit::new(""),
            edit_rule: feed::handoffs::EVERY.into(),
            edit_handoff: TURN_FINISHED.into(),
            edit_once: false,
            channel_name: TextEdit::new(""),
            picked: String::new(),
            member: TextEdit::new(""),
            message: TextEdit::new(""),
            problems: HashMap::new(),
            sent: Arc::new(Mutex::new(None)),
            unsettled: Arc::new(Mutex::new(Unsettled::default())),
            found: None,
            chosen: HashMap::new(),
            shown: messages::Shown::default(),
            searching: Arc::new(AtomicU64::new(0)),
            stale: false,
        }
    }
}

pub fn changed(s: &mut Prefs) {
    if s.tab != TAB || s.client.is_none() {
        return;
    }
    s.handoffs.stale = !reread(s);
}

pub fn flush(s: &mut Prefs) {
    if busy(s) || s.rereading {
        return;
    }
    if s.handoffs.stale {
        return changed(s);
    }
    if let Some(Ok(base)) = &s.base {
        let listed = &base.handoffs;
        s.handoffs.unsettled.lock().unwrap().keep_channels(listed);
        s.handoffs.shown.close_changed(listed);
        if s.handoffs.editing.as_ref().is_some_and(|e| !listed.relays.iter().any(|r| r.id == e.id && r.changeable())) {
            s.handoffs.editing = None;
            leave(&mut s.handoffs.shown, messages::Page::EditHandoff);
        }
        if !s.handoffs.picked.is_empty() && listed.channel(&s.handoffs.picked).is_none() {
            s.handoffs.picked.clear();
            leave(&mut s.handoffs.shown, messages::Page::Channel);
            s.handoffs.message = TextEdit::new("");
            s.handoffs.member = TextEdit::new("");
            s.handoffs.chosen.remove(&Who::Member);
            edited(s, Section::Channels);
        }
    }
}

fn leave(shown: &mut messages::Shown, page: messages::Page) {
    if shown.page == Some(page) {
        shown.page = None;
    }
}

pub fn saved(s: &mut Prefs, key: &str) {
    let shown = &mut s.handoffs.shown.page;
    match (shown.as_ref(), key) {
        (Some(messages::Page::NewHandoff), "relay-add") => *shown = None,
        (Some(messages::Page::EditHandoff), key) if key.starts_with("relay-edit-") => *shown = None,
        (Some(messages::Page::Channel), key) if key.starts_with("channel-delete-") => *shown = None,
        (Some(messages::Page::NewChannel), key) if key.starts_with("channel-create-") => *shown = Some(messages::Page::Channel),
        _ => {}
    }
    let f = &mut s.handoffs;
    if key == "relay-add" {
        f.chosen.remove(&Who::From);
        f.chosen.remove(&Who::To);
        f.relay_from = TextEdit::new("");
        f.relay_to = TextEdit::new("");
        f.relay_pattern = TextEdit::new("");
        f.relay_rule = feed::handoffs::EVERY.into();
        f.relay_once = false;
    } else if let Some(id) = key.strip_prefix("relay-edit-").and_then(|id| id.parse::<i64>().ok()) {
        if f.editing.as_ref().is_some_and(|e| e.id == id) {
            f.editing = None;
            f.chosen.remove(&Who::EditTo);
        }
    } else if let Some(name) = key.strip_prefix("channel-create-") {
        f.channel_name = TextEdit::new("");
        f.picked = name.to_string();
        f.member = TextEdit::new("");
        f.chosen.remove(&Who::Member);
        f.message = TextEdit::new("");
    } else if key.strip_prefix("channel-add-") == Some(f.picked.as_str()) {
        f.member = TextEdit::new("");
        f.chosen.remove(&Who::Member);
    } else if key.strip_prefix("channel-send-") == Some(f.picked.as_str()) {
        f.message = TextEdit::new("");
    } else if let Some(name) = key.strip_prefix("channel-delete-") {
        f.unsettled.lock().unwrap().forget_channel(name);
        if name == f.picked {
            f.picked.clear();
            f.message = TextEdit::new("");
        }
    }
}

fn refused(f: &Failure) -> bool {
    f.denied && f.scope == "control"
}

pub fn writable(s: &Prefs) -> bool {
    let read = matches!(&s.preferences, Some(Err(f)) if refused(f));
    let wrote = [Section::Relays, Section::RelayRows, Section::Channels].iter().any(|at| s.notes.get(at).is_some_and(refused));
    !((read || wrote) && token_verified(s))
}

fn note(s: &mut Prefs, section: Section, problem: Option<&'static str>) {
    match problem {
        Some(p) => s.handoffs.problems.insert(section, p),
        None => s.handoffs.problems.remove(&section),
    };
    if section == Section::Channels {
        *s.handoffs.sent.lock().unwrap() = None;
    }
}

pub fn edited(s: &mut Prefs, section: Section) {
    note(s, section, None);
    if !s.notes.get(&section).is_some_and(refused) {
        s.notes.remove(&section);
    }
}

fn change(s: &mut Prefs, section: Section, key: String, job: impl FnOnce(&Client) -> Result<(), Failure> + Send + 'static) {
    if busy(s) {
        return;
    }
    note(s, section, None);
    forget(s);
    write(s, key, section, REREAD, job);
}

fn text_of(s: &mut Prefs, who: Who) -> &mut TextEdit {
    match who {
        Who::From => &mut s.handoffs.relay_from,
        Who::To => &mut s.handoffs.relay_to,
        Who::EditTo => &mut s.handoffs.edit_to,
        Who::Member => &mut s.handoffs.member,
    }
}

fn search(s: &mut Prefs, who: Who) {
    let mine = s.handoffs.searching.fetch_add(1, Ordering::AcqRel) + 1;
    s.handoffs.found = None;
    let query = text_of(s, who).text.trim().to_string();
    let (Some(client), Some(handle)) = (s.client.clone(), WINDOW.with(|w| w.get().map(|(h, _)| h.clone()))) else { return };
    if query.is_empty() {
        return;
    }
    let current = s.handoffs.searching.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(250));
        if current.load(Ordering::Acquire) != mine {
            return;
        }
        let Ok(found) = client.find_sessions(&query) else { return };
        let found = picks(found, who != Who::From);
        handle.update(move |s: &mut Prefs, _| {
            if s.handoffs.searching.load(Ordering::Acquire) == mine {
                s.handoffs.found = Some((who, found));
            }
        });
    });
}

pub fn forget(s: &mut Prefs) {
    s.handoffs.searching.fetch_add(1, Ordering::AcqRel);
    s.handoffs.found = None;
}

pub fn sent(s: &Prefs, who: Who) -> String {
    let text = match who {
        Who::From => &s.handoffs.relay_from,
        Who::To => &s.handoffs.relay_to,
        Who::EditTo => &s.handoffs.edit_to,
        Who::Member => &s.handoffs.member,
    };
    match s.handoffs.chosen.get(&who) {
        Some((label, id)) if text.text.trim() == label => id.clone(),
        _ => text.text.clone(),
    }
}

fn choose(s: &mut Prefs, who: Who, label: &str, target: &str) {
    forget(s);
    s.handoffs.chosen.insert(who, (label.to_string(), target.to_string()));
    *text_of(s, who) = TextEdit::new(label);
    edited(s, match who {
        Who::Member => Section::Channels,
        Who::EditTo => Section::RelayRows,
        Who::From | Who::To => Section::Relays,
    });
}

pub fn matches(s: &Prefs, who: Who, off: bool, k: &Kit) -> Option<El> {
    let (at, found) = s.handoffs.found.as_ref()?;
    if *at != who || off {
        return None;
    }
    let mut list = col().w_full().gap(2.0).px(12.0).pb(8.0);
    if found.is_empty() {
        list = list.child(text("No chat matches.").font(k.text(META)).color(theme::ink2()).px(4.0));
    }
    let shown = feed::handoffs::labels(found, time::OffsetDateTime::now_utc());
    for (i, (p, label)) in found.iter().zip(shown).take(6).enumerate() {
        let target = p.target();
        let picked = label.clone();
        let pick = parts::button(label).control_size(ControlSize::Small).on_press(move |s: &mut Prefs| choose(s, who, &picked, &target)).build(k).key(format!("settings-match-{i}"));
        list = list.child(row().w_full().child(pick));
    }
    Some(list)
}

pub fn typed(s: &mut Prefs, section: Section, who: Option<Who>) {
    edited(s, section);
    if let Some(who) = who {
        s.handoffs.chosen.remove(&who);
        search(s, who);
    }
}

pub struct Field {
    pub key: &'static str,
    pub section: Section,
    pub label: &'static str,
    pub hint: &'static str,
    pub who: Option<Who>,
    pub pick: for<'a> fn(&'a mut Prefs) -> &'a mut TextEdit,
    pub submit: fn(&mut Prefs),
}

pub fn field(Field { key, section, label, hint, who, pick, submit }: Field, edit: &TextEdit, off: bool, k: &Kit) -> El {
    TextInput::new(edit)
        .label(label.to_string())
        .placeholder(hint.to_string())
        .width(Some(parts::field(240.0)))
        .disabled(off)
        .on_edit(pick)
        .on_change(move |s: &mut Prefs, _: &mut Tx| {
            typed(s, section, who);
        })
        .on_submit(move |s: &mut Prefs, _: &mut Tx| submit(s))
        .build(k)
        .key(format!("settings-{key}"))
}

pub fn small(label: &str, key: &str, off: bool, press: impl Fn(&mut Prefs) + 'static, k: &Kit) -> El {
    parts::button(label).control_size(ControlSize::Small).disabled(off).on_press(press).build(k).key(format!("settings-{key}"))
}

pub fn remove(key: &str, off: bool, press: impl Fn(&mut Prefs) + 'static, k: &Kit) -> El {
    parts::button("Remove").control_size(ControlSize::Small).disabled(off).on_press(press).build(k).key(format!("settings-{key}"))
}

pub fn status(s: &Prefs, section: Section, k: &Kit) -> Option<El> {
    let note = s.notes.get(&section).filter(|f| !(refused(f) && !writable(s)));
    let shown = match (s.handoffs.problems.get(&section), note) {
        (Some(p), _) => text(p.to_string()).font(k.text(META)).color(theme::fail()).wrap().px(4.0),
        (_, Some(f)) => parts::failure(s, f, k),
        _ if section == Section::Channels => text(s.handoffs.sent.lock().unwrap().clone()?).font(k.text(META)).color(theme::ink2()).wrap().px(4.0),
        _ => return None,
    };
    Some(row().w_full().px(12.0).py(8.0).child(shown.grow(1.0)))
}

pub fn draft(s: &Prefs) -> RelayDraft {
    let f = &s.handoffs;
    let pattern = feed::handoffs::rule_pattern(&f.relay_rule, &f.relay_pattern.text, ".*");
    RelayDraft { from: sent(s, Who::From), to: sent(s, Who::To), pattern, handoff: f.relay_handoff.clone(), once: f.relay_once }
}

pub fn read_only(s: &Prefs) -> Failure {
    let why = match &s.preferences {
        Some(Err(f)) if refused(f) => f.clone(),
        _ => [Section::Relays, Section::RelayRows, Section::Channels].iter().find_map(|at| s.notes.get(at).filter(|f| refused(f))).cloned().unwrap_or_else(|| Failure::new("")),
    };
    Failure { message: READ_ONLY.into(), scope: "", ..explain(s, &why) }
}

pub fn page(s: &Prefs, layer: &mut Vec<El>, k: &Kit) -> El {
    let mut out = parts::page();
    let h = match &s.base {
        None => return out.child(parts::reading("channels and handoffs", k)),
        Some(Err(_)) => return out,
        Some(Ok(b)) => &b.handoffs,
    };
    let writable = writable(s);
    if !writable {
        out = out.child(parts::failure(s, &read_only(s), k));
    }
    let off = !writable || busy(s);
    out.child(queue::waiting(s, h, off, k)).child(queue::recent(h, k)).child(relays::section(s, h, off, layer, k)).child(channels::section(s, h, off, layer, k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_session_shows_its_name_and_sends_its_id() {
        let mut s = super::super::init();
        choose(&mut s, Who::To, "Untitled chat", "h1::d");
        assert_eq!(s.handoffs.relay_to.text, "Untitled chat");
        assert_eq!(sent(&s, Who::To), "h1::d");
        s.handoffs.relay_to = TextEdit::new("@other");
        assert_eq!(sent(&s, Who::To), "@other", "typing over the choice sends what was typed");
        choose(&mut s, Who::To, "Untitled chat", "h1::d");
        saved(&mut s, "relay-add");
        s.handoffs.relay_to = TextEdit::new("Untitled chat");
        assert_eq!(sent(&s, Who::To), "Untitled chat", "a reset form forgets the earlier choice");
    }

    #[test]
    fn a_saved_change_clears_its_own_inputs_and_an_edit_closes_only_its_own_editor() {
        let mut s = super::super::init();
        s.handoffs.picked = "ship".into();
        s.handoffs.message = TextEdit::new("hello");
        saved(&mut s, "channel-send-ship");
        assert_eq!(s.handoffs.message.text, "", "a sent channel message leaves the box with no relay being edited");
        s.handoffs.editing = Some(Relay { id: 4, ..Default::default() });
        saved(&mut s, "relay-edit-5");
        assert!(s.handoffs.editing.is_some(), "another relay's edit leaves this editor open");
        saved(&mut s, "relay-edit-4");
        assert!(s.handoffs.editing.is_none());
    }

    #[test]
    fn changes_elsewhere_reread_without_greying_out_the_controls() {
        let mut s = super::super::init();
        s.client = Some(Client::new("http://127.0.0.1:9", "t"));
        s.tab = TAB;
        changed(&mut s);
        assert!(!busy(&s), "a reread for another session's change leaves the controls usable");
        changed(&mut s);
        changed(&mut s);
        assert_eq!(s.in_flight, 1, "changes during a reread wait for it");
        assert!(s.handoffs.stale);
        let seq = s.seq[&Read::Base];
        super::super::take(&mut s, super::super::Done::Read(Read::Base, seq, super::super::Got::Base(Box::new(Err(Failure::new("down"))))));
        assert_eq!(s.in_flight, 1, "the waiting change reads once the reread lands");
        assert!(!s.handoffs.stale && !busy(&s));
        change(&mut s, Section::Channels, "channel-create-ship".into(), |_| Ok(()));
        assert!(super::super::saving(&s, "channel-create-ship"), "a save starts while a reread is out");
        assert!(busy(&s), "the save itself holds the controls");
    }

    fn listing(channels: &[&str]) -> Box<Result<feed::prefs::Base, Failure>> {
        let mut base = feed::prefs::Base::default();
        base.handoffs.channels = channels.iter().map(|name| feed::handoffs::Channel { name: name.to_string(), ..Default::default() }).collect();
        Box::new(Ok(base))
    }

    #[test]
    fn a_reply_already_overtaken_by_a_change_keeps_the_drafts() {
        let mut s = super::super::init();
        s.client = Some(Client::new("http://127.0.0.1:9", "t"));
        s.tab = TAB;
        s.base = Some(*listing(&["ship"]));
        s.handoffs.picked = "ship".into();
        s.handoffs.message = TextEdit::new("hello");
        s.handoffs.member = TextEdit::new("@reviewer");
        changed(&mut s);
        changed(&mut s);
        let seq = s.seq[&Read::Base];
        super::super::take(&mut s, super::super::Done::Read(Read::Base, seq, super::super::Got::Base(listing(&[]))));
        assert_eq!((s.handoffs.picked.as_str(), s.handoffs.message.text.as_str(), s.handoffs.member.text.as_str()), ("ship", "hello", "@reviewer"), "a reply older than a pending change leaves the drafts alone");
        assert!(s.rereading && !s.handoffs.stale);
        let seq = s.seq[&Read::Base];
        super::super::take(&mut s, super::super::Done::Read(Read::Base, seq, super::super::Got::Base(listing(&["ship"]))));
        assert_eq!((s.handoffs.picked.as_str(), s.handoffs.message.text.as_str()), ("ship", "hello"));
        changed(&mut s);
        let seq = s.seq[&Read::Base];
        super::super::take(&mut s, super::super::Done::Read(Read::Base, seq, super::super::Got::Base(listing(&[]))));
        assert!(s.handoffs.picked.is_empty() && s.handoffs.message.text.is_empty(), "the latest reply still drops a deleted channel");
    }

    #[test]
    fn leaving_the_tab_keeps_drafts_until_a_fresh_read() {
        let mut s = super::super::init();
        s.client = Some(Client::new("http://127.0.0.1:9", "t"));
        s.tab = TAB;
        s.base = Some(*listing(&["ship"]));
        s.handoffs.picked = "ship".into();
        s.handoffs.message = TextEdit::new("hello");
        s.handoffs.editing = Some(Relay { id: 4, ..Default::default() });
        let uncertain: Result<(), Failure> = Err(Failure { uncertain: true, ..Failure::new("lost") });
        s.handoffs.unsettled.lock().unwrap().record("ship", "hello", "k1", &uncertain);
        changed(&mut s);
        changed(&mut s);
        s.tab = 0;
        let seq = s.seq[&Read::Base];
        super::super::take(&mut s, super::super::Done::Read(Read::Base, seq, super::super::Got::Base(listing(&[]))));
        assert_eq!((s.handoffs.picked.as_str(), s.handoffs.message.text.as_str()), ("ship", "hello"), "an overtaken reply on another tab leaves the drafts alone");
        assert!(s.handoffs.editing.is_some() && s.handoffs.stale);
        assert_eq!(s.handoffs.unsettled.lock().unwrap().key_for("ship", "hello"), "k1", "a send that may have landed keeps its key");
        super::super::open_tab(&mut s, TAB);
        assert!(!s.handoffs.stale, "coming back rereads");
        let seq = s.seq[&Read::Base];
        super::super::take(&mut s, super::super::Done::Read(Read::Base, seq, super::super::Got::Base(listing(&[]))));
        assert!(s.handoffs.picked.is_empty() && s.handoffs.editing.is_none(), "the fresh reply settles what was deleted");
        assert_ne!(s.handoffs.unsettled.lock().unwrap().key_for("ship", "hello"), "k1");
    }
}
