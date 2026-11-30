use std::cell::RefCell;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use feed::wake::{Bell, Sender};
use rune::Tx;
use time::OffsetDateTime;

pub static MAIN: Bell = Bell::new();
pub static SETTINGS: Bell = Bell::new();
pub static VOICE: Bell = Bell::new();

pub fn channel<T>() -> (Sender<T>, Receiver<T>) {
    feed::wake::channel(&MAIN)
}

pub fn settings_channel<T>() -> (Sender<T>, Receiver<T>) {
    feed::wake::channel(&SETTINGS)
}

pub fn voice_channel<T>() -> (Sender<T>, Receiver<T>) {
    feed::wake::channel(&VOICE)
}

pub use feed::wake::to_thread;

pub fn poke() {
    MAIN.ring();
}

pub fn connect<S: 'static>(bell: &'static Bell, handle: rune::AppHandle<S>)
where
    rune::AppHandle<S>: Send + Sync,
{
    bell.install(move || handle.wake());
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Window {
    Main,
    Settings,
}

const KEPT: usize = 8;
const LATE: Duration = Duration::from_secs(1);

thread_local! {
    static WALL: RefCell<Vec<(OffsetDateTime, Instant)>> = const { RefCell::new(Vec::new()) };
    static DUE: RefCell<(Window, Vec<Instant>, Vec<Instant>)> = const { RefCell::new((Window::Main, Vec::new(), Vec::new())) };
}

fn record(at: Instant) {
    DUE.with_borrow_mut(|(window, main, settings)| {
        let list = if *window == Window::Main { main } else { settings };
        if !list.contains(&at) {
            list.push(at);
        }
    });
}

pub fn due(at: Instant) -> bool {
    if Instant::now() >= at {
        return true;
    }
    record(at);
    false
}

pub fn when(at: OffsetDateTime) {
    record(instant(at));
}

pub fn instant(at: OffsetDateTime) -> Instant {
    instant_for(at, OffsetDateTime::now_utc(), Instant::now())
}

fn instant_for(at: OffsetDateTime, wall: OffsetDateTime, now: Instant) -> Instant {
    let fresh = now + Duration::try_from(at - wall).unwrap_or_default();
    WALL.with_borrow_mut(|known| {
        known.retain(|(target, instant)| *instant > now && *target > wall);
        if at <= wall {
            return now;
        }
        if let Some(i) = known.iter().position(|(target, _)| *target == at) {
            let kept = known[i].1;
            if kept.max(fresh) - kept.min(fresh) < LATE {
                return kept;
            }
            known.remove(i);
        }
        known.push((at, fresh));
        if known.len() > KEPT {
            known.remove(0);
        }
        fresh
    })
}

pub fn by(at: Instant) {
    record(at);
}

pub fn due_after(since: Instant, wait: Duration) -> bool {
    due(since + wait)
}

pub fn due_clock(at: f64, clock: f64) -> bool {
    if clock >= at {
        return true;
    }
    if let Ok(wait) = Duration::try_from_secs_f64(at - clock) {
        record(Instant::now() + wait);
    }
    false
}

pub fn begin(window: Window) {
    DUE.with_borrow_mut(|(current, main, settings)| {
        *current = window;
        if window == Window::Main { main } else { settings }.clear();
    });
}

pub fn next(window: Window) -> Option<Instant> {
    DUE.with_borrow_mut(|(current, main, settings)| {
        *current = Window::Main;
        if window == Window::Main { main } else { settings }.iter().min().copied()
    })
}

#[cfg(test)]
pub fn pending(window: Window) -> Vec<Instant> {
    DUE.with_borrow(|(_, main, settings)| if window == Window::Main { main.clone() } else { settings.clone() })
}

#[derive(Default)]
pub struct Wake {
    pending: Vec<(Option<Instant>, f64)>,
}

impl Wake {
    pub fn at(&mut self, tx: &mut Tx, due: f64) {
        if self.arm(tx.clock(), None, due) {
            tx.wake_at(due);
        }
    }

    pub fn after(&mut self, tx: &mut Tx, step: Duration) {
        let due = tx.clock() + step.as_secs_f64();
        self.at(tx, due);
    }

    pub fn until(&mut self, tx: &mut Tx, at: Instant) {
        let due = tx.clock() + at.saturating_duration_since(Instant::now()).as_secs_f64();
        if self.arm(tx.clock(), Some(at), due) {
            tx.wake_at(due);
        }
    }

    fn arm(&mut self, clock: f64, deadline: Option<Instant>, due: f64) -> bool {
        self.pending.retain(|(_, armed)| clock < *armed);
        if let Some(i) = self.pending.iter().position(|(armed_for, _)| deadline.is_some() && *armed_for == deadline) {
            if self.pending[i].1 <= due + LATE.as_secs_f64() {
                return false;
            }
            self.pending.remove(i);
        }
        let covered = self.pending.iter().any(|(_, armed)| *armed <= due);
        if !covered {
            self.pending.push((deadline, due));
            if self.pending.len() > KEPT {
                self.pending.remove(0);
            }
        }
        !covered
    }
}

#[cfg(test)]
#[path = "wake_tests.rs"]
mod tests;
