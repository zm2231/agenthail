use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use super::*;
use feed::subagents::{self as crew, Asked, ClaudeSubagent, ClaudeSubagents, RowRead};
use rune_kit::{ControlSize, Kit};

const KEPT: usize = 6;
const ROW_EVERY: Duration = Duration::from_secs(15);

struct PageAsk {
    key: String,
    at: Instant,
    seq: u64,
    in_flight: bool,
}

struct RowAsk {
    at: Instant,
    seq: u64,
    in_flight: bool,
}

struct ClaudeAsk {
    stamp: String,
    at: Instant,
    failed: bool,
    misses: u8,
    seq: u64,
    in_flight: bool,
}

const MISSES_SHOWN: u8 = 2;

#[derive(Default)]
pub struct Crew {
    pages: HashMap<String, Vec<Session>>,
    asked: HashMap<String, PageAsk>,
    seq: u64,
    errors: HashMap<String, String>,
    claude: HashMap<String, ClaudeSubagents>,
    claude_errors: HashMap<String, String>,
    claude_asked: HashMap<String, ClaudeAsk>,
    rows: HashMap<String, Session>,
    seen: feed::subagents::Seen,
    row_asked: HashMap<String, RowAsk>,
    expanded: HashSet<String>,
    recent: Vec<String>,
}

pub enum Done {
    Page(String, u64, Result<Vec<Session>, String>),
    Claude(String, u64, u64, Box<crew::ClaudeRead>),
    Row(String, u64, Box<RowRead>),
}

pub(crate) fn fetched<'a>(s: &'a App, id: &str) -> Option<&'a Session> {
    s.crew.pages.values().flatten().find(|x| x.id == id).or_else(|| s.crew.rows.get(id))
}

fn spawn(s: &App, job: impl FnOnce(&feed::catalog::Client) -> Done + Send + 'static) {
    let Some(client) = s.hosts.client().cloned() else { return };
    let out = s.outbox.clone();
    std::thread::spawn(move || {
        let _ = out.send(Bg::Crew(job(&client)));
    });
}

fn lineage(s: &App, id: &str) -> Vec<String> {
    let mut line = vec![id.to_string()];
    while let Some(parent) = line.last().and_then(|at| parent_of(s, at)).filter(|p| !line.contains(p)) {
        line.push(parent);
    }
    line
}

fn held(s: &App) -> HashSet<String> {
    super::follow::ids(s, super::follow::FACTS).into_iter().flat_map(|id| lineage(s, &id)).collect()
}

#[cfg(test)]
pub fn holds(s: &App, id: &str) -> bool {
    held(s).contains(id)
}

fn touch(s: &mut App, id: &str) -> bool {
    s.crew.recent.retain(|x| x != id);
    s.crew.recent.push(id.to_string());
    let held = held(s);
    let shown = (s.crew.pages.len(), s.crew.errors.len(), s.crew.claude.len(), s.crew.claude_errors.len(), s.crew.expanded.len(), s.crew.rows.len());
    while s.crew.recent.len() > KEPT {
        let Some(at) = s.crew.recent.iter().position(|x| !held.contains(x)) else { break };
        let old = s.crew.recent.remove(at);
        s.crew.pages.remove(&old);
        if !s.crew.asked.get(&old).is_some_and(|a| a.in_flight) {
            s.crew.asked.remove(&old);
        }
        s.crew.errors.remove(&old);
        s.crew.claude.remove(&old);
        s.crew.claude_errors.remove(&old);
        if !s.crew.claude_asked.get(&old).is_some_and(|a| a.in_flight) {
            s.crew.claude_asked.remove(&old);
        }
        s.crew.expanded.remove(&old);
    }
    if s.crew.rows.len() > KEPT {
        s.crew.rows.retain(|id, _| held.contains(id));
    }
    if s.crew.row_asked.len() > KEPT {
        s.crew.row_asked.retain(|id, a| a.in_flight || held.contains(id));
    }
    shown != (s.crew.pages.len(), s.crew.errors.len(), s.crew.claude.len(), s.crew.claude_errors.len(), s.crew.expanded.len(), s.crew.rows.len())
}

