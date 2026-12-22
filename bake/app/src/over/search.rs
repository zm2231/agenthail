pub(crate) mod activity;
mod pins;

use rune_kit::Kit;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use feed::catalog::Session;
use feed::search::{Codex, Command, codex_query};
use feed::wake::Sender;
use rune::{El, KeyEvent, Tx};

use agenthail_ui::wake::channel;
use crate::App;

pub(super) const SETTLE: Duration = Duration::from_millis(250);
pub const AGAIN: Duration = Duration::from_millis(500);

type Found = Option<Result<Vec<Session>, String>>;
type CodexFound = Option<Result<Codex, String>>;

pub struct State {
    codex: Option<(String, u64, CodexFound)>,
    sessions: Option<(String, u64, Found)>,
    found_tx: Sender<(u64, Result<Vec<Session>, String>)>,
    found_rx: Receiver<(u64, Result<Vec<Session>, String>)>,
    typed: Option<(String, Instant)>,
    requests: u64,
    answered: u64,
    landed: Option<Instant>,
    #[cfg(test)]
    drained: u64,
    basis: u64,
    stale: bool,
    named: Vec<String>,
    pins: pins::Pins,
    activity: activity::State,
    tx: Sender<(u64, Result<Codex, String>)>,
    rx: Receiver<(u64, Result<Codex, String>)>,
}

impl Default for State {
    fn default() -> State {
        let (tx, rx) = channel();
        let (found_tx, found_rx) = channel();
        State { codex: None, sessions: None, found_tx, found_rx, typed: None, requests: 0, answered: 0, landed: None, basis: 0, stale: false, named: Vec::new(), pins: pins::Pins::default(), activity: activity::State::default(), tx, rx, #[cfg(test)] drained: 0 }
    }
}

pub fn pinned<'a>(s: &'a App, id: &str) -> feed::search::Pinned<'a> {
    s.ov.search.pins.get(id)
}

pub fn patch_pinned(s: &mut App, id: &str, patch: &feed::menu::Patch) {
    s.ov.search.pins.patch(id, patch);
}

pub fn open_pinned(s: &mut App, row: Session) {
    let id = row.id.clone();
    s.ov.search.pins.pin(row);
    crate::over::nav::go(s, agenthail_ui::nav::Route::session(&id));
}

pub fn pin_read(s: &mut App, row: Session) {
    s.ov.search.pins.pin_read(row);
}

pub fn open_read(s: &mut App, row: Session) {
    let id = row.id.clone();
    pin_read(s, row);
    crate::over::nav::go(s, agenthail_ui::nav::Route::session(&id));
}

pub fn activity_open(s: &App) -> bool {
    s.ov.search.activity.panel.is_some()
}

pub fn activity_view(s: &App, layer: &mut Vec<El>, k: &Kit) {
    activity::view(s, layer, k);
}

pub fn activity_key(s: &mut App, ev: &KeyEvent) -> Option<bool> {
    activity::key(s, ev)
}

fn jump_query(s: &App) -> Option<String> {
    s.ov.jump.as_ref().and_then(|e| codex_query(&e.text))
}

pub fn forget_codex(s: &mut App) {
    s.ov.search.codex = None;
    s.ov.search.sessions = None;
    s.ov.search.typed = None;
    s.ov.search.stale = false;
    s.ov.search.named.clear();
}

pub fn world_changed(s: &mut App) {
    if s.ov.search.sessions.is_none() {
        return;
    }
    let basis = s.ov.d.jump_basis();
    if basis != s.ov.search.basis {
        s.ov.search.basis = basis;
        mark(&mut s.ov.search);
    }
}

pub fn removed(s: &mut App, gone: &[feed::watch::Removal]) {
    for r in gone {
        recheck(&mut s.ov.search, &r.id);
    }
}

pub fn session_changed(s: &mut App, id: &str) {
    if s.ov.d.session(id).is_none() {
        recheck(&mut s.ov.search, id);
    }
}

