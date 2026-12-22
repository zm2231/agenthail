use std::time::{Duration, Instant};

const LANDED: Duration = Duration::from_millis(700);
const LOOK_AGAIN: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Absent,
    Moving,
    Over,
}

#[derive(Default)]
pub struct Cover {
    lands: Option<Instant>,
    hidden: bool,
}

impl Cover {
    pub const fn new() -> Self {
        Cover { lands: None, hidden: false }
    }

    pub fn covering(&mut self, now: Instant) {
        self.lands = Some(now + LANDED);
    }

    pub fn leaving(&mut self) {
        self.lands = None;
    }

    pub fn redraw(&mut self, changed: bool, now: Instant, standing: impl FnOnce() -> Standing) -> bool {
        if self.lands.is_some_and(|at| now >= at) {
            match standing() {
                Standing::Absent => self.lands = None,
                Standing::Moving => self.lands = Some(now + LOOK_AGAIN),
                Standing::Over => {}
            }
        }
        let hidden = self.lands.is_some_and(|at| now >= at);
        if std::mem::replace(&mut self.hidden, hidden) != hidden {
            return true;
        }
        changed && !hidden
    }

    pub fn hidden(&self) -> bool {
        self.hidden
    }

    pub fn due(&self) -> Option<Instant> {
        self.lands.filter(|_| !self.hidden)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_covered_page_is_let_go_once_and_drawn_again_when_the_cover_leaves() {
        let (mut c, start) = (Cover::new(), Instant::now());
        assert!(c.redraw(true, start, || Standing::Over) && !c.redraw(false, start, || Standing::Over), "an open page draws what changed");
        c.covering(start);
        assert!(c.redraw(true, start + LANDED / 2, || Standing::Over) && !c.hidden(), "it is still in sight while the cover slides in");
        assert_eq!(c.due(), Some(start + LANDED));
        assert!(c.redraw(false, start + LANDED, || Standing::Over) && c.hidden(), "drawn once more to let go");
        assert!(!c.redraw(true, start + LANDED * 2, || Standing::Over), "news draws nothing behind the cover");
        assert_eq!(c.due(), None, "and it asks for no wake");
        c.leaving();
        assert!(c.redraw(false, start + LANDED * 3, || Standing::Over) && !c.hidden(), "everything since is drawn as the cover leaves");
        assert!(!c.redraw(false, start + LANDED * 3, || Standing::Over));
    }

    #[test]
    fn a_page_hides_only_behind_a_cover_that_is_really_there() {
        let (mut c, start) = (Cover::new(), Instant::now());
        c.covering(start);
        assert!(!c.redraw(false, start + LANDED, || Standing::Absent) && !c.hidden(), "the cover never came");
        assert_eq!(c.due(), None);
        c.covering(start);
        assert!(!c.redraw(false, start + LANDED, || Standing::Moving) && !c.hidden(), "a slow one is waited for");
        assert_eq!(c.due(), Some(start + LANDED + LOOK_AGAIN));
        assert!(c.redraw(false, start + LANDED * 2, || Standing::Over) && c.hidden());
        assert!(c.redraw(false, start + LANDED * 3, || Standing::Absent) && !c.hidden(), "a cover that went on its own gives the page back");
    }
}
