use std::time::{Duration, Instant};

use time::OffsetDateTime;

use super::*;

#[test]
fn a_deadline_that_passes_before_the_poll_ends_still_wakes_it_at_once() {
    let started = Instant::now();
    let at = loop {
        assert!(started.elapsed() < Duration::from_secs(10), "every deadline passed before it was checked");
        begin(Window::Main);
        let at = Instant::now() + Duration::from_millis(5);
        if !due(at) {
            break at;
        }
    };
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
    assert_eq!(pending(Window::Main).len(), 1, "the same minute was recorded as two deadlines");
}

#[test]
fn a_wall_clock_jump_moves_a_kept_deadline() {
    let (wall, now) = (OffsetDateTime::now_utc(), Instant::now());
    let at = wall + time::Duration::seconds(30);
    let first = instant_for(at, wall, now);
    assert_eq!(instant_for(at, wall + time::Duration::milliseconds(10), now + Duration::from_millis(10)), first);
    let later = now + Duration::from_millis(20);
    let jumped = instant_for(at, wall + time::Duration::seconds(10), later);
    assert_eq!(jumped, later + Duration::from_secs(20), "the minute stayed 30 s away after the wall clock jumped 10 s ahead");
}

#[test]
fn a_wall_clock_jump_past_a_kept_deadline_wakes_at_once() {
    let (wall, now) = (OffsetDateTime::now_utc(), Instant::now());
    let at = wall + time::Duration::milliseconds(500);
    assert!(instant_for(at, wall, now) > now);
    let later = now + Duration::from_millis(10);
    assert_eq!(instant_for(at, wall + time::Duration::milliseconds(900), later), later, "a minute the wall clock jumped past still waited");
}

#[test]
fn a_wake_just_after_a_deadline_does_not_stand_in_for_it() {
    let mut w = Wake::default();
    assert!(w.arm(0.0, None, 10.0005));
    assert!(w.arm(0.0, None, 10.0), "a deadline half a millisecond before a waiting wake went unarmed");
    assert!(!w.arm(0.0, None, 10.0002), "a wake already waiting earlier was armed again");
}

const LAG_WALL: Duration = Duration::from_millis(25);
const LAG_CLOCK: f64 = 1.0 / 60.0;

struct Lagging {
    wake: Wake,
    frame: u32,
    clock: f64,
    wall: Instant,
    start: Instant,
    armed: Vec<(Option<Instant>, f64)>,
    arms: Vec<(Instant, f64)>,
    fired: Vec<(u32, Instant, f64, Option<Instant>)>,
}

impl Lagging {
    fn new() -> Self {
        let wall = Instant::now();
        Lagging { wake: Wake::default(), frame: 0, clock: 0.0, wall, start: wall, armed: Vec::new(), arms: Vec::new(), fired: Vec::new() }
    }

    fn step(&mut self, wall: Duration, clock: f64) {
        self.frame += 1;
        self.wall += wall;
        self.clock += clock;
        let now = self.clock;
        let (fired, left): (Vec<_>, Vec<_>) = self.armed.iter().partition(|(_, due)| *due <= now);
        self.fired.extend(fired.into_iter().map(|(at, due)| (self.frame, self.wall, due, at)));
        self.armed = left;
    }

    fn after(&mut self, step: f64) {
        let due = self.clock + step;
        self.at(due);
    }

    fn at(&mut self, due: f64) -> bool {
        let armed = self.wake.arm(self.clock, None, due);
        if armed {
            self.armed.push((None, due));
        }
        armed
    }

    fn until(&mut self, at: Instant) {
        let due = self.clock + at.saturating_duration_since(self.wall).as_secs_f64();
        if self.wake.arm(self.clock, Some(at), due) {
            self.armed.push((Some(at), due));
            self.arms.push((at, due));
        }
    }

    fn lag(&mut self, frames: u32) {
        for _ in 0..frames {
            self.step(LAG_WALL, LAG_CLOCK);
            let at = self.minute();
            self.until(at);
        }
    }

    fn minute(&self) -> Instant {
        self.start + Duration::from_secs(((self.wall - self.start).as_secs() / 60 + 1) * 60)
    }

    fn fired_for(&self, at: Instant) -> Vec<(u32, Instant)> {
        self.fired.iter().filter(|(.., armed_for)| *armed_for == Some(at)).map(|(frame, wall, ..)| (*frame, *wall)).collect()
    }

    fn arms_for(&self, at: Instant) -> usize {
        self.arms.iter().filter(|(armed_for, _)| *armed_for == at).count()
    }
}

