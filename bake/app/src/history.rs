use feed::history::{Miss, Older};
use rune::Tx;

use crate::transcript::Pane;
use crate::{App, Bg};


pub fn batch_arrived(pane: &mut Pane, t: f64) {
    if pane.paged_first {
        let (live, status, loaded) = (pane.live.take(), std::mem::take(&mut pane.status), pane.transcript.items().len());
        let prev = std::mem::replace(pane, Pane::new());
        (pane.live, pane.status, pane.reload, pane.read_through, pane.asks, pane.context_streamed) = (live, status, loaded.max(1), prev.read_through, prev.asks.clone(), prev.context_streamed);
        if prev.held {
            pane.hold(prev);
        }
    }
    pane.last_batch = t;
}

pub fn caught_up(s: &mut App, id: &str) {
    let Some(pane) = s.panes.get_mut(id) else { return };
    pane.caught_up = true;
    pane.paged_first = pane.transcript.items().is_empty();
    if pane.earlier.at_top || pane.blocks.is_empty() || pane.reload > 0 || pane.held {
        load_older(s, id);
    }
}

pub fn seen_rows(s: &mut App, id: &str, window: crate::ui::window::Id, rows: std::ops::Range<usize>) -> bool {
    let Some(pane) = s.panes.get_mut(id) else { return false };
    pane.earlier.at_top = rows.start == 0;
    let shown = pane.blocks.get(rows.start.min(pane.blocks.len())..rows.end.min(pane.blocks.len())).unwrap_or_default().iter().map(|b| b.id.clone()).collect();
    pane.rows.insert(window, shown);
    pane.earlier.at_top && load_older(s, id)
}

pub fn can_load(s: &App, id: &str) -> bool {
    s.hosts.client().is_some() && s.panes.get(id).is_some_and(|p| p.caught_up && p.earlier.more())
}

pub fn load_older(s: &mut App, id: &str) -> bool {
    if !can_load(s, id) {
        return false;
    }
    let Some(client) = s.hosts.client().cloned() else { return false };
    let Some(pane) = s.panes.get_mut(id) else { return false };
    if pane.earlier.loading || pane.earlier.note.is_some() {
        return false;
    }
    pane.earlier.loading = true;
    let oldest = if pane.earlier.anchored { None } else { pane.transcript.items().first().map(|i| i.id.clone()) };
    let (from, known, generation) = (pane.earlier.next.unwrap_or(0), pane.transcript.ids(), pane.generation);
    let (out, id) = (s.outbox.clone(), id.to_string());
    std::thread::spawn(move || {
        let result = client.older(&id, from, oldest.as_deref(), &known);
        let _ = out.send(Bg::Older(id, generation, result));
    });
    true
}

pub fn retry_older(s: &mut App, id: &str) {
    if let Some(pane) = s.panes.get_mut(id) {
        pane.earlier.note = None;
    }
    load_older(s, id);
}

pub fn take_older(s: &mut App, id: String, generation: u64, result: Result<Older, Miss>) {
    let mut counter = s.counter;
    let Some(pane) = s.panes.get_mut(&id).filter(|p| p.generation == generation) else { return };
    pane.earlier.loading = false;
    if std::mem::take(&mut pane.held) {
        (pane.blocks, pane.revs) = (Vec::new(), Vec::new());
        pane.rebuild(&mut counter);
        s.panes_moved = true;
    }
    match result {
        Ok(older) if !older.anchored && older.next == 0 => {
            pane.earlier.note = Some("Couldn't line up earlier messages with this conversation".into());
        }
        Ok(older) => {
            pane.earlier.next = Some(older.next);
            pane.earlier.anchored |= older.anchored;
            crate::streams::learn_asks(pane, &older.items);
            if pane.transcript.prepend(older.items) {
                pane.rebuild(&mut counter);
                s.panes_moved = true;
            }
            if pane.transcript.items().len() >= pane.reload {
                pane.reload = 0;
            }
            if pane.blocks.is_empty() || pane.reload > 0 {
                s.counter = counter;
                load_older(s, &id);
                return;
            }
        }
        Err(Miss::Gone) => {
            pane.earlier.next = Some(0);
            pane.earlier.note = Some(Miss::Gone.note());
        }
        Err(miss) => pane.earlier.note = Some(miss.note()),
    }
    s.counter = counter;
}

