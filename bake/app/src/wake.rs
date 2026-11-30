use std::cell::RefCell;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use feed::wake::{Bell, Sender};
use rune::Tx;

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

thread_local! {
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

pub fn later(wait: time::Duration) {
    record(Instant::now() + Duration::try_from(wait).unwrap_or_default());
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
    armed: Option<f64>,
    anchor: Option<Anchor>,
}

#[derive(Clone, Copy)]
struct Anchor {
    wall: Instant,
    clock: f64,
    until: f64,
}

impl Wake {
    pub fn at(&mut self, tx: &mut Tx, due: f64) {
        if self.arm(tx.clock(), due) {
            tx.wake_at(due);
        }
    }

    pub fn after(&mut self, tx: &mut Tx, step: Duration) {
        let due = tx.clock() + step.as_secs_f64();
        self.at(tx, due);
    }

    pub fn until(&mut self, tx: &mut Tx, at: Instant) {
        let due = self.clock_of(tx.clock(), Instant::now(), at);
        self.at(tx, due);
    }

    fn arm(&mut self, clock: f64, due: f64) -> bool {
        let rearm = self.armed.is_none_or(|armed| clock >= armed || armed > due + 0.001);
        if rearm {
            self.armed = Some(due);
        }
        rearm
    }

    fn clock_of(&mut self, clock: f64, now: Instant, at: Instant) -> f64 {
        let direct = clock + at.saturating_duration_since(now).as_secs_f64();
        if at <= now {
            return direct;
        }
        let due = match self.anchor {
            Some(a) if clock < a.until => {
                let shift = if at >= a.wall { (at - a.wall).as_secs_f64() } else { -(a.wall - at).as_secs_f64() };
                (a.clock + shift).max(direct)
            }
            _ => {
                self.anchor = Some(Anchor { wall: at, clock: direct, until: direct });
                direct
            }
        };
        if let Some(a) = self.anchor.as_mut() {
            a.until = a.until.max(due);
        }
        due
    }
}

#[cfg(test)]
#[path = "wake_tests.rs"]
mod tests;
