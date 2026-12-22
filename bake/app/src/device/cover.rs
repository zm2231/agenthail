use std::time::{Duration, Instant};

const LANDED: Duration = Duration::from_millis(700);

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

    pub fn redraw(&mut self, changed: bool, now: Instant) -> bool {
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
        assert!(c.redraw(true, start) && !c.redraw(false, start), "an open page draws what changed");
        c.covering(start);
        assert!(c.redraw(true, start + LANDED / 2) && !c.hidden(), "it is still in sight while the cover slides in");
        assert_eq!(c.due(), Some(start + LANDED));
        assert!(c.redraw(false, start + LANDED) && c.hidden(), "drawn once more to let go");
        assert!(!c.redraw(true, start + LANDED * 2), "news draws nothing behind the cover");
        assert_eq!(c.due(), None, "and it asks for no wake");
        c.leaving();
        assert!(c.redraw(false, start + LANDED * 3) && !c.hidden(), "everything since is drawn as the cover leaves");
        assert!(!c.redraw(false, start + LANDED * 3));
    }
}
