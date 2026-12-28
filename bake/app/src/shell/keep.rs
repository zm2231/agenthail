use std::cell::{Cell, RefCell};
use std::any::TypeId;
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
    visit: Option<u64>,
    held: bool,
}

#[derive(Clone, Copy)]
pub enum Rows<'a> {
    Page(&'a str),
    Feed(&'a str),
}

#[derive(Default)]
struct Shown {
    screen: String,
    visit: u64,
    returned: bool,
    settled: bool,
}

pub trait Screen {
    fn screen(&self) -> String;
}

impl Screen for App {
    fn screen(&self) -> String {
        format!("{:?} {} {}", self.route(), crate::over::panel::is_open(self), self.tab)
    }
}

thread_local! {
    static UNDER: Cell<bool> = const { Cell::new(false) };
    static KEPT: RefCell<HashMap<String, Kept>> = RefCell::default();
    static UNREAD: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    static SHOWN: RefCell<HashMap<TypeId, Shown>> = RefCell::default();
}

pub fn navigating(back: bool) {
    SHOWN.with_borrow_mut(|windows| {
        let shown = windows.entry(TypeId::of::<App>()).or_default();
        shown.visit += 1;
        shown.returned = back;
        shown.settled = false;
    });
}

/// Whether what's being drawn is the page under a swipe, and not the one on screen.
pub fn is_under() -> bool {
    UNDER.get()
}

pub fn under<T>(draw: impl FnOnce() -> T) -> T {
    UNDER.set(true);
    let drawn = draw();
    UNDER.set(false);
    drawn
}

#[cfg(test)]
pub fn forget() {
    KEPT.with_borrow_mut(HashMap::clear);
    UNREAD.with_borrow_mut(Vec::clear);
    SHOWN.with_borrow_mut(HashMap::clear);
}

fn steady() -> form::Shape {
    form::Shape { keyboard: 0.0, ..form::shape() }
}

fn with<T>(list: &str, f: impl FnOnce(&mut Kept) -> T) -> T {
    KEPT.with_borrow_mut(|kept| f(kept.entry(list.to_string()).or_default()))
}

pub fn kept<S: Screen + 'static>(list: &str, rows: Option<Rows>, scroller: El) -> El {
    let (watched, laid) = (list.to_string(), list.to_string());
    let (rows, feed) = match rows {
        Some(Rows::Page(rows)) => (Some(rows.to_string()), false),
        Some(Rows::Feed(rows)) => (Some(rows.to_string()), true),
        None => (None, false),
    };
    let mounted = list.to_string();
    if UNDER.get() {
        return scroller.scroll_anchor().on_mount(move |_: &mut S, tx| show(&mounted, tx)).chain_on_layout_tx(move |_: &mut S, _, tx| show(&laid, tx));
    }
    scroller
        .scroll_anchor()
        .chain_scroll_offset(move |at| watch(&watched, rows.as_deref(), feed, at))
        .on_mount(move |s: &mut S, tx| restore(&mounted, TypeId::of::<S>(), s.screen(), tx))
        .chain_on_layout_tx(move |s: &mut S, _, tx| restore(&laid, TypeId::of::<S>(), s.screen(), tx))
}

fn watch(list: &str, rows: Option<&str>, feed: bool, at: ScrollPos) {
    if at.source == ScrollSource::None {
        return;
    }
    let at_end = at.max[1] - at.offset[1] < AT_END;
    let place = match rows {
        None => Some(Place::Y(at.offset[1])),
        Some(_) if feed && at_end => Some(Place::End),
        Some(_) => None,
    };
    with(list, |k| {
        if at.source == ScrollSource::Direct {
            k.shape = Some(steady());
        } else if k.shape != Some(steady()) || k.held && at_end {
            return;
        }
        k.held = false;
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

fn restore(list: &str, window: TypeId, screen: String, tx: &mut Tx) {
    let (visit, returned) = SHOWN.with_borrow_mut(|windows| {
        let shown = windows.entry(window).or_default();
        if shown.settled && shown.screen != screen {
            shown.visit += 1;
            shown.returned = false;
        }
        shown.screen = screen;
        shown.settled = true;
        (shown.visit, shown.returned)
    });
    let shape = steady();
    let place = with(list, |k| {
        let arrived = k.visit != Some(visit);
        let reshaped = !arrived && k.shape.is_some_and(|s| s != shape);
        k.shape = Some(shape);
        k.visit = Some(visit);
        let place = (reshaped || arrived && returned).then(|| k.place.clone()).flatten();
        k.held |= place.is_some();
        place
    });
    go_to(list, place, tx);
}

fn show(list: &str, tx: &mut Tx) {
    let place = KEPT.with_borrow(|kept| kept.get(list).and_then(|k| k.place.clone()));
    go_to(list, place, tx);
}

fn go_to(list: &str, place: Option<Place>, tx: &mut Tx) {
    match place {
        Some(Place::End) => tx.scroll_to_bottom(list.to_string()),
        Some(Place::Row(row, at)) => tx.scroll_key_to(row, at),
        Some(Place::Y(y)) => tx.scroll_to_y(list.to_string(), y),
        None => {}
    }
}