pub enum Loading {
    Pending(Vec<Then>, Vec<Then>),
    Missed(Missed),
}

#[derive(Clone)]
pub enum Then {
    Copy,
    Share(String),
}

pub struct Missed {
    pub note: String,
    pub retry: bool,
}

fn missed(item: &feed::Item, miss: &feed::body::Miss) -> Missed {
    let output = item.kind == "toolResult";
    let what = if output { "output" } else { "message" };
    match miss {
        feed::body::Miss::Unreadable => Missed { note: format!("Couldn't load the full {what}."), retry: true },
        feed::body::Miss::Unavailable => Missed { note: if output { "This output is no longer kept.".into() } else { "This message is no longer kept in full.".into() }, retry: false },
        feed::body::Miss::Failed(e) => Missed { note: format!("Couldn't load the full {what}: {e}"), retry: true },
    }
}

pub struct Read {
    body_ref: String,
    version: String,
    len: usize,
}

const READ_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

fn needs_body(t: &feed::Transcript, item: &str) -> bool {
    t.item(item).is_some_and(|i| i.body_ref.is_some() && (i.truncated || t.behind(item)))
}

pub fn load_body(s: &mut App, id: &str, item: &str, then: Option<Then>, retry: bool) {
    let Some(pane) = s.panes.get_mut(id) else { return };
    if !needs_body(&pane.transcript, item) {
        return;
    }
    match pane.expanding.get_mut(item) {
        Some(Loading::Pending(waiting, _)) => {
            waiting.extend(then);
            return;
        }
        Some(Loading::Missed(m)) if !(retry && m.retry) => return,
        _ => {}
    }
    start_body(s, id, item, then.into_iter().collect());
}

fn start_body(s: &mut App, id: &str, item: &str, ready: Vec<Then>) {
    if s.hosts.client().is_none() {
        return;
    }
    let Some(pane) = s.panes.get_mut(id) else { return };
    if pane.transcript.item(item).and_then(|i| i.body_ref.as_ref()).is_none() {
        return;
    }
    pane.expanding.insert(item.to_string(), Loading::Pending(Vec::new(), ready));
    let mut counter = s.counter;
    pane.bump_item(item, &mut counter);
    s.counter = counter;
    let now = std::time::Instant::now();
    let at = pane.read_at.get(item).map_or(now, |last| *last + READ_EVERY);
    if at <= now {
        fetch_body(s, id, item);
        return;
    }
    let (out, id, item, generation) = (s.outbox.clone(), id.to_string(), item.to_string(), pane.generation);
    std::thread::spawn(move || {
        std::thread::sleep(at.saturating_duration_since(std::time::Instant::now()));
        let _ = out.send(Bg::BodyDue(id, generation, item));
    });
}

fn fetch_body(s: &mut App, id: &str, item: &str) {
    let Some(client) = s.hosts.client().cloned() else { return };
    let Some(pane) = s.panes.get_mut(id) else { return };
    let Some(shown) = pane.transcript.item(item) else { return };
    let Some(body_ref) = shown.body_ref.clone() else { return };
    let version = shown.version;
    let held = pane.bodies.get(item).filter(|r| r.body_ref == body_ref && r.len == shown.text.len() && pane.transcript.behind(item)).map(|r| (shown.text.clone(), r.version.clone()));
    pane.read_at.insert(item.to_string(), std::time::Instant::now());
    let (out, id, item, generation) = (s.outbox.clone(), id.to_string(), item.to_string(), pane.generation);
    std::thread::spawn(move || {
        let result = client.full_body(&id, &body_ref, held.as_ref().map(|(text, version)| feed::body::Held { text, version }));
        let _ = out.send(Bg::Body(id, generation, item, version, result));
    });
}

