use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use feed::brief::Brief;
use feed::catalog::{Client, RespondError, request_key};
use feed::composer::Delivered;
use feed::decisions::{Decision, Fresh, Inbox, Own, Read, Reading, gone, hold_host, is_request_hold, request_hold, rev_moved};
use feed::derive::WorkKey;
use feed::request::Response;
use feed::review::{self, Verdict};
use feed::version::{Build, notice};
use feed::wake::Sender;
use feed::watch::{Ask, Hurried, OnNeed};
use rune::TextEdit;

use agenthail_ui::wake::{channel, to_thread};
use crate::ui::answers;

/// How long a question that may have been answered stays held while nothing lists it.
const HELD_FOR: Duration = Duration::from_secs(600);
const RECHECK_AGAIN: Duration = Duration::from_secs(15);

pub const COULDNT_ASK: &str = "Couldn't ask: ";

const OLD_RECHECK: Duration = Duration::from_secs(300);

type Acted = Result<Option<(WorkKey, String, String)>, (RespondError, String)>;

/// Something sent for a decision.
struct Sending {
    id: String,
    /// The chat's id it was sent to.
    to: String,
    outcome: String,
    reviewed: bool,
    host: String,
    shown: Vec<(String, String, Vec<String>)>,
}

/// What came of dismissing several, which stops at the first that fails: those done and those that were closed already, by
/// their holds. The rest weren't tried.
#[derive(Default)]
struct Came {
    done: Vec<String>,
    gone: Vec<String>,
}

enum Done {
    Inbox(Instant, Read),
    Acted(Box<Sending>, Came, Acted),
    Brief(String, Result<Brief, RespondError>),
    Replied(Replied, Result<String, RespondError>),
    Version(Option<String>, Option<String>),
}

/// A reply to a decision: whom it went to, by which computer, and what was said.
struct Replied {
    id: String,
    who: String,
    said: answers::Said,
    key: String,
    host: String,
}

pub struct Sent {
    pub outcome: String,
    pub submitted: String,
    pub project: String,
}

pub fn sent_for<'a>(st: &'a State, w: &feed::derive::Work) -> Option<&'a str> {
    st.reviewed.get(&w.key()).filter(|r| r.submitted == w.submitted_at()).map(|r| r.outcome.as_str())
}

pub fn note_of(st: &State, d: &Decision) -> Option<String> {
    let id = d.id();
    st.notes.get(&id).filter(|(hold, _)| d.holds(hold)).map(|(_, n)| n.clone()).or_else(|| moved(st, &id, &d.since))
}

pub fn moved_for(st: &State, w: &feed::derive::Work) -> Option<String> {
    moved(st, &review::key(w.ledger_key(), &w.id), w.last_at())
}

fn moved(st: &State, id: &str, shown: &str) -> Option<String> {
    st.moved.get(id).filter(|(at, _)| feed::catalog::parse_time(shown).is_none_or(|shown| shown <= *at)).map(|(_, n)| n.clone())
}

pub struct Note {
    pub decision: Decision,
    pub title: String,
    pub text: TextEdit,
    pub gone: bool,
    pub why: Option<String>,
}

#[derive(Default, Clone)]
pub struct BriefState {
    pub asking: bool,
    pub asked: Option<feed::derive::brief_reply::Asked>,
    pub pressed: Option<time::OffsetDateTime>,
    pub prior: Option<String>,
    pub replied: Option<feed::derive::brief_reply::Reply>,
    pub notice: Option<String>,
    pub failed: bool,
    pub unknown: bool,
    key: Option<String>,
}

pub struct State {
    tx: Sender<Done>,
    rx: Receiver<Done>,
    pub inbox: Option<Inbox>,
    pub acting: HashSet<String>,
    /// What each of those is, where it's for a question or a review.
    pub going: HashMap<String, answers::Attempt>,
    pub unconfirmed: HashSet<String>,
    unconfirmed_at: HashMap<String, Instant>,
    /// When to read again, to learn whether what isn't confirmed got there.
    recheck: Option<Instant>,
    /// What's known of each chat's questions.
    pub known: HashMap<String, answers::Known>,
    pub telling: Vec<answers::Telling>,
    /// The notice last made of them.
    pub told: String,
    pub notes: HashMap<String, (String, String)>,
    pub briefs: HashMap<String, BriefState>,
    pub version: Option<String>,
    pub read_here: Option<Instant>,
    pub decided: HashMap<String, Instant>,
    pub permissions: HashMap<String, Vec<String>>,
    review_old: HashMap<String, Instant>,
    pub note: Option<Note>,
    daemon: Option<String>,
    fresh: Fresh,
    reading: Reading,
    rev: Option<String>,
    ask: Option<std::sync::mpsc::Sender<Ask>>,
    pub unreached: bool,
    pub open: Option<String>,
    pub replies: HashMap<String, TextEdit>,
    /// The replies on their way, by their keys, and the card each is on now.
    pub replying: HashMap<String, String>,
    /// The cards whose reply was typed on two that became one.
    twice: HashSet<String>,
    /// The work each card with something parked covers, or did when it was last listed.
    covers: HashMap<String, Vec<String>>,
    pub replied: HashMap<String, String>,
    pub drawn: std::cell::RefCell<agenthail_ui::revisions::Revisions<Decision>>,
    pub reviewed: HashMap<WorkKey, Sent>,
    moved: HashMap<String, (time::OffsetDateTime, String)>,
    words: HashMap<String, (Decision, String, String)>,
    refused: std::collections::VecDeque<(Decision, String, String)>,
    hurried: Hurried,
    pub menu: Option<String>,
    pub shown: crate::over::decisions_page::Shown,
    pub settled_log: crate::over::decisions_page::Answered,
}

impl Default for State {
    fn default() -> Self {
        let (tx, rx) = channel();
        State { tx, rx, inbox: None, acting: HashSet::new(), going: HashMap::new(), unconfirmed: HashSet::new(), unconfirmed_at: HashMap::new(), recheck: None, known: HashMap::new(), telling: Vec::new(), told: String::new(), notes: HashMap::new(), briefs: HashMap::new(), version: None, read_here: None, decided: HashMap::new(), permissions: HashMap::new(), review_old: HashMap::new(), note: None, daemon: None, fresh: Fresh::default(), reading: Reading::default(), rev: None, ask: None, unreached: false, open: None, replies: HashMap::new(), replying: HashMap::new(), twice: HashSet::new(), covers: HashMap::new(), replied: HashMap::new(), drawn: Default::default(), reviewed: HashMap::new(), moved: HashMap::new(), words: HashMap::new(), refused: Default::default(), hurried: Hurried::default(), menu: None, shown: Default::default(), settled_log: Default::default() }
    }
}

impl State {
    pub fn reading(&self) -> bool {
        self.ask.is_some()
    }

    /// Whether a reply from this card is on its way.
    pub fn is_replying(&self, id: &str) -> bool {
        self.replying.values().any(|card| card == id)
    }

    /// Keeps a request that may have been answered from being answered again.
    pub fn hold(&mut self, hold: String) {
        self.hold_since(hold, answers::now());
    }

    fn hold_since(&mut self, hold: String, at: Instant) {
        self.unconfirmed_at.insert(hold.clone(), at);
        self.unconfirmed.insert(hold);
        self.recheck_at(at + crate::SETTLE_GRACE + Duration::from_millis(100));
    }

    /// As if this much time went by for what's held.
    #[cfg(test)]
    pub fn later_for_test(&mut self, by: Duration) {
        self.unconfirmed_at.values_mut().chain(&mut self.recheck).for_each(|at| *at -= by);
    }

    fn recheck_at(&mut self, at: Instant) {
        self.recheck = Some(self.recheck.map_or(at, |sooner| sooner.min(at)));
    }

    pub fn held_at(&self, hold: &str) -> Option<Instant> {
        self.unconfirmed_at.get(hold).copied()
    }

    pub fn release(&mut self, hold: &str) {
        self.unconfirmed_at.remove(hold);
        self.unconfirmed.remove(hold);
    }

    /// Moves what's kept of each request to its chat's new id. A decision read before still has the old one, so what's held
    /// is held by both.
    pub fn rekey(&mut self, moved: impl Fn(&str) -> Option<String>, rekeyed: &HashMap<String, String>) {
        if let Some(inbox) = &mut self.inbox {
            inbox.decisions.iter_mut().chain(inbox.parts.iter_mut().flat_map(|p| &mut p.decisions)).for_each(|d| by_now(rekeyed, d));
        }
        let held: Vec<(String, Instant)> = self.unconfirmed_at.iter().filter_map(|(hold, at)| Some((moved(hold)?, *at))).collect();
        for (hold, at) in held {
            self.unconfirmed.insert(hold.clone());
            self.unconfirmed_at.entry(hold).or_insert(at);
        }
    }
}

