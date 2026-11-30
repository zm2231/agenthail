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

const LAG_WALL: Duration = Duration::from_millis(25);
const LAG_CLOCK: f64 = 1.0 / 60.0;

struct Lagging {
    wake: Wake,
    clock: f64,
    wall: Instant,
    start: Instant,
    armed: Vec<f64>,
    arms: Vec<(Instant, f64)>,
    fired: Vec<f64>,
}

impl Lagging {
    fn new() -> Self {
        let wall = Instant::now();
        Lagging { wake: Wake::default(), clock: 0.0, wall, start: wall, armed: Vec::new(), arms: Vec::new(), fired: Vec::new() }
    }

    fn step(&mut self, wall: Duration, clock: f64) {
        self.wall += wall;
        self.clock += clock;
        let now = self.clock;
        let (fired, left): (Vec<f64>, Vec<f64>) = self.armed.iter().partition(|due| **due <= now);
        self.fired.extend(fired);
        self.armed = left;
    }

    fn after(&mut self, step: f64) {
        let due = self.clock + step;
        if self.wake.arm(self.clock, due) {
            self.armed.push(due);
        }
    }

    fn until(&mut self, at: Instant) {
        let due = self.wake.clock_of(self.clock, self.wall, at);
        if self.wake.arm(self.clock, due) {
            self.armed.push(due);
            self.arms.push((at, due));
        }
    }

    fn minute(&self) -> Instant {
        self.start + Duration::from_secs(((self.wall - self.start).as_secs() / 60 + 1) * 60)
    }

    fn deadlines(&self) -> Vec<Instant> {
        let mut seen: Vec<Instant> = self.arms.iter().map(|(at, _)| *at).collect();
        seen.dedup();
        seen
    }
}

#[test]
fn a_clock_that_lags_the_wall_arms_each_deadline_once() {
    let mut w = Lagging::new();
    for _ in 0..(3 * 60 * 40) {
        w.step(LAG_WALL, LAG_CLOCK);
        let at = w.minute();
        w.until(at);
    }
    let minutes: Vec<Instant> = (1..=3).map(|m| w.start + Duration::from_secs(m * 60)).collect();
    assert_eq!(w.deadlines(), minutes, "each minute is armed, in order");
    assert_eq!(w.arms.len(), 3, "one wake per minute, not one per poll");
    assert_eq!(w.fired.len(), 2, "two of them have come due on the lagging clock: {:?}", w.fired);
    assert!((w.fired[0] - 60.0).abs() < 0.03, "the first lands a minute after it was armed, at {}", w.fired[0]);
    assert!((w.fired[1] - 100.0).abs() < 0.03, "the second a minute after the first minute turned, at {}", w.fired[1]);
}

#[test]
fn a_clock_that_keeps_wall_time_wakes_on_the_deadline() {
    let mut w = Lagging::new();
    let at = w.start + Duration::from_secs(1);
    for _ in 0..70 {
        w.step(Duration::from_millis(16), 0.016);
        if w.wall < at {
            w.until(at);
        }
    }
    assert_eq!(w.arms.len(), 1);
    assert_eq!(w.fired.len(), 1);
    assert!((w.fired[0] - 1.0).abs() < 0.001, "the wake lands on the deadline, at {}", w.fired[0]);
}

#[test]
fn a_new_short_deadline_wakes_on_time_after_the_clock_has_drifted() {
    let mut w = Lagging::new();
    for _ in 0..(30 * 40) {
        w.step(LAG_WALL, LAG_CLOCK);
        let at = w.minute();
        w.until(at);
    }
    let drift = (w.wall - w.start).as_secs_f64() - w.clock;
    assert!(drift > 9.0, "the clock is {drift} s behind");
    let search = w.wall + Duration::from_millis(250);
    let typed = w.clock;
    w.until(search);
    assert_eq!(w.arms.len(), 2, "the search deadline is armed beside the minute");
    let (_, due) = w.arms[1];
    assert!((due - (typed + 0.25)).abs() < 0.001, "the search wakes 250 ms of clock after it was asked, at {due}");
    for _ in 0..20 {
        w.step(LAG_WALL, LAG_CLOCK);
        let at = if w.wall < search { search } else { w.minute() };
        w.until(at);
        if w.wall < search {
            assert_eq!(w.arms.len(), 2, "the search deadline is armed once");
        }
    }
    assert_eq!(w.fired, vec![due], "the search wake fires on its due time");
    assert_eq!(w.arms.len(), 3, "the minute is armed again once after the search wake");
    assert!((w.arms[2].1 - w.arms[0].1).abs() < 0.001, "with its first due time, so it doesn't wake earlier");
}

#[test]
fn a_busy_frame_wake_leaves_the_deadline_armed_once_it_settles() {
    let mut w = Lagging::new();
    for _ in 0..200 {
        w.step(LAG_WALL, LAG_CLOCK);
        w.after(0.016);
        let at = w.minute();
        w.until(at);
    }
    assert!(w.arms.is_empty(), "busy frame wakes come first");
    for _ in 0..400 {
        w.step(LAG_WALL, LAG_CLOCK);
        let at = w.minute();
        w.until(at);
    }
    assert_eq!(w.arms.len(), 1, "the minute is armed once when the busy wakes stop");
    let first = w.wake.seen.first().map(|(_, due)| *due);
    assert_eq!(Some(w.arms[0].1), first, "with the due time it got when first asked");
}