fn recheck(st: &mut State, id: &str) {
    if waiting(st) {
        if !st.named.iter().any(|x| x == id) {
            st.named.push(id.to_string());
        }
    } else if matched(st, id) {
        mark(st);
    }
}

fn matched(st: &State, id: &str) -> bool {
    matches!(&st.sessions, Some((_, _, Some(Ok(found)))) if found.iter().any(|x| x.id == id))
}

fn mark(st: &mut State) {
    st.stale = true;
    agenthail_ui::wake::by(st.landed.map_or_else(Instant::now, |at| at + AGAIN));
}

fn waiting(st: &State) -> bool {
    st.sessions.as_ref().is_some_and(|(_, seq, _)| *seq != st.answered)
}

fn due_again(st: &State) -> bool {
    st.stale && st.sessions.is_some() && !waiting(st) && st.landed.is_none_or(|at| agenthail_ui::wake::due_after(at, AGAIN))
}

#[cfg(test)]
pub fn drained(s: &App) -> u64 {
    s.ov.search.drained
}

#[cfg(test)]
pub fn last_ask(s: &App) -> (u64, Option<Instant>) {
    let st = &s.ov.search;
    (st.sessions.as_ref().map_or(0, |(_, seq, _)| *seq), st.landed.map(|at| at + AGAIN))
}

pub fn codex_for(s: &App) -> Option<&CodexFound> {
    let q = jump_query(s)?;
    match &s.ov.search.codex {
        Some((asked, _, found)) if *asked == q => Some(found),
        _ => Some(&None),
    }
}

pub fn sessions_for(s: &App) -> Option<&Found> {
    let q = typed_query(s)?;
    match &s.ov.search.sessions {
        Some((asked, _, found)) if *asked == q => Some(found),
        _ => None,
    }
}

fn ask_sessions(s: &mut App, q: String) {
    let st = &mut s.ov.search;
    st.requests += 1;
    let seq = st.requests;
    st.basis = s.ov.d.jump_basis();
    st.stale = false;
    st.named.clear();
    let Some(client) = s.hosts.client().cloned() else {
        s.ov.search.answered = seq;
        s.ov.search.sessions = Some((q, seq, Some(Ok(Vec::new()))));
        return;
    };
    let shown = s.ov.search.sessions.take().filter(|(asked, _, _)| *asked == q).and_then(|(_, _, found)| found);
    s.ov.search.sessions = Some((q.clone(), seq, shown));
    let tx = s.ov.search.found_tx.clone();
    std::thread::spawn(move || {
        let request = feed::listing::Request { scope: "all".into(), query: q, ..Default::default() };
        let found = client.listing_page(&request, None).map(|page| page.sessions);
        let _ = tx.send((seq, found));
    });
}

fn ask_codex(s: &mut App, q: String) {
    let st = &mut s.ov.search;
    st.requests += 1;
    let seq = st.requests;
    let Some(client) = s.hosts.client().cloned() else {
        s.ov.search.codex = Some((q, seq, Some(Err("Codex history search needs a running Agenthail.".into()))));
        return;
    };
    let st = &mut s.ov.search;
    st.codex = Some((q.clone(), seq, None));
    let tx = st.tx.clone();
    std::thread::spawn(move || {
        let found = client.search_codex(&q);
        let _ = tx.send((seq, found));
    });
}

fn typed_query(s: &App) -> Option<String> {
    s.ov.jump.as_ref().map(|e| e.text.trim().to_string()).filter(|q| !q.is_empty())
}

