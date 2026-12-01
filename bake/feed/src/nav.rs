pub const KEEP: usize = 100;

#[derive(Clone, Debug, PartialEq)]
pub struct History<P> {
    places: Vec<P>,
    at: usize,
}

impl<P> Default for History<P> {
    fn default() -> History<P> {
        History { places: Vec::new(), at: 0 }
    }
}

impl<P: Clone + PartialEq> History<P> {
    pub fn current(&self) -> Option<&P> {
        self.places.get(self.at)
    }

    pub fn places(&self) -> &[P] {
        &self.places
    }

    pub fn leave(&mut self, from: Option<&P>) {
        if let (true, Some(from)) = (self.places.is_empty(), from) {
            self.places.push(from.clone());
        }
        self.places.truncate(self.at + 1);
    }

    pub fn visit(&mut self, from: Option<&P>, to: &P) {
        if let (true, Some(from)) = (self.places.is_empty(), from) {
            self.places.push(from.clone());
        }
        if self.current() == Some(to) {
            return;
        }
        if !self.places.is_empty() {
            self.places.truncate(self.at + 1);
        }
        self.places.push(to.clone());
        if self.places.len() > KEEP {
            self.places.drain(..self.places.len() - KEEP);
        }
        self.at = self.places.len() - 1;
    }

    pub fn can_back(&self, here: Option<&P>) -> bool {
        self.at > 0 || self.strayed(here)
    }

    pub fn can_forward(&self) -> bool {
        self.at + 1 < self.places.len()
    }

    pub fn back(&mut self, here: Option<&P>) -> Option<P> {
        if self.strayed(here) {
            return self.current().cloned();
        }
        self.at = self.at.checked_sub(1)?;
        self.current().cloned()
    }

    pub fn forward(&mut self) -> Option<P> {
        if !self.can_forward() {
            return None;
        }
        self.at += 1;
        self.current().cloned()
    }

    pub fn map(&mut self, f: impl Fn(&P) -> Option<P>) {
        for place in &mut self.places {
            if let Some(moved) = f(place) {
                *place = moved;
            }
        }
        let mut i = 1;
        while i < self.places.len() {
            if self.places[i] == self.places[i - 1] {
                self.places.remove(i);
                if self.at >= i {
                    self.at -= 1;
                }
            } else {
                i += 1;
            }
        }
    }

    fn strayed(&self, here: Option<&P>) -> bool {
        self.current().is_some() && here != self.current()
    }
}

#[cfg(test)]
#[path = "nav_tests.rs"]
mod tests;
