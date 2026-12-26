use rune::TextEdit;
use std::collections::HashSet;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use feed::listing::{Listing, Page, RECENT, Request, SCOPES};
use feed::wake::Sender;
use feed::watch::Removal;

use crate::App;
use agenthail_ui::wake::channel;

const SETTLE: Duration = Duration::from_millis(300);
const TYPING: Duration = Duration::from_millis(250);

/// How long after a letter the search waits for another. Tests can say.
fn typing_pause() -> Duration {
    #[cfg(test)]
    return PAUSE.get();
    #[cfg(not(test))]
    TYPING
}

#[cfg(test)]
thread_local! {
    pub static PAUSE: std::cell::Cell<Duration> = const { std::cell::Cell::new(TYPING) };
}
const SOONEST: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq)]
enum Read {
    First,
    More,
    Again,
    Fill(String),
}

enum Got {
    Page(Page),
    Whole(Listing),
}

type Reply = (u64, Read, Request, Result<Got, String>);

pub struct State {
    pub query: TextEdit,
    pub project: Option<String>,
    pub project_open: bool,
    pub scope: usize,
    pub status: Option<String>,
    pub surface: Option<String>,
    pub status_open: bool,
    pub surface_open: bool,
    pub expanded: HashSet<String>,
    pub listing: Option<Listing>,
    pub error: Option<String>,
    surfaces: Vec<String>,
    projects: Vec<(String, String)>,
    shown: Option<Request>,
    failed: Option<Request>,
    filled: HashSet<String>,
    asked: Option<(u64, Read, Request)>,
    typed: Option<(Request, Instant)>,
    due: Option<Instant>,
    stale: bool,
    visible: bool,
    seq: u64,
    /// Projects opened up in a list that's asked for but not read yet, with what was asked.
    opened: Option<(Request, HashSet<String>)>,
    /// Counts changes to what was read.
    pub changes: u64,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
}

impl Default for State {
    fn default() -> Self {
        let (tx, rx) = channel();
        State {
            scope: RECENT,
            query: TextEdit::new(""),
            project: None,
            project_open: false,
            status: None,
            surface: None,
            status_open: false,
            surface_open: false,
            expanded: HashSet::new(),
            listing: None,
            error: None,
            surfaces: Vec::new(),
            projects: Vec::new(),
            shown: None,
            failed: None,
            filled: HashSet::new(),
            asked: None,
            typed: None,
            due: None,
            stale: false,
            visible: false,
            seq: 0,
            opened: None,
            changes: 0,
            tx,
            rx,
        }
    }
}

impl State {
    pub fn loading(&self) -> bool {
        self.asked.is_some()
    }

    pub fn loading_more(&self) -> bool {
        self.asked.as_ref().is_some_and(|a| a.1 == Read::More)
    }

    pub fn surfaces(&self) -> &[String] {
        &self.surfaces
    }

    pub fn projects(&self) -> &[(String, String)] {
        &self.projects
    }

    pub fn menu_open(&self) -> bool {
        self.status_open || self.surface_open || self.project_open
    }

    pub fn close_menus(&mut self) {
        (self.status_open, self.surface_open, self.project_open) = (false, false, false);
    }

    pub fn clear_refinement(&mut self) {
        self.status = None;
        self.surface = None;
    }
}

/// The list in this pane.
pub fn state(s: &App) -> &State {
    s.chat().page()
}

pub fn state_mut(s: &mut App) -> &mut State {
    s.chat_mut().page_mut()
}

/// Changes the list in one pane, whichever is in use by then.
pub fn change(s: &mut App, pane: crate::ui::chat_pane::Id, f: impl FnOnce(&mut State)) {
    if let Some(pane) = s.chats.get_mut(pane) {
        f(pane.page_mut());
    }
}

/// A chat any of the window's lists has read.
pub fn row<'a>(s: &'a App, id: &str) -> Option<&'a feed::catalog::Session> {
    crate::ui::window::main_panes(s).iter().find_map(|p| p.page::<State>().listing.as_ref()?.rows.get(id))
}

/// Runs `f` for the list in every pane.
fn each(s: &mut App, mut f: impl FnMut(&mut App)) {
    crate::ui::window::within(s, crate::ui::window::MAIN, |s| crate::ui::chat_pane::each(s, &mut f));
}

pub fn request(s: &App) -> Request {
    Request {
        scope: SCOPES[state(s).scope.min(SCOPES.len() - 1)].1.to_string(),
        project: state(s).project.clone(),
        surface: state(s).surface.clone(),
        status: state(s).status.clone(),
        query: state(s).query.text.trim().to_string(),
    }
}