pub(crate) fn load(s: &mut App, id: &str) {
    if s.crew.claude_asked.get(id).is_some_and(|a| !a.in_flight) {
        s.crew.claude_asked.remove(id);
    }
    if s.crew.errors.remove(id).is_some() && !loading(s, id) {
        s.crew.asked.remove(id);
    }
    if let Some(parent) = parent_of(s, id) {
        s.crew.row_asked.retain(|p, a| *p != parent || a.in_flight);
    }
    refresh(s, id);
}

pub(crate) fn refresh(s: &mut App, id: &str) -> bool {
    if s.hosts.client().is_none() || (s.selected().is_none() && !super::follow::has(s, id, super::follow::FACTS)) {
        return false;
    }
    let line = lineage(s, id);
    let mut moved = false;
    for at in line.iter().rev() {
        moved |= touch(s, at);
    }
    let unresolved_subagent = session(s, id).is_none() && known(s, id).and_then(crew::parent_of).is_some();
    if (s.crew.rows.contains_key(id) || unresolved_subagent) && outside(s, id) {
        read_row(s, id);
    }
    for ancestor in &line[1..] {
        if outside(s, ancestor) {
            read_row(s, ancestor);
        }
    }
    for at in &line {
        moved |= page(s, at);
    }
    claude(s, id);
    moved
}

fn outside(s: &App, id: &str) -> bool {
    !listed(s, id) && !s.crew.pages.values().flatten().any(|x| x.id == id)
}

fn known<'a>(s: &'a App, id: &str) -> Option<&'a Session> {
    super::gone::shown(s, id)
}

fn listed(s: &App, id: &str) -> bool {
    s.sessions.iter().any(|x| x.id == id)
}

fn parent_of(s: &App, id: &str) -> Option<String> {
    known(s, id).and_then(crew::parent_of)
}

fn read_row(s: &mut App, id: &str) {
    if s.crew.row_asked.get(id).is_some_and(|a| a.in_flight || a.at.elapsed() < ROW_EVERY) {
        return;
    }
    s.crew.seq += 1;
    let seq = s.crew.seq;
    s.crew.row_asked.insert(id.to_string(), RowAsk { at: Instant::now(), seq, in_flight: true });
    let id = id.to_string();
    spawn(s, move |c| Done::Row(id.clone(), seq, Box::new(c.session_row(&id))));
}

fn loading(s: &App, id: &str) -> bool {
    s.crew.asked.get(id).is_some_and(|a| a.in_flight)
}

#[cfg(test)]
pub(crate) fn reading(s: &mut App, id: &str) -> u64 {
    touch(s, id);
    s.crew.seq += 1;
    let seq = s.crew.seq;
    s.crew.asked.insert(id.to_string(), PageAsk { key: String::new(), at: Instant::now(), seq, in_flight: true });
    seq
}

fn first_loading(s: &App, id: &str) -> bool {
    loading(s, id) && !s.crew.pages.contains_key(id)
}

fn page(s: &mut App, id: &str) -> bool {
    let Some(x) = known(s, id) else { return false };
    if !crew::page_wanted(x, listed(s, id)) {
        if loading(s, id) {
            return false;
        }
        let kept = keep_open_lineage(s, id, &[]);
        let page = s.crew.pages.remove(id).is_some();
        s.crew.asked.remove(id);
        return kept | page | s.crew.errors.remove(id).is_some();
    }
    let key = crew::page_key(x);
    let held = held(s);
    let holds_open = s.crew.pages.get(id).is_some_and(|rows| rows.iter().any(|x| held.contains(&x.id)));
    if s.crew.asked.get(id).is_some_and(|a| a.in_flight || !crew::page_due(a.key == key, a.at.elapsed(), holds_open)) {
        return false;
    }
    s.crew.seq += 1;
    let seq = s.crew.seq;
    s.crew.asked.insert(id.to_string(), PageAsk { key, at: Instant::now(), seq, in_flight: true });
    let id = id.to_string();
    let shown = first_loading(s, &id);
    spawn(s, move |c| Done::Page(id.clone(), seq, c.subagent_sessions(&id)));
    shown
}