pub fn app_build() -> Build {
    Build {
        version: option_env!("AGENTHAIL_VERSION").unwrap_or_default().into(),
        revision: option_env!("AGENTHAIL_REVISION").unwrap_or_default().into(),
        modified: option_env!("AGENTHAIL_MODIFIED") == Some("true"),
        release: option_env!("AGENTHAIL_RELEASE") == Some("true"),
    }
}

fn fetch(client: &Client, reading: &Reading, tx: &Sender<Done>) {
    let (started, tx) = (Instant::now(), tx.clone());
    client.inbox(reading, move |read| tx.send(Done::Inbox(started, read)).is_ok());
}

pub fn start(state: &mut State, client: &Client) {
    if state.ask.is_some() {
        return;
    }
    let (ask, asked) = to_thread::<Ask>();
    let _ = ask.send(Ask::Changed);
    state.ask = Some(ask);
    let (client, tx, reading) = (client.clone(), state.tx.clone(), state.reading.clone());
    check_version(&client, &tx);
    std::thread::spawn(move || {
        let mut pace = feed::watch::Pace::default();
        loop {
            let got = match pace.wait(Instant::now()) {
                Some(wait) => asked.recv_timeout(wait),
                None => asked.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match got {
                Ok(ask) => pace.ask(ask, Instant::now()),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while let Ok(ask) = asked.try_recv() {
                pace.ask(ask, Instant::now());
            }
            if !pace.due(Instant::now()) {
                continue;
            }
            let started = Instant::now();
            fetch(&client, &reading, &tx);
            pace.read(started);
        }
    });
}

fn check_version(client: &Client, tx: &Sender<Done>) {
    let (client, tx) = (client.clone(), tx.clone());
    std::thread::spawn(move || {
        let daemon = client.version().ok();
        let shown = daemon.as_ref().and_then(|d| notice(&app_build(), d));
        let _ = tx.send(Done::Version(shown, daemon.filter(|d| d.known()).map(|d| d.revision)));
    });
}

pub fn changed(s: &crate::App) {
    if let Some(ask) = &s.ov.inbox.ask {
        let _ = ask.send(Ask::Changed);
    }
}

#[cfg(test)]
pub fn asking(s: &mut crate::App) -> std::sync::mpsc::Receiver<Ask> {
    let (ask, asked) = to_thread::<Ask>();
    s.ov.inbox.ask = Some(ask);
    asked
}

#[cfg(test)]
pub fn hear(s: &mut crate::App, read: Read) {
    let _ = s.ov.inbox.tx.send(Done::Inbox(Instant::now(), read));
}

pub fn reopened(s: &crate::App) {
    if let Some(client) = s.hosts.client() {
        check_version(client, &s.ov.inbox.tx);
    }
    changed(s);
}

pub fn refresh(client: &Client, st: &State) {
    read_now(client, st, Ask::Now);
}

fn acted(s: &mut crate::App, on: OnNeed) {
    let host = on.host(s.ov.inbox.inbox.as_ref());
    acted_on_host(s, on, host);
}

fn acted_on_host(s: &mut crate::App, on: OnNeed, host: String) {
    let Some(client) = s.hosts.client().cloned() else { return };
    s.ov.inbox.hurried.add(on, host, Instant::now());
    read_now(&client, &s.ov.inbox, Ask::Acted);
}

fn read_now(client: &Client, st: &State, why: Ask) {
    match &st.ask {
        Some(ask) => {
            let _ = ask.send(why);
        }
        None => fetch(client, &st.reading, &st.tx),
    }
}

pub fn acted_on(s: &mut crate::App, session: &str) {
    let needs = s.ov.needs.iter().any(|n| matches!(&n.target, crate::over::Target::Session(id) if id == session));
    if needs || s.ov.inbox.inbox.as_ref().is_some_and(|i| i.decisions.iter().any(|d| d.session_id == session)) {
        acted(s, OnNeed::Session(session.to_string()));
    }
}

pub fn answered(s: &mut crate::App, session: &str) {
    acted(s, OnNeed::Session(session.to_string()));
}

#[cfg(test)]
pub fn unsure_for_test(s: &mut crate::App, d: &Decision, request: &str) {
    let error = RespondError { message: "the daemon restarted".into(), code: "submitted".into(), maybe_delivered: true, answered: false, reply: serde_json::Value::Null, status: 0 };
    s.ov.inbox.going.insert(d.id(), answers::Attempt { keys: vec![answers::key(s, &d.session_id, request)], since: Some(answers::now()), answers: Some(request.to_string()), ..Default::default() });
    acted_for_test(s, d, "Answered", (&[], &[]), Err((error, request)));
}

#[cfg(test)]
pub fn read_for_test(s: &mut crate::App, started: Instant, decisions: Vec<Decision>) {
    let page = feed::decisions::Page { decisions, ..Default::default() };
    let _ = s.ov.inbox.tx.send(Done::Inbox(started, feed::decisions::Read::Part(feed::decisions::Part::of("", "", "", Ok(page)))));
}

#[cfg(test)]
pub fn host_read_for_test(s: &mut crate::App, started: Instant, host: &str, decisions: Vec<Decision>) {
    let page = feed::decisions::Page { decisions, ..Default::default() };
    let _ = s.ov.inbox.tx.send(Done::Inbox(started, feed::decisions::Read::Part(feed::decisions::Part::of(host, host, "own", Ok(page)))));
}

#[cfg(test)]
pub fn acted_for_test(s: &mut crate::App, d: &Decision, outcome: &str, (done, gone): (&[String], &[String]), result: Result<(), (RespondError, &str)>) {
    let hold = |request: &str| request_hold(&d.session_id, request);
    let kept: HashSet<String> = d.requests.iter().filter(|r| !done.contains(&r.id) && !gone.contains(&r.id)).map(|r| hold(&r.id)).collect();
    let shown = match outcome {
        COMMENTED => Vec::new(),
        "Answered" => d.seen(),
        _ => d.seen_for(&kept),
    };
    let sending = Sending { id: d.id(), to: d.session_id.clone(), outcome: outcome.into(), reviewed: false, host: d.host.clone(), shown };
    let came = Came { done: done.iter().map(|r| hold(r)).collect(), gone: gone.iter().map(|r| hold(r)).collect() };
    let _ = s.ov.inbox.tx.send(Done::Acted(Box::new(sending), came, result.map(|()| None).map_err(|(e, request)| (e, hold(request)))));
}

#[cfg(test)]
pub fn replied_for_test(s: &mut crate::App, d: &Decision, words: &str, key: &str, result: Result<(), RespondError>) {
    let sent = Replied { id: d.id(), who: "the chat".into(), said: reply_said(d, words), key: key.into(), host: d.host.clone() };
    let _ = s.ov.inbox.tx.send(Done::Replied(sent, result.map(|()| "Sent".into())));
}

#[cfg(test)]
pub fn parked_for_test(s: &mut crate::App, d: &Decision, result: Result<(), RespondError>) {
    let sending = Sending { id: d.id(), to: d.session_id.clone(), outcome: "Not now".into(), reviewed: false, host: d.host.clone(), shown: d.seen() };
    let _ = s.ov.inbox.tx.send(Done::Acted(Box::new(sending), Came::default(), result.map(|()| None).map_err(|e| (e, d.hold_key()))));
}

#[cfg(test)]
pub fn failed_for_test(s: &mut crate::App, started: Instant) {
    let _ = s.ov.inbox.tx.send(Done::Inbox(started, feed::decisions::Read::Part(feed::decisions::Part::of("", "", "", Err(feed::decisions::Unread::Failed)))));
}

pub fn rev_seen(s: &mut crate::App, rev: &str) {
    if rev_moved(&mut s.ov.inbox.rev, rev) {
        changed(s);
    }
}

pub fn drain(s: &mut crate::App) -> bool {
    let changed = drain_done(s);
    if changed {
    }
    changed
}

fn drain_done(s: &mut crate::App) -> bool {
    let led = led_requests(s);
    let mut decisions_moved = false;
    let mut changed = false;
    let held = s.ov.inbox.review_old.len();
    if s.ov.inbox.recheck.is_some_and(agenthail_ui::wake::due) {
        s.ov.inbox.recheck = None;
        recheck_chats(s);
        self::changed(s);
        if let Some(client) = s.hosts.client().filter(|_| s.ov.inbox.ask.is_none()) {
            refresh(client, &s.ov.inbox);
        }
    }
    s.ov.inbox.review_old.retain(|_, at| !agenthail_ui::wake::due_after(*at, OLD_RECHECK));
    changed |= s.ov.inbox.review_old.len() != held;
    while let Ok(done) = s.ov.inbox.rx.try_recv() {
        let st = &mut s.ov.inbox;
        match done {
            Done::Inbox(started, mut read) => {
                if let Read::Part(part) = &mut read {
                    part.decisions.iter_mut().for_each(|d| by_now(&s.rekeyed, d));
                }
                if st.reading.missed(read.key())
                    && let Some(ask) = &st.ask
                {
                    let _ = ask.send(Ask::Changed);
                }
                if !st.fresh.admit(&read, started) {
                    if let Some(ask) = st.ask.as_ref().filter(|_| st.hurried.waiting()) {
                        let _ = ask.send(Ask::Changed);
                    }
                    continue;
                }
                if read.key().is_empty() {
                    st.read_here = Some(started);
                }
                if let Read::Part(p) = &read
                    && p.read
                    && !p.failed
                {
                    st.decided.insert(p.host.clone(), started);
                }
                let heard = match &read {
                    Read::Part(p) => Some((p.host.clone(), p.read, Inbox { decisions: p.decisions.clone(), ..Default::default() })),
                    Read::Paired(_) => None,
                };
                let left_out = match &mut read {
                    Read::Part(part) if part.read => still_offered(s, part, started),
                    _ => Vec::new(),
                };
                let st = &mut s.ov.inbox;
                let inbox = Inbox::merged(st.inbox.as_ref(), read, started);
                let held = (st.words.len(), st.unconfirmed.len());
                if let Some(ask) = &st.ask
                    && let Some((from, answered, said)) = &heard
                    && let Some(settled) = st.hurried.read(started, said, from, *answered)
                {
                    let _ = ask.send(if settled { Ask::Settled } else { Ask::Changed });
                }
                if inbox.failed {
                    st.rev = None;
                }
                if feed::decisions::own(Some(&inbox)) == Own::Failed
                    && let Some(ask) = &st.ask
                {
                    let _ = ask.send(Ask::Changed);
                }
                if let Some((from, true, said)) = &heard {
                    // What isn't a question is free once a list from late enough still has it: it didn't get there. The
                    // service refuses a second verdict or dismissal, so trying again can't count twice.
                    let at = &st.unconfirmed_at;
                    st.unconfirmed.retain(|hold| hold_host(hold) != from || at.get(hold).is_some_and(|set| started < *set || is_request_hold(hold) && set.elapsed() < HELD_FOR) || said.decisions.iter().any(|d| d.holds(hold)) && (is_request_hold(hold) || at.get(hold).is_some_and(|set| started < *set + crate::SETTLE_GRACE)));
                    let kept = &st.unconfirmed;
                    st.unconfirmed_at.retain(|hold, _| kept.contains(hold));
                }
                let asked: Vec<(String, Vec<feed::catalog::OpenRequest>)> = match &heard {
                    Some((_, true, said)) => said.decisions.iter().filter(|d| !d.is_review()).map(|d| (d.session_id.clone(), d.requests.clone())).collect(),
                    _ => Vec::new(),
                };
                let still = |id: &str, host: &str| !inbox.read.iter().any(|h| h == host) || inbox.decisions.iter().any(|d| d.id() == id);
                let acting = &st.acting;
                st.words.retain(|id, (d, ..)| acting.contains(id) || still(id, &d.host));
                let moved = st.inbox.as_ref().is_none_or(|was| was.decisions != inbox.decisions || was.lead_handling != inbox.lead_handling || was.read != inbox.read || was.pending != inbox.pending || was.notes != inbox.notes);
                changed |= held != (st.words.len(), st.unconfirmed.len()) || st.inbox.as_ref().is_none_or(|was| !was.shows_same(&inbox));
                decisions_moved |= moved;
                if moved || !s.ov.inbox.reviewed.is_empty() {
                    s.ov.live.touch();
                }
                let was = shown_review(s);
                s.ov.inbox.inbox = Some(inbox);
                follow_cards(&mut s.ov.inbox);
                if let Some((host, true, _)) = &heard {
                    answers::everyones_sighted(s, host, &asked, started);
                }
                for (chat, mut requests) in asked {
                    answers::heard(s, &chat, &requests, false, started);
                    requests.retain(|r| !answers::closed(s, &chat, &r.id));
                    changed |= s.reopen_undelivered(&chat, &requests, started);
                }
                for chat in left_out {
                    crate::fetch_requests(s, &chat);
                }
                if let Some(key) = was.filter(|_| shown_review(s).is_none()) {
                    crate::over::worksearch::read_back(s, &key);
                }
            }
            Done::Acted(sent, Came { done, gone: closed }, mut result) => {
                let Sending { id, to, outcome, reviewed, host, shown } = *sent;
                changed = true;
                // What the server says of an id the chat no longer has says nothing about its questions.
                let retired = feed::composer::current(&s.rekeyed, &to) != to;
                match closed.first() {
                    Some(hold) if retired => {
                        let why = RespondError { message: "the chat has a new id now, so try again".into(), code: "stale".into(), maybe_delivered: false, answered: true, reply: serde_json::Value::Null, status: 409 };
                        result = result.and(Err((why, hold.clone())));
                    }
                    _ => {}
                }
                // Whether a comment was posted isn't known when its key was another's.
                if let Err((e, _)) = &mut result {
                    e.maybe_delivered |= outcome == COMMENTED && e.code == answers::KEY_TAKEN;
                }
                let error = result.as_ref().err().map(|(e, _)| e.clone());
                // What was done, and what was closed before it got there: neither is open, but only what was done took its words.
                let mut over = done.clone();
                over.extend(closed.iter().filter(|_| !retired).cloned());
                let acted_id = id.clone();
                let acted_host = host.clone();
                let mut back = None;
                let mut settled = false;
                let unsure = result.as_ref().is_err_and(|(e, _)| e.maybe_delivered);
                let mut decided: Vec<crate::over::Target> = Vec::new();
                st.acting.remove(&id);
                let answers::Attempt { keys: going, since, key: sent_with, words, answers: answered, covers: covered, .. } = st.going.remove(&id).unwrap_or_default();
                let mut failed = None;
                let refusal = result.as_ref().err().filter(|_| !unsure).map(|(e, _)| e.clone());
                // The one it ended on. Those after it weren't tried.
                let ended = result.as_ref().err().and_then(|(_, hold)| hold.split_once('|')).map(|(_, request)| request.to_string());
                let ended: Vec<String> = going.iter().filter(|key| key.split_once('|').map(|(_, r)| r) == ended.as_deref()).cloned().collect();
                let ended = if ended.is_empty() { going.clone() } else { ended };
                let partly = result.is_err() && !over.is_empty();
                st.fresh.mark(&host, answers::now());
                match result {
                    Err((e, _)) if reviewed && review::needs_newer(&e) => {
                        st.review_old.insert(host, Instant::now());
                        st.notes.remove(&id);
                        failed = Some(review::needs_newer_note());
                    }
                    Ok(read) => {
                        settled = true;
                        st.notes.remove(&id);
                        st.words.remove(&id);
                        if let Some((key, submitted, project)) = read {
                            let key = if s.ov.d.work.contains_key(&key) { key } else { s.ov.d.work.values().find(|w| w.id == key.id && w.project == project).map_or(key, |w| w.key()) };
                            decided.push(crate::over::Target::Work(key.clone()));
                            st.reviewed.insert(key.clone(), Sent { outcome: outcome.clone(), submitted, project });
                            back = Some(key);
                        }
                        if let Some(inbox) = &st.inbox {
                            for d in inbox.decisions.iter().filter(|d| d.id() != id && covered.iter().any(|(c, since)| *c == d.id() && *since == d.since)) {
                                let loaded = s.ov.d.work.get(&WorkKey::new(&d.ledger_key, &d.work_item));
                                let same = |w: &&std::sync::Arc<feed::derive::Work>| feed::catalog::parse_time(&w.submitted_at()).zip(feed::catalog::parse_time(&d.since)).is_none_or(|(loaded, listed)| loaded <= listed);
                                if loaded.is_none_or(|w| same(&w)) {
                                    decided.extend(review::target(d).map(|t| crate::over::Target::Work(WorkKey::new(&t.ledger_key, &t.work_item))));
                                }
                                if let Some(w) = loaded.filter(same) {
                                    st.reviewed.insert(w.key(), Sent { outcome: outcome.clone(), submitted: w.submitted_at(), project: w.project.clone() });
                                }
                            }
                        }
                        if let Some(inbox) = st.inbox.as_mut().filter(|_| outcome != COMMENTED) {
                            if let Some(d) = inbox.decisions.iter().find(|d| d.id() == id) {
                                st.settled_log.note(&s.ov.d, d, &outcome);
                            }
                            inbox.settled(&id, answered.as_deref(), &covered, &shown);
                        }
                    }
                    Err((e, _)) if reviewed && review::moved_on(&e) => {
                        st.notes.remove(&id);
                        back = id.strip_prefix("review:").and_then(|r| r.rsplit_once(':')).map(|(ledger, item)| WorkKey::new(ledger, item));
                        let said = review::refusal(&e);
                        let said = match st.words.get(&id) {
                            Some(kept) => {
                                st.refused.push_back(kept.clone());
                                format!("{said} Your note wasn't sent; it's kept for when you ask for changes again.")
                            }
                            None => said,
                        };
                        failed = Some(said.clone());
                        st.moved.insert(id, (time::OffsetDateTime::now_utc(), said));
                    }
                    Err((e, hold)) if e.maybe_delivered => {
                        let said = format!("{}: {}", if outcome == COMMENTED { "Comment sent, not confirmed" } else { "Sent, not confirmed" }, e.message);
                        st.notes.insert(id, (hold.clone(), said.clone()));
                        // The one that may have got there, by the id its chat has now too.
                        if !going.is_empty() {
                            ended.iter().for_each(|key| st.hold(key.clone()));
                        }
                        st.hold(hold);
                        failed = Some(said);
                    }
                    Err((e, hold)) => {
                        let why = if reviewed { review::refusal(&e) } else { e.message };
                        let said = format!("Not sent: {why}");
                        st.notes.insert(id, (hold, said.clone()));
                        failed = Some(said);
                    }
                }
                if settled {
                    s.ov.live.touch();
                }
                if settled && outcome != COMMENTED {
                    let went = going.iter().filter(|key| !closed.contains(key)).cloned().collect();
                    answers::went(s, went, if answered.is_some() { "Answered" } else { "Dismissed" });
                }
                for (chat, request) in closed.iter().filter(|hold| !retired && is_request_hold(hold)).filter_map(|hold| hold.split_once('|')) {
                    let key = answers::key(s, chat, request);
                    answers::told(s, &key, false);
                }
                if partly {
                    settle_part(s, &acted_id, &over, &done);
                }
                if outcome == COMMENTED {
                    words.iter().for_each(|w| answers::came_of(s, &sent_with, &answers::Said::comment(w.clone()), error.as_ref()));
                }
                // Words go with what was taken, or may have been. A comment that may have been stays in its box, to ask about.
                let went = |w: &&answers::Words| {
                    let of = |holds: &[String]| holds.iter().filter_map(|hold| hold.split_once('|')).any(|(chat, request)| answers::key(s, chat, request) == answers::asked_of(&w.key));
                    !of(&closed) && (settled || unsure && outcome != COMMENTED && of(&ended) || of(&done))
                };
                let went: Vec<answers::Words> = words.iter().filter(went).cloned().collect();
                answers::took(s, &went);
                if let Some(said) = failed {
                    for key in &ended {
                        match &refusal {
                            Some(why) => answers::refused(s, key, why, retired, since.filter(|_| answered.is_some())),
                            None if outcome != COMMENTED => answers::unknown(s, key, since),
                            None => {}
                        }
                    }
                    if outcome != COMMENTED {
                        answers::failed(s, &ended, &said);
                    }
                    answers::tell_of(s, Some(&acted_id), &to, &said);
                }
                if let Some(key) = back.as_ref().filter(|key| !decided.is_empty() && s.route() == Some(&agenthail_ui::nav::Route::work((*key).clone()))) {
                    let who = s.ov.d.work.get(key).and_then(|w| w.assignee.clone()).map(|a| s.ov.d.name_of(&a));
                    let said = who.map_or_else(|| outcome.clone(), |who| format!("{outcome} for {who}"));
                    crate::over::advance(s, &decided, said);
                }
                match answered {
                    Some(request) if settled || unsure => crate::ui::secret::sent(s, &answers::key(s, &to, &request)),
                    Some(request) => crate::ui::secret::refused(s, &answers::key(s, &to, &request)),
                    None => {}
                }
                if let Some(key) = back {
                    crate::over::worksearch::read_back(s, &key);
                }
                acted_on_host(s, OnNeed::Decision(acted_id), acted_host);
            }
            Done::Brief(project, result) => {
                changed = true;
                let b = st.briefs.entry(project.clone()).or_default();
                b.asking = false;
                match result {
                    Ok(brief) => {
                        let now = time::OffsetDateTime::now_utc();
                        b.notice = Some(brief.notice(now));
                        b.asked = brief.asked(b.pressed.unwrap_or(now), now).map(|a| feed::derive::brief_reply::Asked { prior: b.prior.clone(), ..a });
                        b.failed = false;
                        b.unknown = false;
                        b.key = None;
                    }
                    Err(e) => {
                        if !e.maybe_delivered {
                            b.key = None;
                        }
                        b.unknown = e.outcome_unknown();
                        b.notice = Some(if b.unknown {
                            format!("{} {BRIEF_AS_NEW} asks as a new request.", feed::catalog::unknown_outcome(&e.message))
                        } else if e.maybe_delivered {
                            format!("Asked, not confirmed: {}", e.message)
                        } else {
                            format!("{COULDNT_ASK}{}", e.message)
                        });
                        b.failed = true;
                        let (said, title) = (b.notice.clone().unwrap_or_default(), s.ov.d.project(&project).map_or_else(|| "A project".into(), |p| p.name.clone()));
                        answers::tell(s, vec![brief_line(&project)], title, &said);
                    }
                }
            }
            Done::Replied(Replied { mut id, who, said, key, host }, result) => {
                changed = true;
                // Its card can go by another id by now.
                if let Some(now) = st.replying.remove(&key) {
                    id = now;
                }
                let replied_id = id.clone();
                answers::came_of(s, &key, &said, result.as_ref().err());
                let st = &mut s.ov.inbox;
                match result {
                    Ok(outcome) => {
                        st.notes.remove(&id);
                        // Another card's words can have been the same when the two became one after this was sent. Those weren't.
                        let more = st.covers.get(&id).is_some_and(|works| works.iter().any(|work| !said.covers.contains(work)));
                        if !(st.twice.remove(&id) && more) && st.replies.get(&id).is_some_and(|t| t.text.trim() == said.words.text) {
                            st.replies.remove(&id);
                        }
                        st.replied.insert(id, outcome);
                    }
                    Err(e) => {
                        let hold = st.inbox.as_ref().and_then(|i| i.decisions.iter().find(|d| d.id() == id)).map(Decision::hold_key).unwrap_or_default();
                        let why = if e.outcome_unknown() {
                            format!("{} Send as new sends it as a new message.", feed::catalog::unknown_outcome(&e.message))
                        } else if e.maybe_delivered {
                            format!("Sent to {who}, not confirmed: {}", e.message)
                        } else {
                            format!("Couldn't send to {who}: {}. Open the chat to retry.", e.message)
                        };
                        let chat = st.inbox.as_ref().and_then(|i| i.decisions.iter().find(|d| d.id() == id)).map(|d| d.session_id.clone()).unwrap_or_default();
                        st.notes.insert(id, (hold, why.clone()));
                        answers::tell_of(s, Some(&replied_id), &chat, &why);
                    }
                }
                acted_on_host(s, OnNeed::Decision(replied_id), host);
            }
            Done::Version(shown, daemon) => {
                changed |= st.version != shown || (daemon.is_some() && daemon != st.daemon);
                st.version = shown;
                if daemon.is_some() && daemon != st.daemon {
                    if st.daemon.is_some() {
                        st.review_old.clear();
                    }
                    st.daemon = daemon;
                }
            }
        }
    }
    changed |= crate::over::decision_card::forget_gone_menu(s);
    if s.ov.inbox.note.is_none()
        && let Some((decision, title, words)) = s.ov.inbox.refused.pop_front()
    {
        s.ov.inbox.note = Some(Note { decision, title, text: TextEdit::new(words), gone: true, why: None });
        changed = true;
    }
    if changed {
        watch_briefs(s);
    }
    if decisions_moved || led_requests(s) != led {
        decided_moved(s);
        changed = true;
    }
    changed
}

/// Reads the chats that have a question whose answer isn't confirmed, as everyone's list leaves some out, such as those a lead
/// sees to. One that's still held, as when the read fails, is read again in a while.
fn recheck_chats(s: &mut crate::App) {
    let now = answers::now();
    let held: Vec<(String, Instant)> = s.ov.inbox.unconfirmed.iter().filter(|hold| is_request_hold(hold)).filter_map(|hold| Some((hold.clone(), s.ov.inbox.held_at(hold)?))).collect();
    let mut chats = HashSet::new();
    for (hold, at) in held {
        let Some((chat, request)) = hold.split_once('|') else { continue };
        if feed::composer::current(&s.rekeyed, chat) != chat || answers::closed(s, chat, request) || now.saturating_duration_since(at) > HELD_FOR {
            continue;
        }
        if now < at + crate::SETTLE_GRACE {
            s.ov.inbox.recheck_at(at + crate::SETTLE_GRACE + Duration::from_millis(100));
            continue;
        }
        chats.insert(chat.to_string());
    }
    if !chats.is_empty() {
        // Nothing is connected for a moment after changing computers.
        s.ov.inbox.recheck_at(now + if s.hosts.client().is_some() { RECHECK_AGAIN } else { Duration::from_secs(1) });
    }
    chats.iter().for_each(|chat| crate::fetch_requests(s, chat));
}

fn led_requests(s: &crate::App) -> Vec<String> {
    let mut led: Vec<String> = s.requests.keys().filter(|id| crate::over::request_led(s, id)).cloned().collect();
    led.sort_unstable();
    led
}

pub fn decided_moved(s: &mut crate::App) {
    crate::rebuild(s);
    let mut remembered: HashMap<String, Vec<String>> = HashMap::new();
    for d in s.ov.inbox.inbox.iter().flat_map(|i| &i.decisions).filter(|d| !d.is_review()) {
        remembered.entry(d.session_id.clone()).or_default().extend(d.requests.iter().filter(|r| r.kind != "ask").map(|r| r.id.clone()));
    }
    for (id, earlier) in &s.ov.inbox.permissions {
        let held = s.requests.get(id);
        let kept = earlier.iter().filter(|p| held.is_none_or(|r| r.iter().any(|r| &r.id == *p)));
        let into = remembered.entry(id.clone()).or_default();
        for p in kept {
            if !into.contains(p) {
                into.push(p.clone());
            }
        }
    }
    remembered.retain(|_, kept| !kept.is_empty());
    s.ov.inbox.permissions = remembered;
    let stale: Vec<String> = s.requests.keys().filter(|id| card_stale(s, id)).cloned().collect();
    for id in stale {
        crate::fetch_requests(s, &id);
    }
}

pub fn card_read(s: &mut crate::App, id: &str) {
    let held = s.requests.get(id);
    if let Some(remembered) = s.ov.inbox.permissions.get_mut(id) {
        let listed: Vec<String> = s.ov.inbox.inbox.iter().flat_map(|i| &i.decisions).filter(|d| d.session_id == id && !d.is_review()).flat_map(|d| d.requests.iter().map(|r| r.id.clone())).collect();
        remembered.retain(|p| listed.contains(p) || held.is_some_and(|r| r.iter().any(|r| &r.id == p)));
        if remembered.is_empty() {
            s.ov.inbox.permissions.remove(id);
        }
    }
    if card_stale(s, id) {
        crate::fetch_requests(s, id);
    }
}

fn card_stale(s: &crate::App, id: &str) -> bool {
    if crate::over::request_led(s, id) {
        return false;
    }
    if !s.requests.contains_key(id) {
        return false;
    }
    let ids = |asks: bool, of: &mut dyn Iterator<Item = &feed::catalog::OpenRequest>| -> Vec<String> {
        let mut ids: Vec<String> = of.filter(|r| (r.kind == "ask") == asks).map(|r| r.id.clone()).collect();
        ids.sort_unstable();
        ids
    };
    // As listed: this list is the newer one, so what the chat's lacks is a reason to read that again.
    let decided = || s.ov.inbox.inbox.iter().flat_map(|i| &i.decisions).filter(|d| d.session_id == id && !d.is_review()).flat_map(|d| d.requests.iter());
    let (asks, granted) = (ids(true, &mut decided()), ids(false, &mut decided()));
    let open = || answers::open_in(s, id).into_iter();
    let (held_asks, held_granted) = (ids(true, &mut open()), ids(false, &mut open()));
    let dropped = s.ov.inbox.permissions.get(id).into_iter().flatten().any(|p| !granted.contains(p) && held_granted.contains(p));
    let missing = granted.iter().any(|p| !held_granted.contains(p));
    held_asks != asks || missing || dropped
}

/// Puts back what a newer list of everyone's leaves out and isn't known to be closed, as it may only be that an agent didn't
/// answer in time. The chats to read to find out.
fn still_offered(s: &crate::App, part: &mut feed::decisions::Part, started: Instant) -> Vec<String> {
    let mut chats = Vec::new();
    let before = s.ov.inbox.inbox.iter().flat_map(|i| &i.parts).filter(|p| p.host == part.host).flat_map(|p| &p.decisions);
    for d in before.filter(|d| !d.is_review() && !part.lead_handling.iter().any(|h| h.session_id == d.session_id)) {
        let listed = |request: &str| part.decisions.iter().any(|n| n.session_id == d.session_id && n.requests.iter().any(|r| r.id == request));
        let open: Vec<_> = answers::open_of(s, d).into_iter().filter(|r| !listed(&r.id) && !answers::settled(s, &d.session_id, &r.id)).cloned().collect();
        if open.is_empty() {
            continue;
        }
        if answers::whole_read(s, &d.session_id).is_none_or(|whole| whole < started) {
            chats.push(d.session_id.clone());
        }
        match part.decisions.iter_mut().find(|n| n.id() == d.id()) {
            Some(now) => now.requests.extend(open),
            None => part.decisions.push(Decision { requests: open, ..d.clone() }),
        }
    }
    chats
}

/// Takes what's on its way, and what isn't confirmed, along to another computer: no answer to it comes there.
pub fn carry(s: &mut crate::App, next: &mut crate::App, moved: Option<&feed::moved::Move>) {
    let id = |id: &str| moved.map_or_else(|| id.to_string(), |m| m.id(id));
    let host = |host: &str| moved.map_or_else(|| host.to_string(), |m| m.host(host, ""));
    let named = |key: &str| key.split_once('|').map_or_else(|| key.to_string(), |(chat, request)| request_hold(&id(chat), request));
    let there = |d: &Decision| {
        let mut d = d.clone();
        (d.session_id, d.project_id, d.host) = (id(&d.session_id), id(&d.project_id), host(&d.host));
        for c in &mut d.covers {
            (c.session_id, c.project_id, c.host) = (id(&c.session_id), id(&c.project_id), host(&c.host));
        }
        d
    };
    let title = |d: &Decision| crate::over::decision_card::title_was(&s.ov.d, d);
    let all: Vec<Decision> = s.ov.inbox.inbox.iter().flat_map(|i| &i.decisions).cloned().collect();
    let mut tells = Vec::new();
    next.ov.inbox.telling = std::mem::take(&mut s.ov.inbox.telling);
    next.ov.inbox.telling.iter_mut().for_each(|t| t.about(&id));

    // What was already unsure stays so, with what its card says. Before the list there is read, only the holds tell.
    let there_of = |was: &str| all.iter().find(|d| d.id() == was).map_or_else(|| was.to_string(), |d| there(d).id());
    let held = |hold: &str| match hold.split('|').collect::<Vec<_>>().as_slice() {
        [kind @ ("parked" | "review"), of, rest @ ..] => [&[*kind, &host(of)], rest].concat().join("|"),
        ["state", chat, rest @ ..] => [&["state", &id(chat)], rest].concat().join("|"),
        _ => named(hold),
    };
    for hold in &s.ov.inbox.unconfirmed {
        let now = held(hold);
        if let Some(said) = s.answer_status.get(hold) {
            answers::failed(next, std::slice::from_ref(&now), said);
        }
        if is_request_hold(hold) {
            answers::unknown(next, &now, s.ov.inbox.held_at(hold));
        }
        next.ov.inbox.hold_since(now, s.ov.inbox.held_at(hold).unwrap_or_else(answers::now));
    }
    for (was, (hold, note)) in s.ov.inbox.notes.iter().filter(|(was, (hold, _))| s.ov.inbox.unconfirmed.contains(hold) || next.asks.unsettled.iter().any(|u| u.said.words.key.strip_prefix(REPLY) == Some(was.as_str()))) {
        next.ov.inbox.notes.insert(there_of(was), (held(hold), note.clone()));
    }
    for (was, (d, title, words)) in std::mem::take(&mut s.ov.inbox.words) {
        next.ov.inbox.words.insert(there_of(&was), (there(&d), title, words));
    }
    // A review being written stays open.
    let there_note = |n: Note| Note { decision: there(&n.decision), ..n };
    next.ov.inbox.note = s.ov.inbox.note.take().map(there_note);
    next.ov.inbox.refused = std::mem::take(&mut s.ov.inbox.refused).into_iter().map(|(d, title, words)| (there(&d), title, words)).collect();
    let own = s.answering.take().map(|a| (None, a));
    let going: Vec<(Option<String>, answers::Attempt)> = own.into_iter().chain(s.ov.inbox.going.drain().map(|(id, a)| (Some(id), a))).collect();
    for (of, a) in going {
        let d = all.iter().find(|d| match &of {
            Some(of) => d.id() == *of,
            None => a.keys.iter().any(|key| d.holds(key)),
        });
        let said = format!("{}: {}", if a.comment { "Comment sent, not confirmed" } else { answers::NOT_CONFIRMED }, feed::moved::NO_ANSWER_CAME);
        let keys: Vec<String> = a.keys.iter().map(|key| named(key)).collect();
        let mut holds = keys.clone();
        if let Some((d, now)) = d.map(|d| (d, there(d))) {
            if keys.is_empty() {
                holds = if d.is_review() { vec![now.hold_key()] } else { now.open_dismissals(&HashSet::new()).iter().map(|t| now.hold_of(t)).collect() };
            }
            next.ov.inbox.notes.insert(now.id(), (holds.first().cloned().unwrap_or_else(|| now.hold_key()), said.clone()));
        }
        for key in keys.iter().filter(|_| !a.comment) {
            answers::unknown(next, key, a.since);
        }
        holds.into_iter().for_each(|hold| next.ov.inbox.hold(hold));
        if !a.comment {
            answers::failed(next, &keys, &said);
        }
        let chat = a.keys.first().and_then(|key| key.split_once('|')).map(|(chat, _)| chat.to_string());
        let name = chat.as_ref().and_then(|chat| crate::session(s, chat)).map(|x| x.title()).or_else(|| d.map(title)).unwrap_or_else(|| "A chat".into());
        tells.push((d.map(|d| there(d).id()).into_iter().chain(chat.map(|chat| id(&chat))).collect(), name, said));
    }
    // Replies: the words of all, and which may have got there.
    for key in next.asks.unsettled.iter_mut().map(|u| &mut u.said.words.key) {
        *key = key.strip_prefix(REPLY).map(|was| format!("{REPLY}{}", there_of(was))).unwrap_or_else(|| key.clone());
    }
    next.ov.inbox.replies = std::mem::take(&mut s.ov.inbox.replies).into_iter().map(|(was, words)| (there_of(&was), words)).collect();
    next.ov.inbox.covers = s.ov.inbox.covers.iter().map(|(was, works)| (there_of(was), works.clone())).collect();
    for d in all.iter().filter(|d| s.ov.inbox.is_replying(&d.id())) {
        let now = there(d);
        let said = format!("Sent to {}, not confirmed: {}", title_of(s, d), feed::moved::NO_ANSWER_CAME);
        next.ov.inbox.notes.insert(now.id(), (now.hold_key(), said.clone()));
        tells.push((vec![now.id(), now.session_id.clone()], title(d), said));
    }
    for (about, title, said) in tells {
        answers::tell(next, about, title, &said);
    }
}

pub fn brief_line(project: &str) -> String {
    format!("brief:{project}")
}

fn title_of(s: &crate::App, d: &Decision) -> String {
    s.ov.d.reply_name(d)
}

/// Does it unless an answer to one of `requests` is on its way or was sent, from this card or another.
fn act(s: &mut crate::App, d: &Decision, outcome: &str, requests: &[&str], shown: Vec<(String, String, Vec<String>)>, sent: answers::Attempt, run: impl FnOnce(&Client, &Decision) -> Acted + Send + 'static) {
    act_each(s, d, outcome, requests, shown, sent, move |client, d, _| run(client, d));
}

/// As `act`, for several at once: `run` notes what came of each.
fn act_each(s: &mut crate::App, d: &Decision, outcome: &str, requests: &[&str], shown: Vec<(String, String, Vec<String>)>, sent: answers::Attempt, run: impl FnOnce(&Client, &Decision, &mut Came) -> Acted + Send + 'static) {
    let reviewed = review::target(d).is_some();
    let host = d.host.clone();
    let id = d.id();
    if s.ov.inbox.acting.contains(&id) || requests.iter().any(|r| answers::busy(s, &d.session_id, r)) {
        return;
    }
    let Some(client) = s.hosts.client().cloned() else {
        s.ov.inbox.notes.insert(id, (d.hold_key(), "Fixture mode: not sent".into()));
        return;
    };
    let keys = requests.iter().map(|r| answers::key(s, &d.session_id, r)).collect();
    s.ov.inbox.going.insert(id.clone(), answers::Attempt { keys, since: Some(answers::now()), ..sent });
    s.ov.inbox.acting.insert(id.clone());
    s.ov.inbox.notes.remove(&id);
    s.ov.inbox.moved.remove(&id);
    let (tx, d) = (s.ov.inbox.tx.clone(), d.clone());
    let sending = Box::new(Sending { id, to: d.session_id.clone(), outcome: outcome.to_string(), reviewed, host, shown });
    std::thread::spawn(move || {
        let mut came = Came::default();
        let result = run(&client, &d, &mut came);
        let _ = tx.send(Done::Acted(sending, came, result));
    });
}

/// Gives a decision its chat's id as it is now. A card can hold one from before.
fn by_now(rekeyed: &HashMap<String, String>, d: &mut Decision) {
    for d in std::iter::once(&mut d.session_id).chain(d.covers.iter_mut().map(|c| &mut c.session_id)) {
        let now = feed::composer::current(rekeyed, d);
        if now != d.as_str() {
            *d = now.to_string();
        }
    }
}

fn now_of(s: &crate::App, d: &Decision) -> Decision {
    let mut d = d.clone();
    by_now(&s.rekeyed, &mut d);
    d
}

/// Some of what was dismissed together went through before one failed.
fn settle_part(s: &mut crate::App, id: &str, over: &[String], done: &[String]) {
    let st = &mut s.ov.inbox;
    let row = st.inbox.as_ref().and_then(|i| i.decisions.iter().find(|d| d.id() == id)).cloned();
    let (questions, waits): (Vec<&String>, Vec<&String>) = over.iter().partition(|hold| is_request_hold(hold));
    if let Some(inbox) = st.inbox.as_mut() {
        for request in questions.iter().filter_map(|hold| hold.split_once('|')).map(|(_, request)| request) {
            inbox.settled(id, Some(request), &[], &[]);
        }
        if let Some(d) = row.filter(|_| !waits.is_empty()) {
            let rows = d.seen_for(&over.iter().cloned().collect());
            let went = d.seen().into_iter().filter(|row| !rows.contains(row)).collect::<Vec<_>>();
            inbox.settled(id, None, &[], &went);
        }
    }
    let keys = questions.iter().filter(|hold| done.contains(hold)).filter_map(|hold| hold.split_once('|')).map(|(chat, request)| answers::key(s, chat, request)).collect();
    answers::went(s, keys, "Dismissed");
    s.ov.live.touch();
}

pub fn held(s: &crate::App, d: &Decision, request: &str) -> bool {
    s.ov.inbox.acting.contains(&d.id()) || answers::busy(s, &d.session_id, request)
}

pub fn answer(s: &mut crate::App, d: &Decision, request: &str, response: Response) {
    let d = &now_of(s, d);
    if held(s, d, request) {
        return;
    }
    let (asked, request) = (request, request.to_string());
    let outcome = if response.choices.is_empty() { "Answered in your own words" } else { "Answered" };
    let sent = answers::Attempt { words: answers::words_in(s, &d.session_id, asked, &response), answers: Some(asked.to_string()), ..Default::default() };
    act(s, d, outcome, &[asked], d.seen(), sent, move |client, d| client.answer(&d.session_id, &request, &response).map(|_| None).map_err(|e| (e, request_hold(&d.session_id, &request))));
}

pub fn reply(s: &mut crate::App, d: &Decision) {
    if reply_may_be_there(s, d) != Some(false) {
        send_reply(s, d);
    }
}

pub fn reply_said(d: &Decision, words: &str) -> answers::Said {
    answers::Said { words: answers::Words::new(format!("{REPLY}{}", d.id()), words), covers: works(d), message: d.parked_reply(words) }
}

/// The work a card covers.
fn works(d: &Decision) -> Vec<String> {
    let all = if d.covers.is_empty() { std::slice::from_ref(d) } else { &d.covers };
    all.iter().map(|c| c.work_item.clone()).filter(|work| !work.is_empty()).collect()
}

const REPLY: &str = "reply:";

/// A list that adds work to a card or takes some away can give it another id. What's typed on it goes along, and what's said of
/// it, even if a list or two left it out.
fn follow_cards(st: &mut State) {
    let now: HashMap<String, (Vec<String>, String)> = st.inbox.iter().flat_map(|i| &i.decisions).filter(|d| d.is_parked()).map(|d| (d.id(), (works(d), d.hold_key()))).collect();
    let used = |st: &State, id: &str| st.replies.contains_key(id) || st.is_replying(id);
    for old in st.covers.keys().filter(|id| !now.contains_key(*id) && used(st, id)).cloned().collect::<Vec<_>>() {
        let Some((new, (_, hold))) = now.iter().find(|(_, (all, _))| all.iter().any(|work| st.covers[&old].contains(work))) else { continue };
        // Another reply can be written there already. Both stay.
        let there = st.replies.get(new).map(|t| t.text.trim().to_string()).unwrap_or_default();
        if let Some(moved) = st.replies.remove(&old) {
            let words = moved.text.trim().to_string();
            match (there.is_empty(), words.is_empty() || words == there) {
                (true, _) => {
                    st.replies.insert(new.clone(), moved);
                    crate::move_member(&mut st.twice, &old, new);
                }
                (false, true) => _ = (!words.is_empty()).then(|| st.twice.insert(new.clone())),
                (false, false) => _ = st.replies.insert(new.clone(), TextEdit::new(format!("{there}\n{words}"))),
            }
        }
        st.replying.values_mut().filter(|card| **card == old).for_each(|card| card.clone_from(new));
        if let Some((_, note)) = st.notes.remove(&old) {
            st.notes.entry(new.clone()).or_insert((hold.clone(), note));
        }
    }
    let gone: Vec<String> = st.covers.keys().filter(|id| !used(st, id)).cloned().collect();
    gone.iter().for_each(|id| _ = st.covers.remove(id));
    st.twice.retain(|id| st.replies.contains_key(id));
    st.covers.extend(now.into_iter().map(|(id, (all, _))| (id, all)));
}

/// Whether the reply in the decision's box may be there already: see `answers::may_be_there`.
pub fn reply_may_be_there(s: &crate::App, d: &Decision) -> Option<bool> {
    let words = s.ov.inbox.replies.get(&d.id())?.text.trim();
    answers::may_be_there(s, &reply_said(d, words), &d.session_id)
}

pub fn reply_as_new(s: &mut crate::App, d: &Decision) {
    send_reply(s, d);
}

fn send_reply(s: &mut crate::App, d: &Decision) {
    let d = &now_of(s, d);
    let id = d.id();
    let words = s.ov.inbox.replies.get(&id).map(|t| t.text.trim().to_string()).unwrap_or_default();
    if words.is_empty() || d.session_id.is_empty() || s.ov.inbox.is_replying(&id) || crate::closed(s, &d.session_id) {
        return;
    }
    let who = title_of(s, d);
    let Some(client) = s.hosts.client().cloned() else {
        s.ov.inbox.notes.insert(id, (d.hold_key(), "Fixture mode: not sent".into()));
        return;
    };
    s.ov.inbox.notes.remove(&id);
    s.ov.inbox.replied.remove(&id);
    let said = reply_said(d, &words);
    let message = said.message.clone();
    let key = answers::key_for(s, said.clone(), &d.session_id, &client);
    s.ov.inbox.replying.insert(key.clone(), id.clone());
    let (tx, session, host) = (s.ov.inbox.tx.clone(), d.session_id.clone(), d.host.clone());
    std::thread::spawn(move || {
        let result = client.send_as(&session, &message, &[], None, None, &key).and_then(|delivered| match delivered {
            Delivered::Unconfirmed => Err(RespondError { message: "the daemon took it but hasn't confirmed it ran".into(), code: "submitted".into(), maybe_delivered: true, answered: false, reply: serde_json::Value::Null, status: 0 }),
            Delivered::Queued(_) => Ok(format!("Queued for {who}")),
            Delivered::QueuedUntilAnswer(_) => Ok(format!("Queued for {who} until it answers")),
            Delivered::Sent | Delivered::Steered | Delivered::NotSteered => Ok(format!("Sent to {who}")),
        });
        let _ = tx.send(Done::Replied(Replied { id, who, said, key, host }, result));
    });
}

/// A question's comment box, which takes the reason it's dismissed too.
pub fn comment_key(asked: &str) -> String {
    format!("{asked}|decision")
}

fn dismiss_reasons(s: &mut crate::App, d: &Decision, request: Option<&str>) -> Option<HashMap<String, String>> {
    let mut reasons = HashMap::new();
    // One that may have been answered isn't dismissed, so its words stay.
    let held = |request: &str| answers::unsure(s, &d.session_id, request);
    let asked: Vec<_> = answers::open_of(s, d).into_iter().filter(|r| request.is_none_or(|id| r.id == id) && r.basis().is_some() && !held(&r.id)).collect();
    for r in asked {
        let reason = answers::comment_box(s, &answers::key(s, &d.session_id, &r.id)).text;
        if reason.is_empty() {
            s.ov.inbox.notes.insert(d.id(), (d.hold_key(), "Say why you dismiss it: write the reason in the comment box under Answer…; the asker is told.".into()));
            return None;
        }
        reasons.insert(r.id.clone(), reason);
    }
    Some(reasons)
}

fn reason_for<'a>(reasons: &'a HashMap<String, String>, target: &feed::action::Dismiss) -> &'a str {
    match target {
        feed::action::Dismiss::Request { request, .. } => reasons.get(*request).map(String::as_str).unwrap_or(""),
        _ => "",
    }
}

