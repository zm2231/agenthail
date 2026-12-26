use std::collections::HashSet;

use agenthail_ui::wake;
use feed::source::Message;
use feed::wire::Event;

use crate::App;

pub const SHOWN_EVERY: f64 = 0.033;
pub const HIDDEN_EVERY: f64 = 0.25;
pub const REPLAY_QUIET_SECS: f64 = 1.5;

#[derive(Default)]
pub struct Polled {
    pub changed: bool,
    pub busy: bool,
}

pub fn poll(s: &mut App, t: f64) -> Polled {
    let mut shown: HashSet<String> = crate::ui::window::shown(s).into_iter().map(|(_, id)| id).collect();
    shown.extend(crate::ui::window::panels(s).into_iter().map(|(_, id, _)| id));
    shown.extend(crate::ui::window::read_sessions(s, true));
    let ids: Vec<String> = s.panes.keys().cloned().collect();
    let mut out = Polled::default();
    for id in ids {
        let (changed, busy) = step(s, &id, shown.contains(&id), t, false);
        out.changed |= changed;
        out.busy |= busy;
    }
    out
}

pub fn catch_up(s: &mut App, id: &str) {
    let t = s.clock;
    step(s, id, true, t, true);
}

fn step(s: &mut App, id: &str, shown: bool, t: f64, now: bool) -> (bool, bool) {
    let Some(pane) = s.panes.get_mut(id) else { return (false, false) };
    let (mut moved, mut busy) = (false, false);
    if let Some(replay) = &mut pane.replay {
        let (c, more) = replay.pump(t, &mut pane.transcript);
        moved |= c;
        busy |= more;
        if !more {
            pane.status = "replay finished".into();
        }
    }
    let live = pane.live.is_some();
    if let Some(rx) = &pane.live {
        pane.waiting.extend(rx.try_iter());
    }
    let arrived = if pane.waiting.is_empty() {
        Vec::new()
    } else {
        let every = if shown { SHOWN_EVERY } else { HIDDEN_EVERY };
        if now || pane.waiting.iter().any(|m| urgent(m, &pane.asks)) || pane.applied_at.is_none_or(|at| wake::due_clock(at + every, t)) {
            pane.applied_at = Some(t);
            std::mem::take(&mut pane.waiting)
        } else {
            Vec::new()
        }
    };
    let (mut caught, mut read, mut statuses, mut panes_moved, mut viewed, mut settled) = (false, false, false, false, false, false);
    let mut streamed: Vec<feed::wire::Streamed> = Vec::new();
    for message in arrived {
        match message {
            Message::Batch(b) => {
                s.laid.heard(&s.rekeyed, id, &b.events);
                viewed |= b.events.iter().any(shows_a_view);
                pane.asks.extend(ask_ids(b.events.iter().filter_map(|e| match e {
                    Event::Upsert(item) => Some(item),
                    _ => None,
                })));
                let from = streamed.len();
                streamed.extend(feed::inspect::streamed(&b.events));
                pane.context_streamed |= streamed[from..].iter().any(|x| matches!(x, feed::wire::Streamed::Context(_)));
                if pane.read_through {
                    settled |= b.events.iter().any(compacts);
                    if b.events.iter().any(ends_turn) {
                        settled |= !std::mem::take(&mut pane.context_streamed);
                    }
                }
                crate::history::batch_arrived(pane, t);
                let at = pane.transcript.seq;
                moved |= pane.transcript.apply(b.seq, b.events);
                panes_moved |= pane.read_through && pane.transcript.seq != at;
            }
            Message::Status(status) => {
                if status == "live" && !pane.caught_up {
                    pane.last_batch = pane.last_batch.min(t);
                }
                if status.starts_with("reconnecting") && !pane.caught_up && pane.transcript.items().is_empty() {
                    caught = true;
                }
                statuses |= pane.status != status;
                pane.status = status;
            }
            Message::CaughtUp => {
                caught = true;
                read = true;
                panes_moved |= !std::mem::replace(&mut pane.read_through, true);
            }
            Message::Ended => panes_moved |= std::mem::take(&mut pane.read_through),
        }
    }
    if live && !pane.caught_up && !caught && wake::due_clock(pane.last_batch + REPLAY_QUIET_SECS, t) {
        caught = true;
    }
    let mut changed = caught || statuses;
    if moved {
        let mut counter = s.counter;
        pane.rebuild(&mut counter);
        changed |= shown || viewed;
        s.counter = counter;
        panes_moved = true;
    }
    s.panes_moved |= panes_moved;
    if caught {
        crate::history::caught_up(s, id);
    }
    if read {
        s.ov.live.transcript_read(id);
    }
    changed |= shown && !streamed.is_empty();
    for x in streamed {
        crate::ui::inspect::streamed(s, id, x);
    }
    if settled {
        crate::ui::inspect::context_moved(s, id);
    }
    if moved {
        for item in crate::history::fell_behind(s, id) {
            crate::history::load_body(s, id, &item, None, false);
        }
    }
    (changed, busy)
}

fn ends_turn(event: &Event) -> bool {
    match event {
        Event::Done => true,
        Event::Upsert(item) => item.kind == "done",
        _ => false,
    }
}

fn compacts(event: &Event) -> bool {
    matches!(event, Event::Upsert(item) if item.kind == "event" && item.title == "Context compacted")
}

pub fn learn_asks(pane: &mut crate::transcript::Pane, items: &[feed::Item]) {
    pane.asks.extend(ask_ids(items));
}

fn ask_ids<'a>(items: impl IntoIterator<Item = &'a feed::Item>) -> impl Iterator<Item = String> {
    items.into_iter().filter(|i| feed::focus::is_ask(i)).filter_map(|i| i.call_id.clone())
}

fn urgent(message: &Message, asks: &HashSet<String>) -> bool {
    let Message::Batch(b) = message else { return true };
    b.events.iter().any(|e| shows_a_view(e) || match e {
        Event::Done | Event::SourceError(_) => true,
        Event::Upsert(item) => {
            feed::focus::is_ask(item)
                || matches!(item.kind.as_str(), "done" | "event" | "notice")
                || (item.kind == "toolCall" && feed::focus::is_end_turn(&item.title))
                || (item.kind == "toolResult" && item.call_id.as_ref().is_some_and(|c| asks.contains(c)))
        }
        Event::Remove(_) | Event::State(_) => false,
    })
}

fn shows_a_view(e: &Event) -> bool {
    matches!(e, Event::Upsert(item) if item.view.is_some() || !item.views.is_empty())
}
