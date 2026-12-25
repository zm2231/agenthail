//! One answer to each question, on whichever card it's given: the chat's own, or one for the decision that lists it. What's
//! known of an answer is kept by the chat and the request together, by the chat's id as it is now.
use std::time::Instant;

use feed::decisions::request_hold;

use crate::App;

/// How an answer that was refused, or may not have got there, is told of.
const NOT_CONFIRMED: &str = "Sent, not confirmed";

pub fn key(s: &App, chat: &str, request: &str) -> String {
    request_hold(feed::composer::current(&s.rekeyed, chat), request)
}

/// Whether an answer from the chat's own card is on its way or was sent.
pub fn settled(s: &App, chat: &str, request: &str) -> bool {
    s.settled.contains_key(&key(s, chat, request))
}

/// Whether an answer, a dismissal or a comment is on its way, from any card.
pub fn sending(s: &App, chat: &str, request: &str) -> bool {
    let key = key(s, chat, request);
    s.answering.as_ref() == Some(&key) || s.ov.inbox.going.values().flatten().any(|k| *k == key)
}

/// Whether it can't be answered now: something is on its way, was sent and may have got there, or it's closed.
pub fn busy(s: &App, chat: &str, request: &str) -> bool {
    settled(s, chat, request) || sending(s, chat, request) || unsure(s, chat, request) || closed(s, chat, request)
}

pub fn unsure(s: &App, chat: &str, request: &str) -> bool {
    s.ov.inbox.unconfirmed.contains(&key(s, chat, request))
}

pub fn status<'a>(s: &'a App, chat: &str, request: &str) -> Option<&'a str> {
    s.answer_status.get(&key(s, chat, request)).map(String::as_str)
}

/// A decision's card had these answered or dismissed, so the chats' own cards don't offer them until they're read again.
pub fn went(s: &mut App, keys: Vec<String>, said: &str) {
    for key in keys {
        let chat = key.split_once('|').map_or("", |(chat, _)| chat);
        if s.answer_status.get(&key).is_some_and(|was| s.status_line.get(chat) == Some(was)) {
            s.status_line.remove(chat);
        }
        if let Some((_, request)) = key.split_once('|') {
            super::secret::forget_sent(s, request);
        }
        s.settled.insert(key.clone(), Some(Instant::now()));
        s.answer_status.insert(key, said.to_string());
    }
}

/// The chat's own card had it answered, so no decision offers it.
pub fn answered(s: &mut App, chat: &str, request: &str) {
    let key = key(s, chat, request);
    let Some(d) = listing(s, &key) else { return };
    if let Some(inbox) = s.ov.inbox.inbox.as_mut() {
        inbox.settled(&d.id(), Some(request), &[], &d.seen());
        s.ov.live.touch();
    }
}

/// It may have got there: every card says so, and none sends another.
pub fn not_confirmed(s: &mut App, chat: &str, request: &str, why: &str) {
    let key = key(s, chat, request);
    s.ov.inbox.hold(key.clone());
    if let Some(d) = listing(s, &key) {
        s.ov.inbox.notes.insert(d.id(), (request_hold(&d.session_id, request), format!("{NOT_CONFIRMED}: {why}")));
    }
}

/// A later read still lists it, so it can be answered again.
pub fn reopened(s: &mut App, key: &str) {
    s.ov.inbox.release(key);
    if let Some(said) = s.answer_status.remove(key)
        && let Some((chat, _)) = key.split_once('|')
        && s.status_line.get(chat) == Some(&said)
    {
        s.status_line.remove(chat);
    }
    if let Some(d) = listing(s, key)
        && s.ov.inbox.notes.get(&d.id()).is_some_and(|(_, note)| note.starts_with(NOT_CONFIRMED))
    {
        s.ov.inbox.notes.remove(&d.id());
    }
}

/// A decision's card couldn't have these answered or dismissed, or can't tell. Their chat says so too, as it may be what's
/// on screen.
pub fn failed(s: &mut App, keys: &[String], said: &str, unsure: bool) {
    let Some(chat) = keys.first().and_then(|key| key.split_once('|')).map(|(chat, _)| chat.to_string()) else { return };
    for key in keys {
        s.answer_status.insert(key.clone(), said.to_string());
        if !unsure {
            refused(s, key);
        }
    }
    crate::note(s, &chat, said.to_string());
    tell(s, &chat, said);
}

fn listing(s: &App, key: &str) -> Option<feed::decisions::Decision> {
    let holds = |d: &&feed::decisions::Decision| !d.is_review() && d.requests.iter().any(|r| self::key(s, &d.session_id, &r.id) == key);
    s.ov.inbox.inbox.as_ref()?.decisions.iter().find(holds).cloned()
}

pub fn rekey(s: &mut App, old: &str, new: &str) {
    let moved = |key: &str| key.split_once('|').filter(|(chat, _)| *chat == old).map(|(_, request)| request_hold(new, request));
    s.answering = s.answering.take().map(|key| moved(&key).unwrap_or(key));
    for key in s.settled.keys().filter(|key| moved(key).is_some()).cloned().collect::<Vec<_>>() {
        crate::move_key(&mut s.settled, &key, &moved(&key).expect("it moved"));
    }
    for key in s.answer_status.keys().filter(|key| moved(key).is_some()).cloned().collect::<Vec<_>>() {
        crate::move_key(&mut s.answer_status, &key, &moved(&key).expect("it moved"));
    }
    s.ov.inbox.telling.iter_mut().filter(|t| t.chat == old).for_each(|t| t.chat = new.to_string());
    s.ov.inbox.rekey(moved);
}

