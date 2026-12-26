//! One answer to each question, on whichever card it's given: the chat's own, or one for the decision that lists it. What's
//! known of an answer is kept by the chat and the request together, by the chat's id as it is now.
use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime};

use feed::decisions::request_hold;

use crate::App;
use feed::basis::ViewPin;
use feed::catalog::{OpenRequest, RespondError};
use feed::request::Response;

/// How an answer that was refused, or may not have got there, is told of.
pub const NOT_CONFIRMED: &str = "Sent, not confirmed";

/// Something on its way for some of a chat's questions.
#[derive(Default)]
pub struct Attempt {
    /// The questions, by `key`.
    pub keys: Vec<String>,
    pub since: Option<Instant>,
    /// The key a comment went with.
    pub key: String,
    /// A comment, which leaves its question as it is. The daemon can leave the others' out of its lists while it passes them on.
    pub comment: bool,
    /// What was in the boxes it was sent from.
    pub words: Vec<Words>,
    /// The question it answers, from a decision's card.
    pub answers: Option<String>,
    /// The other decisions a verdict covers, and when each was listed.
    pub covers: Vec<(String, String)>,
}

/// What a box held when it was sent.
#[derive(Clone, Debug, PartialEq)]
pub struct Words {
    pub key: String,
    pub text: String,
    pub quote: Option<String>,
    pub view: Option<ViewPin>,
}

impl Words {
    pub fn new(key: String, text: &str) -> Words {
        Words { key, text: text.trim().to_string(), quote: None, view: None }
    }
}

/// A comment or a reply that was sent and may have got there. No list says whether it did, and the service takes a second one,
/// so this stays until it's known what became of it.
pub struct Unsettled {
    pub said: Said,
    /// The service takes it once for this, however often it's asked.
    key: String,
    /// Who asked, about which chat, and when. The service knows the key only from them, and for a month.
    asked: (feed::catalog::Client, String),
    at: SystemTime,
    /// Asking with the key again doesn't tell.
    lost: bool,
    /// How often it was sent again, with the same key.
    again: u32,
    /// It was sent before with another key, which may have got there whatever comes of this one.
    older: bool,
}

/// What a person said: a comment's words, or a reply's.
#[derive(Clone)]
pub struct Said {
    /// What's typed, by the box it's from.
    pub words: Words,
    /// For a reply, the work it covers and the message that made. A list can add to the card's work, take from it, or give the
    /// card another id, and the same words are still the same reply as long as any of the work is.
    pub covers: Vec<String>,
    pub message: String,
}

impl Said {
    pub fn comment(words: Words) -> Said {
        Said { words, covers: Vec::new(), message: String::new() }
    }

    fn same(&self, other: &Said) -> bool {
        if self.covers.is_empty() && other.covers.is_empty() {
            return self.words == other.words;
        }
        self.words.text == other.words.text && self.covers.iter().any(|work| other.covers.contains(work))
    }
}

const DAY: Duration = Duration::from_secs(24 * 3600);
const KEY_KEPT: Duration = Duration::from_secs(29 * 24 * 3600);
const UNSETTLED_KEPT: usize = 200;

/// Whether these words may be there already, and if so, whether sending them again can't put them there twice.
pub fn may_be_there(s: &App, said: &Said, chat: &str) -> Option<bool> {
    let chat = feed::composer::current(&s.rekeyed, chat);
    let u = s.asks.unsettled.iter().find(|u| u.said.same(said))?;
    let same = |client: &feed::catalog::Client| client.asks_as(&u.asked.0, chat) && u.asked.1 == chat;
    // The clock on the wall goes on while the device sleeps, and can be set back a little.
    let kept = wall().duration_since(u.at).map_or_else(|back| back.duration() < DAY, |passed| passed < KEY_KEPT);
    Some(!u.lost && kept && u.said.message == said.message && s.hosts.client().is_some_and(same))
}

/// As `may_be_there`, for what's in a question's comment box.
pub fn unsettled(s: &App, chat: &str, request: &str) -> Option<bool> {
    may_be_there(s, &Said::comment(comment_box(s, &key(s, chat, request))), chat)
}

