use std::time::{Duration, Instant};

const LANDED: Duration = Duration::from_millis(700);
pub const LOOK_AGAIN: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    Absent,
    Moving,
    Over,
}

#[derive(Clone, Copy)]
pub struct Sheet {
    pub wanted: bool,
    pub standing: Standing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Rest,
    Wait,
    Lower(usize),
    Raise(usize),
}

pub fn next(sheets: [Sheet; 2]) -> Step {
    if sheets.iter().any(|s| s.standing == Standing::Moving) {
        return Step::Wait;
    }
    let lower = sheets.iter().position(|s| !s.wanted && s.standing == Standing::Over).map(Step::Lower);
    let raise = || sheets.iter().position(|s| s.wanted && s.standing == Standing::Absent).map(Step::Raise);
    lower.or_else(raise).unwrap_or(Step::Rest)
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

    pub fn at_rest(&mut self, sheets: [Sheet; 2], now: Instant) {
        if sheets.iter().any(|s| s.standing == Standing::Over) {
            self.lands.get_or_insert(now);
        }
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

    #[test]
    fn a_page_stays_let_go_while_one_of_two_covers_is_left() {
        for left in [0, 1] {
            let sheets = |over: bool| [0, 1].map(|at| Sheet { wanted: over && at == left, standing: if over && at == left { Standing::Over } else { Standing::Absent } });
            let (mut c, start) = (Cover::new(), Instant::now());
            c.covering(start);
            assert!(c.redraw(false, start + LANDED, || Standing::Over) && c.hidden());
            let closed = start + LANDED * 2;
            c.leaving();
            c.redraw(false, closed, || Standing::Over);
            c.at_rest(sheets(true), closed);
            assert_eq!(c.due(), Some(closed), "the page is asked to let go again");
            assert!(c.redraw(false, closed, || Standing::Over) && c.hidden());
            assert!(!c.redraw(true, closed + LANDED, || Standing::Over), "news draws nothing behind the one that is left");
            c.leaving();
            c.at_rest(sheets(false), closed + LANDED);
            assert!(c.redraw(false, closed + LANDED, || Standing::Absent) && !c.hidden(), "the last one leaving gives the page back");
        }
    }

    struct Stack {
        above: Vec<usize>,
        wanted: [bool; 2],
    }

    impl Stack {
        fn settle(&mut self) {
            for _ in 0..8 {
                let standing = |at| if self.above.contains(&at) { Standing::Over } else { Standing::Absent };
                match next([0, 1].map(|at| Sheet { wanted: self.wanted[at], standing: standing(at) })) {
                    Step::Rest => return,
                    Step::Wait => unreachable!("nothing moves here"),
                    Step::Lower(at) => self.above.truncate(self.above.iter().position(|a| *a == at).expect("only a screen that stands is lowered")),
                    Step::Raise(at) => self.above.push(at),
                }
            }
            panic!("never at rest: {:?} for {:?}", self.above, self.wanted);
        }
    }

    #[test]
    fn a_screen_that_should_show_comes_back_when_the_one_under_it_leaves() {
        for from in [vec![], vec![0], vec![1], vec![0, 1], vec![1, 0]] {
            for wanted in [[false, false], [true, false], [false, true], [true, true]] {
                let mut stack = Stack { above: from.clone(), wanted };
                stack.settle();
                assert_eq!([0, 1].map(|at| stack.above.contains(&at)), wanted, "{from:?}");
            }
        }
        let mut call_over_settings = Stack { above: vec![0, 1], wanted: [false, true] };
        call_over_settings.settle();
        assert_eq!(call_over_settings.above, [1], "the call stays on screen without Settings under it");
    }

    #[test]
    fn nothing_is_asked_of_a_screen_while_another_moves() {
        for wanted in [false, true] {
            for other in [Standing::Absent, Standing::Over] {
                let sheets = [Sheet { wanted: !wanted, standing: Standing::Moving }, Sheet { wanted, standing: other }];
                assert_eq!(next(sheets), Step::Wait, "{wanted} {other:?}");
            }
        }
    }
}