/// What the newest read that knows of a question says of it.
pub struct Word {
    pub open: bool,
    at: Instant,
    /// Whether it was ever among everyone's decisions, which leave out some that a chat's own list has.
    decided: bool,
}

/// What was read: one chat's questions, which may be only some of them, or a computer's decisions.
pub enum From<'a> {
    Chat { id: &'a str, whole: bool },
    Decisions(&'a str),
}

/// Takes in what a read lists and leaves out. The two kinds can arrive out of order, so the one that began last counts.
pub fn heard(s: &mut App, from: From, listed: &[(String, Vec<feed::catalog::OpenRequest>)], started: Instant) {
    let listed: std::collections::HashSet<String> = listed.iter().flat_map(|(chat, requests)| requests.iter().map(|r| key(s, chat, &r.id))).collect();
    let decided = matches!(from, From::Decisions(_));
    let covers = |key: &str, word: &Word| match from {
        From::Chat { id, whole } => whole && key.split_once('|').is_some_and(|(chat, _)| chat == feed::composer::current(&s.rekeyed, id)),
        From::Decisions(host) => word.decided && feed::decisions::hold_host(key) == host,
    };
    // While an answer is passed on, the daemon leaves its question out, and puts it back if it's refused.
    let going = |key: &String| s.answering.as_ref() == Some(key) || s.ov.inbox.going.values().flatten().any(|k| k == key);
    let closed: Vec<String> = s.ov.inbox.words_on.iter().filter(|(key, word)| word.open && word.at < started && !listed.contains(*key) && covers(key, word) && !going(key)).map(|(key, _)| key.clone()).collect();
    let words = &mut s.ov.inbox.words_on;
    for key in closed {
        if let Some(word) = words.get_mut(&key) {
            (word.open, word.at) = (false, started);
        }
    }
    for key in listed {
        let word = words.entry(key).or_insert(Word { open: true, at: started, decided });
        word.decided |= decided;
        if word.at <= started {
            (word.open, word.at) = (true, started);
        }
    }
    words.retain(|_, word| word.open || word.at.elapsed() < CLOSED_KEPT);
}

/// Longer than any read takes.
const CLOSED_KEPT: std::time::Duration = std::time::Duration::from_secs(600);

pub fn closed(s: &App, chat: &str, request: &str) -> bool {
    s.ov.inbox.words_on.get(&key(s, chat, request)).is_some_and(|word| !word.open)
}

/// Whether it's known to be open after `at`.
pub fn open_since(s: &App, chat: &str, request: &str, at: Instant) -> bool {
    s.ov.inbox.words_on.get(&key(s, chat, request)).is_some_and(|word| word.open && word.at > at)
}

/// An answer to it was refused, so it's open.
pub fn refused(s: &mut App, key: &str) {
    if let Some(word) = s.ov.inbox.words_on.get_mut(key) {
        (word.open, word.at) = (true, Instant::now());
    }
}

/// Something to tell of that a line on screen may be saying.
pub struct Telling {
    seq: u64,
    chat: String,
    said: String,
    until: f64,
}

/// How long a line has to show up before the notice says it instead.
const LINE_WAIT: f64 = 0.25;

/// Tells of an answer that failed or isn't confirmed: by whichever line says it on screen, or else by a notice.
pub fn tell(s: &mut App, chat: &str, said: &str) {
    let chat = feed::composer::current(&s.rekeyed, chat).to_string();
    let until = s.clock + LINE_WAIT;
    let telling = &mut s.ov.inbox.telling;
    let seq = telling.last().map_or(1, |t| t.seq + 1);
    telling.retain(|t| t.chat != chat || t.said != said);
    telling.push(Telling { seq, chat, said: said.to_string(), until });
    agenthail_ui::wake::poke();
}

/// `line` says `words` of the chat: if that's something to tell of, it's told once the line is on screen. `in_panel` is for
/// lines the panel has too.
pub fn saying(s: &App, chat: &str, words: &str, in_panel: bool, line: rune::El) -> rune::El {
    let chat = feed::composer::current(&s.rekeyed, chat);
    let Some(seq) = s.ov.inbox.telling.iter().find(|t| t.chat == chat && words.contains(&t.said)).map(|t| t.seq) else { return line };
    rune::col().key(format!("telling-{seq}")).w_full().child(line).on_visible(move |s: &mut App, on, _| {
        if on && !covered(s, in_panel) {
            s.ov.inbox.telling.retain(|t| t.seq != seq);
        }
    })
}

/// Whether the sidebar or the panel lies over the line, as on a phone.
fn covered(s: &App, in_panel: bool) -> bool {
    let panel = || s.selected().and_then(|id| crate::session(s, id)).filter(|_| s.ov.inspector.is_open()).map(|x| super::panel::selected(s, x));
    agenthail_ui::form::one_page() && (s.ov.drawer.open || panel().is_some_and(|tab| !in_panel || tab != super::panel_decisions::DECISIONS))
}

pub fn poll(s: &mut App) -> bool {
    let clock = s.clock;
    let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut s.ov.inbox.telling).into_iter().partition(|t| t.until <= clock);
    if !waiting.is_empty() {
        agenthail_ui::wake::poke();
    }
    s.ov.inbox.telling = waiting;
    for t in &due {
        let title = super::gone::shown(s, feed::composer::current(&s.rekeyed, &t.chat)).map(|x| x.title()).unwrap_or_else(|| "A chat".into());
        s.ov.notice = Some(format!("{title}: {}", t.said));
    }
    !due.is_empty()
}
