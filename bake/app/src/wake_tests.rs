use std::time::{Duration, Instant};

use super::*;

#[test]
fn a_deadline_that_passes_before_the_poll_ends_still_wakes_it_at_once() {
    begin(Window::Main);
    let at = Instant::now() + Duration::from_millis(5);
    assert!(!due(at));
    std::thread::sleep(Duration::from_millis(10));
    assert_eq!(next(Window::Main), Some(at), "a deadline that came due while the poll ran is kept, so the wake is immediate");
}

#[test]
fn each_poll_starts_with_only_its_own_deadlines() {
    begin(Window::Main);
    assert!(!due(Instant::now() + Duration::from_secs(60)));
    begin(Window::Main);
    assert_eq!(next(Window::Main), None, "a deadline no check asked for again arms nothing");
}

#[test]
fn settings_deadlines_do_not_wake_main() {
    begin(Window::Settings);
    let at = Instant::now() + Duration::from_secs(5);
    assert!(!due(at));
    assert_eq!(next(Window::Settings), Some(at));
    begin(Window::Main);
    assert_eq!(next(Window::Main), None);
}

#[test]
fn a_clock_deadline_too_far_to_measure_arms_nothing() {
    begin(Window::Main);
    assert!(!due_clock(f64::MAX, 0.0));
    assert_eq!(next(Window::Main), None);
}

struct Lagging {
    wake: Wake,
    clock: f64,
    wall: Instant,
    armed: Vec<f64>,
    fired: usize,
}

impl Lagging {
    fn new() -> Self {
        Lagging { wake: Wake::default(), clock: 0.0, wall: Instant::now(), armed: Vec::new(), fired: 0 }
    }

    fn frame(&mut self, wall_step: Duration, clock_step: f64, at: Instant) {
        self.wall += wall_step;
        self.clock += clock_step;
        let clock = self.clock;
        let before = self.armed.len();
        self.armed.retain(|due| *due > clock);
        self.fired += before - self.armed.len();
        let due = self.wake.clock_of(clock, self.wall, at);
        if self.wake.arm(clock, due) {
            self.armed.push(due);
        }
    }
}

fn next_minute(start: Instant, wall: Instant) -> Instant {
    let minutes = (wall - start).as_secs() / 60 + 1;
    start + Duration::from_secs(minutes * 60)
}

#[test]
fn a_clock_that_lags_the_wall_still_wakes_once_per_deadline() {
    let mut w = Lagging::new();
    let start = w.wall;
    for _ in 0..(3 * 60 * 40) {
        let at = next_minute(start, w.wall + Duration::from_millis(25));
        w.frame(Duration::from_millis(25), 1.0 / 60.0, at);
    }
    let pending = w.armed.len();
    assert!(w.fired <= 3, "three wall minutes passed, so at most three timed wakes fire, not {}", w.fired);
    assert!(pending <= 1, "one wake waits for the next minute, not {pending}");
}

#[test]
fn a_clock_that_keeps_wall_time_wakes_on_the_deadline() {
    let mut w = Lagging::new();
    let start = w.wall;
    let at = start + Duration::from_secs(1);
    for _ in 0..30 {
        w.frame(Duration::from_millis(16), 0.016, at);
    }
    assert_eq!(w.armed.len(), 1);
    assert!((w.armed[0] - 1.0).abs() < 0.001, "the wake lands on the deadline, at {}", w.armed[0]);
}

#[test]
fn an_earlier_deadline_still_wakes_sooner_under_a_lagging_clock() {
    let mut w = Lagging::new();
    let start = w.wall;
    w.frame(Duration::from_millis(25), 1.0 / 60.0, start + Duration::from_secs(60));
    let late = w.armed[0];
    w.frame(Duration::from_millis(25), 1.0 / 60.0, start + Duration::from_secs(5));
    assert_eq!(w.armed.len(), 2);
    assert!(w.armed[1] < late, "a five second deadline wakes before the minute one");
}
