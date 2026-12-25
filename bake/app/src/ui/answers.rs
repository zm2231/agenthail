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

/// Whether it can't be answered now: something is on its way, or was sent and may have got there.
pub fn busy(s: &App, chat: &str, request: &str) -> bool {
    settled(s, chat, request) || sending(s, chat, request) || unsure(s, chat, request)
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
pub fn failed(s: &mut App, keys: &[String], said: &str, card: bool) {
    let Some(chat) = keys.first().and_then(|key| key.split_once('|')).map(|(chat, _)| chat.to_string()) else { return };
    for key in keys {
        s.answer_status.insert(key.clone(), said.to_string());
    }
    crate::note(s, &chat, said.to_string());
    if !card {
        tell(s, &chat, said);
    }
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
    s.ov.inbox.rekey(moved);
}

/// Tells of an answer that failed or isn't confirmed, unless its chat is on screen saying it.
pub fn tell(s: &mut App, chat: &str, said: &str) {
    let chat = feed::composer::current(&s.rekeyed, chat).to_string();
    let there = crate::ui::window::drawn_sessions(s).contains(&chat) && !page_covered(s) && crate::session(s, &chat).is_some_and(|x| !x.archived && x.moving.is_none());
    if !(there && crate::composer_note(s, &chat).is_some_and(|line| line.contains(said))) {
        say(s, &chat, said);
    }
}

pub fn say(s: &mut App, chat: &str, said: &str) {
    let title = super::gone::shown(s, feed::composer::current(&s.rekeyed, chat)).map(|x| x.title()).unwrap_or_else(|| "A chat".into());
    s.ov.notice = Some(format!("{title}: {said}"));
}

/// Whether the sidebar or the panel lies over the page, as on a phone.
pub fn page_covered(s: &App) -> bool {
    agenthail_ui::form::one_page() && (s.ov.drawer.open || s.selected().is_some() && s.ov.inspector.is_open())
}