/// Sends what's in the question's comment box, unless it may be there already and could be posted twice.
pub fn comment(s: &mut crate::App, session: &str, request: &str) {
    if answers::unsettled(s, session, request) != Some(false) {
        comment_again(s, session, request);
    }
}

/// As `comment`, for a person who was told so.
pub fn comment_again(s: &mut crate::App, session: &str, request: &str) {
    let Some(d) = dismissed(s, session, Some(request)).cloned() else { return };
    let words = answers::comment_box(s, &answers::key(s, &d.session_id, request));
    let text = words.text.clone();
    if text.is_empty() {
        s.ov.inbox.notes.insert(d.id(), (d.hold_key(), "Write the comment first.".into()));
        return;
    }
    let (quote, view) = (words.quote.clone().unwrap_or_default(), words.view.clone());
    let (asked, request) = (request, request.to_string());
    let free = !s.ov.inbox.acting.contains(&d.id()) && !answers::busy(s, &d.session_id, asked);
    let key = s.hosts.client().cloned().filter(|_| free).map(|client| answers::key_for(s, answers::Said::comment(words.clone()), &d.session_id, &client)).unwrap_or_default();
    let sent = answers::Attempt { comment: true, key: key.clone(), words: vec![words], ..Default::default() };
    act(s, &d, COMMENTED, &[asked], Vec::new(), sent, move |client, d| {
        client.comment_decision(&d.session_id, &request, &text, &quote, view.as_ref(), &key).map_err(|e| (e, request_hold(&d.session_id, &request)))?;
        Ok(None)
    });
}