/// These words go out: the key to send them with, which is the one they had if that still counts.
pub fn key_for(s: &mut App, mut said: Said, chat: &str, client: &feed::catalog::Client) -> String {
    let before = may_be_there(s, &said, chat);
    if before == Some(true)
        && let Some(u) = s.asks.unsettled.iter_mut().find(|u| u.said.same(&said))
    {
        u.again += 1;
        return u.key.clone();
    }
    // Whatever else the ones before covered may have them still.
    let older: Vec<Unsettled> = s.asks.unsettled.extract_if(.., |u| u.said.same(&said)).collect();
    said.covers.extend(older.into_iter().flat_map(|u| u.said.covers));
    let key = feed::catalog::request_key();
    s.asks.unsettled.push(Unsettled { said, key: key.clone(), asked: (client.clone(), chat.to_string()), at: wall(), lost: false, again: 0, older: before.is_some() });
    let over = s.asks.unsettled.len().saturating_sub(UNSETTLED_KEPT);
    s.asks.unsettled.drain(..over);
    key
}

/// What came of sending this with `key`. It says nothing of the same words sent with another, even where their work is shared.
pub fn came_of(s: &mut App, key: &str, said: &Said, error: Option<&RespondError>) {
    let rekeyed = &s.rekeyed;
    s.asks.unsettled.retain_mut(|u| {
        if u.key != key {
            return true;
        }
        // What's said to an id the chat no longer has says nothing of the first one.
        let retired = feed::composer::current(rekeyed, &u.asked.1) != u.asked.1;
        let Some(e) = error else {
            // This one's there. One before it may be as well, for work this one didn't cover.
            u.said.covers.retain(|work| !said.covers.contains(work));
            u.lost = true;
            return !u.said.covers.is_empty();
        };
        let refused = if u.again > 0 { !retired && SETTLES.contains(&e.code.as_str()) } else { !e.maybe_delivered && e.code != KEY_TAKEN };
        u.lost |= u.older || e.outcome_unknown() || e.code == KEY_TAKEN || u.again > 0 && !ask_again(e, u.again);
        u.older || !refused
    });
}

/// The service had the key for another request, so it doesn't say what came of this one.
pub const KEY_TAKEN: &str = "action_idempotency_mismatch";
/// Asked again with the same key, these say that it was refused the first time too. Anything else can be said before the
/// service looks at what became of it: see internal/daemon/action_idempotency.go and action_chain.go.
const SETTLES: [&str; 3] = ["stale", "conflict", "invalid_request"];

/// Whether the same key can still tell another time. The service answers with some failures from then on, and with "submitted"
/// too where it can't tell.
fn ask_again(e: &RespondError, times: u32) -> bool {
    if e.code == "submitted" {
        return times < 2;
    }
    !e.answered || matches!(e.status, 401 | 403 | 429 | 503 | 504) || ["unreadable_reply", "action_reservation_failed"].contains(&e.code.as_str())
}

#[cfg(test)]
pub fn key_of(s: &App, said: &Said) -> Option<String> {
    s.asks.unsettled.iter().find(|u| u.said.same(said)).map(|u| u.key.clone())
}

/// The time on the wall. Tests can be ahead of it.
fn wall() -> SystemTime {
    #[cfg(test)]
    return SystemTime::now() + AHEAD.get();
    #[cfg(not(test))]
    SystemTime::now()
}

/// The words of a question's boxes that are in its answer.
pub fn words_in(s: &App, chat: &str, request: &str, response: &Response) -> Vec<Words> {
    let asked = key(s, chat, request);
    let comment = crate::over::inbox::comment_key(&asked);
    let boxes = s.typed.iter().filter(|(key, _)| **key != comment && asked_of(key) == asked);
    boxes.map(|(key, edit)| Words::new(key.clone(), &edit.text)).filter(|w| !w.text.is_empty() && response.says(&w.text)).collect()
}

/// The question a box is for, by `key`, which the box's own key starts with.
pub fn asked_of(key: &str) -> &str {
    key.match_indices('|').nth(1).map_or(key, |(at, _)| &key[..at])
}

/// A question's comment box as it is, with what it's about.
pub fn comment_box(s: &App, asked: &str) -> Words {
    let key = crate::over::inbox::comment_key(asked);
    let text = s.typed.get(&key).map(|t| t.text.trim().to_string()).unwrap_or_default();
    Words { key, text, quote: s.asks.quotes.get(asked).cloned(), view: s.asks.comment_views.get(asked).cloned() }
}

/// These were taken, or may have been. A box that says something else by now keeps it, and a comment that's about something
/// else by now keeps all of it.
pub fn took(s: &mut App, words: &[Words]) {
    for w in words {
        let asked = asked_of(&w.key);
        let comment = comment_box(s, asked);
        if comment.key == w.key {
            if comment != *w {
                continue;
            }
            s.asks.quotes.remove(asked);
            s.asks.comment_views.remove(asked);
        } else if s.typed.get(&w.key).is_none_or(|edit| edit.text.trim() != w.text) {
            continue;
        }
        s.typed.remove(&w.key);
    }
}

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
    attempts(s).any(|a| a.keys.contains(&key))
}

