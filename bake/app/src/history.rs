use feed::history::{Miss, Older};
use rune::Tx;

use crate::transcript::Pane;
use crate::{App, Bg};


pub fn batch_arrived(pane: &mut Pane, t: f64) {
    if pane.paged_first {
        let (live, status, loaded) = (pane.live.take(), std::mem::take(&mut pane.status), pane.transcript.items().len());
        let prev = std::mem::replace(pane, Pane::new());
        (pane.live, pane.status, pane.reload, pane.read_through, pane.asks) = (live, status, loaded.max(1), prev.read_through, prev.asks.clone());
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

pub fn seen_rows(s: &mut App, id: &str, start: usize) -> bool {
    let Some(pane) = s.panes.get_mut(id) else { return false };
    pane.earlier.at_top = start == 0;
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
    Pending(Vec<Then>),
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

pub fn load_body(s: &mut App, id: &str, item: &str, then: Option<Then>, retry: bool) {
    let Some(client) = s.hosts.client().cloned() else { return };
    let Some(pane) = s.panes.get_mut(id) else { return };
    let Some((body_ref, version)) = pane.transcript.item(item).filter(|i| i.truncated).and_then(|i| Some((i.body_ref.clone()?, i.version))) else { return };
    let thens = match pane.expanding.get_mut(item) {
        Some(Loading::Pending(list)) => {
            list.extend(then);
            return;
        }
        Some(Loading::Missed(m)) if !(retry && m.retry) => return,
        _ => then.into_iter().collect(),
    };
    pane.expanding.insert(item.to_string(), Loading::Pending(thens));
    let mut counter = s.counter;
    pane.bump_item(item, &mut counter);
    s.counter = counter;
    let (out, id, item, generation) = (s.outbox.clone(), id.to_string(), item.to_string(), pane.generation);
    std::thread::spawn(move || {
        let result = client.full_body(&id, &body_ref);
        let _ = out.send(Bg::Body(id, generation, item, version, result));
    });
}

pub fn take_body(s: &mut App, tx: &mut Tx, id: String, generation: u64, item: String, version: u64, result: Result<String, feed::body::Miss>) {
    let mut counter = s.counter;
    let Some(pane) = s.panes.get_mut(&id).filter(|p| p.generation == generation) else { return };
    let thens = match pane.expanding.remove(&item) {
        Some(Loading::Pending(thens)) => thens,
        _ => Vec::new(),
    };
    let Some(shown) = pane.transcript.item(&item).cloned() else { return };
    match result.map(|text| pane.transcript.expand(&item, version, text)) {
        Ok(true) => {
            pane.rebuild(&mut counter);
            s.panes_moved = true;
            s.counter = counter;
            let full = s.panes.get(&id).and_then(|p| p.transcript.item(&item)).map(|i| i.text.clone()).unwrap_or_default();
            for then in thens {
                match then {
                    Then::Copy => tx.copy(full.clone()),
                    Then::Share(anchor) => share(id.clone(), anchor, full.clone())(s, tx),
                }
            }
            return;
        }
        Ok(false) if shown.truncated && shown.version != version => {
            s.counter = counter;
            let mut thens = thens.into_iter();
            load_body(s, &id, &item, thens.next(), true);
            for then in thens {
                load_body(s, &id, &item, Some(then), true);
            }
            return;
        }
        Ok(false) => {
            if shown.truncated {
                pane.expanding.insert(item.clone(), Loading::Missed(missed(&shown, &feed::body::Miss::Failed("it changed while loading".into()))));
            }
        }
        Err(miss) => {
            pane.expanding.insert(item.clone(), Loading::Missed(missed(&shown, &miss)));
        }
    }
    pane.bump_item(&item, &mut counter);
    s.counter = counter;
}

pub fn copy_full(session: String, item: String) -> impl Fn(&mut App, &mut Tx) + 'static {
    move |s: &mut App, tx: &mut Tx| match s.panes.get(&session).and_then(|p| p.transcript.item(&item)) {
        Some(i) if i.truncated && i.body_ref.is_some() => load_body(s, &session, &item, Some(Then::Copy), true),
        Some(i) => tx.copy(i.text.clone()),
        None => {}
    }
}

pub fn share_full(session: String, anchor: String, item: String) -> impl Fn(&mut App, &mut Tx) + 'static {
    move |s: &mut App, tx: &mut Tx| match s.panes.get(&session).and_then(|p| p.transcript.item(&item)) {
        Some(i) if i.truncated && i.body_ref.is_some() => load_body(s, &session, &item, Some(Then::Share(anchor.clone())), true),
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

pub fn edit(text: String) -> impl Fn(&mut App) + 'static {
    move |s: &mut App| {
        let merged = feed::composer::put_back(&crate::ui::paste::draft(s), &text);
        crate::ui::paste::set_composer(s, &merged);
        s.composer.focused = true;
    }
}