const COMMENTED: &str = "Commented";

fn asked_in<'a>(targets: &[feed::action::Dismiss<'a>]) -> Vec<&'a str> {
    targets.iter().filter_map(|t| if let feed::action::Dismiss::Request { request, .. } = t { Some(*request) } else { None }).collect()
}

/// Whether nothing it would dismiss is being answered.
pub fn dismissable(s: &crate::App, d: &Decision, request: Option<&str>) -> bool {
    let held = answers::undismissable(s, d);
    let targets = d.dismissals_of(&held, request);
    !s.ov.inbox.acting.contains(&d.id()) && !targets.is_empty() && !asked_in(&targets).iter().any(|r| answers::busy(s, &d.session_id, r))
}

/// The reasons go out as they are in their boxes.
fn reasoned(s: &crate::App, d: &Decision, reasons: &HashMap<String, String>) -> answers::Attempt {
    answers::Attempt { words: reasons.keys().map(|request| answers::comment_box(s, &answers::key(s, &d.session_id, request))).collect(), ..Default::default() }
}

fn dismiss_each(client: &Client, d: &Decision, targets: Vec<feed::action::Dismiss>, reasons: &HashMap<String, String>, came: &mut Came) -> Acted {
    for target in targets {
        let hold = d.hold_of(&target);
        let reason = reason_for(reasons, &target).to_string();
        match client.dismiss_decision_because(target, &reason) {
            Ok(()) => came.done.push(hold),
            Err(e) if gone(&e) => came.gone.push(hold),
            Err(e) => return Err((e, hold)),
        }
    }
    Ok(None)
}