fn claude(s: &mut App, id: &str) {
    let Some(stamp) = known(s, id).filter(|x| x.surface == "claude").map(|x| x.last_active.clone()) else { return };
    if s.crew.claude_asked.get(id).is_some_and(|a| a.in_flight) {
        return;
    }
    let working = s.crew.claude.get(id).is_some_and(ClaudeSubagents::working);
    let asked = s.crew.claude_asked.get(id).map(|a| Asked { stamp: &a.stamp, since: a.at.elapsed(), failed: a.failed });
    if !crew::claude_due(asked, &stamp, working) {
        return;
    }
    s.crew.seq += 1;
    let seq = s.crew.seq;
    let misses = s.crew.claude_asked.get(id).map_or(0, |a| a.misses);
    s.crew.claude_asked.insert(id.to_string(), ClaudeAsk { stamp, at: Instant::now(), failed: false, misses, seq, in_flight: true });
    let id = id.to_string();
    let ticket = super::inspect::ticket(s);
    spawn(s, move |c| Done::Claude(id.clone(), seq, ticket, Box::new(c.claude_subagents(&id))));
}

pub(crate) fn retry_due(s: &App, id: &str) -> bool {
    s.hosts.client().is_some() && s.crew.claude_asked.get(id).is_some_and(|a| a.failed && !a.in_flight && agenthail_ui::wake::due(a.at + crew::CLAUDE_EVERY))
}

pub(crate) fn retry(s: &mut App, id: &str) {
    claude(s, id);
}

pub(crate) fn done(s: &mut App, done: Done) -> bool {
    let moved = take(s, done);
    settle(s);
    moved
}

fn take(s: &mut App, done: Done) -> bool {
    match done {
        Done::Page(id, seq, result) => {
            let first = first_loading(s, &id);
            let Some(asked) = s.crew.asked.get_mut(&id).filter(|a| a.seq == seq) else { return false };
            asked.in_flight = false;
            if !s.crew.recent.contains(&id) {
                s.crew.asked.remove(&id);
                return first;
            }
            match result {
                Ok(mut rows) => {
                    let seen = &mut s.crew.seen;
                    rows.retain(|x| seen.read(&x.id, seq, true) || !seen.absent(&x.id));
                    let error = s.crew.errors.remove(&id).is_some();
                    let kept = keep_open_lineage(s, &id, &rows);
                    first | error | kept | crate::differs::put(&mut s.crew.pages, id, rows)
                }
                Err(error) => first | crate::differs::put(&mut s.crew.errors, id, error),
            }
        }
        Done::Claude(id, seq, ticket, read) => {
            let Some(asked) = s.crew.claude_asked.get_mut(&id).filter(|a| a.seq == seq) else { return false };
            asked.in_flight = false;
            let unanswered = read.metadata.is_err();
            let metadata = super::inspect::read(s, &id, ticket, read.metadata);
            let Some(asked) = s.crew.claude_asked.get_mut(&id) else { return metadata };
            let result = read.subagents;
            if !s.crew.recent.contains(&id) {
                s.crew.claude_asked.remove(&id);
                return metadata;
            }
            match result {
                Ok(list) => {
                    asked.misses = 0;
                    let error = s.crew.claude_errors.remove(&id).is_some();
                    metadata | error | crate::differs::put(&mut s.crew.claude, id, list)
                }
                Err(error) => {
                    asked.failed = true;
                    agenthail_ui::wake::by(asked.at + crew::CLAUDE_EVERY);
                    if unanswered {
                        asked.misses = asked.misses.saturating_add(1);
                        if asked.misses < MISSES_SHOWN {
                            return metadata;
                        }
                    }
                    let list = s.crew.claude.remove(&id).is_some();
                    metadata | list | crate::differs::put(&mut s.crew.claude_errors, id, error)
                }
            }
        }
        Done::Row(id, seq, result) => {
            let Some(asked) = s.crew.row_asked.get_mut(&id).filter(|a| a.seq == seq) else { return false };
            asked.in_flight = false;
            asked.at = Instant::now();
            match *result {
                RowRead::Found(row) => s.crew.seen.read(&id, seq, true) && crate::differs::put(&mut s.crew.rows, id, row),
                RowRead::Gone => s.crew.seen.read(&id, seq, false) && evict(s, &id),
                RowRead::Failed(_) => false,
            }
        }
    }
}

