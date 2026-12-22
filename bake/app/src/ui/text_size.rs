use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::{Condvar, Mutex};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use feed::look::{self as fl, Change};
use feed::prefs::Failure;
use feed::wake::Sender;

use crate::App;
use agenthail_ui::wake::channel;

const WRITE_AFTER: Duration = Duration::from_secs(1);

type Wrote = (Option<String>, Result<(), Failure>);

#[derive(Default)]
struct State {
    due: Option<(f32, Instant)>,
    writing: bool,
    latest: Option<f32>,
    asker: Option<String>,
    tx: Option<Sender<Wrote>>,
    rx: Option<Receiver<Wrote>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn step(s: &mut App, steps: Option<i32>) {
    let Some(scale) = STATE.with_borrow(|st| st.latest).or_else(crate::look::text_scale) else {
        crate::over::say_here(s, "Text size is still loading. Try again in a moment.".into());
        return;
    };
    let next = fl::text_scale_step(scale, steps);
    crate::look::hold_text_scale(Some(next));
    let asker = s.selected().map(str::to_string).filter(|_| s.windows.current() != crate::ui::window::MAIN);
    STATE.with_borrow_mut(|st| {
        st.asker = asker;
        st.due = Some((next, Instant::now() + WRITE_AFTER));
        st.latest = Some(next);
    });
}

struct Line {
    taken: u64,
    done: u64,
    finished: BTreeSet<u64>,
}

static LINE: Mutex<Line> = Mutex::new(Line { taken: 0, done: 0, finished: BTreeSet::new() });
static MOVED: Condvar = Condvar::new();

pub struct Turn(u64);

pub fn turn() -> Turn {
    let mut line = LINE.lock().expect("text size line");
    line.taken += 1;
    Turn(line.taken)
}

impl Turn {
    pub fn wait(&self) {
        let mut line = LINE.lock().expect("text size line");
        while line.done + 1 < self.0 {
            line = MOVED.wait(line).expect("text size line");
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut line = LINE.lock().expect("text size line");
        line.finished.insert(self.0);
        loop {
            let next = line.done + 1;
            if !line.finished.remove(&next) {
                break;
            }
            line.done = next;
        }
        MOVED.notify_all();
    }
}

pub fn left() {
    supersede();
    STATE.set(State::default());
}

pub fn supersede() {
    STATE.with_borrow_mut(|st| {
        st.due = None;
        st.latest = None;
    });
    crate::look::hold_text_scale(None);
}

pub fn pump(s: &mut App) -> bool {
    let (due, wrote, latest) = STATE.with_borrow_mut(|st| {
        if st.tx.is_none() {
            let (tx, rx) = channel();
            st.tx = Some(tx);
            st.rx = Some(rx);
        }
        let wrote: Vec<Wrote> = st.rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        if !wrote.is_empty() {
            st.writing = false;
        }
        let due = st.due.filter(|(_, at)| !st.writing && agenthail_ui::wake::due(*at)).map(|(scale, _)| scale);
        if due.is_some() {
            st.due = None;
            st.writing = true;
        }
        if st.due.is_none() && !st.writing && due.is_none() {
            st.latest = None;
        }
        (due.zip(st.tx.clone()).map(|(scale, tx)| (scale, tx, st.asker.clone())), wrote, st.latest)
    });
    let failure = wrote.into_iter().find_map(|(asker, result)| result.err().map(|f| (asker, f)));
    let changed = failure.is_some();
    match (&failure, latest) {
        (Some(_), None) => crate::look::release_text_scale(),
        _ => crate::look::hold_text_scale(latest),
    }
    if let Some((asker, failure)) = failure {
        let said = format!("Couldn't save the text size: {}", failure.message);
        match asker {
            Some(session) => crate::over::say_on(s, &session, said),
            None => s.ov.notice = Some(said),
        }
    }
    let Some((scale, tx, asker)) = due else { return changed };
    let Some(client) = s.hosts.client().cloned() else {
        STATE.with_borrow_mut(|st| st.writing = false);
        return changed;
    };
    let device = crate::look::device();
    let turn = turn();
    std::thread::spawn(move || {
        turn.wait();
        let _ = tx.send((asker, client.ui_change(feed::platform::current().device_class(), &device, &Change::text_scale(scale, &device)).map(drop)));
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_size_writes_go_in_the_order_they_were_asked() {
        let (first, second) = (turn(), turn());
        let base = first.0 - 1;
        let waiting = std::thread::spawn(move || {
            second.wait();
            LINE.lock().unwrap().done
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!waiting.is_finished());
        drop(first);
        assert_eq!(waiting.join().unwrap(), base + 1);
        let (third, fourth) = (turn(), turn());
        drop(fourth);
        assert_eq!(LINE.lock().unwrap().done, base + 2);
        drop(third);
        assert_eq!(LINE.lock().unwrap().done, base + 4);
    }

    #[test]
    fn a_text_size_still_being_saved_on_the_last_computer_is_left_there() {
        let (tx, rx) = channel();
        STATE.set(State { due: Some((1.2, Instant::now())), writing: true, latest: Some(1.2), asker: None, tx: Some(tx.clone()), rx: Some(rx) });
        left();
        assert!(tx.send((None, Err(Failure::new("down")))).is_err(), "its failure isn't shown on the next computer");
        assert!(STATE.with_borrow(|st| st.due.is_none() && !st.writing && st.latest.is_none()));
    }
}