pub fn not_now(s: &mut crate::App, d: &Decision) {
    let d = &now_of(s, d);
    let held = answers::undismissable(s, d);
    if d.open_dismissals(&held).is_empty() {
        return;
    }
    let Some(reasons) = dismiss_reasons(s, d, None) else { return };
    act_each(s, d, "Not now", &asked_in(&d.open_dismissals(&held)), d.seen_for(&held), reasoned(s, d, &reasons), move |client, d, came| dismiss_each(client, d, d.open_dismissals(&held), &reasons, came));
}

fn dismissed<'a>(s: &'a crate::App, session: &str, request: Option<&str>) -> Option<&'a Decision> {
    let session = feed::composer::current(&s.rekeyed, session);
    s.ov.inbox.inbox.as_ref()?.decisions.iter().find(|d| {
        d.session_id == session
            && !d.is_review()
            && match request {
                Some(id) => d.requests.iter().any(|r| r.id == id),
                None => d.is_session_wait(),
            }
    })
}

pub fn can_dismiss(s: &crate::App, session: &str, request: Option<&str>) -> bool {
    dismissed(s, session, request).is_some_and(|d| dismissable(s, d, request))
}

pub fn dismiss_in_session(s: &mut crate::App, session: &str, request: Option<&str>) {
    let Some(d) = dismissed(s, session, request).cloned() else { return };
    let held = answers::undismissable(s, &d);
    if d.dismissals_of(&held, request).is_empty() {
        return;
    }
    let Some(reasons) = dismiss_reasons(s, &d, request) else { return };
    let request = request.map(String::from);
    act_each(s, &d, "Dismissed", &asked_in(&d.dismissals_of(&held, request.as_deref())), d.seen_of(&held, request.as_deref()), reasoned(s, &d, &reasons), move |client, d, came| {
        dismiss_each(client, d, d.dismissals_of(&held, request.as_deref()), &reasons, came)
    });
}

