use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use feed::brief::Brief;
use feed::catalog::{Client, RespondError, request_key};
use feed::composer::Delivered;
use feed::decisions::{Decision, Fresh, Inbox, Own, Read, Reading, gone, hold_host, request_hold, rev_moved};
use feed::derive::WorkKey;
use feed::request::Response;
use feed::review::{self, Verdict};
use feed::version::{Build, notice};
use feed::wake::Sender;
use feed::watch::{Ask, Hurried, OnNeed};
use rune::TextEdit;

use agenthail_ui::wake::{channel, to_thread};

pub const COULDNT_ASK: &str = "Couldn't ask: ";

const OLD_RECHECK: Duration = Duration::from_secs(300);

type Acted = Result<Option<(WorkKey, String, String)>, (RespondError, String)>;

enum Done {
    Inbox(Instant, Read),
    Acted(String, String, bool, String, Vec<(String, String, Vec<String>)>, Acted),
    Brief(String, Result<Brief, RespondError>),
    Replied(String, String, String, String, Result<String, RespondError>),
    Version(Option<String>, Option<String>),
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
    pub unconfirmed: HashSet<String>,
    unconfirmed_at: HashMap<String, Instant>,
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
    commenting: HashMap<String, Comment>,
    /// Each question's comments whose outcome isn't known, what they sent and their keys, the latest last.
    comment_keys: Vec<(String, SentComment, String)>,
    pub replies: HashMap<String, TextEdit>,
    pub replying: HashSet<String>,
    pub replied: HashMap<String, String>,
    reply_keys: HashMap<String, (String, String)>,
    pub reply_unknown: HashSet<String>,
    /// The chat and the request of an answer on its way, by its decision.
    answered: HashMap<String, (String, String)>,
    pub drawn: std::cell::RefCell<agenthail_ui::revisions::Revisions<Decision>>,
    pub reviewed: HashMap<WorkKey, Sent>,
    covers: HashMap<String, Vec<(String, String)>>,
    moved: HashMap<String, (time::OffsetDateTime, String)>,
    words: HashMap<String, (Decision, String, String)>,
    refused: std::collections::VecDeque<(Decision, String, String)>,
    hurried: Hurried,
    pub menu: Option<String>,
    /// The decisions whose cards each window last drew.
    pub cards: std::cell::RefCell<HashMap<crate::ui::window::Id, HashSet<String>>>,
    pub shown: crate::over::decisions_page::Shown,
    pub settled_log: crate::over::decisions_page::Answered,
}

impl Default for State {
    fn default() -> Self {
        let (tx, rx) = channel();
        State { tx, rx, inbox: None, commenting: HashMap::new(), comment_keys: Vec::new(), acting: HashSet::new(), unconfirmed: HashSet::new(), unconfirmed_at: HashMap::new(), notes: HashMap::new(), briefs: HashMap::new(), version: None, read_here: None, decided: HashMap::new(), permissions: HashMap::new(), review_old: HashMap::new(), note: None, daemon: None, fresh: Fresh::default(), reading: Reading::default(), rev: None, ask: None, unreached: false, open: None, replies: HashMap::new(), replying: HashSet::new(), replied: HashMap::new(), reply_keys: HashMap::new(), reply_unknown: HashSet::new(), answered: HashMap::new(), drawn: Default::default(), reviewed: HashMap::new(), covers: HashMap::new(), moved: HashMap::new(), words: HashMap::new(), refused: Default::default(), hurried: Hurried::default(), menu: None, cards: Default::default(), shown: Default::default(), settled_log: Default::default() }
    }
}

