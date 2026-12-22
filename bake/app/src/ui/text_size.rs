use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::{Arc, Condvar, LazyLock, Mutex};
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

#[derive(Default)]
struct Line {
    taken: u64,
    done: u64,
    finished: BTreeSet<u64>,
}

type Queue = Arc<(Mutex<Line>, Condvar)>;

static QUEUE: LazyLock<Mutex<Queue>> = LazyLock::new(Mutex::default);

pub struct Turn(u64, Queue);

pub fn turn() -> Turn {
    let queue = QUEUE.lock().expect("text size queue").clone();
    let mine = {
        let mut line = queue.0.lock().expect("text size line");
        line.taken += 1;
        line.taken
    };
    Turn(mine, queue)
}

impl Turn {
    pub fn wait(&self) {
        let (line, moved) = &*self.1;
        let mut line = line.lock().expect("text size line");
        while line.done + 1 < self.0 {
            line = moved.wait(line).expect("text size line");
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let (line, moved) = &*self.1;
        let mut line = line.lock().expect("text size line");
        line.finished.insert(self.0);
        loop {
            let next = line.done + 1;
            if !line.finished.remove(&next) {
                break;
            }
            line.done = next;
        }
        moved.notify_all();
    }
}

pub fn left() {
    supersede();
    STATE.set(State::default());
    *QUEUE.lock().expect("text size queue") = Queue::default();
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

    static ALONE: Mutex<()> = Mutex::new(());

    #[test]
    fn text_size_writes_go_in_the_order_they_were_asked() {
        let _alone = ALONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (first, second) = (turn(), turn());
        let queue = first.1.clone();
        let done = || queue.0.lock().unwrap().done;
        let base = first.0 - 1;
        let waiting = std::thread::spawn(move || second.wait());
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!waiting.is_finished());
        drop(first);
        waiting.join().unwrap();
        assert_eq!(done(), base + 2);
        let (third, fourth) = (turn(), turn());
        drop(fourth);
        assert_eq!(done(), base + 2);
        drop(third);
        assert_eq!(done(), base + 4);
    }

    #[test]
    fn a_text_size_still_being_saved_on_the_last_computer_is_left_there() {
        let _alone = ALONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let slow = turn();
        let (tx, rx) = channel();
        STATE.set(State { due: Some((1.2, Instant::now())), writing: true, latest: Some(1.2), asker: None, tx: Some(tx.clone()), rx: Some(rx) });
        left();
        assert!(tx.send((None, Err(Failure::new("down")))).is_err(), "its failure isn't shown on the next computer");
        assert!(STATE.with_borrow(|st| st.due.is_none() && !st.writing && st.latest.is_none()));
        turn().wait();
        drop(slow);
    }
}