pub fn too_old(st: &State, d: &Decision) -> bool {
    st.review_old.get(&d.host).is_some_and(|at| at.elapsed() < OLD_RECHECK)
}

pub fn outdated(st: &State, d: &Decision) -> bool {
    too_old(st, d) || d.submit.is_none()
}

pub fn note_outdated(st: &State, n: &Note) -> bool {
    listed(st, &n.decision).is_some_and(|c| outdated(st, &c))
}

pub fn reviewable(st: &State, d: &Decision) -> bool {
    review::target(d).is_some() && !outdated(st, d) && !st.acting.contains(&d.id()) && !st.unconfirmed.contains(&d.hold_key())
}

pub fn review(s: &mut crate::App, d: &Decision, verdict: Verdict, note: &str) {
    if !reviewable(&s.ov.inbox, d) || verdict == Verdict::Reject && review::note_problem(note).is_some() {
        return;
    }
    let note = note.to_string();
    let t = review::target(d).expect("checked above");
    let key = WorkKey::new(&t.ledger_key, &t.work_item);
    if !loaded_current(s, d) || s.ov.inbox.inbox.is_some() && listed(&s.ov.inbox, d).is_none_or(|c| outdated(&s.ov.inbox, &c)) {
        return;
    }
    let covered = match verdict {
        Verdict::Approve => s.ov.inbox.inbox.as_ref().map(|i| i.covered(&d.id())).unwrap_or_default(),
        Verdict::Reject => Vec::new(),
    };
    let covered = if covered.is_empty() { vec![(d.id(), d.since.clone())] } else { covered };
    let (submitted, project) = s.ov.d.work.get(&key).map(|w| (w.submitted_at(), w.project.clone())).unwrap_or_default();
    let submits = review::submits(d, verdict);
    act(s, d, verdict.outcome(), &[], d.seen(), answers::Attempt { covers: covered, ..Default::default() }, move |client, d| {
        client.work_review(&t, verdict, &note, &submits).map(|_| Some((key, submitted, project))).map_err(|e| (e, d.hold_key()))
    });
}