pub(crate) fn forget(s: &mut App, id: &str) {
    let asked = s.crew.seq;
    s.crew.seen.gone(id, asked);
    evict(s, id);
    settle(s);
}

fn evict(s: &mut App, id: &str) -> bool {
    let mut moved = s.crew.rows.remove(id).is_some();
    for rows in s.crew.pages.values_mut() {
        let before = rows.len();
        rows.retain(|x| x.id != id);
        moved |= rows.len() != before;
    }
    moved
}

fn settle(s: &mut App) {
    let pages = s.crew.asked.values().filter(|a| a.in_flight).map(|a| a.seq);
    let rows = s.crew.row_asked.values().filter(|a| a.in_flight).map(|a| a.seq);
    let oldest = pages.chain(rows).min();
    s.crew.seen.settle(oldest);
}

fn keep_open_lineage(s: &mut App, parent: &str, rows: &[Session]) -> bool {
    let Some(old) = s.crew.pages.get(parent) else { return false };
    let held = held(s);
    let kept: Vec<Session> = old.iter().filter(|x| held.contains(&x.id) && !rows.iter().any(|r| r.id == x.id) && !listed(s, &x.id) && !s.crew.seen.absent(&x.id)).cloned().collect();
    let mut moved = false;
    for row in kept {
        moved |= crate::differs::put(&mut s.crew.rows, row.id.clone(), row);
    }
    moved
}

/// Goes to the chat, or opens it in its own window from a window that keeps to one chat.
pub(crate) fn open(s: &mut App, id: &str) {
    if s.windows.current() == super::window::MAIN {
        crate::over::nav::go(s, agenthail_ui::nav::Route::session(id));
    } else {
        super::window::show(s, id);
    }
}

fn child_row(s: &App, c: &Session, k: &Kit) -> El {
    let state = if feed::derive::sessions::listed_need(c, &s.ov.needs) { State::NeedsYou } else { c.state(s.ov.d.shown) };
    let id = c.id.clone();
    row()
        .key(format!("subagent-{}", c.id))
        .w_full()
        .gap(8.0)
        .items_center()
        .px(6.0)
        .py(5.0)
        .radius(7.0)
        .hover(agenthail_ui::theme::tone(0.06))
        .help(if c.archived { "Archived" } else { state.label() })
        .on_press(move |s: &mut App| open(s, &id))
        .child(el().size(7.0, 7.0).radius(3.5).fill(state_color(state)))
        .child(text(crew::label(c)).font(k.text(CAPTION)).color(theme::ink()).truncate().grow(1.0).min_w(0.0))
        .child(text(catalog::ago(&c.last_active, s.now)).font(k.text(META)).color(ink3()))
}

