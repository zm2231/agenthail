use std::cell::RefCell;
use std::collections::HashMap;

use agenthail_ui::form;
use rune::{El, ScrollPos, ScrollSource, Tx};

use crate::App;

const AT_END: f32 = 2.0;

#[derive(Clone, Debug, PartialEq)]
enum Place {
    End,
    Row(String, f32),
    Y(f32),
}

#[derive(Default)]
struct Kept {
    place: Option<Place>,
    moves: u64,
    shape: Option<form::Shape>,
    rect: Option<[f32; 4]>,
}

thread_local! {
    static KEPT: RefCell<HashMap<String, Kept>> = RefCell::default();
    static UNREAD: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub fn forget() {
    KEPT.with_borrow_mut(HashMap::clear);
    UNREAD.with_borrow_mut(Vec::clear);
}

fn steady() -> form::Shape {
    form::Shape { keyboard: 0.0, ..form::shape() }
}

fn with<T>(list: &str, f: impl FnOnce(&mut Kept) -> T) -> T {
    KEPT.with_borrow_mut(|kept| f(kept.entry(list.to_string()).or_default()))
}

pub fn kept<S: 'static>(list: &str, rows: Option<&str>, scroller: El) -> El {
    let (watched, laid) = (list.to_string(), list.to_string());
    let rows = rows.map(str::to_string);
    scroller.scroll_anchor().chain_scroll_offset(move |at| watch(&watched, rows.as_deref(), at)).chain_on_layout_tx(move |_: &mut S, r, tx| restore(&laid, r, tx))
}

fn watch(list: &str, rows: Option<&str>, at: ScrollPos) {
    if at.source == ScrollSource::None {
        return;
    }
    let place = match rows {
        None => Some(Place::Y(at.offset[1])),
        Some(_) if at.max[1] - at.offset[1] < AT_END => Some(Place::End),
        Some(_) => None,
    };
    with(list, |k| {
        if k.shape != Some(steady()) {
            return;
        }
        k.moves += 1;
        match (place, rows) {
            (Some(place), _) => k.place = Some(place),
            (None, Some(rows)) => unread(list, rows),
            (None, None) => {}
        }
    });
}

fn unread(list: &str, rows: &str) {
    UNREAD.with_borrow_mut(|unread| {
        if !unread.iter().any(|(l, _)| l == list) {
            unread.push((list.to_string(), rows.to_string()));
        }
    });
    agenthail_ui::wake::poke();
}

pub fn read(tx: &mut Tx) {
    for (list, rows) in UNREAD.with_borrow_mut(std::mem::take) {
        let (moves, shape) = with(&list, |k| (k.moves, steady()));
        tx.read_anchor(rows, move |_: &mut App, anchor, _| {
            with(&list, |k| {
                if let Some((row, at)) = anchor.filter(|_| k.moves == moves && steady() == shape) {
                    k.place = Some(Place::Row(row, at));
                }
            });
        });
    }
}

fn restore(list: &str, rect: [f32; 4], tx: &mut Tx) {
    let shape = steady();
    let place = with(list, |k| {
        let reshaped = k.shape.is_some_and(|s| s != shape);
        let remounted = k.rect == Some(rect);
        k.shape = Some(shape);
        k.rect = Some(rect);
        (reshaped || remounted).then(|| k.place.clone()).flatten()
    });
    match place {
        Some(Place::End) => tx.scroll_to_bottom(list.to_string()),
        Some(Place::Row(row, at)) => tx.scroll_key_to(row, at),
        Some(Place::Y(y)) => tx.scroll_to_y(list.to_string(), y),
        None => {}
    }
}