pub fn body_due(s: &mut App, tx: &mut Tx, id: String, generation: u64, item: String) {
    let looking = crate::transcript::on_screen(s, &id, &item);
    let Some(pane) = s.panes.get_mut(&id).filter(|p| p.generation == generation) else { return };
    let asked = match pane.expanding.get(&item) {
        Some(Loading::Pending(waiting, ready)) => !waiting.is_empty() || !ready.is_empty(),
        _ => return,
    };
    if (looking || asked) && needs_body(&pane.transcript, &item) {
        fetch_body(s, &id, &item);
        return;
    }
    let thens: Vec<Then> = match pane.expanding.remove(&item) {
        Some(Loading::Pending(waiting, ready)) => ready.into_iter().chain(waiting).collect(),
        _ => Vec::new(),
    };
    let mut counter = s.counter;
    pane.bump_item(&item, &mut counter);
    s.counter = counter;
    let whole = pane.transcript.item(&item).filter(|i| !i.truncated && !pane.transcript.behind(&item)).map(|i| i.text.clone());
    if let Some(text) = whole {
        settle(s, tx, &id, thens, &text);
    }
}

pub fn sighted(s: &mut App, id: &str, item: &str, visible: bool) {
    if visible && s.panes.get(id).is_some_and(|p| !p.transcript.folded(item)) {
        load_body(s, id, item, None, false);
    }
}

pub fn fell_behind(s: &App, id: &str) -> Vec<String> {
    let Some(pane) = s.panes.get(id) else { return Vec::new() };
    pane.transcript.behind_ids().filter(|i| !pane.expanding.contains_key(*i) && crate::transcript::on_screen(s, id, i)).map(str::to_string).collect()
}

pub fn take_body(s: &mut App, tx: &mut Tx, id: String, generation: u64, item: String, version: u64, result: Result<feed::body::Body, feed::body::Miss>) {
    let mut counter = s.counter;
    let looking = crate::transcript::on_screen(s, &id, &item);
    let Some(pane) = s.panes.get_mut(&id).filter(|p| p.generation == generation) else { return };
    pane.read_at.insert(item.clone(), std::time::Instant::now());
    let (waiting, ready) = match pane.expanding.remove(&item) {
        Some(Loading::Pending(waiting, ready)) => (waiting, ready),
        _ => (Vec::new(), Vec::new()),
    };
    let Some(shown) = pane.transcript.item(&item).cloned() else { return };
    if !needs_body(&pane.transcript, &item) {
        pane.bump_item(&item, &mut counter);
        s.counter = counter;
        settle(s, tx, &id, ready.into_iter().chain(waiting), &shown.text);
        return;
    }
    match result.map(|body| remember(pane, &item, body, version)) {
        Ok(true) => {
            pane.rebuild(&mut counter);
            s.panes_moved = true;
            s.counter = counter;
            let behind = pane.transcript.behind(&item);
            let again = behind && (looking || !waiting.is_empty());
            let full = pane.transcript.item(&item).map(|i| i.text.clone()).unwrap_or_default();
            let (now, later) = if behind { (ready, waiting) } else { (ready.into_iter().chain(waiting).collect(), Vec::new()) };
            settle(s, tx, &id, now, &full);
            if again {
                start_body(s, &id, &item, later);
            }
            return;
        }
        Ok(false) if needs_body(&pane.transcript, &item) && shown.version != version => {
            if looking || !ready.is_empty() || !waiting.is_empty() {
                s.counter = counter;
                start_body(s, &id, &item, ready.into_iter().chain(waiting).collect());
                return;
            }
        }
        Ok(false) => {
            if shown.truncated || pane.transcript.behind(&item) {
                pane.expanding.insert(item.clone(), Loading::Missed(missed(&shown, &feed::body::Miss::Failed("it changed while loading".into()))));
            }
        }
        Err(miss) => {
            pane.bodies.remove(&item);
            pane.expanding.insert(item.clone(), Loading::Missed(missed(&shown, &miss)));
        }
    }
    pane.bump_item(&item, &mut counter);
    s.counter = counter;
}

