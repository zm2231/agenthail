//! One answer to each question, on whichever card it's given: the chat's own, or one for the decision that lists it. What's
//! known of an answer is kept by the chat and the request together, by the chat's id as it is now.
use std::collections::HashMap;
use std::time::Instant;

use feed::decisions::request_hold;

use crate::App;
use feed::basis::ViewPin;
use feed::catalog::OpenRequest;
use feed::request::Response;

/// How an answer that was refused, or may not have got there, is told of.
pub const NOT_CONFIRMED: &str = "Sent, not confirmed";

/// Something on its way for some of a chat's questions.
#[derive(Default)]
pub struct Attempt {
    /// The questions, by `key`.
    pub keys: Vec<String>,
    pub since: Option<Instant>,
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

/// A comment that may have got there. No list says whether it did.
pub struct Unsettled {
    pub words: Words,
    /// The service posts it once for this, however often it's asked.
    key: String,
    /// Who asked, about which chat, and when. The service knows the key only from them, and for a month.
    asked: (feed::catalog::Client, String),
    at: Instant,
    /// The service can't tell either.
    lost: bool,
    /// It was sent again, with the same key.
    again: bool,
    /// It was sent before with another key, which may have got there whatever comes of this one.
    older: bool,
}

const KEY_KEPT: std::time::Duration = std::time::Duration::from_secs(29 * 24 * 3600);
const UNSETTLED_KEPT: usize = 200;

/// Whether what's in the question's comment box may be there already, and if so, whether sending it again can't post it twice.
pub fn unsettled(s: &App, chat: &str, request: &str) -> Option<bool> {
    let chat = feed::composer::current(&s.rekeyed, chat);
    let u = find_unsettled(s, &comment_box(s, &request_hold(chat, request)))?;
    let same = |client: &feed::catalog::Client| client.asks_as(&u.asked.0, chat) && u.asked.1 == chat;
    Some(!u.lost && now().saturating_duration_since(u.at) < KEY_KEPT && s.hosts.client().is_some_and(same))
}

fn find_unsettled<'a>(s: &'a App, words: &Words) -> Option<&'a Unsettled> {
    s.asks.unsettled.iter().find(|u| u.words == *words)
}

/// A comment goes out: the key to send it with, which is the one it had if that still counts.
pub fn commenting(s: &mut App, chat: &str, request: &str, client: &feed::catalog::Client) -> String {
    let words = comment_box(s, &key(s, chat, request));
    if unsettled(s, chat, request) == Some(true)
        && let Some(u) = s.asks.unsettled.iter_mut().find(|u| u.words == words)
    {
        u.again = true;
        return u.key.clone();
    }
    let older = find_unsettled(s, &words).is_some();
    s.asks.unsettled.retain(|u| u.words != words);
    let key = feed::catalog::request_key();
    s.asks.unsettled.push(Unsettled { words, key: key.clone(), asked: (client.clone(), chat.to_string()), at: now(), lost: false, again: false, older });
    let over = s.asks.unsettled.len().saturating_sub(UNSETTLED_KEPT);
    s.asks.unsettled.drain(..over);
    key
}

/// What came of a comment.
pub fn commented(s: &mut App, words: &Words, error: Option<&feed::catalog::RespondError>) {
    s.asks.unsettled.retain_mut(|u| {
        if u.words != *words {
            return true;
        }
        let Some(e) = error else { return false };
        // A computer that couldn't be reached this time says nothing of the time before.
        let open = e.maybe_delivered || u.again && (!e.answered || e.status == 503);
        u.lost |= e.outcome_unknown() || e.code == KEY_TAKEN || u.older;
        open || u.lost
    });
}

/// The service had the key for another request, so it doesn't say what came of this one.
pub const KEY_TAKEN: &str = "action_idempotency_mismatch";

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
pub fn refused(s: &mut App, key: &str, why: &feed::catalog::RespondError, retired: bool, since: Option<Instant>) {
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
    until: f64,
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
    let until = s.clock + LINE_WAIT;
    let telling = &mut s.ov.inbox.telling;
    let seq = telling.last().map_or(1, |t| t.seq + 1);
    telling.retain(|t| t.about != about || t.said != said);
    telling.push(Telling { seq, about, title, said: said.to_string(), until });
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
    let Some(due) = s.ov.inbox.telling.iter().position(|t| t.until <= clock) else { return false };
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