fn attempts(s: &App) -> impl Iterator<Item = &Attempt> {
    s.answering.iter().chain(s.ov.inbox.going.values())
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
        super::secret::sent(s, &key);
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
pub fn failed(s: &mut App, keys: &[String], said: &str) {
    for key in keys {
        s.answer_status.insert(key.clone(), said.to_string());
    }
    if let Some((chat, _)) = keys.first().and_then(|key| key.split_once('|')) {
        crate::note(s, chat, said.to_string());
    }
}

fn listing(s: &App, key: &str) -> Option<feed::decisions::Decision> {
    let holds = |d: &&feed::decisions::Decision| !d.is_review() && d.requests.iter().any(|r| self::key(s, &d.session_id, &r.id) == key);
    s.ov.inbox.inbox.as_ref()?.decisions.iter().find(holds).cloned()
}

pub fn rekey(s: &mut App, old: &str, new: &str) {
    let moved = |key: &str| key.split_once('|').filter(|(chat, _)| *chat == old).map(|(_, request)| request_hold(new, request));
    for a in s.answering.iter_mut().chain(s.ov.inbox.going.values_mut()) {
        for key in a.keys.iter_mut().chain(a.words.iter_mut().map(|w| &mut w.key)) {
            *key = moved(key).unwrap_or_else(|| key.clone());
        }
    }
    super::secret::rekey(s, &moved);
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
        for (request, (open, at)) in older.said {
            if newer.whole.is_none_or(|whole| at > whole) && newer.said.get(&request).is_none_or(|(_, newest)| at > *newest) {
                newer.said.insert(request, (open, at));
            }
        }
        newer.passed.extend(older.passed);
        if newer.tried.as_ref().map(|t| t.0) < older.tried.as_ref().map(|t| t.0) {
            newer.tried = older.tried;
        }
        for (request, was) in older.sighted {
            if newer.sighted.get(&request).is_none_or(|now| now.at < was.at) {
                newer.sighted.insert(request, was);
            }
        }
    }
    s.ov.inbox.telling.iter_mut().flat_map(|t| &mut t.about).filter(|about| *about == old).for_each(|about| *about = new.to_string());
    s.ov.inbox.rekey(moved, &s.rekeyed);
}

/// Which of a chat's questions are open. Only a whole read of the chat's own questions closes one by leaving it out: what
/// everyone waits on leaves some out without saying so, as when an agent doesn't answer in time.
#[derive(Default)]
pub struct Known {
    /// When its newest whole read began. Until there's one, any question listed is open.
    whole: Option<Instant>,
    /// For each question, whether it was last listed or said to be closed, and as of when.
    said: HashMap<String, (bool, Instant)>,
    /// From when to when something was passed on for a question that may not have got there. The daemon leaves a question out
    /// meanwhile, so a read that began then and lacks it proves nothing, however late it comes.
    passed: Vec<(String, Instant, Instant)>,
    /// When its own questions were last read, and why that didn't tell.
    tried: Option<(Instant, Option<String>)>,
    /// For each question, when lists had it and when they left it out.
    sighted: HashMap<String, Sighted>,
}

/// When a question was really in a list. The app goes on showing one that a list leaves out, which is no sighting.
struct Sighted {
    at: Instant,
    /// The newest list that could have had it and didn't.
    missed: Option<Instant>,
    /// It was in the last list of what everyone waits on. That one never has some of a chat's questions, so leaving one out
    /// says something only of those it had.
    everyones: bool,
    /// Known not to be secret.
    ordinary: bool,
}

/// A read that began at `started` had these questions of the chat: its own list, or `everyones`.
pub fn sighted(s: &mut App, chat: &str, requests: &[OpenRequest], everyones: bool, started: Instant) {
    let chat = feed::composer::current(&s.rekeyed, chat).to_string();
    let seen = &mut s.ov.inbox.known.entry(chat).or_default().sighted;
    for (_, q) in seen.iter_mut().filter(|(id, q)| (!everyones || q.everyones) && !requests.iter().any(|r| r.id == **id)) {
        q.missed = q.missed.max(Some(started));
        q.everyones &= !everyones;
    }
    for r in requests {
        let q = seen.entry(r.id.clone()).or_insert(Sighted { at: started, missed: None, everyones: false, ordinary: false });
        q.everyones |= everyones;
        if q.at <= started {
            (q.at, q.ordinary) = (started, r.known_ordinary());
        }
    }
}

