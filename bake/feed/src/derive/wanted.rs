use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};

static RING: OnceLock<fn()> = OnceLock::new();

#[derive(Default)]
struct Names {
    seen: HashSet<String>,
    fresh: Vec<String>,
}

#[derive(Clone, Default)]
pub struct Wanted(Arc<Mutex<Names>>);

impl Wanted {
    pub fn on_new(ring: fn()) {
        let _ = RING.set(ring);
    }

    pub(crate) fn want(&self, id: &str) {
        let mut names = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if names.seen.contains(id) {
            return;
        }
        names.seen.insert(id.to_string());
        names.fresh.push(id.to_string());
        drop(names);
        if let Some(ring) = RING.get() {
            ring();
        }
    }

    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()).fresh)
    }

    pub fn again(&self) {
        let mut names = self.0.lock().unwrap_or_else(|e| e.into_inner());
        names.fresh = names.seen.iter().cloned().collect();
    }
}