fn claude_row(s: &App, link: &ClaudeSubagent, k: &Kit) -> El {
    let mut top = row()
        .w_full()
        .gap(8.0)
        .child(if link.working { crate::marks::glyph(crate::marks::Mark::Working, k) } else { el().size(7.0, 7.0).radius(3.5).mt(5.0).fill(ink3()) })
        .child(text(link.title()).font(k.text(META)).color(theme::ink()).wrap().max_lines(2).grow(1.0).min_w(0.0));
    if !link.last_active.is_empty() {
        top = top.child(text(catalog::ago(&link.last_active, s.now)).font(k.text(META)).color(ink3()));
    }
    let mut c = col().key(format!("claude-subagent-{}", link.key())).w_full().gap(1.0).px(6.0).py(4.0).help(if link.working { "Working" } else { "Idle" }).child(top);
    if let Some(kind) = link.kind_label() {
        c = c.child(text(kind.to_string()).font(k.text(META)).color(ink3()).pl(15.0));
    }
    c
}

pub(crate) fn section(s: &App, x: &Session, k: &Kit) -> Option<El> {
    let parent = crew::parent_of(x).and_then(|p| session(s, &p));
    let mut children = crew::children(&x.id, &s.sessions, s.crew.pages.get(&x.id).map(Vec::as_slice).unwrap_or_default());
    crew::in_daemon_order(&mut children, &s.sessions);
    let loading = first_loading(s, &x.id);
    let error = s.crew.errors.get(&x.id);
    let observed = s.crew.claude.get(&x.id).map(|c| c.list(s.crew.expanded.contains(&x.id)));
    let total = observed.as_ref().map_or(0, |o| o.total);
    let claude_error = s.crew.claude_errors.get(&x.id);
    if parent.is_none() && children.is_empty() && total == 0 && !loading && error.is_none() && claude_error.is_none() {
        return None;
    }
    let mut body = col().w_full().gap(2.0);
    if let Some(p) = parent {
        let id = p.id.clone();
        body = body.child(
            row()
                .key("subagent-parent")
                .w_full()
                .gap(8.0)
                .items_center()
                .px(6.0)
                .py(5.0)
                .radius(7.0)
                .hover(agenthail_ui::theme::tone(0.06))
                .on_press(move |s: &mut App| open(s, &id))
                .child(icon(&icons::CORNER, k.text_size(12.0)).color(ink()))
                .child(text(format!("Spawned by {}", p.title())).font(k.text(CAPTION)).color(ink()).truncate().min_w(0.0)),
        );
    }
    body = body.children(children.iter().map(|c| child_row(s, c, k)));
    if loading || error.is_some() {
        let note = error.map_or_else(|| "Loading subagents".to_string(), |e| format!("Couldn't load subagents: {e}"));
        body = body.child(text(note).font(k.text(META)).color(if error.is_some() { you() } else { ink3() }).wrap().px(6.0).py(4.0));
    }
    if let Some(e) = claude_error {
        body = body.child(text(format!("Couldn't read Claude's subagents: {e}")).font(k.text(META)).color(you()).wrap().px(6.0).py(4.0));
    }
    if let Some(o) = observed.filter(|o| o.total > 0) {
        body = body.child(text(o.summary()).font(k.text(META)).color(ink3()).px(6.0).pt(if children.is_empty() && parent.is_none() { 0.0 } else { 8.0 }).pb(2.0));
        body = body.children(o.shown.iter().map(|l| claude_row(s, l, k)));
        if o.earlier > 0 {
            let id = x.id.clone();
            body = body.child(
                Button::new(o.earlier_label())
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut App| {
                        s.crew.expanded.insert(id.clone());
                    })
                    .build(k)
                    .key("claude-subagents-earlier"),
            );
        }
    }
    Some(rail_section("Subagents", body, k))
}

#[cfg(test)]
pub(crate) fn age_claude_ask(s: &mut App, id: &str, by: Duration) {
    if let Some(a) = s.crew.claude_asked.get_mut(id) {
        a.at = a.at.checked_sub(by).unwrap_or(a.at);
    }
}