/// What everyone at `host` waits on was read, and lists these.
pub fn everyones_sighted(s: &mut App, host: &str, listed: &[(String, Vec<OpenRequest>)], started: Instant) {
    let mut chats: HashMap<String, Vec<OpenRequest>> = HashMap::new();
    let of_host = s.ov.inbox.known.iter().filter(|(chat, k)| feed::decisions::hold_host(&request_hold(chat, "")) == host && k.sighted.values().any(|q| q.everyones));
    chats.extend(of_host.map(|(chat, _)| (chat.clone(), Vec::new())));
    for (chat, requests) in listed {
        chats.entry(feed::composer::current(&s.rekeyed, chat).to_string()).or_default().extend(requests.iter().cloned());
    }
    chats.iter().for_each(|(chat, requests)| sighted(s, chat, requests, true, started));
}

fn sight<'a>(s: &'a App, key: &str) -> Option<&'a Sighted> {
    let (chat, request) = key.split_once('|')?;
    s.ov.inbox.known.get(chat)?.sighted.get(request)
}

/// Whether the newest list that could have the question has it.
pub fn in_sight(s: &App, key: &str) -> bool {
    sight(s, key).is_some_and(|q| q.missed.is_none_or(|missed| missed <= q.at))
}

/// Whether it's known not to be secret, if it was ever listed here.
pub fn ordinary(s: &App, key: &str) -> Option<bool> {
    sight(s, key).map(|q| q.ordinary)
}

/// Whether it's known what a chat waits on.
#[derive(Clone, Debug, PartialEq)]
pub enum Checked {
    Reading,
    /// It couldn't be read, or not all of it, and why.
    Failed(String),
    Fine,
}

/// A read of the chat's own questions that began at `started` came to this.
pub fn tried(s: &mut App, chat: &str, started: Instant, failed: Option<String>) -> bool {
    let chat = feed::composer::current(&s.rekeyed, chat).to_string();
    let known = s.ov.inbox.known.entry(chat).or_default();
    if known.tried.as_ref().is_some_and(|(newest, _)| *newest > started) {
        return false;
    }
    let same = known.tried.as_ref().is_some_and(|(_, was)| *was == failed);
    known.tried = Some((started, failed));
    !same
}

pub fn checked(s: &App, chat: &str) -> Checked {
    if s.fixtures.is_some() {
        return Checked::Fine;
    }
    if let Some(problem) = s.link.problem.as_ref().filter(|p| p.unreached()) {
        return Checked::Failed(problem.detail());
    }
    // A lead's crew's questions come from everyone's list.
    if crate::over::lead::project_led_by(s, chat).is_some() {
        match s.ov.own() {
            feed::decisions::Own::Looking => return Checked::Reading,
            feed::decisions::Own::Failed => return Checked::Failed("What everyone waits on couldn't be read.".into()),
            feed::decisions::Own::Heard => {}
        }
        // One that was read and then couldn't be goes on showing what it had, which may not be all by now.
        let host = request_hold(feed::composer::current(&s.rekeyed, chat), "");
        let host = feed::decisions::hold_host(&host);
        let missed = |p: &feed::decisions::Part| (p.host.is_empty() || p.host == host) && p.unread.is_some_and(|why| why != feed::decisions::Unread::Older);
        if s.ov.inbox.inbox.as_ref().is_some_and(|i| i.parts.iter().any(missed)) {
            return Checked::Failed("What everyone waits on couldn't be read this time.".into());
        }
    }
    match s.ov.inbox.known.get(feed::composer::current(&s.rekeyed, chat)).and_then(|k| k.tried.as_ref()) {
        None => Checked::Reading,
        Some((_, Some(why))) => Checked::Failed(why.clone()),
        Some((_, None)) => Checked::Fine,
    }
}

/// Reads it again, as someone asked.
pub fn check_again(s: &mut App, chat: &str) {
    if let Some(known) = s.ov.inbox.known.get_mut(feed::composer::current(&s.rekeyed, chat)) {
        known.tried = None;
    }
    let chat = feed::composer::current(&s.rekeyed, chat).to_string();
    crate::fetch_requests(s, &chat);
    crate::over::inbox::changed(s);
}