/// Shows all of a project, or its first few, in the list that's asked for. One that isn't read yet has it once it is.
pub fn unfold(s: &mut App, project: String, all: bool) {
    let (current, want) = (current(s), request(s));
    let st = state_mut(s);
    let projects = if current {
        &mut st.expanded
    } else {
        if st.opened.as_ref().is_none_or(|(of, _)| *of != want) {
            st.opened = Some((want, HashSet::new()));
        }
        &mut st.opened.as_mut().expect("it was just put there").1
    };
    if all { projects.insert(project) } else { projects.remove(&project) };
}

fn ask(s: &mut App, read: Read, request: Request) {
    let Some(client) = s.hosts.client().cloned() else { return };
    let st = state_mut(s);
    st.opened.take_if(|(of, _)| *of != request);
    st.seq += 1;
    if matches!(read, Read::First | Read::Again) {
        st.due = None;
        st.stale = false;
    }
    st.typed = None;
    st.failed = None;
    st.error = None;
    let (seq, tx) = (st.seq, st.tx.clone());
    let (cursor, families) = (st.listing.as_ref().and_then(|l| l.next.clone()), st.listing.as_ref().map_or(0, Listing::families));
    st.asked = Some((seq, read.clone(), request.clone()));
    std::thread::spawn(move || {
        let got = match &read {
            Read::First => client.listing_page(&request, None).map(Got::Page),
            Read::More => client.listing_page(&request, cursor.as_deref()).map(Got::Page),
            Read::Again => client.listing_reread(&request, families).map(Got::Whole),
            Read::Fill(project) => client.listing_project(&request, project).map(Got::Page),
        };
        let _ = tx.send((seq, read, request, got));
    });
}

pub fn more(s: &mut App) {
    let st = state(s);
    if st.asked.is_some() || st.listing.as_ref().is_none_or(|l| l.next.is_none()) {
        return;
    }
    let Some(request) = st.shown.clone() else { return };
    ask(s, Read::More, request);
}

#[cfg(test)]
pub fn show(s: &mut App, listing: Listing) {
    state_mut(s).shown = Some(request(s));
    state_mut(s).changes += 1;
    state_mut(s).listing = Some(listing);
}

#[cfg(test)]
pub fn refreshed(s: &mut App, page: Page) {
    let want = request(s);
    let st = state_mut(s);
    st.seq += 1;
    st.asked = Some((st.seq, Read::Again, want.clone()));
    st.tx.send((st.seq, Read::Again, want, Ok(Got::Page(page)))).unwrap();
}

pub fn current(s: &App) -> bool {
    state(s).shown.as_ref() == Some(&request(s))
}

pub fn retry(s: &mut App) {
    let want = request(s);
    let read = if state(s).shown.as_ref() == Some(&want) && state(s).listing.is_some() { Read::Again } else { Read::First };
    ask(s, read, want);
}

fn soon(s: &mut App, after: Duration) {
    let st = state_mut(s);
    if st.listing.is_none() && st.asked.is_none() {
        return;
    }
    if !st.visible {
        st.stale = true;
        return;
    }
    let at = Instant::now() + after;
    st.due = Some(st.due.map_or(at, |d| d.min(at)));
}

pub fn news(s: &mut App) {
    each(s, |s| soon(s, SETTLE));
}

pub fn reopened(s: &mut App) {
    each(s, |s| {
        state_mut(s).failed = None;
        soon(s, Duration::ZERO);
    });
}

pub fn removed(s: &mut App, gone: &[Removal]) {
    each(s, |s| {
        let mut again = state(s).asked.is_some();
        if let Some(listing) = state_mut(s).listing.as_mut() {
            for x in gone {
                again |= listing.remove(&x.id) || x.unlisted;
            }
        }
        state_mut(s).changes += 1;
        if again {
            soon(s, SETTLE);
        }
    });
}

fn refresh_at(listing: &Listing) -> Option<Duration> {
    let at = feed::catalog::parse_time(listing.view.refresh_at.as_deref()?)?;
    let wait = at - time::OffsetDateTime::now_utc();
    Some(Duration::try_from(wait).unwrap_or_default().max(SOONEST))
}