fn remember(pane: &mut crate::transcript::Pane, item: &str, body: feed::body::Body, version: u64) -> bool {
    let read = pane.transcript.item(item).and_then(|i| i.body_ref.clone()).zip(body.version).map(|(body_ref, v)| Read { body_ref, version: v, len: body.text.len() });
    let raw = read.as_ref().map(|_| body.text.clone());
    let expanded = pane.transcript.expand(item, version, body.text);
    match read.filter(|_| pane.transcript.item(item).is_some_and(|i| raw.as_deref() == Some(i.text.as_str()))) {
        Some(read) if expanded => pane.bodies.insert(item.to_string(), read),
        _ if expanded => pane.bodies.remove(item),
        _ => None,
    };
    expanded
}

fn settle(s: &mut App, tx: &mut Tx, id: &str, thens: impl IntoIterator<Item = Then>, full: &str) {
    for then in thens {
        match then {
            Then::Copy => tx.copy(full.to_string()),
            Then::Share(anchor) => share(id.to_string(), anchor, full.to_string())(s, tx),
        }
    }
}

pub fn copy_full(session: String, item: String) -> impl Fn(&mut App, &mut Tx) + 'static {
    move |s: &mut App, tx: &mut Tx| match s.panes.get(&session).and_then(|p| p.transcript.item(&item)) {
        Some(_) if needs_body(&s.panes[&session].transcript, &item) => load_body(s, &session, &item, Some(Then::Copy), true),
        Some(i) => tx.copy(i.text.clone()),
        None => {}
    }
}

pub fn share_full(session: String, anchor: String, item: String) -> impl Fn(&mut App, &mut Tx) + 'static {
    move |s: &mut App, tx: &mut Tx| match s.panes.get(&session).and_then(|p| p.transcript.item(&item)) {
        Some(_) if needs_body(&s.panes[&session].transcript, &item) => load_body(s, &session, &item, Some(Then::Share(anchor.clone())), true),
        Some(i) => {
            let text = i.text.clone();
            share(session.clone(), anchor.clone(), text)(s, tx)
        }
        None => {}
    }
}

pub fn show_more(s: &mut App, block: &str, item: &str, limit: usize) {
    let mut counter = s.counter;
    for pane in s.panes.values_mut() {
        if pane.transcript.item(item).is_some() {
            pane.shown.insert(item.to_string(), limit);
            pane.bump(block, &mut counter);
        }
    }
    s.counter = counter;
}

pub fn copy(text: String) -> impl Fn(&mut App, &mut Tx) + 'static {
    move |_: &mut App, tx: &mut Tx| tx.copy(text.clone())
}

pub fn share(session: String, anchor: String, text: String) -> impl Fn(&mut App, &mut Tx) + 'static {
    move |_: &mut App, tx: &mut Tx| {
        let session = session.clone();
        tx.share(rune::Share::new().text(text.clone()), anchor.clone(), move |s: &mut App, result, _| {
            let why = match result {
                Err(rune::ShareError::Failed(why)) => why,
                Err(error) => error.to_string(),
                Ok(_) => return,
            };
            crate::note(s, &session, format!("Couldn't share: {why}"));
        });
    }
}

pub fn edit(pane: crate::ui::chat_pane::Id, text: String) -> impl Fn(&mut App, &mut Tx) + 'static {
    crate::ui::chat_pane::act(pane, move |s, _| {
        let merged = feed::composer::put_back(&crate::ui::paste::draft(s), &text);
        crate::ui::paste::set_composer(s, &merged);
        s.chat_mut().composer.focused = true;
    })
}