/// A read that began at `started` lists these questions of the chat. A `whole` one says there are no others.
pub fn heard(s: &mut App, chat: &str, requests: &[OpenRequest], whole: bool, started: Instant) {
    let chat = feed::composer::current(&s.rekeyed, chat).to_string();
    let known = s.ov.inbox.known.get(&chat);
    if known.and_then(|k| k.whole).is_some_and(|newest| started < newest) {
        return;
    }
    // Those the whole read before it had closed already: they're no news, so this one's date decides.
    let over: Vec<String> = known.into_iter().filter(|_| whole).flat_map(|k| &k.said).filter(|(request, (_, at))| *at <= started && closed(s, &chat, request)).map(|(request, _)| request.clone()).collect();
    let known = s.ov.inbox.known.entry(chat).or_default();
    if whole {
        known.said.retain(|request, _| !over.contains(request));
        known.passed.retain(|(.., to)| *to >= started);
        known.whole = Some(started);
    }
    for r in requests {
        match known.said.get(&r.id) {
            Some((false, at)) if *at >= started => {}
            Some((true, at)) if *at > started => {}
            _ => _ = known.said.insert(r.id.clone(), (true, started)),
        }
    }
}

pub fn closed(s: &App, chat: &str, request: &str) -> bool {
    let chat = feed::composer::current(&s.rekeyed, chat);
    let Some(known) = s.ov.inbox.known.get(chat) else { return false };
    match (known.said.get(request), known.whole) {
        (Some((false, _)), _) => true,
        (_, None) => false,
        (None, Some(_)) => true,
        (Some((true, at)), Some(whole)) => *at < whole && !passed_on(s, known, chat, request, whole),
    }
}

/// Whether something was being passed on for the question at `at`.
fn passed_on(s: &App, known: &Known, chat: &str, request: &str, at: Instant) -> bool {
    let key = request_hold(chat, request);
    known.passed.iter().any(|(of, from, to)| of == request && (*from..=*to).contains(&at)) || attempts(s).any(|a| !a.comment && a.keys.contains(&key) && a.since.is_some_and(|since| at >= since))
}

/// When the chat's newest whole read began.
pub fn whole_read(s: &App, chat: &str) -> Option<Instant> {
    s.ov.inbox.known.get(feed::composer::current(&s.rekeyed, chat))?.whole
}

/// What was sent for a question since `since` may have got there, or was passed on and came to nothing.
pub fn unknown(s: &mut App, key: &str, since: Option<Instant>) {
    if let (Some((chat, request)), Some(since)) = (key.split_once('|'), since) {
        s.ov.inbox.known.entry(chat.to_string()).or_default().passed.push((request.to_string(), since, now()));
    }
}

/// The server said whether it's open.
pub fn told(s: &mut App, key: &str, open: bool) {
    if let Some((chat, request)) = key.split_once('|') {
        s.ov.inbox.known.entry(chat.to_string()).or_default().said.insert(request.to_string(), (open, now()));
    }
}

/// What was sent for it was refused, so it's open, unless that's because it's closed. A refusal by an id the chat no longer
/// has says neither.
pub fn refused(s: &mut App, key: &str, why: &RespondError, retired: bool, since: Option<Instant>) {
    match feed::decisions::gone(why) {
        true if retired => unknown(s, key, since),
        closed => told(s, key, !closed),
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

/// A chat's own questions that are open and that no answer went to.
pub fn open_in<'a>(s: &'a App, chat: &str) -> Vec<&'a OpenRequest> {
    s.requests.get(chat).into_iter().flatten().filter(|r| !settled(s, chat, &r.id) && !closed(s, chat, &r.id)).collect()
}

/// As `open_in`, with those whose answer isn't confirmed.
pub fn open_or_unsure<'a>(s: &'a App, chat: &str) -> Vec<&'a OpenRequest> {
    s.requests.get(chat).into_iter().flatten().filter(|r| (!settled(s, chat, &r.id) || unsure(s, chat, &r.id)) && !closed(s, chat, &r.id)).collect()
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
    pub static AHEAD: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) };
}

/// What not to dismiss: questions that may have been answered, and those that are closed.
pub fn undismissable(s: &App, d: &feed::decisions::Decision) -> std::collections::HashSet<String> {
    let closed = d.requests.iter().filter(|r| !d.is_review() && closed(s, &d.session_id, &r.id)).map(|r| request_hold(&d.session_id, &r.id));
    s.ov.inbox.unconfirmed.iter().cloned().chain(closed).collect()
}