pub fn loaded_current(s: &crate::App, d: &Decision) -> bool {
    review::target(d).is_none_or(|t| s.ov.d.work.get(&WorkKey::new(&t.ledger_key, &t.work_item)).is_none_or(|w| review::current(d, w)))
}

pub fn ask_changes(s: &mut crate::App, d: &Decision) {
    if !reviewable(&s.ov.inbox, d) || !loaded_current(s, d) || listed(&s.ov.inbox, d).is_some_and(|c| outdated(&s.ov.inbox, &c)) {
        return;
    }
    let title = if d.work_title.is_empty() { title_of(s, d) } else { d.work_title.clone() };
    let mut text = TextEdit::new(s.ov.inbox.words.get(&d.id()).map_or("", |(.., words)| words.as_str())).with_return_inserts_newline(agenthail_ui::form::touch());
    text.focused = true;
    s.chat_mut().composer.focused = false;
    s.ov.inbox.note = Some(Note { decision: d.clone(), title, text, gone: false, why: None });
}

fn listed(st: &State, d: &Decision) -> Option<Decision> {
    st.inbox.as_ref()?.decisions.iter().find(|x| x.host == d.host && x.hold_key() == d.hold_key()).cloned()
}

pub fn send_changes(s: &mut crate::App) {
    let st = &s.ov.inbox;
    let Some(n) = st.note.as_ref() else { return };
    if n.gone || review::note_problem(&n.text.text).is_some() {
        return;
    }
    let current = listed(st, &n.decision).filter(|c| loaded_current(s, c));
    let read = st.inbox.as_ref().is_some_and(|i| i.read.contains(&n.decision.host));
    let why = match &current {
        None => (!read).then(|| "The reviews there aren't read yet. Try again in a moment.".into()),
        Some(c) if !reviewable(st, c) => Some(if outdated(st, c) { review::needs_newer_note() } else { "A verdict on this review is still on its way.".into() }),
        Some(_) => None,
    };
    let note = n.text.text.clone();
    let n = s.ov.inbox.note.as_mut().expect("checked above");
    match (current, why) {
        (None, None) => n.gone = true,
        (_, Some(why)) => n.why = Some(why),
        (Some(current), None) => {
            let title = std::mem::take(&mut n.title);
            s.ov.inbox.note = None;
            s.ov.inbox.words.insert(current.id(), (current.clone(), title, note.clone()));
            review(s, &current, Verdict::Reject, &note);
        }
    }
}

