use std::time::{Duration, Instant};

const ON_SCREEN: Duration = Duration::from_secs(1);

/// Whether the screen needs a cover while the app is away. The page can't be drawn again once the
/// app is in the background, so what counts is what was drawn last, not what the page holds now.
#[derive(Default)]
pub struct Veiled {
    secret: bool,
    hid: Option<Instant>,
    up: bool,
    back: bool,
}

impl Veiled {
    pub const fn new() -> Self {
        Veiled { secret: false, hid: None, up: false, back: false }
    }

    pub fn left(&mut self, now: Instant) -> bool {
        self.back = false;
        let seen = self.secret || self.hid.is_some_and(|at| now.duration_since(at) < ON_SCREEN);
        let cover = seen && !self.up;
        self.up |= seen;
        cover
    }

    pub fn returned(&mut self) -> bool {
        self.back = self.up;
        self.up
    }

    pub fn wants_a_frame(&self) -> bool {
        self.up && self.back
    }

    pub fn drew(&mut self, secret: bool, now: Instant) -> bool {
        if self.secret && !secret {
            self.hid = Some(now);
        }
        self.secret = secret;
        self.wants_a_frame()
    }

    pub fn lift(&mut self) -> bool {
        let lift = self.wants_a_frame();
        self.up &= !lift;
        lift
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_on_screen_is_covered_until_the_page_is_drawn_again() {
        let (mut v, now) = (Veiled::new(), Instant::now());
        v.drew(true, now);
        assert!(v.left(now), "covered as the app leaves");
        assert!(!v.lift() && !v.wants_a_frame(), "and it stays while the app is away");
        assert!(v.returned() && v.wants_a_frame(), "coming back asks for a frame");
        assert!(v.drew(false, now), "which lets the cover go");
        assert!(v.lift() && !v.wants_a_frame());
        assert!(!v.lift(), "once");
        assert!(!v.left(now + ON_SCREEN), "with nothing showing, leaving again covers nothing");
    }

    #[test]
    fn a_secret_hidden_a_moment_ago_may_still_be_on_screen() {
        let (mut v, now) = (Veiled::new(), Instant::now());
        v.drew(true, now);
        v.drew(false, now);
        assert!(v.left(now + ON_SCREEN / 2));
        let mut v = Veiled::new();
        v.drew(true, now);
        v.drew(false, now);
        assert!(!v.left(now + ON_SCREEN));
    }

    #[test]
    fn an_app_that_showed_no_secret_is_never_covered() {
        let (mut v, now) = (Veiled::new(), Instant::now());
        for _ in 0..3 {
            assert!(!v.drew(false, now));
            assert!(!v.left(now) && !v.returned() && !v.wants_a_frame() && !v.lift());
        }
    }

    #[test]
    fn leaving_again_before_the_cover_lifts_keeps_the_one_already_there() {
        let (mut v, now) = (Veiled::new(), Instant::now());
        v.drew(true, now);
        assert!(v.left(now));
        v.returned();
        v.drew(false, now);
        assert!(!v.left(now), "no second cover");
        assert!(!v.lift(), "a lift asked for on the last visit does nothing while away");
        assert!(v.returned() && v.lift(), "and coming back still takes it off");
    }
}