/// The chat was removed.
pub fn forget_chat(s: &mut App, id: &str) {
    let id = feed::composer::current(&s.rekeyed, id).to_string();
    s.requests.remove(&id);
    s.requests_at.remove(&id);
    s.ov.inbox.known.remove(&id);
    super::secret::forget_chat(s, &id);
    if let Some(inbox) = &mut s.ov.inbox.inbox {
        let gone = |d: &feed::decisions::Decision| !d.is_review() && d.session_id == id;
        inbox.decisions.retain(|d| !gone(d));
        inbox.parts.iter_mut().for_each(|p| p.decisions.retain(|d| !gone(d)));
        s.ov.live.touch();
    }
}

/// Something to tell of that a line on screen may be saying.
pub struct Telling {
    seq: u64,
    /// The chat and the decision it's about, whose lines say it.
    about: Vec<String>,
    title: String,
    said: String,
    /// How much longer a line has to show up, and when that was reckoned.
    left: f64,
    seen: f64,
}

impl Telling {
    /// Its chat goes by the name `named` gives it now.
    pub fn about(&mut self, named: &dyn Fn(&str) -> String) {
        let new: Vec<String> = self.about.iter().map(|about| named(about)).collect();
        self.about.extend(new);
    }
}

/// How long a line has to show up before the notice says it instead.
const LINE_WAIT: f64 = 0.25;

/// Tells of something a person did that failed or isn't confirmed: by whichever line about it says so on screen, or else by a
/// notice.
pub fn tell(s: &mut App, about: Vec<String>, title: String, said: &str) {
    let seen = s.clock;
    let telling = &mut s.ov.inbox.telling;
    let seq = telling.last().map_or(1, |t| t.seq + 1);
    telling.retain(|t| t.about != about || t.said != said);
    telling.push(Telling { seq, about, title, said: said.to_string(), left: LINE_WAIT, seen });
    agenthail_ui::wake::poke();
}

/// As `tell`, of a decision, a chat, or both.
pub fn tell_of(s: &mut App, decision: Option<&str>, chat: &str, said: &str) {
    let chat = feed::composer::current(&s.rekeyed, chat).to_string();
    let listed = s.ov.inbox.inbox.iter().flat_map(|i| &i.decisions).find(|d| Some(d.id().as_str()) == decision).map(|d| crate::over::decision_card::title_was(&s.ov.d, d));
    let title = super::gone::shown(s, &chat).map(|x| x.title()).or(listed).unwrap_or_else(|| if chat.is_empty() { "A decision" } else { "A chat" }.into());
    tell(s, decision.map(str::to_string).into_iter().chain((!chat.is_empty()).then_some(chat)).collect(), title, said);
}

/// `line` says `words` about these: if that's something to tell of, it's told once the line is on screen. `in_panel` is for
/// lines the panel has too.
pub fn saying(s: &App, about: &[&str], words: &str, in_panel: bool, line: rune::El) -> rune::El {
    said_by(s, about, words, in_panel, line, rune::col().w_full())
}

/// As `saying`, for a line among others in a row.
pub fn saying_in_row(s: &App, about: &[&str], words: &str, line: rune::El) -> rune::El {
    said_by(s, about, words, false, line, rune::row().shrink().min_w(0.0))
}

fn said_by(s: &App, about: &[&str], words: &str, in_panel: bool, line: rune::El, around: rune::El) -> rune::El {
    let about = |t: &Telling| about.iter().any(|a| t.about.iter().any(|of| of == feed::composer::current(&s.rekeyed, a)));
    let Some(seq) = s.ov.inbox.telling.iter().find(|t| words.contains(&t.said) && about(t)).map(|t| t.seq) else { return line };
    around.key(format!("telling-{seq}")).child(line).on_visible(move |s: &mut App, on, _| {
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
    for t in &mut s.ov.inbox.telling {
        // A pause, as when the app is busy, isn't time a line had to be drawn in.
        t.left -= (clock - t.seen).clamp(0.0, LINE_WAIT / 2.0);
        t.seen = clock;
    }
    let Some(due) = s.ov.inbox.telling.iter().position(|t| t.left <= 1e-9) else { return false };
    let t = s.ov.inbox.telling.remove(due);
    let line = format!("{}: {}", t.title, t.said);
    // One after another in one notice, until it's closed.
    let told = match s.ov.notice.take().filter(|n| *n == s.ov.inbox.told) {
        Some(before) => format!("{before}\n{line}"),
        None => line,
    };
    s.ov.inbox.told = told.clone();
    s.ov.notice = Some(told);
    true
}