fn settle_codex(s: &mut App) -> bool {
    let Some(q) = typed_query(s) else {
        let st = &mut s.ov.search;
        let had = st.codex.take().is_some() | st.sessions.take().is_some();
        st.typed = None;
        return had;
    };
    let st = &mut s.ov.search;
    match &st.typed {
        Some((typed, _)) if *typed == q => {}
        _ => {
            if st.codex.as_ref().is_some_and(|(asked, _, _)| *asked != q) {
                st.codex = None;
            }
            if st.sessions.as_ref().is_some_and(|(asked, _, _)| *asked != q) {
                st.sessions = None;
            }
            st.typed = Some((q, Instant::now()));
            st.stale = false;
            agenthail_ui::wake::due_after(Instant::now(), SETTLE);
            return false;
        }
    }
    if !st.typed.as_ref().is_some_and(|(_, at)| agenthail_ui::wake::due_after(*at, SETTLE)) {
        return false;
    }
    let mut asked = false;
    if !st.sessions.as_ref().is_some_and(|(a, _, _)| *a == q) || due_again(st) {
        ask_sessions(s, q.clone());
        asked = true;
    }
    if codex_query(&q).is_some() && !s.ov.search.codex.as_ref().is_some_and(|(a, _, _)| *a == q) {
        ask_codex(s, q);
        asked = true;
    }
    asked
}

pub fn drain(s: &mut App) -> bool {
    let mut changed = false;
    while let Ok((seq, found)) = s.ov.search.rx.try_recv() {
        if let Some((_, _, slot)) = s.ov.search.codex.as_mut().filter(|(_, asked, _)| *asked == seq) {
            *slot = Some(found);
            changed = true;
        }
    }
    while let Ok((seq, found)) = s.ov.search.found_rx.try_recv() {
        #[cfg(test)]
        {
            s.ov.search.drained += 1;
        }
        if s.ov.search.sessions.as_ref().is_some_and(|(_, asked, _)| *asked == seq) {
            s.ov.search.answered = seq;
            s.ov.search.landed = Some(Instant::now());
            crate::over::jump::keep_highlight(s, |s| {
                if let Some((_, _, slot)) = s.ov.search.sessions.as_mut() {
                    *slot = Some(found);
                }
            });
            let st = &mut s.ov.search;
            if std::mem::take(&mut st.named).iter().any(|id| matched(st, id)) {
                mark(st);
            }
            changed = true;
        }
    }
    changed |= pins::drain(s);
    changed |= settle_codex(s);
    changed |= activity::drain(s);
    changed
}

pub fn selected(s: &App) -> Option<String> {
    (s.selected().is_some()).then(|| s.selected().map(str::to_string)).flatten()
}

pub fn selected_title(s: &App, id: &str) -> String {
    crate::ui::gone::shown(s, id).map(|x| x.title()).unwrap_or_else(|| "this chat".into())
}

pub fn can_stop(s: &App, id: &str) -> bool {
    crate::can_stop(s, id) && !s.stopping.contains(id)
}

pub fn run(s: &mut App, command: Command, tx: &mut Tx) {
    crate::over::close_palette(s);
    match command {
        Command::NewSession => {
            let prefill = crate::ui::new_session::prefill_for(s);
            crate::ui::new_session::open(s, prefill, tx);
        }
        Command::Stop => {
            if let Some(id) = selected(s).filter(|id| can_stop(s, id)) {
                crate::stop(s, &id);
            }
        }
        Command::Rename => {
            if let Some(id) = selected(s) {
                crate::ui::session_menu::run(s, &id, feed::menu::Act::Rename);
            }
        }
        Command::Window => {
            if let Some(id) = selected(s) {
                crate::ui::window::show(s, &id);
            }
        }
        Command::Inspector => crate::over::panel::toggle(s),
        Command::Refresh => refresh(s),
        Command::Restart => crate::ui::connect::start_daemon(s),
        Command::Activity => activity::open(s, tx),
    }
}

fn refresh(s: &mut App) {
    crate::ask_overview(s, crate::Ask::Reset);
    if let Some(client) = s.hosts.client().cloned() {
        crate::over::inbox::refresh(&client, &s.ov.inbox);
    }
    match selected(s) {
        Some(id) => {
            crate::fetch_requests(s, &id);
            crate::ui::session_menu::load(s, &id);
            crate::ui::queue::fetch(s, &id);
            crate::ui::role::refresh(s, &id);
        }
        None => crate::over::nav::refresh(s),
    }
}