impl State {
    pub fn reading(&self) -> bool {
        self.ask.is_some()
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
    s.ov.inbox.answered.insert(d.id(), (d.session_id.clone(), request.to_string()));
    let error = RespondError { message: "the daemon restarted".into(), code: "submitted".into(), maybe_delivered: true, answered: false, reply: serde_json::Value::Null, status: 0 };
    let _ = s.ov.inbox.tx.send(Done::Acted(d.id(), "Answered".into(), false, d.host.clone(), d.seen(), Err((error, request_hold(&d.session_id, request)))));
}

#[cfg(test)]
pub fn read_for_test(s: &mut crate::App, started: Instant, decisions: Vec<Decision>) {
    let page = feed::decisions::Page { decisions, ..Default::default() };
    let _ = s.ov.inbox.tx.send(Done::Inbox(started, feed::decisions::Read::Part(feed::decisions::Part::of("", "", "", Ok(page)))));
}

pub fn rev_seen(s: &mut crate::App, rev: &str) {
    if rev_moved(&mut s.ov.inbox.rev, rev) {
        changed(s);
    }
}

pub fn drain(s: &mut crate::App) -> bool {
    let changed = drain_done(s);
    if changed {
        forget_drafts(s);
    }
    changed
}

fn drain_done(s: &mut crate::App) -> bool {
    let led = led_requests(s);
    let mut decisions_moved = false;
    let mut changed = false;
    let held = s.ov.inbox.review_old.len();
    s.ov.inbox.review_old.retain(|_, at| !agenthail_ui::wake::due_after(*at, OLD_RECHECK));
    changed |= s.ov.inbox.review_old.len() != held;
    let mut reopened: Vec<String> = Vec::new();
    while let Ok(done) = s.ov.inbox.rx.try_recv() {
        for hold in reopened.drain(..) {
            open_again(s, &hold);
        }
        let st = &mut s.ov.inbox;
        match done {
            Done::Inbox(started, read) => {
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
                    let at = &st.unconfirmed_at;
                    let back = |d: &Decision, hold: &str| d.asks(hold) && at.get(hold).is_some_and(|set| started >= *set + crate::SETTLE_GRACE);
                    st.unconfirmed.retain(|hold| hold_host(hold) != from || at.get(hold).is_some_and(|set| started < *set) || said.decisions.iter().any(|d| d.holds(hold) && !back(d, hold)));
                    let undelivered: Vec<String> = at.keys().filter(|hold| !st.unconfirmed.contains(*hold) && said.decisions.iter().any(|d| back(d, hold))).cloned().collect();
                    let kept = &st.unconfirmed;
                    st.unconfirmed_at.retain(|hold, _| kept.contains(hold));
                    reopened.extend(undelivered);
                }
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
                if let Some(key) = was.filter(|_| shown_review(s).is_none()) {
                    crate::over::worksearch::read_back(s, &key);
                }
            }
            Done::Acted(id, outcome, reviewed, host, shown, result) => {
                changed = true;
                let acted_id = id.clone();
                let acted_host = host.clone();
                let mut back = None;
                let mut settled = false;
                let same_key = result.as_ref().is_err_and(|(e, _)| !e.settles_key());
                let unsure = result.as_ref().is_err_and(|(e, _)| e.maybe_delivered);
                let mut decided: Vec<crate::over::Target> = Vec::new();
                st.acting.remove(&id);
                let answered = st.answered.remove(&id);
                let said = match &result {
                    Ok(_) => ANSWERED.to_string(),
                    Err((e, _)) if e.maybe_delivered => format!("Sent, not confirmed: {}", e.message),
                    Err((e, _)) => format!("Not answered: {}", e.message),
                };
                st.fresh.mark(&host, Instant::now());
                match result {
                    Err((e, _)) if reviewed && review::needs_newer(&e) => {
                        st.review_old.insert(host, Instant::now());
                        st.notes.remove(&id);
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
                        let covered = st.covers.remove(&id).unwrap_or_default();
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
                            inbox.settled(&id, answered.as_ref().map(|(_, request)| request.as_str()), &covered, &shown);
                        }
                    }
                    Err((e, _)) if reviewed && review::moved_on(&e) => {
                        st.covers.remove(&id);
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
                        st.moved.insert(id, (time::OffsetDateTime::now_utc(), said));
                    }
                    Err((e, hold)) if e.maybe_delivered => {
                        st.notes.insert(id, (hold.clone(), format!("Sent, not confirmed: {}", e.message)));
                        st.unconfirmed_at.insert(hold.clone(), Instant::now());
                        st.unconfirmed.insert(hold);
                    }
                    Err((e, hold)) => {
                        st.covers.remove(&id);
                        let why = if reviewed { review::refusal(&e) } else { e.message };
                        st.notes.insert(id, (hold, format!("Not sent: {why}")));
                    }
                }
                if settled {
                    s.ov.live.touch();
                }
                if let Some(key) = back.as_ref().filter(|key| !decided.is_empty() && s.route() == Some(&agenthail_ui::nav::Route::Work { key: (*key).clone() })) {
                    let who = s.ov.d.work.get(key).and_then(|w| w.assignee.clone()).map(|a| s.ov.d.name_of(&a));
                    let said = who.map_or_else(|| outcome.clone(), |who| format!("{outcome} for {who}"));
                    crate::over::advance(s, &decided, said);
                }
                if let Some((session, request)) = answered {
                    if settled || unsure {
                        crate::ui::secret::forget_sent(s, &request);
                    } else {
                        crate::ui::secret::refused(s, &request);
                    }
                    if !on_screen(s, &acted_id) {
                        tell_elsewhere(s, &session, &said);
                    }
                    tell_chat(s, &session, request, said);
                }
                if let Some(key) = back {
                    crate::over::worksearch::read_back(s, &key);
                }
                if outcome == COMMENTED {
                    settle_comment(s, &acted_id, settled, same_key);
                }
                acted_on_host(s, OnNeed::Decision(acted_id), acted_host);
            }
            Done::Brief(project, result) => {
                changed = true;
                let b = st.briefs.entry(project).or_default();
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
                    }
                }
            }
            Done::Replied(id, who, words, host, result) => {
                changed = true;
                let replied_id = id.clone();
                st.replying.remove(&id);
                match result {
                    Ok(outcome) => {
                        st.notes.remove(&id);
                        if st.replies.get(&id).is_some_and(|t| t.text.trim() == words) {
                            st.replies.remove(&id);
                        }
                        st.reply_keys.remove(&id);
                        st.reply_unknown.remove(&id);
                        st.replied.insert(id, outcome);
                    }
                    Err(e) => {
                        let hold = st.inbox.as_ref().and_then(|i| i.decisions.iter().find(|d| d.id() == id)).map(Decision::hold_key).unwrap_or_default();
                        let why = if e.outcome_unknown() {
                            st.reply_unknown.insert(id.clone());
                            format!("{} Send as new sends it as a new message.", feed::catalog::unknown_outcome(&e.message))
                        } else if e.maybe_delivered {
                            format!("Sent to {who}, not confirmed: {}", e.message)
                        } else {
                            format!("Couldn't send to {who}: {}. Open the chat to retry.", e.message)
                        };
                        st.notes.insert(id, (hold, why));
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
    for hold in reopened {
        open_again(s, &hold);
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
    let Some(requests) = s.requests.get(id) else { return false };
    let ids = |asks: bool, of: &mut dyn Iterator<Item = &feed::catalog::OpenRequest>| -> Vec<String> {
        let mut ids: Vec<String> = of.filter(|r| (r.kind == "ask") == asks).map(|r| r.id.clone()).collect();
        ids.sort_unstable();
        ids
    };
    let decided = || s.ov.inbox.inbox.iter().flat_map(|i| &i.decisions).filter(|d| d.session_id == id && !d.is_review()).flat_map(|d| d.requests.iter());
    let (asks, granted) = (ids(true, &mut decided()), ids(false, &mut decided()));
    let open = || requests.iter().filter(|r| !s.is_settled(&r.id));
    let (held_asks, held_granted) = (ids(true, &mut open()), ids(false, &mut open()));
    let dropped = s.ov.inbox.permissions.get(id).into_iter().flatten().any(|p| !granted.contains(p) && held_granted.contains(p));
    let missing = granted.iter().any(|p| !held_granted.contains(p));
    held_asks != asks || missing || dropped
}

fn title_of(s: &crate::App, d: &Decision) -> String {
    s.ov.d.reply_name(d)
}

fn act(s: &mut crate::App, d: &Decision, outcome: &str, shown: Vec<(String, String, Vec<String>)>, run: impl FnOnce(&Client, &Decision) -> Acted + Send + 'static) {
    let reviewed = review::target(d).is_some();
    let host = d.host.clone();
    let id = d.id();
    if s.ov.inbox.acting.contains(&id) {
        return;
    }
    let Some(client) = s.hosts.client().cloned() else {
        s.ov.inbox.notes.insert(id, (d.hold_key(), "Fixture mode: not sent".into()));
        return;
    };
    let outcome = outcome.to_string();
    s.ov.inbox.acting.insert(id.clone());
    s.ov.inbox.notes.remove(&id);
    s.ov.inbox.moved.remove(&id);
    let (tx, d) = (s.ov.inbox.tx.clone(), d.clone());
    std::thread::spawn(move || {
        let result = run(&client, &d);
        let _ = tx.send(Done::Acted(id, outcome, reviewed, host, shown, result));
    });
}

/// Whether it can't be answered on its decision's card: something is on its way or not confirmed, or its chat's own card
/// has answered it.
pub fn held(s: &crate::App, d: &Decision, request: &str) -> bool {
    s.ov.inbox.acting.contains(&d.id()) || s.is_settled(request) || unsure(s, &d.session_id, request)
}

/// Whether an answer from a decision's card is on its way.
pub fn sending(s: &crate::App, session: &str, request: &str) -> bool {
    s.ov.inbox.answered.values().any(|(chat, asked)| chat == session && asked == request)
}

/// Whether what a decision's card sent isn't confirmed.
pub fn unsure(s: &crate::App, session: &str, request: &str) -> bool {
    s.ov.inbox.unconfirmed.contains(&request_hold(session, request))
}

/// A chat's own later read still lists what a decision's card may have answered, so it never got there.
pub fn still_asked(s: &mut crate::App, session: &str, requests: &[feed::catalog::OpenRequest], fetched_at: Instant) -> bool {
    let st = &s.ov.inbox;
    let open: Vec<String> = requests.iter().map(|r| request_hold(session, &r.id)).filter(|hold| st.unconfirmed.contains(hold) && st.unconfirmed_at.get(hold).is_some_and(|set| fetched_at >= *set + crate::SETTLE_GRACE)).collect();
    open.iter().for_each(|hold| open_again(s, hold));
    !open.is_empty()
}

/// Either card can answer it again, and nothing says it was sent.
fn open_again(s: &mut crate::App, hold: &str) {
    let st = &mut s.ov.inbox;
    st.unconfirmed.remove(hold);
    st.unconfirmed_at.remove(hold);
    st.notes.retain(|_, (noted, _)| noted != hold);
    if let Some((session, request)) = hold.split_once('|') {
        crate::arrivals::unsay(s, session, request);
    }
}

/// The chat's own card goes by what came of an answer from its decision's.
fn tell_chat(s: &mut crate::App, session: &str, request: String, said: String) {
    if said == ANSWERED {
        s.settled.insert(request.clone(), Some(Instant::now()));
    }
    crate::note(s, session, said.clone());
    s.answer_status.insert(request, said);
    crate::fetch_requests_at(s, session, &[0, 2000, 6000, 9000]);
}

/// Whether a window shows this decision's card.
fn on_screen(s: &crate::App, id: &str) -> bool {
    s.ov.inbox.cards.borrow().iter().any(|(w, ids)| crate::ui::window::alive(s, *w) && ids.contains(id))
}

/// Says what came of an answer that failed or isn't confirmed, unless its chat is on screen to say it.
pub fn tell_elsewhere(s: &mut crate::App, session: &str, said: &str) {
    let id = feed::composer::current(&s.rekeyed, session).to_string();
    if said == ANSWERED || crate::ui::window::showing(s, &id).is_some() {
        return;
    }
    let title = crate::session(s, &id).map_or_else(|| "A chat".into(), |x| x.title());
    s.ov.notice = Some(format!("{title}: {said}"));
}

const ANSWERED: &str = "Answered";

pub fn answer(s: &mut crate::App, d: &Decision, request: &str, response: Response) {
    if held(s, d, request) {
        return;
    }
    let request = request.to_string();
    if !s.ov.inbox.acting.contains(&d.id()) && s.hosts.client().is_some() {
        s.ov.inbox.answered.insert(d.id(), (d.session_id.clone(), request.clone()));
    }
    let outcome = if response.choices.is_empty() { "Answered in your own words" } else { "Answered" };
    act(s, d, outcome, d.seen(), move |client, d| client.answer(&d.session_id, &request, &response).map(|_| None).map_err(|e| (e, request_hold(&d.session_id, &request))));
}

pub fn reply(s: &mut crate::App, d: &Decision) {
    if !s.ov.inbox.reply_unknown.contains(&d.id()) {
        send_reply(s, d);
    }
}

pub fn reply_as_new(s: &mut crate::App, d: &Decision) {
    send_reply(s, d);
}

fn send_reply(s: &mut crate::App, d: &Decision) {
    let id = d.id();
    let words = s.ov.inbox.replies.get(&id).map(|t| t.text.trim().to_string()).unwrap_or_default();
    if words.is_empty() || d.session_id.is_empty() || s.ov.inbox.replying.contains(&id) || crate::closed(s, &d.session_id) {
        return;
    }
    let who = title_of(s, d);
    let Some(client) = s.hosts.client().cloned() else {
        s.ov.inbox.notes.insert(id, (d.hold_key(), "Fixture mode: not sent".into()));
        return;
    };
    s.ov.inbox.replying.insert(id.clone());
    s.ov.inbox.notes.remove(&id);
    s.ov.inbox.replied.remove(&id);
    let message = d.parked_reply(&words);
    let as_new = s.ov.inbox.reply_unknown.remove(&id);
    let key = match s.ov.inbox.reply_keys.get(&id) {
        Some((sent, key)) if *sent == message && !as_new => key.clone(),
        _ => request_key(),
    };
    s.ov.inbox.reply_keys.insert(id.clone(), (message.clone(), key.clone()));
    let (tx, session, host) = (s.ov.inbox.tx.clone(), d.session_id.clone(), d.host.clone());
    std::thread::spawn(move || {
        let result = client.send_as(&session, &message, &[], None, None, &key).and_then(|delivered| match delivered {
            Delivered::Unconfirmed => Err(RespondError { message: "the daemon took it but hasn't confirmed it ran".into(), code: "submitted".into(), maybe_delivered: true, answered: false, reply: serde_json::Value::Null, status: 0 }),
            Delivered::Queued(_) => Ok(format!("Queued for {who}")),
            Delivered::QueuedUntilAnswer(_) => Ok(format!("Queued for {who} until it answers")),
            Delivered::Sent | Delivered::Steered | Delivered::NotSteered => Ok(format!("Sent to {who}")),
        });
        let _ = tx.send(Done::Replied(id, who, words, host, result));
    });
}

pub fn comment_key(request: &str) -> String {
    format!("{request}|decision")
}

fn dismiss_reasons(s: &mut crate::App, d: &Decision, request: Option<&str>) -> Option<HashMap<String, String>> {
    let mut reasons = HashMap::new();
    for r in d.requests.iter().filter(|r| request.is_none_or(|id| r.id == id) && r.basis().is_some()) {
        let reason = s.typed.get(&comment_key(&r.id)).map(|t| t.text.trim().to_string()).unwrap_or_default();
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

pub fn forget_drafts(s: &mut crate::App) {
    let Some(inbox) = s.ov.inbox.inbox.as_ref().filter(|i| !i.failed && !i.pending && i.parts.iter().all(|p| !p.failed)) else { return };
    let open: HashSet<String> = inbox.decisions.iter().flat_map(|d| d.requests.iter().map(|r| r.id.clone())).collect();
    s.asks.quotes.retain(|id, _| open.contains(id));
    s.asks.comment_views.retain(|id, _| open.contains(id));
}

pub fn comment(s: &mut crate::App, session: &str, request: &str) {
    let Some(d) = dismissed(s, session, Some(request)).cloned() else { return };
    if s.ov.inbox.acting.contains(&d.id()) {
        return;
    }
    let key = comment_key(request);
    let text = s.typed.get(&key).map(|t| t.text.trim().to_string()).unwrap_or_default();
    if text.is_empty() {
        s.ov.inbox.notes.insert(d.id(), (d.hold_key(), "Write the comment first.".into()));
        return;
    }
    let quote = s.asks.quotes.get(request).cloned().unwrap_or_default();
    let view = s.asks.comment_views.get(request).cloned();
    let typed = s.typed.get(&key).map(|t| t.text.clone()).unwrap_or_default();
    let sends = (text.clone(), quote.trim().to_string(), view.clone());
    let kept = &mut s.ov.inbox.comment_keys;
    let key = match kept.iter().position(|(asked, sent, _)| asked == request && *sent == sends) {
        Some(at) => kept.remove(at).2,
        None => request_key(),
    };
    kept.push((request.to_string(), sends, key.clone()));
    kept.drain(..kept.len().saturating_sub(COMMENT_KEYS));
    let comment = Comment { request: request.to_string(), typed, quote: quote.clone(), view: view.clone(), key: key.clone() };
    s.ov.inbox.commenting.insert(d.id(), comment);
    let (session, request) = (session.to_string(), request.to_string());
    act(s, &d, COMMENTED, Vec::new(), move |client, d| {
        client.comment_decision(&session, &request, &text, &quote, view.as_ref(), &key).map_err(|e| (e, d.hold_key()))?;
        Ok(None)
    });
}

const COMMENTED: &str = "Commented";

/// The most comments kept for a try under the same key. The oldest goes first.
const COMMENT_KEYS: usize = 32;

/// The words and the quote, trimmed as they're sent, and the view.
type SentComment = (String, String, Option<feed::basis::ViewPin>);

struct Comment {
    request: String,
    typed: String,
    quote: String,
    view: Option<feed::basis::ViewPin>,
    key: String,
}

/// The same comment goes by the same key again until it's known what became of that key.
fn settle_comment(s: &mut crate::App, id: &str, sent: bool, same_key: bool) {
    let Some(c) = s.ov.inbox.commenting.remove(id) else { return };
    if !same_key {
        s.ov.inbox.comment_keys.retain(|(.., key)| *key != c.key);
    }
    if !sent {
        return;
    }
    let key = comment_key(&c.request);
    if s.typed.get(&key).is_some_and(|t| t.text == c.typed) {
        s.typed.remove(&key);
    }
    if s.asks.quotes.get(&c.request).cloned().unwrap_or_default() == c.quote {
        s.asks.quotes.remove(&c.request);
    }
    if s.asks.comment_views.get(&c.request) == c.view.as_ref() {
        s.asks.comment_views.remove(&c.request);
    }
}

pub fn not_now(s: &mut crate::App, d: &Decision) {
    let held = s.ov.inbox.unconfirmed.clone();
    if d.open_dismissals(&held).is_empty() {
        return;
    }
    let Some(reasons) = dismiss_reasons(s, d, None) else { return };
    act(s, d, "Not now", d.seen_for(&held), move |client, d| {
        for target in d.open_dismissals(&held) {
            let hold = d.hold_of(&target);
            let reason = reason_for(&reasons, &target).to_string();
            match client.dismiss_decision_because(target, &reason) {
                Ok(()) => {}
                Err(e) if gone(&e) => {}
                Err(e) => return Err((e, hold)),
            }
        }
        Ok(None)
    });
}

fn dismissed<'a>(s: &'a crate::App, session: &str, request: Option<&str>) -> Option<&'a Decision> {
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
    dismissed(s, session, request).is_some_and(|d| !s.ov.inbox.acting.contains(&d.id()) && !d.dismissals_of(&s.ov.inbox.unconfirmed, request).is_empty())
}

pub fn dismiss_in_session(s: &mut crate::App, session: &str, request: Option<&str>) {
    let Some(d) = dismissed(s, session, request).cloned() else { return };
    let held = s.ov.inbox.unconfirmed.clone();
    if d.dismissals_of(&held, request).is_empty() {
        return;
    }
    let Some(reasons) = dismiss_reasons(s, &d, request) else { return };
    let request = request.map(String::from);
    act(s, &d, "Dismissed", d.seen_of(&held, request.as_deref()), move |client, d| {
        for target in d.dismissals_of(&held, request.as_deref()) {
            let hold = d.hold_of(&target);
            let reason = reason_for(&reasons, &target).to_string();
            match client.dismiss_decision_because(target, &reason) {
                Ok(()) => {}
                Err(e) if gone(&e) => {}
                Err(e) => return Err((e, hold)),
            }
        }
        Ok(None)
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
    s.ov.inbox.covers.insert(d.id(), covered);
    let (submitted, project) = s.ov.d.work.get(&key).map(|w| (w.submitted_at(), w.project.clone())).unwrap_or_default();
    let submits = review::submits(d, verdict);
    act(s, d, verdict.outcome(), d.seen(), move |client, d| {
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
    s.composer.focused = false;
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
    let why = match &current {
        None => None,
        Some(c) if !reviewable(st, c) => Some(if outdated(st, c) { review::needs_newer_note() } else { "A verdict on this review is still on its way.".into() }),
        Some(_) => None,
    };
    let note = n.text.text.clone();
    let n = s.ov.inbox.note.as_mut().expect("checked above");
    match (current, why) {
        (None, _) => n.gone = true,
        (Some(_), Some(why)) => n.why = Some(why),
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
    let Some(agenthail_ui::nav::Route::Work { key }) = s.route() else { return None };
    crate::over::listed_review(s, key).map(|_| key.clone())
}
