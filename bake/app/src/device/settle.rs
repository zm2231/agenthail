use std::time::{Duration, Instant};

const LANDED: Duration = Duration::from_millis(700);

/// Rune reports no new positions to VoiceOver while anything on screen animates, and a working
/// chat's dot always does, so each change is drawn once more after its slide has landed.
#[derive(Default)]
pub struct Settle {
    due: Option<Instant>,
    again: bool,
}

impl Settle {
    pub const fn new() -> Self {
        Settle { due: None, again: false }
    }

    pub fn drawn(&mut self, listening: bool, now: Instant) -> bool {
        if !listening {
            *self = Settle::new();
            return false;
        }
        if std::mem::take(&mut self.again) {
            return false;
        }
        self.due.replace(now + LANDED).is_none()
    }

    pub fn redraw(&mut self, changed: bool, now: Instant) -> bool {
        if changed || self.due.is_none_or(|at| now < at) {
            return changed;
        }
        self.due = None;
        self.again = true;
        true
    }

    pub fn due(&self) -> Option<Instant> {
        self.due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_drawn_once_more_after_it_lands_and_then_rests() {
        let (mut s, start) = (Settle::new(), Instant::now());
        assert!(s.drawn(true, start), "the first change asks for a wake");
        assert!(!s.redraw(false, start + LANDED / 2), "not while the slide is moving");
        let second = start + LANDED / 2;
        assert!(!s.drawn(true, second), "a second change moves the wake");
        assert_eq!(s.due(), Some(second + LANDED));
        assert!(!s.redraw(false, start + LANDED));
        assert!(s.redraw(false, second + LANDED));
        assert!(!s.drawn(true, second + LANDED));
        assert_eq!(s.due(), None, "the extra draw asks for no further one");
        assert!(!s.redraw(false, second + LANDED * 9));
    }

    #[test]
    fn a_change_that_lands_with_the_redraw_gets_its_own() {
        let (mut s, start) = (Settle::new(), Instant::now());
        s.drawn(true, start);
        assert!(s.redraw(true, start + LANDED));
        s.drawn(true, start + LANDED);
        assert_eq!(s.due(), Some(start + LANDED * 2));
    }

    #[test]
    fn nothing_is_drawn_again_when_nobody_reads_the_positions() {
        let (mut s, start) = (Settle::new(), Instant::now());
        assert!(!s.drawn(false, start));
        assert!(!s.redraw(false, start + LANDED));
    }

    #[test]
    fn a_waiting_redraw_goes_when_the_reader_is_turned_off() {
        let (mut s, start) = (Settle::new(), Instant::now());
        s.drawn(true, start);
        s.drawn(false, start + LANDED / 2);
        assert_eq!(s.due(), None);
        assert!(!s.redraw(false, start + LANDED));
    }
}