fn take(s: &mut App, read: Read, request: Request, got: Result<Got, String>) {
    let st = state_mut(s);
    match got {
        Ok(Got::Page(page)) if matches!(read, Read::Fill(_)) => {
            if let Some(held) = st.listing.as_mut() {
                held.fill(page);
            }
        }
        Err(error) if matches!(read, Read::Fill(_)) => st.error = Some(error),
        Ok(got) => {
            let listing = match (got, st.listing.take()) {
                (Got::Page(page), Some(mut held)) if read == Read::More => {
                    held.append(page);
                    held
                }
                (Got::Page(page), _) => Listing::first(page),
                (Got::Whole(whole), _) => whole,
            };
            for x in &listing.view.surfaces {
                if !st.surfaces.contains(&x.surface) {
                    st.surfaces.push(x.surface.clone());
                }
            }
            st.surfaces.sort();
            for p in &listing.view.projects {
                if !p.id.is_empty() && !st.projects.iter().any(|(id, _)| *id == p.id) {
                    st.projects.push((p.id.clone(), p.name.clone()));
                }
            }
            // Whichever read brings a list, what was opened up in it before it was here is.
            let opened = st.opened.take().filter(|(of, _)| *of == request).map(|(_, projects)| projects);
            if read == Read::First || opened.is_some() || st.shown.as_ref() != Some(&request) {
                st.expanded = opened.unwrap_or_default();
            }
            if read != Read::More {
                st.filled.clear();
            }
            let wait = refresh_at(&listing);
            st.listing = Some(listing);
            st.shown = Some(request);
            if let Some(wait) = wait {
                soon(s, wait);
            }
        }
        Err(error) => {
            st.error = Some(error);
            st.failed = Some(request);
        }
    }
}

type Shown = (Option<Listing>, Option<String>, Vec<String>, Vec<(String, String)>, HashSet<String>, HashSet<String>, Option<Request>, Option<Request>);

fn shown(st: &State) -> Shown {
    (st.listing.clone(), st.error.clone(), st.surfaces.clone(), st.projects.clone(), st.expanded.clone(), st.filled.clone(), st.shown.clone(), st.failed.clone())
}

pub fn poll(s: &mut App) -> bool {
    // What was opened up in a list nobody asks for any more isn't for the next time someone does.
    if state(s).opened.as_ref().is_some_and(|(of, _)| *of != request(s)) {
        state_mut(s).opened = None;
    }
    let mut changed = false;
    while let Ok((seq, read, request, got)) = state(s).rx.try_recv() {
        if state(s).asked.as_ref().is_none_or(|a| a.0 != seq) {
            continue;
        }
        state_mut(s).asked = None;
        let loading = read == Read::More || !crate::over::sessions::lists_rows(s);
        if request != self::request(s) {
            changed |= loading;
            continue;
        }
        let before = shown(state(s));
        take(s, read, request, got);
        let moved = shown(state(s)) != before;
        state_mut(s).changes += u64::from(moved);
        changed |= loading || moved;
    }
    let visible = s.route().is_some_and(|r| r.is(agenthail_ui::nav::CHATS)) && crate::shell::splits::shows(s, s.chat().id);
    state_mut(s).visible = visible;
    if !visible || s.hosts.client().is_none() {
        return changed;
    }
    let want = request(s);
    let asked = state(s).asked.as_ref().map(|a| &a.2);
    let current = asked.or(state(s).failed.as_ref()).or(state(s).shown.as_ref());
    if current != Some(&want) {
        let typing = current.is_some_and(|c| Request { query: want.query.clone(), ..c.clone() } == want);
        if typing && state(s).typed.as_ref().is_none_or(|t| t.0 != want) {
            state_mut(s).typed = Some((want, Instant::now() + typing_pause()));
            agenthail_ui::wake::due(Instant::now() + typing_pause());
            return changed;
        }
        if typing && state(s).typed.as_ref().is_some_and(|t| !agenthail_ui::wake::due(t.1)) {
            return changed;
        }
        ask(s, Read::First, want);
        return true;
    }
    state_mut(s).typed = None;
    if state(s).asked.is_some() {
        return changed;
    }
    if state(s).stale {
        state_mut(s).due = Some(Instant::now());
    }
    if state(s).due.is_some_and(agenthail_ui::wake::due) {
        ask(s, Read::Again, want);
        return true;
    }
    let st = state(s);
    // One that failed to change stays as it was read: what's asked for now isn't more of it.
    if st.shown.as_ref() != Some(&want) {
        return changed;
    }
    let short = st.listing.as_ref().map(Listing::short).unwrap_or_default();
    let paged = st.listing.as_ref().is_some_and(|l| l.next.is_some());
    if let Some(project) = short.into_iter().find(|p| st.expanded.contains(p) && !st.filled.contains(p) && (!p.is_empty() || paged)) {
        if project.is_empty() {
            ask(s, Read::More, want);
        } else {
            state_mut(s).filled.insert(project.clone());
            ask(s, Read::Fill(project), want);
        }
        return true;
    }
    changed
}
