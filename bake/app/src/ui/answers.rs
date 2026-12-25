//! One answer to each question, on whichever card it's given: the chat's own, or one for the decision that lists it. What's
//! known of an answer is kept by the chat and the request together, by the chat's id as it is now.
use std::time::Instant;

use feed::decisions::request_hold;

use crate::App;
use feed::catalog::OpenRequest;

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
        s.settled.insert(key.clone(), Some(now()));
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
    // It's held by each id the chat has had.
    let held: Vec<String> = s.ov.inbox.unconfirmed.iter().filter(|hold| hold.split_once('|').is_some_and(|(chat, request)| self::key(s, chat, request) == key)).cloned().collect();
    held.iter().for_each(|hold| s.ov.inbox.release(hold));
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
pub fn failed(s: &mut App, keys: &[String], said: &str, refusal: Option<&feed::catalog::RespondError>) {
    let Some(chat) = keys.first().and_then(|key| key.split_once('|')).map(|(chat, _)| chat.to_string()) else { return };
    for key in keys {
        s.answer_status.insert(key.clone(), said.to_string());
        if let Some(why) = refusal {
            refused(s, key, why);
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
    if let Some(requests) = s.requests.remove(old) {
        let at = s.requests_at.remove(old);
        if s.requests_at.get(new) < at.as_ref() || !s.requests.contains_key(new) {
            s.requests.insert(new.to_string(), requests);
            at.map(|at| s.requests_at.insert(new.to_string(), at));
        }
    }
    if let Some(was) = s.ov.inbox.known.remove(old) {
        let known = s.ov.inbox.known.entry(new.to_string()).or_default();
        let (older, newer) = if was.whole > known.whole { (std::mem::replace(known, was), known) } else { (was, known) };
        for (request, at) in older.open {
            if newer.whole.is_none_or(|whole| at > whole) {
                newer.open.entry(request).or_insert(at);
            }
        }
    }
    s.ov.inbox.telling.iter_mut().filter(|t| t.chat == old).for_each(|t| t.chat = new.to_string());
    s.ov.inbox.rekey(moved);
}

/// Which of a chat's questions are open. Only a whole read of the chat's own questions closes one: what everyone waits on
/// leaves some out without saying so, as when an agent doesn't answer in time.
#[derive(Default)]
pub struct Known {
    /// When its newest whole read began. Until there's one, any question listed is open.
    whole: Option<Instant>,
    /// Those known to be open, and as of when.
    open: std::collections::HashMap<String, Instant>,
}

/// A read that began at `started` lists these questions of the chat. A `whole` one says there are no others.
pub fn heard(s: &mut App, chat: &str, requests: &[OpenRequest], whole: bool, started: Instant) {
    let chat = feed::composer::current(&s.rekeyed, chat).to_string();
    // The daemon leaves a question out while it passes an answer on, and puts it back if that's refused.
    let going: Vec<String> = s.ov.inbox.known.get(&chat).into_iter().flat_map(|known| known.open.keys()).filter(|request| sending(s, &chat, request)).cloned().collect();
    let known = s.ov.inbox.known.entry(chat).or_default();
    if known.whole.is_some_and(|newest| started < newest) {
        return;
    }
    if whole {
        known.whole = Some(started);
        known.open.retain(|request, at| *at > started || going.contains(request));
    }
    for r in requests {
        let at = known.open.entry(r.id.clone()).or_insert(started);
        *at = (*at).max(started);
    }
}

pub fn closed(s: &App, chat: &str, request: &str) -> bool {
    s.ov.inbox.known.get(feed::composer::current(&s.rekeyed, chat)).is_some_and(|known| known.whole.is_some() && !known.open.contains_key(request))
}

/// Whether it's known to be open after `at`.
pub fn open_since(s: &App, chat: &str, request: &str, at: Instant) -> bool {
    s.ov.inbox.known.get(feed::composer::current(&s.rekeyed, chat)).and_then(|known| known.open.get(request)).is_some_and(|open| *open > at)
}

/// An answer to it was refused, so it's open, unless that's because it's closed.
pub fn refused(s: &mut App, key: &str, why: &feed::catalog::RespondError) {
    if let Some((chat, request)) = key.split_once('|') {
        if feed::decisions::gone(why) {
            if let Some(known) = s.ov.inbox.known.get_mut(chat) {
                known.open.remove(request);
            }
            return;
        }
        s.ov.inbox.known.entry(chat.to_string()).or_default().open.insert(request.to_string(), now());
    }
}

/// A decision's questions that are open. Everything that shows, counts, answers or dismisses them goes by this.
pub fn open_of<'a>(s: &App, d: &'a feed::decisions::Decision) -> Vec<&'a OpenRequest> {
    d.requests.iter().filter(|r| d.is_review() || !closed(s, &d.session_id, &r.id)).collect()
}

/// Whether every question it was about is closed. It's hidden, not dropped, as one can open again.
pub fn over(s: &App, d: &feed::decisions::Decision) -> bool {
    !d.requests.is_empty() && open_of(s, d).is_empty()
}

/// A chat's own questions that are open and that no answer went to. The list was sorted out when it was read.
pub fn open_in<'a>(s: &'a App, chat: &str) -> Vec<&'a OpenRequest> {
    s.requests.get(chat).into_iter().flatten().filter(|r| !settled(s, chat, &r.id)).collect()
}

/// What time it is for reads and answers. Tests can be ahead of the clock.
pub fn now() -> Instant {
    #[cfg(test)]
    return Instant::now() + AHEAD.get();
    #[cfg(not(test))]
    Instant::now()
}

#[cfg(test)]
thread_local! {
    pub static AHEAD: std::cell::Cell<std::time::Duration> = const { std::cell::Cell::new(std::time::Duration::ZERO) };
}

/// What not to dismiss: questions that may have been answered, and those that are closed.
pub fn undismissable(s: &App, d: &feed::decisions::Decision) -> std::collections::HashSet<String> {
    let closed = d.requests.iter().filter(|r| !d.is_review() && closed(s, &d.session_id, &r.id)).map(|r| request_hold(&d.session_id, &r.id));
    s.ov.inbox.unconfirmed.iter().cloned().chain(closed).collect()
}

/// Lets go of chats that are gone.
pub fn forget_gone(s: &mut App) {
    let listed: std::collections::HashSet<&str> = s.sessions.iter().map(|x| x.id.as_str()).chain(s.ov.inbox.inbox.iter().flat_map(|i| &i.decisions).map(|d| feed::composer::current(&s.rekeyed, &d.session_id))).collect();
    let gone: Vec<String> = s.ov.inbox.known.keys().filter(|id| !listed.contains(id.as_str()) && !s.requests.contains_key(*id) && s.ov.d.session(id).is_none()).cloned().collect();
    gone.iter().for_each(|id| _ = s.ov.inbox.known.remove(id));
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
    if !s.ov.inbox.telling.is_empty() {
        agenthail_ui::wake::poke();
    }
    let Some(due) = s.ov.inbox.telling.iter().position(|t| t.until <= clock) else { return false };
    let t = s.ov.inbox.telling.remove(due);
    let title = super::gone::shown(s, feed::composer::current(&s.rekeyed, &t.chat)).map(|x| x.title()).unwrap_or_else(|| "A chat".into());
    let line = format!("{title}: {}", t.said);
    // One after another in one notice, until it's closed.
    let told = match s.ov.notice.take().filter(|n| *n == s.ov.inbox.told) {
        Some(before) => format!("{before}\n{line}"),
        None => line,
    };
    s.ov.inbox.told = told.clone();
    s.ov.notice = Some(told);
    true
}