#[test]
fn a_clock_that_lags_the_wall_wakes_soon_after_each_minute_without_stacking() {
    let mut w = Lagging::new();
    w.lag(3 * 60 * 40 + 80);
    for m in 1..=3 {
        let minute = w.start + Duration::from_secs(m * 60);
        let woke = w.fired_for(minute);
        let first = woke.iter().map(|(_, wall)| *wall).min();
        assert!(first.is_some_and(|wall| wall >= minute && wall - minute < Duration::from_millis(1600)), "minute {m} first woke {:?} after it turned", first.map(|wall| wall.saturating_duration_since(minute)));
        assert!(woke.windows(2).all(|pair| pair[1].0 - pair[0].0 >= 60), "minute {m} woke on frames {:?}", woke.iter().map(|(frame, _)| frame).collect::<Vec<_>>());
        assert!(woke.len() <= 25, "minute {m} woke {} times", woke.len());
    }
    let crowded = w.fired.iter().map(|(frame, ..)| w.fired.iter().filter(|(other, ..)| (*frame..*frame + 120).contains(other)).count()).max();
    assert!(crowded.is_some_and(|n| n <= 4), "{crowded:?} wakes fired within 120 frames");
}

#[test]
fn a_clock_deadline_asked_on_every_poll_arms_once_on_its_own_time() {
    let mut w = Lagging::new();
    let mut arms = 0;
    for _ in 0..600 {
        w.step(LAG_WALL, LAG_CLOCK);
        if w.clock < 5.0 && w.at(5.0) {
            arms += 1;
        }
    }
    assert_eq!(arms, 1);
    let dues: Vec<f64> = w.fired.iter().map(|(_, _, due, _)| *due).collect();
    assert_eq!(dues, vec![5.0]);
}

#[test]
fn a_clock_deadline_is_kept_in_clock_terms() {
    begin(Window::Main);
    assert!(!due_clock(5.0, 1.0));
    let kept = DUE.with_borrow(|(_, main, _)| main.clock.iter().map(|(at, _)| *at).collect::<Vec<_>>());
    assert_eq!(kept, vec![5.0]);
    assert!(next(Window::Main).is_some_and(|at| at > Instant::now() + Duration::from_secs(3)));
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
    let dues: Vec<f64> = w.fired.iter().map(|(_, _, due, _)| *due).collect();
    assert_eq!(dues.len(), 1);
    assert!((dues[0] - 1.0).abs() < 0.001, "the wake came at {}, not on the deadline", dues[0]);
}

#[test]
fn a_new_short_deadline_wakes_on_time_after_the_clock_has_drifted() {
    let mut w = Lagging::new();
    w.lag(30 * 40);
    let drift = (w.wall - w.start).as_secs_f64() - w.clock;
    assert!(drift > 9.0, "the clock is {drift} s behind");
    let search = w.wall + Duration::from_millis(250);
    let typed = w.clock;
    let fired = w.fired.len();
    w.until(search);
    for _ in 0..20 {
        w.step(LAG_WALL, LAG_CLOCK);
        let at = if w.wall < search { search } else { w.minute() };
        w.until(at);
    }
    assert_eq!(w.arms_for(search), 1);
    let dues: Vec<f64> = w.fired[fired..].iter().map(|(_, _, due, _)| *due).collect();
    assert_eq!(dues.len(), 1);
    assert!((dues[0] - (typed + 0.25)).abs() < 0.001, "the search woke at {} of clock, typed at {typed}", dues[0]);
}

#[test]
fn a_deadline_just_before_another_still_gets_its_own_wake() {
    let mut w = Lagging::new();
    w.lag(30 * 40);
    let near = w.minute() - Duration::from_millis(5);
    let fresh = w.clock + (near - w.wall).as_secs_f64();
    w.until(near);
    assert_eq!(w.arms_for(near), 1);
    let due = w.arms.last().map(|(_, due)| *due);
    assert!(due.is_some_and(|due| (due - fresh).abs() < 0.001), "it wakes at {due:?}, not {fresh}");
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
    assert!(w.arms.is_empty(), "the minute woke beside a frame wake that comes sooner");
    let (wall, clock) = (w.wall + LAG_WALL, w.clock + LAG_CLOCK);
    w.lag(400);
    let expected = clock + (w.minute() - wall).as_secs_f64();
    assert!((w.arms[0].1 - expected).abs() < 0.001, "the minute woke at {}, not {expected}", w.arms[0].1);
    assert!(w.arms.len() <= 4, "the minute was armed {} times in ten seconds", w.arms.len());
}

#[test]
fn waiting_wakes_stay_few() {
    let mut w = Lagging::new();
    for i in 0..100 {
        w.until(w.start + Duration::from_secs(1000 - i));
    }
    assert!(w.wake.pending.len() <= KEPT, "{} wakes remembered", w.wake.pending.len());
    assert_eq!(w.arms.len(), 100, "an earlier deadline went without a wake");
    w.until(w.start + Duration::from_secs(1000));
    assert_eq!(w.arms.len(), 100, "a later deadline woke though earlier wakes come first");
}
