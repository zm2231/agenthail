use std::time::{Duration, Instant};

use time::OffsetDateTime;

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

#[test]
fn deadlines_for_the_same_wall_time_share_one_instant() {
    begin(Window::Main);
    let at = OffsetDateTime::now_utc() + time::Duration::seconds(30);
    when(at);
    std::thread::sleep(Duration::from_millis(2));
    when(at);
    assert_eq!(pending(Window::Main).len(), 1, "a minute asked for again on a later poll is the same deadline");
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
        if self.wake.arm(self.clock, None, due) {
            self.armed.push(due);
        }
    }

    fn until(&mut self, at: Instant) {
        let due = self.clock + at.saturating_duration_since(self.wall).as_secs_f64();
        if self.wake.arm(self.clock, Some(at), due) {
            self.armed.push(due);
            self.arms.push((at, due));
        }
    }

    fn minute(&self) -> Instant {
        self.start + Duration::from_secs(((self.wall - self.start).as_secs() / 60 + 1) * 60)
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
    assert_eq!(w.arms.iter().map(|(at, _)| *at).collect::<Vec<_>>(), minutes, "one wake per minute, not one per poll");
    assert_eq!(w.fired.len(), 2, "two of them have come due on the lagging clock: {:?}", w.fired);
    assert!((w.fired[0] - 60.0).abs() < 0.03, "the first lands a minute after it was armed, at {}", w.fired[0]);
    assert!((w.fired[1] - 90.0).abs() < 0.03, "the second is armed when the first fires, half a minute of wall before it, at {}", w.fired[1]);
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
    }
    assert_eq!(w.fired, vec![due], "the search wake fires on its due time");
    assert_eq!(w.arms.len(), 2, "the minute's first wake is still waiting, so it isn't armed again");
}

#[test]
fn a_deadline_just_after_another_still_gets_its_own_wake() {
    let mut w = Lagging::new();
    for _ in 0..(30 * 40) {
        w.step(LAG_WALL, LAG_CLOCK);
        let at = w.minute();
        w.until(at);
    }
    let minute = w.minute();
    let near = minute - Duration::from_millis(5);
    w.until(near);
    assert_eq!(w.arms.len(), 2, "a different deadline 5 ms before the minute is armed on its own");
    assert!(w.arms[1].1 < w.arms[0].1 - 9.0, "from now, not from the minute's drifted due");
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
    let (wall, clock) = (w.wall + LAG_WALL, w.clock + LAG_CLOCK);
    for _ in 0..400 {
        w.step(LAG_WALL, LAG_CLOCK);
        let at = w.minute();
        w.until(at);
    }
    assert_eq!(w.arms.len(), 1, "the minute is armed once when the busy wakes stop");
    let expected = clock + (w.minute() - wall).as_secs_f64();
    assert!((w.arms[0].1 - expected).abs() < 0.001, "from the first quiet frame, at {}", w.arms[0].1);
}

#[test]
fn waiting_wakes_stay_few() {
    let mut w = Lagging::new();
    for i in 0..100 {
        w.until(w.start + Duration::from_secs(1000 - i));
    }
    assert!(w.wake.pending.len() <= KEPT, "{} wakes remembered", w.wake.pending.len());
    assert_eq!(w.arms.len(), 100, "each earlier deadline still gets its wake");
}