pub const BRIEF_AS_NEW: &str = "Ask again as new";

fn watch_briefs(s: &mut crate::App) {
    let leads = s.ov.inbox.briefs.values().filter(|b| b.replied.is_none()).filter_map(|b| b.asked.as_ref().map(|a| a.session.clone())).collect();
    if s.ov.live.watch_tails(leads) {
        crate::fetch_tails(s);
    }
}

pub fn settle_briefs(s: &mut crate::App) {
    let mut settled = false;
    for b in s.ov.inbox.briefs.values_mut().filter(|b| b.replied.is_none()) {
        let Some(asked) = &mut b.asked else { continue };
        if asked.found.is_none() {
            asked.found = s.ov.d.find_ask(asked);
        }
        if let Some(reply) = s.ov.d.brief_final(asked) {
            b.replied = Some(reply);
            settled = true;
        }
    }
    if settled {
        watch_briefs(s);
    }
}

pub fn ask_brief(s: &mut crate::App, project: &str) {
    let Some(client) = s.hosts.client().cloned() else {
        s.ov.inbox.briefs.insert(project.into(), BriefState { notice: Some("Fixture mode: not sent".into()), failed: true, ..Default::default() });
        return;
    };
    let b = s.ov.inbox.briefs.entry(project.into()).or_default();
    if b.asking {
        return;
    }
    b.asking = true;
    if let Some(at) = b.asked.as_ref().and_then(|a| a.found.as_ref()).map(|f| f.at.clone()) {
        b.prior = Some(at);
    }
    b.asked = None;
    b.replied = None;
    b.pressed = Some(time::OffsetDateTime::now_utc());
    if std::mem::take(&mut b.unknown) {
        b.key = None;
    }
    let key = b.key.get_or_insert_with(request_key).clone();
    let (tx, project) = (s.ov.inbox.tx.clone(), project.to_string());
    std::thread::spawn(move || {
        let result = client.project_brief(&project, &key);
        let _ = tx.send(Done::Brief(project, result));
    });
}

fn shown_review(s: &crate::App) -> Option<WorkKey> {
    let Some(key) = &s.route().and_then(|at| at.work_key()) else { return None };
    crate::over::listed_review(s, key).map(|_| key.clone())
}
